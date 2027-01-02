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

/// A post of radius 4 (or a hole of radius 4 in a block 20 x 20) 12 tall, with two notches 1.4 wide
/// and 7 deep cut through its rim at x > 0 and at y > 0.
fn notched_rim(s: &mut Session, hole: bool) {
    let x = if hole {
        run(s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 12, "operation": "new", "body_name": "P"}));
        run(s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": 4, "height": 14, "axis": [0, 0, 1], "operation": "cut"}));
        2.0
    } else {
        run(s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 4, "height": 12, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}));
        3.0
    };
    run(s, "solid.box", json!({"corner": [x, -0.7, 5], "length": 3, "width": 1.4, "height": 10, "operation": "cut"}));
    run(s, "solid.box", json!({"corner": [-0.7, x, 5], "length": 1.4, "width": 3, "height": 10, "operation": "cut"}));
}

/// The volume of [`notched_rim`] `tall` instead of 12, the short stretch of its rim, between the
/// notches, rounded `r`. A notch's section is the integral of sqrt(16 - y^2) - 3 (post) or
/// 5 - sqrt(16 - y^2) (hole) over |y| < 0.7. At `x` from the wall the round is
/// r - sqrt(r^2 - (r - x)^2) deep, over the arc of radius p = 4 - x (post) or 4 + x (hole)
/// between the notches' walls, a quarter turn less asin(0.7 / p) at each: summed over x = r (1 - cos a).
fn notched_volume(hole: bool, tall: f64, r: f64) -> f64 {
    let under = 0.7 * (16.0f64 - 0.49).sqrt() + 16.0 * (0.7f64 / 4.0).det_asin();
    let (section, notch, side) = if hole { (400.0 - 16.0 * PI, 7.0 - under, 1.0) } else { (16.0 * PI, under - 4.2, -1.0) };
    let n = 2000;
    let step = PI / 2.0 / f64::from(n);
    let round: f64 = (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let p = 4.0 + side * r * (1.0 - a.det_cos());
            r * (1.0 - a.det_sin()) * p * (PI / 2.0 - 2.0 * (0.7 / p).det_asin()) * r * a.det_sin() * step
        })
        .sum();
    section * tall - 2.0 * notch * (tall - 5.0) - round
}

/// Two notches cut the rim of a post, or of a hole, into two stretches. A round on one of them
/// stays on that one when the top moves (#38796): the other one came out round as well.
#[test]
fn a_round_on_one_stretch_of_a_notched_rim_stays_on_that_stretch() {
    let on_short = 8.0f64.sqrt();
    for hole in [false, true] {
        for d in [-0.5, 1.0] {
            let mut s = Session::default();
            notched_rim(&mut s, hole);
            run(&mut s, "solid.fillet", json!({"edges": [[on_short, on_short, 12]], "radius": 0.3}));
            let (got, want) = (volume(&mut s), notched_volume(hole, 12.0, 0.3));
            assert!((got - want).abs() < 1e-4, "hole {hole}, before: {got} against {want}");
            let top = if hole { [7, 7, 12] } else { [0, 0, 12] };
            run(&mut s, "solid.offset_face", json!({"faces": [top], "distance": d}));
            let (got, want) = (volume(&mut s), notched_volume(hole, 12.0 + d, 0.3));
            assert!((got - want).abs() < 1e-4, "hole {hole} by {d}: {got} against {want}");
        }
    }
}

/// The part of #38796: a post whose slanted top two notches cut into two stretches, the round 0.1
/// on one of them. The ball rolled along that stretch, its points between the ball and the two
/// faces summed between the notches' walls, takes 0.02958 off; along both stretches 0.05139.
#[test]
fn a_round_on_one_stretch_of_a_slanted_notched_rim_stays_on_that_stretch() {
    let mut taken = [0.0; 2];
    for rounded in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 4, "height": 24, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}));
        let cut = |s: &mut Session, name: &str, plane: Value, points: Value, distance: f64| {
            run(s, "sketch.create", json!({"plane": plane, "name": name}));
            run(s, "sketch.line", json!({"sketch": name, "points": points, "closed": true}));
            run(s, "solid.extrude", json!({"sketch": name, "distance": distance, "operation": "cut", "targets": ["P"]}));
        };
        let slant =
            json!({"origin": [-13.47795134975158, 8.622344658718392, 0], "x_dir": [0.5388965411698995, 0.8423719593594737, 0], "y_dir": [0, 0, 1]});
        cut(&mut s, "S", slant, json!([[-16, 8.099598611263845], [16, 15.900401388736155], [16, 51.90040138873616], [-16, 51.90040138873616]]), 32.0);
        let first = json!({"origin": [0, 0, 4.4], "x_dir": [-0.5388965411698999, -0.8423719593594734, 0], "y_dir": [0.8423719593594734, -0.5388965411698999, 0]});
        let (x, y) = (3.367519716573381, 0.7149211604164833);
        cut(&mut s, "N0", first, json!([[x, -y], [6, -y], [6, y], [x, y]]), 80.0);
        let second =
            json!({"origin": [0, 0, 4.4], "x_dir": [0.2956142688380715, 0.955307387210699, 0], "y_dir": [-0.955307387210699, 0.2956142688380715, 0]});
        let (x, y) = (3.5659964444540546, 0.6828919210801481);
        cut(&mut s, "N1", second, json!([[x, -y], [6, -y], [6, y], [x, y]]), 80.0);
        for (moved, taken) in [false, true].into_iter().zip(&mut taken) {
            if moved {
                run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 12]], "distance": -0.2}));
            } else if rounded {
                run(
                    &mut s,
                    "solid.fillet",
                    json!({"body": "P", "edges": [[2.2011289030814147, -3.339914901912863, 11.603312137063877]], "radius": 0.1}),
                );
            }
            *taken += if rounded { -volume(&mut s) } else { volume(&mut s) };
        }
    }
    for (off, when) in taken.into_iter().zip(["before", "after"]) {
        assert!((off - 0.02958).abs() < 1e-4, "{when} the move the round takes {off}");
    }
}

