use super::*;
use solidcraft_derive::json;

/// The body `name` at `x`: a block 20 x 30 x 12 with a wall 9 tall along its back, whose foot (y
/// -10, z 12) the tests chamfer.
fn block(s: &mut Session, x: f64, name: &str) {
    run(s, "solid.box", json!({"corner": [x, -30, 0], "length": 20, "width": 30, "height": 12, "operation": "new", "body_name": name}));
    run(s, "solid.box", json!({"corner": [x, -10, 12], "length": 20, "width": 10, "height": 9, "operation": "join"}));
}

/// A pin of radius 0.5, 6 over the top of the block at `x`, 1 from the wall.
fn pin(s: &mut Session, x: f64) {
    run(s, "solid.cylinder", json!({"radius": 0.5, "height": 8, "base": [x + 10.0, -11, 10], "axis": [0, 0, 1], "operation": "join"}));
}

/// A blind hole of radius 0.5, 4 deep in the top of the block at `x`, 1 from the wall.
fn hole(s: &mut Session, x: f64) {
    run(s, "solid.cylinder", json!({"radius": 0.5, "height": 5, "base": [x + 10.0, -11, 8], "axis": [0, 0, 1], "operation": "cut"}));
}

/// A chamfer's sizes: `a` along the block's top and `b` up the wall, asked for as `sides`.
fn chamfers() -> [(f64, f64, Value); 4] {
    let up = 2.5 / 3f64.sqrt();
    [
        (2.5, 2.5, json!({"edges": [[5, -10, 12]], "distance": 2.5})),
        (2.5, 1.0, json!({"edges": [[5, -10, 12]], "distance": 2.5, "distance2": 1.0})),
        (2.0, 4.0, json!({"edges": [[5, -10, 12]], "distance": 2.0, "distance2": 4.0})),
        (2.5, up, json!({"edges": [[5, -10, 12]], "distance": 2.5, "angle": "30 deg"})),
    ]
}

/// #36808: a chamfer along the wall's foot over a pin or a blind hole keeps it: the pin stands
/// out of the chamfer, the hole runs on up through it. The chamfer is `b (1 - t / a)` high at `t`
/// from the wall, so it adds `a b / 2` along its 20 less its height at the middle of the pin's or
/// hole's circle over that circle. Every form removed the pin and filled the hole with no message.
#[test]
fn a_chamfer_keeps_a_pin_and_a_blind_hole_beside_the_edge() {
    for (a, b, sizes) in chamfers() {
        for is_pin in [true, false] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            if is_pin {
                pin(&mut s, 0.0)
            } else {
                hole(&mut s, 0.0)
            }
            let before = volume(&mut s);
            run(&mut s, "solid.chamfer", sizes.clone());
            let added = volume(&mut s) - before;
            let want = 0.5 * a * b * 20.0 - PI * 0.25 * b * (1.0 - 1.0 / a);
            assert!((added - want).abs() < 1e-5, "{a} by {b}, pin {is_pin}: {added} against {want}");
        }
    }
}

/// `chamfers-lost-pin-and-hole-0.69.0.sc` and `-0.70.0.sc`, the same two parts saved by SolidCraft
/// 0.69.0 and by 0.70.0 (`solidcraft-cli run --save`): "Pinned", whose chamfer of 2.5 removed its pin, and "Drilled", whose chamfer filled
/// its hole, both saved with no error as the block with its chamfer alone, `9000 + 2.5^2 / 2 * 20`.
/// Opened, both are shown as saved. The rebuild says both came out differently and keeps the
/// saved ones. Undo shows the rebuild: the pin 6 high, the hole 4 deep, and the chamfer 1.5 high
/// over the middle of each.
#[test]
fn chamfers_0_69_0_and_0_70_0_lost_a_pin_and_a_hole_to_say_so_when_opened() {
    let volume_of = |s: &mut Session, name: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
        body["volume_mm3"].as_f64().unwrap()
    };
    let lost = 9062.5;
    for saved_by in ["0.69.0", "0.70.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/chamfers-lost-pin-and-hole-{saved_by}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        for name in ["Pinned", "Drilled"] {
            assert!((volume_of(&mut s, name) - lost).abs() < 1e-5, "{saved_by}, {name} as saved: {}", volume_of(&mut s, name));
        }
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Pinned") && said.contains("Drilled") && said.contains("came out differently"), "{saved_by}: {said}");
        for name in ["Pinned", "Drilled"] {
            assert!((volume_of(&mut s, name) - lost).abs() < 1e-5, "{saved_by}, {name} kept: {}", volume_of(&mut s, name));
        }
        run(&mut s, "edit.undo", json!({}));
        assert!(
            s.model.results.iter().all(|r| r.error.is_none()),
            "{:?}",
            s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>()
        );
        let circle = PI * 0.25;
        let pinned = volume_of(&mut s, "Pinned");
        assert!((pinned - (lost + (6.0 - 1.5) * circle)).abs() < 1e-5, "{saved_by}: {pinned}");
        let drilled = volume_of(&mut s, "Drilled");
        assert!((drilled - (lost - (4.0 + 1.5) * circle)).abs() < 1e-5, "{saved_by}: {drilled}");
    }
}

