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