/// The volume, faces and edges of the only body.
fn measured(s: &mut Session) -> (f64, Value, Value) {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    (body["volume_mm3"].as_f64().unwrap(), body["faces"].clone(), body["edges"].clone())
}

/// Twice the integral of sqrt(rad^2 - x^2) over |x| < `half`: the part of a disc between two walls.
fn between_walls(rad: f64, half: f64) -> f64 {
    2.0 * (half * (rad * rad - half * half).sqrt() + rad * rad * (half / rad).det_asin())
}

/// A post of radius 4 cut off flat at x = 3.4 and x = -3.4 from z = 5 up, its rim's +y stretch and
/// both flat walls' top edges rounded 0.5, the -y stretch sharp. The walls' rounds had cut the sharp
/// stretch's ends off, on its circle: with the rounds off it is one edge again, and stays sharp.
/// A level where the rounds are `x` in from the walls is 3.4 - x to either side, a half disc of
/// radius 4 - x at +y and one of radius 4 at -y; summed over x = r (1 - sin a), r (1 - cos a) down.
#[test]
fn a_sharp_stretch_the_rounds_beside_it_cut_short_stays_sharp() {
    let r = 0.5;
    let want = |tall: f64| {
        let level = |x: f64| (between_walls(4.0 - x, 3.4 - x) + between_walls(4.0, 3.4 - x)) / 2.0;
        let n = 2000;
        let step = PI / 2.0 / f64::from(n);
        let rounded: f64 = (0..n)
            .map(|i| {
                let a = (f64::from(i) + 0.5) * step;
                level(r * (1.0 - a.det_sin())) * r * a.det_sin() * step
            })
            .sum();
        80.0 * PI + level(0.0) * (tall - 5.0 - r) + rounded
    };
    for d in [0.5, -0.3] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 4, "height": 12, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}));
        for x in [3.4, -7.4] {
            run(&mut s, "solid.box", json!({"corner": [x, -6, 5], "length": 4, "width": 12, "height": 20, "operation": "cut"}));
        }
        run(&mut s, "solid.fillet", json!({"edges": [[0, 4, 12], [3.4, 0, 12], [-3.4, 0, 12]], "radius": r}));
        let (got, ..) = measured(&mut s);
        assert!((got - want(12.0)).abs() < 1e-5, "before: {got} against {}", want(12.0));
        run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 12]], "distance": d}));
        let (got, faces, edges) = measured(&mut s);
        assert!((got - want(12.0 + d)).abs() < 1e-5, "by {d}: {got} against {}", want(12.0 + d));
        assert_eq!((faces, edges), (json!(10), json!(22)), "by {d}");
    }
}

/// The same on a steep top (z = 30 + 1.5 x), one of the walls askew: a rail of the round passes
/// nearest an end of the sharp stretch between its own ends, though it is right across the post.
/// The walls are upright, so the top moved by d adds its outline seen from above, a disc of radius 4
/// less what lies past the walls 2.5 and `c` from its middle, times d sqrt(1 + 1.5^2).
#[test]
fn a_sharp_stretch_across_a_steep_post_is_not_the_rounds_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 4, "height": 120, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 16, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(&mut s, "sketch.line", json!({"sketch": "S", "points": [[-16, 6], [16, 54], [16, 300], [-16, 300]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 32, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.box", json!({"corner": [-8.5, -6, 2], "length": 6, "width": 12, "height": 200, "operation": "cut"}));
    let (from, to) = ([-0.593713134547243f64, -6.810591761509077f64], [3.793713134547243f64, 5.687213384499737f64]);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "N"}));
    let askew = json!([from, [10.728854917783142, -10.78544429969805], [15.116281186877629, 1.712360846310765], to]);
    run(&mut s, "sketch.line", json!({"sketch": "N", "points": askew, "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "N", "distance": 200, "operation": "cut", "targets": ["P"]}));
    let edges = json!([[0, 4, 30], [1.6, -0.56168918850467, 32.4], [-2.5, 0, 26.25]]);
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": edges, "radius": 0.2}));
    let (before, faces, edges) = measured(&mut s);
    run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 30]], "distance": 0.5}));
    let (after, faces_after, edges_after) = measured(&mut s);
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let c = (from[0] * dy - from[1] * dx) / (dx * dx + dy * dy).sqrt();
    let outline = (between_walls(4.0, 2.5) + between_walls(4.0, c)) / 2.0;
    let want = outline * 0.5 * (1.0f64 + 1.5 * 1.5).sqrt();
    assert!((after - before - want).abs() < 1e-5, "{before} and {after}: {} against {want}", after - before);
    assert_eq!((faces_after, edges_after), (faces, edges));
}

/// A block joined over one end of a rounded front leaves the front's top edge round up to x = 20 and
/// sharp past it. The round can't be put back to end there (it came back along the whole edge), so
/// the move is refused, says what to do, and the part stays as it was.
#[test]
fn a_round_that_ends_part_way_along_a_sharp_edge_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 10], [0, 10, 10]], "radius": 1}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 5, "height": 10, "operation": "join"}));
    // 20 of each edge rounded, the corner where they meet counted once: (5/3 - pi/2) of it back
    let before = 6000.0 - 40.0 * (1.0 - PI / 4.0) + 5.0 / 3.0 - PI / 2.0;
    assert!((volume(&mut s) - before).abs() < 1e-6);
    let e = s.execute("solid.offset_face", &json!({"faces": [[15, 15, 10]], "distance": 2})).unwrap_err().to_string();
    assert!(e.contains("move the face before adding the blend"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-6);
}