/// The mean over the square `x` by `y` (each a start and a length) of `of`, summed on a grid.
fn mean_over(x: (f64, f64), y: (f64, f64), of: impl Fn(f64, f64) -> f64) -> f64 {
    let n = 1000;
    let at = |(start, length): (f64, f64), i: i32| start + length * (f64::from(i) + 0.5) / f64::from(n);
    let sum: f64 = (0..n).flat_map(|i| (0..n).map(move |j| (i, j))).map(|(i, j)| of(at(x, i), at(y, j))).sum();
    sum / f64::from(n * n)
}

/// #36808: a square hole beside the corner of a square post 14 across, its feet chamfered all
/// round: the two chamfers meet in a mitre over the hole, which runs on up through both. The fill
/// is `h (1 - t / 2.5)` high at `t` from the post, `h = 2.5 tan 20`: `2.5 h / 2` along the four
/// sides and `2.5^2 h / 3` at each corner, where `t` is the larger of the distances from the two
/// sides. The hole was filled with no message.
#[test]
fn a_chamfer_keeps_a_hole_across_its_mitre() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 10}));
    run(&mut s, "solid.box", json!({"corner": [-7, -7, 10], "length": 14, "width": 14, "height": 12, "operation": "join"}));
    run(&mut s, "solid.box", json!({"corner": [8.2, 8, 6], "length": 1.2, "width": 1.2, "height": 40, "operation": "cut"}));
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[7, 0, 10], [0, 7, 10], [-7, 0, 10], [0, -7, 10]], "distance": 2.5, "angle": "20 deg"}));
    let h = 2.5 * 20f64.to_radians().det_tan();
    let over = 1.44 * mean_over((1.2, 1.2), (1.0, 1.2), |x, y| h * (1.0 - x.max(y) / 2.5));
    let want = 4.0 * 14.0 * 2.5 * h / 2.0 + 4.0 * 2.5 * 2.5 * h / 3.0 - over;
    let added = volume(&mut s) - before;
    assert!((added - want).abs() < 1e-5, "{added} against {want}");
}

/// #36808: a chamfer round a pocket's floor or a boss's foot keeps a small square pin or hole
/// beside the round wall, and all of itself. In a pocket of radius 9 in a block 60 x 60 x 20 it
/// adds `pi d^2 (9 - d / 3)`; at `t` from the wall it is `d - t` high, and what stands over the
/// pin's or hole's square is not added. A version of this fix built these with part of the chamfer
/// missing next to the pin or hole; before it, the pin was removed and the hole filled.
#[test]
fn a_chamfer_round_a_pocket_keeps_a_square_pin_or_hole_and_all_of_itself() {
    for is_pin in [true, false] {
        for (d, off) in [(2.0, 1.0), (3.0, 1.5), (3.0, 0.6)] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [-30, -30, -12], "length": 60, "width": 60, "height": 20}));
            run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 9, "height": 9, "operation": "cut"}));
            let (z, height, operation) = if is_pin { (-2, 8, "join") } else { (-3, 4, "cut") };
            let corner = json!([-0.3, off - 9.3, z]);
            run(&mut s, "solid.box", json!({"corner": corner, "length": 0.6, "width": 0.6, "height": height, "operation": operation}));
            let before = volume(&mut s);
            run(&mut s, "solid.chamfer", json!({"edges": [[-9, 0, 0]], "distance": d}));
            let over = 0.36 * mean_over((-0.3, 0.6), (off - 9.3, 0.6), |x, y| (d - (9.0 - (x * x + y * y).sqrt())).max(0.0));
            let want = PI * d * d * (9.0 - d / 3.0) - over;
            let added = volume(&mut s) - before;
            assert!((added - want).abs() < 1e-4, "{d}, {off} from the wall, pin {is_pin}: {added} against {want}");
        }
    }
}