/// Draft takes the rounds off and puts them back as Offset Face does: the front of a block, a slot
/// cutting its top edge into two stretches, drafted by `lean` with the left stretch and the left side's
/// edge rounded 1, keeps its right stretch sharp. The same part with that stretch, 14 long, rounded
/// as well has less by the round between two faces at 90 degrees and the lean: cot(a / 2) - (pi - a) / 2
/// per length, a the angle between them.
#[test]
fn a_drafted_front_keeps_the_stretch_beside_a_slot_sharp() {
    for lean in [5.0f64, -5.0] {
        let part = |edges: Value| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "operation": "new", "body_name": "P"}));
            run(&mut s, "solid.box", json!({"corner": [12, -1, 5], "length": 4, "width": 6, "height": 6, "operation": "cut"}));
            run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1}));
            run(&mut s, "solid.draft", json!({"faces": [[20, 0, 3]], "neutral": "XY", "angle": format!("{lean} deg")}));
            volume(&mut s)
        };
        let one = part(json!([[6, 0, 10], [0, 10, 10]]));
        let both = part(json!([[6, 0, 10], [0, 10, 10], [23, 0, 10]]));
        let a = (90.0 + lean).to_radians();
        let want = 14.0 * ((a / 2.0).det_cos() / (a / 2.0).det_sin() - (PI - a) / 2.0);
        assert!((one - both - want).abs() < 1e-5, "{lean}: {one} less {both} against {want}");
    }
}

/// The volume of the body called `name`.
fn volume_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
    body["volume_mm3"].as_f64().unwrap()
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

/// #37977: a tube in front of a wall, inside the width of the 6 mm fillet at the wall's foot, is
/// kept: its outside trims the fillet and its bore stays open. 0.70.0 refused it.
///
/// The floor and the wall are 45 x 40 x 5 + 5 x 40 x 20 = 13000, the fillet adds
/// (1 - pi/4) 36 x 40 = 309.027, the bore takes 0.64 pi x 5 = 10.053 of the floor, and the tube
/// 12 tall adds (2.25 - 0.64) pi x 12 = 60.696, less what of the fillet stands over its whole foot,
/// 6.208 ([`under_foot`]): 13353.461.
#[test]
fn a_fillet_at_a_walls_foot_keeps_a_tube_within_its_width() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-5, -20, -5], "length": 45, "width": 40, "height": 5, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [-5, -20, 0], "length": 5, "width": 40, "height": 20, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.cylinder", json!({"base": [3, 0, 0], "axis": "Z", "radius": 1.5, "height": 12, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.cylinder", json!({"base": [3, 0, -8], "axis": "Z", "radius": 0.8, "height": 21, "operation": "cut", "targets": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 15, 0]], "radius": 6}));
    let want = 13_000.0 + (1.0 - PI / 4.0) * 1_440.0 - 0.64 * PI * 5.0 + 1.61 * PI * 12.0 - under_foot(1.5);
    assert!((want - 13_353.461).abs() < 1e-3, "{want}");
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-4, "{got} against {want}");
}

/// #37977: a chamfer at a wall's foot keeps what stands beside a tube in its width. A chamfer of `c`
/// is `c - x` high at `x` from the wall, so over a foot that lies all within it the mean height is
/// the one at the foot's middle.
///
/// Chamfer 6 on the part of the test above, its tube 12 tall at 3: 13000 + 18 x 40, the tube's
/// 1.61 pi (12 - 3), less its bore's 0.64 pi (5 + 3): 13749.437. A pin of radius 1.5, 12 tall, at
/// 3 adds 2.25 pi (12 - 3): 13813.054. A blind hole of radius 1, 3 deep, at 3 takes pi (3 + 3):
/// 13730.587.
///
/// Chamfer 7.46 on a floor 55 x 40 x 5 and a wall 15 x 40 x 20: 23000 + 7.46^2 / 2 x 40 = 24113.032.
/// A tube of 1.58 and 1.011, 11.44 tall, at 3.17 (4.29 high there) adds
/// (1.58^2 - 1.011^2) pi (11.44 - 4.29) and takes 1.011^2 pi (5 + 4.29): 24116.317. A square boss of
/// 0.82, 6.16 tall, its middle at 6.11 (1.35 high there) adds 0.82^2 (6.16 - 1.35): 24119.551.
#[test]
fn a_chamfer_at_a_walls_foot_keeps_what_stands_beside_a_tube() {
    let round = |base: [f64; 3], radius: f64, height: f64| json!({"base": base, "axis": "Z", "radius": radius, "height": height});
    let square = json!({"corner": [5.7, 7.94, 0], "length": 0.82, "width": 0.82, "height": 6.16});
    let six = 13_720.0 + 1.61 * PI * 9.0 - 0.64 * PI * 8.0;
    let bored = 1.011 * 1.011;
    let wide = 23_000.0 + 7.46 * 7.46 * 20.0 + (1.58 * 1.58 - bored) * PI * 7.15 - bored * PI * 9.29;
    for (what, back, tube, beside, chamfer, want, known) in [
        (
            "pin",
            5.0,
            [3.0, 0.0, 1.5, 0.8, 12.0],
            ("solid.cylinder", round([3.0, 10.0, 0.0], 1.5, 12.0), "join"),
            6.0,
            six + 2.25 * PI * 9.0,
            13_813.054,
        ),
        (
            "blind hole",
            5.0,
            [3.0, 0.0, 1.5, 0.8, 12.0],
            ("solid.cylinder", round([3.0, 10.0, -3.0], 1.0, 5.0), "cut"),
            6.0,
            six - PI * 6.0,
            13_730.587,
        ),
        ("square boss", 15.0, [3.17, -6.87, 1.58, 1.011, 11.44], ("solid.box", square, "join"), 7.46, wide + 0.82 * 0.82 * 4.81, 24_119.551),
    ] {
        assert!((want - known).abs() < 1e-3, "{what}: {want}");
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-back, -20, -5], "length": 40.0 + back, "width": 40, "height": 5, "body_name": "A"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-back, -20, 0], "length": back, "width": 40, "height": 20, "operation": "join", "targets": ["A"]}),
        );
        let [x, y, outside, bore, height] = tube;
        let (command, shape, operation) = beside;
        for (command, mut params, operation) in [
            ("solid.cylinder", round([x, y, 0.0], outside, height), "join"),
            (command, shape, operation),
            ("solid.cylinder", round([x, y, -8.0], bore, 34.0), "cut"),
        ] {
            params["operation"] = json!(operation);
            params["targets"] = json!(["A"]);
            run(&mut s, command, params);
        }
        run(&mut s, "solid.chamfer", json!({"edges": [[0, 19.5, 0]], "distance": chamfer}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-4, "{what}: {got} against {want}");
    }
}

/// What of a 6 mm fillet at a wall's foot stands over a circle of radius `r` whose middle is 3 from
/// the wall: `6 - sqrt(36 - (6 - x)^2)` high at `x` from it, over the circle's chord there, summed
/// over its half angle.
fn under_foot(r: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let in_from_rail = 3.0 + r * a.det_cos();
            let height = 6.0 - (36.0 - in_from_rail * in_from_rail).sqrt();
            2.0 * r * r * a.det_sin() * a.det_sin() * height * step
        })
        .sum()
}

/// `fillet-over-a-low-tube-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`): the
/// part of the test above with its tube only 0.15 tall, lower than the fillet all over it (0.19 at
/// its far side). 0.69.0 left a pit in the fillet over the whole tube, down to the tube's top, with
/// no message: 13293.525, which is 13309.027 less the bore in the floor and the tube
/// (0.64 pi x 5.15 = 10.355 and what of the fillet stands over the foot's 2.25 pi circle past 0.15,
/// 5.147). The tube is inside the fillet, and only its bore goes on up through it:
/// 13309.027 - 10.053 - 1.658 = 13297.316. Opened, the part is shown as saved; the rebuild says that
/// it came out differently, and Undo shows it.
#[test]
fn a_fillet_0_69_0_left_open_over_a_low_tube_closes_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-over-a-low-tube-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let filled = 13_000.0 + (1.0 - PI / 4.0) * 1_440.0;
    // a pit down to the tube's top, and its bore: never the part's volume
    let saved = filled - (under_foot(1.5) - 0.15 * 2.25 * PI) - 0.64 * PI * 5.15;
    assert!((volume(&mut s) - saved).abs() < 1e-4, "shown as saved: {} against {saved}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-4, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let want = filled - 0.64 * PI * 5.0 - under_foot(0.8);
    assert!((volume(&mut s) - want).abs() < 1e-4, "rebuilt: {} against {want}", volume(&mut s));
}

/// `fillet-over-a-bored-boss-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`):
/// two parts as above, the boss 0.15 tall with a hole of radius 0.8 that isn't drilled through: from
/// 0.05 up in the boss ("Blind"), and from 2 down in the floor ("Floor"). 0.70.0 filled the first
/// hole and left a pit in the fillet over the whole boss of the second, with no message. Now both
/// holes go on up through the fillet (#38840). Opened, both parts are shown as saved; the rebuild
/// says that they came out differently and keeps them, and Undo shows it.
#[test]
fn fillets_0_70_0_made_over_a_bored_boss_say_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-over-a-bored-boss-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let filled = 13_000.0 + (1.0 - PI / 4.0) * 1_440.0;
    let bore = 0.64 * PI;
    let saved = [("Blind", filled), ("Floor", filled - (under_foot(1.5) - 0.15 * 2.25 * PI) - bore * 2.15)];
    for (name, want) in saved {
        let got = volume_of(&mut s, name);
        assert!((got - want).abs() < 1e-4, "{name} as saved: {got} against {want}");
    }
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Blind") && said.contains("Floor") && said.contains("came out differently"), "{said}");
    for (name, want) in saved {
        let got = volume_of(&mut s, name);
        assert!((got - want).abs() < 1e-4, "{name} kept: {got} against {want}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    for (name, want) in [("Blind", filled - (under_foot(0.8) - 0.05 * bore)), ("Floor", filled - 2.0 * bore - under_foot(0.8))] {
        let got = volume_of(&mut s, name);
        assert!((got - want).abs() < 1e-4, "{name} rebuilt: {got} against {want}");
    }
}

/// A round of 5 at a wall's foot covers a tube 0.4 high, 2 from the wall, whose hole of radius 0.25
/// ends 0.2 below the floor. A slot 14.5 to 17 from the edge crosses the round's far side, so the
/// round is made with the floor carried on across it. The hole stays open up to the round
/// (#39830): against the same part without the tube, which is the round alone, the hole takes its
/// `0.2 pi 0.25^2` below the floor and the round over its circle. The hole used to be filled above
/// the floor and left as a closed space under it.
#[test]
fn a_round_run_past_a_slot_keeps_a_shallow_hole_in_the_tube_it_covers_open() {
    const TUBE: f64 = 0.25;
    let mut volume = [0.0; 2];
    for (tube, volume) in [false, true].into_iter().zip(&mut volume) {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
        if tube {
            run(&mut s, "solid.cylinder", json!({"base": [10, -12, 9], "axis": "Z", "radius": 0.5, "height": 1.4, "operation": "join"}));
            run(&mut s, "solid.cylinder", json!({"base": [10, -12, 9.8], "axis": "Z", "radius": TUBE, "height": 30, "operation": "cut"}));
        }
        run(&mut s, "solid.box", json!({"corner": [24, -17, 6], "length": 3, "width": 2.5, "height": 40, "operation": "cut"}));
        run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 5}));
        *volume = volume_of(&mut s, "P");
    }
    let n = 20_000;
    let step = PI / f64::from(n);
    // the round's height over the circle's chord 2 - 0.25 cos a from the wall, over the half angle
    let over: f64 = (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = 2.0 - TUBE * a.det_cos();
            2.0 * TUBE * TUBE * a.det_sin() * a.det_sin() * (5.0 - (25.0 - (5.0 - t) * (5.0 - t)).sqrt()) * step
        })
        .sum();
    let [bare, open] = volume;
    let want = bare - 0.2 * PI * TUBE * TUBE - over;
    assert!((open - want).abs() < 1e-5, "{open} against {want}");
}