/// #36808: a chamfer round a boss's foot runs a hole beside it on up through itself: the boss is 8
/// in radius, the hole 0.5 and 8.9 from the boss's middle, where the mean distance of its circle is
/// `D + r^2 / (8 D) + r^4 / (192 D^3)`. The chamfer adds `pi d^2 (8 + d / 3)`, less what stands
/// over the hole. It filled the hole with no message.
#[test]
fn a_chamfer_round_a_boss_keeps_a_hole_beside_it() {
    let far = 8.9 + 0.25 / (8.0 * 8.9) + 0.0625 / (192.0 * 8.9 * 8.9 * 8.9);
    for d in [1.51, 2.66] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-25, -25, 0], "length": 50, "width": 50, "height": 12}));
        run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 12, "base": [0, 0, 10], "axis": [0, 0, 1], "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 3.57, "base": [8.9, 0, 8.93], "axis": [0, 0, 1], "operation": "cut"}));
        let before = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"edges": [[-8, 0, 12]], "distance": d}));
        let want = PI * d * d * (8.0 + d / 3.0) - PI * 0.25 * (d + 8.0 - far);
        let added = volume(&mut s) - before;
        assert!((added - want).abs() < 1e-5, "{d}: {added} against {want}");
    }
}

/// #36808: a tapered hole under a wall that leans over it, at 50° to the floor. The kernel alone
/// cannot run it on up through the chamfer; built past the floor's edge, the chamfer keeps it: its
/// opening runs straight on, and the chamfer adds its own triangle less that column. It was filled
/// with no message.
#[test]
fn a_chamfer_over_a_tapered_hole_under_a_leaning_wall_keeps_it() {
    let mut s = Session::default();
    let lean = -7.66044443118978 * 40f64.to_radians().det_tan();
    run(&mut s, "sketch.create", json!({"name": "P", "plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[-25, -12], [25, -12], [25, 7.66044443118978], [lean, 7.66044443118978], [0, 0], [-25, 0], [-25, -12]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "profiles": "all", "distance": 30, "operation": "new"}));
    run(&mut s, "solid.cone", json!({"base": [12, -0.8, -3], "axis": [0, 0, 1], "radius": 0.05, "top_radius": 0.5, "height": 3, "operation": "cut"}));
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": 3}));
    let wedge = 50f64.to_radians();
    // the column in strips across it, each `y` from the foot: up to the wall, or to the chamfer,
    // whichever is lower
    let strips = 20_000_u32;
    let column: f64 = (0..strips)
        .map(|i| {
            let across = (f64::from(i) + 0.5) / f64::from(strips) - 0.5;
            let y = 0.8 - across;
            let height = (y * wedge.det_tan()).min((3.0 - y) * wedge.det_sin() / (1.0 - wedge.det_cos()));
            2.0 * (0.25 - across * across).sqrt() * height / f64::from(strips)
        })
        .sum();
    let added = volume(&mut s) - before;
    let expected = 0.5 * 3.0 * 3.0 * wedge.det_sin() * 30.0 - column;
    assert!((added - expected).abs() < 1e-4, "{added} against {expected}");
}

/// A tube of radius 0.4 standing 0.2 out of the block 1 from the wall, its bore of radius 0.2 closed
/// 5 down, under a chamfer that is 1.5 high there: covered whole, bore and all, as before #36808.
/// That the bore is filled is a known fault (#38840), and this volume is not the right part's.
/// Taken for a hole to keep, the tube left an empty space of its own width up through the chamfer.
#[test]
fn a_chamfer_covers_a_tube_lower_than_it() {
    let mut s = Session::default();
    block(&mut s, 0.0, "B");
    let plain = volume(&mut s);
    run(&mut s, "solid.cylinder", json!({"radius": 0.4, "height": 2.2, "base": [10, -11, 10], "axis": [0, 0, 1], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.2, "height": 40, "base": [10, -11, 7], "axis": [0, 0, 1], "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[5, -10, 12]], "distance": 2.5}));
    let added = volume(&mut s) - plain;
    assert!((added - 0.5 * 2.5 * 2.5 * 20.0).abs() < 1e-6, "{added}");
}

/// A pin of radius 0.75 standing 0.4 out of the block 1 from the wall, a cone of 0.9 to 0.675 over 0.09
/// round its foot, under a chamfer that is 0.6 high at the cone's far side: covered whole. The cone
/// rises by 22° only and both its edges turn in, as those of a pocket's floor do. Taken for one, it
/// had the chamfer refused for filling a hole.
#[test]
fn a_chamfer_covers_a_pin_with_a_shallow_cone_at_its_foot() {
    let mut s = Session::default();
    block(&mut s, 0.0, "B");
    let plain = volume(&mut s);
    run(&mut s, "solid.cylinder", json!({"radius": 0.75, "height": 1.4, "base": [10, -11, 11], "axis": [0, 0, 1], "operation": "join"}));
    run(
        &mut s,
        "solid.cone",
        json!({"radius": 0.9, "top_radius": 0.675, "height": 0.09, "base": [10, -11, 12], "axis": [0, 0, 1], "operation": "join"}),
    );
    run(&mut s, "solid.chamfer", json!({"edges": [[5, -10, 12]], "distance": 2.5}));
    let added = volume(&mut s) - plain;
    assert!((added - 0.5 * 2.5 * 2.5 * 20.0).abs() < 1e-6, "{added}");
}

/// The part that first showed that: a hole through the floor, a pin with a shallow cone at its foot and
/// a plain pin, all in the way of a chamfer of 2.767984 along the floor and 1.66079 up the wall. The
/// floor and wall are 37200, the chamfer adds `a b / 2` along 60, less the hole up to the chamfer at
/// its axis, and the pins add what stands out of the chamfer: 37333.4267.
#[test]
fn a_chamfer_past_a_hole_and_a_pin_with_a_shallow_cone_is_built() {
    let (a, b) = (2.767984, 1.66079);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -30, -12], "length": 60, "width": 30, "height": 12, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, -12], "length": 60, "width": 10, "height": 26, "operation": "join"}));
    let hole = (2.009478256, 0.458959928);
    run(&mut s, "solid.cylinder", json!({"radius": hole.1, "height": 40, "base": [6, -hole.0, -20], "axis": [0, 0, 1], "operation": "cut"}));
    let coned = (2.036281617, 1.548905, 0.493493);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": coned.1, "height": 1.0 + coned.2, "base": [14, -coned.0, -1], "axis": [0, 0, 1], "operation": "join"}),
    );
    let cone = (1.858686, 1.3940145, 0.1973972);
    run(
        &mut s,
        "solid.cone",
        json!({"radius": cone.0, "top_radius": cone.1, "height": cone.2, "base": [14, -coned.0, 0], "axis": [0, 0, 1], "operation": "join"}),
    );
    let plain = (4.495761142, 1.333549, 0.411725);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": plain.1, "height": 1.0 + plain.2, "base": [20, -plain.0, -1], "axis": [0, 0, 1], "operation": "join"}),
    );
    run(&mut s, "solid.chamfer", json!({"edges": [[1.2, 0, 0]], "distance": a, "distance2": b}));
    // the chamfer's height at `y` from the wall
    let up = |y: f64| (b * (1.0 - y / a)).max(0.0);
    // what of the coned pin stands out of it, in rings and turns
    let (rings, turns) = (1500_u32, 1500_u32);
    let mut out = 0.0;
    for i in 0..rings {
        let r = cone.0 * (f64::from(i) + 0.5) / f64::from(rings);
        let round = cone.2 * ((cone.0 - r) / (cone.0 - cone.1)).min(1.0);
        let high = if r < coned.1 { round.max(coned.2) } else { round };
        for j in 0..turns {
            let turn = 2.0 * PI * (f64::from(j) + 0.5) / f64::from(turns);
            out += (high - up(coned.0 + r * turn.det_sin())).max(0.0) * r * (cone.0 / f64::from(rings)) * (2.0 * PI / f64::from(turns));
        }
    }
    let (built, expected) =
        (volume(&mut s), 37200.0 + 0.5 * a * b * 60.0 - PI * hole.1 * hole.1 * (12.0 + up(hole.0)) + PI * plain.1 * plain.1 * plain.2 + out);
    assert!((built - expected).abs() < 1e-3, "{built} against {expected}");
}