/// A round of 2.943 where a wall leans back from a floor 1.394 wide, too narrow for it, over a boss
/// 0.0271 high with a hole down through it. On the first face the kernel carries on, the round
/// would fill the hole. It is refused by naming the hole, never made on another face instead: that
/// one ends elsewhere and came out 0.0732 larger than the same round with the boss and the hole made
/// after it, with no message (#38840).
#[test]
fn a_round_refused_for_a_hole_is_not_made_on_another_face_instead() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    let outline = json!([[-15, -5], [1.394, -5], [1.394, 0], [0, 0], [-2.0876, 2.8137], [-15, 2.8137]]);
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "A"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0.588, 0, -1], "axis": "Z", "radius": 0.506, "height": 1.0271, "operation": "join", "targets": ["A"]}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0.588, 0, -2.205], "axis": "Z", "radius": 0.29, "height": 62.205, "operation": "cut", "targets": ["A"]}),
    );
    let e = s.execute("solid.fillet", &json!({"edges": [[0, 17, 0]], "radius": 2.943})).unwrap_err().to_string();
    assert!(e.contains("would remove the hole inside its band at (0.588, 0.000, 0.000)"), "{e}");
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

/// `plate-side-off-its-disc-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`): the
/// 32 x 32 x 6 plate of #39040 with a disc of radius 9 about its corner, in one outline, and its side
/// y = 32 moved in by 9. The plate would touch the disc along a line only; 0.73.0 left the disc out,
/// 32 x 23 x 6 without a word. This build refuses the move. Opened, the plate is shown as saved, the
/// move is said not to build, and the plate is kept; Undo shows it with its disc, not moved.
#[test]
fn a_side_moved_off_its_disc_by_0_73_0_is_said_and_kept() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-side-off-its-disc-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 32.0 * 23.0 * 6.0;
    let got = volume(&mut s);
    assert!(rel(got, saved) < 1e-9, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("OffsetFace1 can't be rebuilt in this version") && said.contains("The body as it was saved is kept"), "{said}");
    let got = volume(&mut s);
    assert!(rel(got, saved) < 1e-9, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let whole = (32.0 * 32.0 + 0.75 * std::f64::consts::PI * 81.0) * 6.0;
    let got = volume(&mut s);
    assert!(rel(got, whole) < 1e-9, "not moved: {got}, by hand {whole}");
}

/// #41831: a plate's side at a disc of radius 14 about the plate's corner, moved in past the 4 mm bevel at
/// its other end. By hand: the plate cut off at the moved side, and the disc but for the part on the
/// plate, `49 π` less the strip from the side as drawn to the moved one. The disc's wall ran on
/// straight past its arc: 57.332 mm³ too large at 12 mm.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form
fn a_side_moved_past_the_bevel_at_its_end_keeps_its_disc_round() {
    use std::f64::consts::PI;
    for d in [3.0_f64, 6.0, 8.0, 10.0, 12.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40], [4, -44], [50, -44], [50, 0]], "closed": true}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 14}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": "all", "distance": 10, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.offset_face", json!({"faces": [[0, -30, 5]], "distance": -d}));
        let strip = 0.5 * (d * (196.0 - d * d).sqrt() + 196.0 * cad_geom::det::asin(d / 14.0));
        let bevel = 0.5 * cad_geom::det::powi((4.0 - d).max(0.0), 2);
        let want = 10.0 * ((50.0 - d) * 44.0 - bevel + 196.0 * PI - (49.0 * PI - strip));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-3, "by {d}: {got} against {want}");
    }
}

/// #41816: the flat side of a D-shaped bar with 3 degrees of draft, moved out in several steps, makes the
/// body one move makes. The bar's cone ran on straight after the first: 1.837 mm³ too large by 0.5
/// and then 2 mm.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form
fn a_drafted_bars_flat_moved_in_steps_makes_what_one_move_makes() {
    let (tan, cos) = (cad_geom::det::tan(3f64.to_radians()), cad_geom::det::cos(3f64.to_radians()));
    let bar = |steps: &[f64]| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[7.794228634059948, 4.5], [-7.794228634059948, 4.5]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-7.794228634059948, 4.5], "through": [0, -9], "end": [7.794228634059948, 4.5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "S", "profiles": "all", "distance": 6, "operation": "new", "body_name": "B", "taper": "3 deg"}),
        );
        let mut at = 4.5 + 3.0 * tan;
        for d in steps {
            run(&mut s, "solid.offset_face", json!({"faces": [[0, at, 3]], "distance": d}));
            at += d / cos;
        }
        volume(&mut s)
    };
    for steps in [&[1.5, 1.5][..], &[1.0, 1.0, 1.0], &[0.5, 2.0], &[-2.0, -2.0]] {
        let (got, want) = (bar(steps), bar(&[steps.iter().sum()]));
        assert!((got - want).abs() < 1e-3, "{steps:?}: {got} against {want}");
    }
}

/// What a side of a 60 x 40 x 20 block, its top edge there rounded 3, loses when it leans in by
/// `angle` degrees about its foot: 60 times the wedge, 20^2 tan(angle) / 2, and the round's corner,
/// 3^2 (cot(45 + angle / 2) - (45 - angle / 2) pi / 180), less the corner before, 3^2 (1 - pi / 4).
fn leaned_off(angle: f64) -> f64 {
    let deg = PI / 180.0;
    let tan = |a: f64| (a * deg).det_sin() / (a * deg).det_cos();
    let corner = 1.0 / tan(45.0 + angle / 2.0) - (45.0 - angle / 2.0) * deg;
    60.0 * (200.0 * tan(angle) + 9.0 * corner - 9.0 * (1.0 - PI / 4.0))
}

/// A round hole: a point on its axis, its direction and its radius.
type Hole = ([f64; 3], [f64; 3], f64);

/// That block, its foot along x, with bosses 8 high of radius `radius` on its top at `middles`,
/// and round `holes` cut in it, each from its point on.
fn block_with_bosses(s: &mut Session, radius: f64, middles: &[[f64; 2]], holes: &[Hole]) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 20, "operation": "new", "body_name": "B"}));
    run(s, "solid.fillet", json!({"body": "B", "edges": [[30, 0, 20]], "radius": 3}));
    for &[x, y] in middles {
        run(
            s,
            "solid.cylinder",
            json!({"base": [x, y, 20], "axis": [0, 0, 1], "radius": radius, "height": 8, "operation": "join", "targets": ["B"]}),
        );
    }
    for &(base, axis, radius) in holes {
        run(s, "solid.cylinder", json!({"base": base, "axis": axis, "radius": radius, "height": 40, "operation": "cut", "targets": ["B"]}));
    }
}