/// A tube of radius 0.5 standing 1.2 out of the block 1 from the wall, its bore of radius 0.25 closed
/// 5 down, under a chamfer of 2.5 that covers the bore's mouth but not the far side of the tube's top.
/// That side stays, and the bore runs on up through the chamfer to its flat, 1.5 high at the bore's
/// axis: 9061.2328. 0.70.0 cut the side off and filled the bore, with no message: 9062.5.
#[test]
fn a_chamfer_over_part_of_a_tube_keeps_its_top_and_its_blind_bore() {
    let mut s = Session::default();
    block(&mut s, 0.0, "B");
    let plain = volume(&mut s);
    run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 3.2, "base": [10, -11, 10], "axis": [0, 0, 1], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.25, "height": 40, "base": [10, -11, 7], "axis": [0, 0, 1], "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[5, -10, 12]], "distance": 2.5}));
    // the tube's top over the chamfer: `t` high at 1.3 + `t` from the wall, to the tube's side at 1.5
    let strips = 20_000_u32;
    let wide = 0.2 / f64::from(strips);
    let side: f64 = (0..strips)
        .map(|i| {
            let t = (f64::from(i) + 0.5) * wide;
            2.0 * (0.25 - (0.3 + t) * (0.3 + t)).sqrt() * t * wide
        })
        .sum();
    let (built, expected) = (volume(&mut s), plain + 0.5 * 2.5 * 2.5 * 20.0 - PI * 0.0625 * 6.5 + side);
    assert!((built - expected).abs() < 1e-5, "{built} against {expected}");
}