/// #43428: a side leans in under a boss that its round then reaches, and the boss has a hole that
/// goes on into the block. The boss came off with the whole hole, the block was closed over the foot,
/// and the hole was filled below the boss without a word: 31.416 mm^3 of it in the issue's part.
///
/// The draft takes the same off whatever holes there are ([`leaned_off`]). One under a boss with
/// such a hole may be refused, and then the part stays as it was and the draft says that the hole
/// would be filled. The others were right in 0.76.0.
#[test]
fn a_draft_under_a_bored_boss_does_not_fill_the_hole() {
    let up = [0.0, 0.0, 1.0];
    let one: &[[f64; 2]] = &[[30.0, 9.0]];
    let two: &[[f64; 2]] = &[[18.0, 9.0], [42.0, 9.0]];
    let into_block = ([30.0, 9.0, 10.0], up, 1.0);
    let cases: [(&str, f64, f64, &[[f64; 2]], &[Hole], bool); 13] = [
        ("no hole", 10.0, 4.0, one, &[], false),
        ("no hole, 5 degrees", 5.0, 4.0, &[[30.0, 7.5]], &[], false),
        ("two bosses, no hole", 10.0, 4.0, two, &[], false),
        ("a hole that ends in the boss", 10.0, 4.0, one, &[([30.0, 9.0, 25.0], up, 1.0)], false),
        ("a hole that ends at the block's top", 10.0, 4.0, one, &[([30.0, 9.0, 20.0], up, 1.0)], false),
        ("a hole across the boss", 10.0, 4.0, one, &[([20.0, 9.0, 24.0], [1.0, 0.0, 0.0], 1.0)], false),
        ("the issue's part", 10.0, 4.0, one, &[into_block], true),
        ("5 degrees", 5.0, 4.0, &[[30.0, 7.5]], &[([30.0, 7.5, 10.0], up, 1.0)], true),
        ("a screw boss", 10.0, 3.0, &[[30.0, 8.0]], &[([30.0, 8.0, 16.0], up, 1.25)], true),
        ("a hole down and one out of the side", 10.0, 4.0, one, &[into_block, ([30.0, 9.0, 24.0], [1.0, 0.0, 0.0], 1.0)], true),
        ("a slanted hole", 10.0, 4.0, one, &[([26.0, 9.0, 12.0], [1.0, 0.0, 1.5], 1.0)], true),
        ("a slanted hole out of the back", 10.0, 4.0, one, &[([30.0, 13.5, 13.0], [0.0, -1.0, 2.0], 0.8)], true),
        ("two bosses, one with a hole", 10.0, 4.0, two, &[([18.0, 9.0, 10.0], up, 1.0)], true),
    ];
    for (what, angle, radius, middles, holes, may_refuse) in cases {
        for tilt in [0.0, 30.0] {
            let mut s = Session::default();
            block_with_bosses(&mut s, radius, middles, holes);
            let before = volume_of(&mut s, "B");
            let (sin, cos) = ((tilt * PI / 180.0).det_sin(), (tilt * PI / 180.0).det_cos());
            if tilt > 0.0 {
                run(&mut s, "solid.move", json!({"bodies": ["B"], "axis": [1, 0, 0], "angle": tilt, "origin": [0, 0, 0]}));
            }
            let up = [0.0, -sin, cos];
            let made = s.execute(
                "solid.draft",
                &json!({"body": "B", "faces": [[30.0, -8.0 * sin, 8.0 * cos]], "angle": angle, "neutral": {"origin": [0, 0, 0], "normal": up}, "pull": up}),
            );
            let got = volume_of(&mut s, "B");
            assert!(made.is_ok() || may_refuse, "{what}, tilted {tilt}: volume {got}, {made:?}");
            // the refusal says what would happen to the hole and what to do (not Shell's "the wall may be too thick")
            if let (Err(e), "the issue's part") = (&made, what) {
                let e = e.to_string();
                assert!(
                    e.contains("draft: the round beside the moved face would reach a boss whose hole goes on into the body"),
                    "tilted {tilt}: {e}"
                );
                assert!(
                    e.contains("the hole would be filled; move the face less (a smaller draft angle), or make the hole after the move"),
                    "tilted {tilt}: {e}"
                );
            }
            let want = if made.is_ok() { before - leaned_off(angle) } else { before };
            assert!((got - want).abs() < 1e-4, "{what}, tilted {tilt}: volume {got}, want {want}, before {before}, {made:?}");
        }
    }
}

/// `draft-under-a-bored-boss-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run --save`):
/// the part of #43428 after its draft, with 10 mm of the hole filled. By hand, the part is
/// 48000 - (1 - pi/4) 3^2 60 + 128 pi - 18 pi before the draft and [`leaned_off`] less after it; saved,
/// it has 10 pi more. Opened, it is shown as saved and said not to come out so any more. Undo shows
/// the rebuild: the draft refused, which leaves the part as before it, or the right one.
#[test]
fn a_draft_0_76_0_filled_a_hole_in_says_so_when_opened() {
    let before = 48_000.0 - (1.0 - PI / 4.0) * 9.0 * 60.0 + 110.0 * PI;
    let right = before - leaned_off(10.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-under-a-bored-boss-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let opened = volume_of(&mut s, "B");
    let said = s.settle_recheck(true).join(" ");
    let kept = volume_of(&mut s, "B");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume_of(&mut s, "B");
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    let all = format!("opened {opened}, kept {kept}, rebuilt {rebuilt} (right {right}, before the draft {before}), errors {errors:?}, said: {said}");
    assert!((opened - right - 10.0 * PI).abs() < 1e-3 && (kept - opened).abs() < 1e-3, "{all}");
    assert!(said.contains("no longer builds") || said.contains("came out differently"), "{all}");
    let want = if errors.is_empty() { right } else { before };
    assert!((rebuilt - want).abs() < 1e-3, "{all}");
}

/// The top of a block moves with the round along its front edge while a rib, a narrow rib or a pin
/// stands on it and hangs out over the round (#43175). The edges of its foot are pieces of longer
/// curves, and these moves were refused. By hand: the block is 60 x 40 x (20 + d) less the
/// round's corner, (1 - pi/4) 3^2 60, and what stands on it, 8 high before, is 8 - d high.
#[test]
fn a_top_moves_with_its_round_under_a_rib_that_hangs_over_it() {
    let ribs = [
        ("solid.box", json!({"corner": [20, 1, 20], "length": 10, "width": 9, "height": 8, "operation": "join", "targets": ["B"]}), 90.0),
        ("solid.box", json!({"corner": [20, -2, 20], "length": 10, "width": 12, "height": 8, "operation": "join", "targets": ["B"]}), 120.0),
        ("solid.box", json!({"corner": [20, 1, 20], "length": 1.5, "width": 9, "height": 8, "operation": "join", "targets": ["B"]}), 13.5),
        (
            "solid.cylinder",
            json!({"base": [30, 3.5, 20], "axis": [0, 0, 1], "radius": 3, "height": 8, "operation": "join", "targets": ["B"]}),
            9.0 * PI,
        ),
    ];
    for (command, params, area) in &ribs {
        for d in [2.0, -2.0, 0.5] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 20, "operation": "new", "body_name": "B"}));
            run(&mut s, "solid.fillet", json!({"body": "B", "edges": [[30, 0, 20]], "radius": 3}));
            run(&mut s, command, params.clone());
            run(&mut s, "solid.offset_face", json!({"body": "B", "faces": [[5, 20, 20]], "distance": d}));
            let want = 2400.0 * (20.0 + d) - (1.0 - PI / 4.0) * 9.0 * 60.0 + area * (8.0 - d);
            let got = volume(&mut s);
            assert!((got - want).abs() < 1e-4, "{params} at {d}: {got} against {want}");
        }
    }
}

/// The first rib of [`a_top_moves_with_its_round_under_a_rib_that_hangs_over_it`] with a hole down
/// into it. The hole's floor doesn't move with the top. Where it stays above the top the part is
/// right: by hand as above, less the hole, 4 deep. Where the floor is at the top's height or
/// lower, the block would fill the hole: the move is refused, and the part stays as it was.
#[test]
fn a_hole_in_a_rib_that_hangs_over_a_round_is_not_filled() {
    let hole = PI * 2.25;
    for (floor, d) in [(24.0, 2.0), (24.0, 5.0), (20.0, 2.0), (12.0, 2.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 20, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.fillet", json!({"body": "B", "edges": [[30, 0, 20]], "radius": 3}));
        run(&mut s, "solid.box", json!({"corner": [20, 1, 20], "length": 10, "width": 9, "height": 8, "operation": "join", "targets": ["B"]}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [25, 6, floor], "axis": [0, 0, 1], "radius": 1.5, "height": 20, "operation": "cut", "targets": ["B"]}),
        );
        let part = |top: f64| 2400.0 * top - (1.0 - PI / 4.0) * 9.0 * 60.0 + 90.0 * (28.0 - top) - hole * (28.0 - floor);
        let moved = s.execute("solid.offset_face", &json!({"body": "B", "faces": [[5, 20, 20]], "distance": d}));
        let want = if floor > 20.0 + d { part(20.0 + d) } else { part(20.0) };
        assert_eq!(moved.is_ok(), floor > 20.0 + d, "floor {floor} by {d}: {moved:?}");
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-4, "floor {floor} by {d}: {got} against {want}");
    }
}