/// #36808: a chamfer 3 by 1 over a blind hole under a wall that leans 30° over the floor, which
/// neither the kernel nor the ways past the floor's edge can build with the hole kept: refused
/// naming the hole, and the part stays as it was. The hole was filled with no message.
#[test]
fn a_chamfer_that_would_fill_a_hole_it_cannot_keep_is_refused_naming_it() {
    let mut s = Session::default();
    let lean = -5.0 / 30f64.to_radians().det_tan();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-25, -12], [25, -12], [25, 5], [lean, 5], [0, 0], [-25, 0]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 5, "base": [12, -0.8, -4], "axis": [0, 0, 1], "operation": "cut"}));
    let before = volume(&mut s);
    let e = s.execute("solid.chamfer", &json!({"edges": [[3, 0, 0]], "distance": 3, "distance2": 1})).unwrap_err().to_string();
    assert!(e.contains("the chamfer would remove the hole inside its band"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9);
}

/// `chamfers-beside-pin-and-hole-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): two steps 30 long, each with a pin and a hole in one chamfer, which 0.69.0 built
/// right. "Hole and pin" has a chamfer 8 along the floor and 2 up the wall, over a hole of radius
/// 0.5 at 0.6 from the wall and a pin of radius 0.8 at 1.1; "Pin and hole" one 2 up the wall and
/// `2 tan 70` along the floor, over a pin of radius 0.3 at 4 and a hole of radius 0.8 at 1.1. Each
/// circle lies inside the band, so what stands over it is its area by the height at its middle.
/// Opened and rebuilt they stay as they are, with nothing to say and no error. A version of this
/// fix refused both as too large.
#[test]
fn chamfers_over_a_pin_and_a_hole_saved_by_0_69_0_rebuild_as_they_were() {
    // the step and its pin (6 high) and hole (12 deep), and the chamfer less what stands over them
    let want = |along: f64, pin: (f64, f64), hole: (f64, f64)| {
        let area = |r: f64| PI * r * r;
        let over = |(r, off): (f64, f64)| area(r) * 2.0 * (1.0 - off / along);
        25500.0 + 6.0 * area(pin.0) - 12.0 * area(hole.0) + 30.0 * along - over(pin) - over(hole)
    };
    let parts =
        [("Hole and pin", want(8.0, (0.8, 1.1), (0.5, 0.6))), ("Pin and hole", want(2.0 * 70f64.to_radians().det_tan(), (0.3, 4.0), (0.8, 1.1)))];
    let volume_of = |s: &mut Session, name: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
        body["volume_mm3"].as_f64().unwrap()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfers-beside-pin-and-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    for (name, want) in parts {
        assert!((volume_of(&mut s, name) - want).abs() < 1e-5, "{name} as saved: {} against {want}", volume_of(&mut s, name));
    }
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
    for (name, want) in parts {
        assert!((volume_of(&mut s, name) - want).abs() < 1e-5, "{name} rebuilt: {} against {want}", volume_of(&mut s, name));
    }
}

/// A chamfer of 2.03 up a wall at 69 degrees to it reaches `2.03 tan 69` = 5.29 along the floor. It
/// covers part of the top of a pin 3 from the wall, past 2.03, and part of that pin's blind bore. The
/// kernel refuses it, naming the pin. The try after that, on the block with a face carried on, looked
/// only about 2.03 along both faces for what it lost: it filled the bore with no message, and before
/// that removed the pin too.
#[test]
fn a_chamfer_by_an_angle_is_refused_for_a_pin_past_its_distance() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -20, -12], "length": 30, "width": 35, "height": 12, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 15, "height": 20, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.57, "height": 1.948, "base": [15, -2.987, -1], "axis": [0, 0, 1], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.2, "height": 40, "base": [15, -2.987, 0.389], "axis": [0, 0, 1], "operation": "cut"}));
    let chamfer = json!({"edges": [[3, 0, 0]], "distance": 2.03, "angle": "69 deg", "flip": true});
    let e = s.execute("solid.chamfer", &chamfer).unwrap_err().to_string();
    assert!(e.contains("the chamfer would remove the boss inside its band"), "{e}");
}