/// #41650: moving a raised pad's top face down level with the plate (`distance: -3` on a 3 mm
/// pad) must succeed both when a through-hole passes through the pad and when the pad runs along
/// one edge of the plate. Previously the inward room check bounded the plate's top face by its
/// untrimmed UV domain, which sealed off the pad's footprint at `z = 5` and refused both with
/// NoRoom.
#[test]
fn a_pad_moved_down_level_with_its_plate_builds_with_a_hole_or_along_an_edge() {
    // 1. 30 x 40 x 5 plate + 8 x 10 x 3 pad + r=1.5 through-hole, pad top moved by -3.
    let mut s1 = Session::default();
    run(&mut s1, "sketch.create", json!({"name": "S1", "plane": "XY", "offset": 0}));
    run(&mut s1, "sketch.line", json!({"points": [[0, 0], [30, 0]]}));
    run(&mut s1, "sketch.line", json!({"points": [[30, 0], [30, 40]]}));
    run(&mut s1, "sketch.line", json!({"points": [[30, 40], [0, 40]]}));
    run(&mut s1, "sketch.line", json!({"points": [[0, 40], [0, 0]]}));
    run(&mut s1, "sketch.finish", json!({}));
    run(
        &mut s1,
        "solid.extrude",
        json!({"name": "E1", "sketch": "S1", "profiles": [{"point": [15, 20]}], "distance": 5, "operation": "new", "body_name": "B"}),
    );
    run(&mut s1, "sketch.create", json!({"name": "S2", "plane": "XY", "offset": 5}));
    run(&mut s1, "sketch.line", json!({"points": [[10, 15], [18, 15]]}));
    run(&mut s1, "sketch.line", json!({"points": [[18, 15], [18, 25]]}));
    run(&mut s1, "sketch.line", json!({"points": [[18, 25], [10, 25]]}));
    run(&mut s1, "sketch.line", json!({"points": [[10, 25], [10, 15]]}));
    run(&mut s1, "sketch.finish", json!({}));
    run(
        &mut s1,
        "solid.extrude",
        json!({"name": "E2", "sketch": "S2", "profiles": [{"point": [14.0, 20.0]}], "distance": 3, "operation": "join", "targets": ["B"]}),
    );
    run(&mut s1, "sketch.create", json!({"name": "S3", "plane": "XY", "offset": 0}));
    run(&mut s1, "sketch.circle.center", json!({"center": [14, 20], "radius": 1.5}));
    run(&mut s1, "sketch.finish", json!({}));
    run(
        &mut s1,
        "solid.extrude",
        json!({"name": "E3", "sketch": "S3", "profiles": [{"point": [14, 20]}], "distance": 8, "operation": "cut", "targets": ["B"]}),
    );
    run(&mut s1, "solid.offset_face", json!({"faces": [[11, 16, 8]], "distance": -3}));
    let body1 = s1.world_state().unwrap().body("B").unwrap().body.clone();
    assert_eq!(body1.face_count(), 7, "pad with hole moved flush: 7 faces");
    let want1 = 30.0 * 40.0 * 5.0 - PI * 1.5 * 1.5 * 5.0;
    let got1 = volume(&mut s1);
    assert!((got1 - want1).abs() < 1e-2, "pad with hole volume {got1} vs {want1}");

    // 2. 30 x 40 x 5 plate + 30 x 6 x 3 pad along y = 0..6, pad top moved by -3.
    let mut s2 = Session::default();
    run(&mut s2, "sketch.create", json!({"name": "S1", "plane": "XY", "offset": 0}));
    run(&mut s2, "sketch.line", json!({"points": [[0, 0], [30, 0]]}));
    run(&mut s2, "sketch.line", json!({"points": [[30, 0], [30, 40]]}));
    run(&mut s2, "sketch.line", json!({"points": [[30, 40], [0, 40]]}));
    run(&mut s2, "sketch.line", json!({"points": [[0, 40], [0, 0]]}));
    run(&mut s2, "sketch.finish", json!({}));
    run(
        &mut s2,
        "solid.extrude",
        json!({"name": "E1", "sketch": "S1", "profiles": [{"point": [15, 20]}], "distance": 5, "operation": "new", "body_name": "B"}),
    );
    run(&mut s2, "sketch.create", json!({"name": "S2", "plane": "XY", "offset": 5}));
    run(&mut s2, "sketch.line", json!({"points": [[0, 0], [30, 0]]}));
    run(&mut s2, "sketch.line", json!({"points": [[30, 0], [30, 6]]}));
    run(&mut s2, "sketch.line", json!({"points": [[30, 6], [0, 6]]}));
    run(&mut s2, "sketch.line", json!({"points": [[0, 6], [0, 0]]}));
    run(&mut s2, "sketch.finish", json!({}));
    run(
        &mut s2,
        "solid.extrude",
        json!({"name": "E2", "sketch": "S2", "profiles": [{"point": [15.0, 3.0]}], "distance": 3, "operation": "join", "targets": ["B"]}),
    );
    run(&mut s2, "solid.offset_face", json!({"faces": [[1, 1, 8]], "distance": -3}));
    let body2 = s2.world_state().unwrap().body("B").unwrap().body.clone();
    assert_eq!(body2.face_count(), 6, "edge pad moved flush: 6 faces");
    let got2 = volume(&mut s2);
    assert!((got2 - 6000.0).abs() < 1e-2, "edge pad volume {got2} vs 6000.0");
}

/// #41831: a plate with a disc about one corner, sketched in one outline, whose side ending on the
/// disc moves in past the whole of the short bevel at its other end. The disc stays whole. 0.78.0
/// refused these moves where the side goes far round the disc ("meet nowhere near their edge").
/// Tests run with "Certify geometry" on, where 13.9 is refused, as in 0.77.0.
///
/// The first plate is 50 x 44 x 10, its disc of radius 14 about the origin and its bevel 4 wide. With
/// its side x = 0 at `d` the plate holds `(50 - d) 44`, and a quarter of the disc less its strip up
/// to `d` lies in both. The second is the fourth part of the report: its six-sided plate cut along
/// the moved side, with the disc of radius 12.6506 less what lies in both, 6.7498 thick.
#[test]
fn a_side_moves_in_along_a_disc_past_the_bevel_beside_it() {
    let plate = |d: f64| {
        let r = 14.0f64;
        let strip = 0.5 * (d * (r * r - d * d).sqrt() + r * r * (d / r).det_asin());
        10.0 * (0.75 * PI * r * r + strip + (50.0 - d) * 44.0)
    };
    let first = json!([[0, -14], [0, -40], [4, -44], [50, -44], [50, 0], [14, 0]]);
    let through = -14.0 * 0.5f64.sqrt();
    let first_arc = json!({"start": [14, 0], "through": [through, -through], "end": [0, -14]});
    let second = json!([
        [-14.707077156, -37.772854681],
        [46.1272, -10.5096],
        [47.0908, -4.5415],
        [18.7087, 43.4529],
        [-22.0211, 41.8717],
        [-22.705034427, -26.608231335]
    ]);
    let second_arc = json!({
        "start": [-22.705034427, -26.608231335],
        "through": [-37.627287888, -45.745071551],
        "end": [-14.707077156, -37.772854681]
    });
    let mut cases: Vec<_> = [4.5, 8.0, 12.0, 13.0, 13.5].map(|d| (&first, &first_arc, 10.0, json!([0, -27, 5]), d, plate(d))).to_vec();
    cases.push((&second, &second_arc, 6.7498, json!([15.710061422, -24.141227341, 3.3749]), 12.2333, 24_775.770_773));
    let mut wrong = Vec::new();
    for (points, arc, high, side, d, want) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": points}));
        run(&mut s, "sketch.arc.three_point", arc.clone());
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": "all", "distance": high, "operation": "new", "body_name": "B"}));
        match s.execute("solid.offset_face", &json!({"faces": [side], "distance": -d})) {
            Err(e) => wrong.push(format!("in by {d}: {e}")),
            Ok(_) => {
                let got = volume(&mut s);
                if (got - want).abs() > 1e-5 {
                    wrong.push(format!("in by {d}: {got} against {want}"));
                }
                let check = run(&mut s, "inspect.check_body", json!({}));
                let body = &check["bodies"][0];
                assert!(body["closed"] == true && body["errors"] == 0, "in by {d}: {check}");
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
