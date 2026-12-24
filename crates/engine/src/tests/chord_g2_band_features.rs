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

/// #38487: a G2 round of 5 at a wall's foot, too large for a flared tube standing on the floor
/// beside it, in a channel. The round's contact is as far from the wall as its radius; the tube's
/// foot, of radius 0.985 about y -15.15, comes to y -14.165, 4.165 from the wall at y -10. Less
/// the kernel's fit margin of 0.01, 4.155 fits, and the refusal names it. A round known not to fit
/// is not tried again at a looser tolerance, which took 4 minutes to say the same (the tries are
/// counted in solidcore-ops, `a_refused_blend_is_tried_looser_unless_it_is_known_not_to_fit`).
#[test]
fn a_g2_round_too_large_beside_a_flared_tube_names_the_size_that_fits() {
    let mut s = Session::default();
    let block = |s: &mut Session, corner: [f64; 3], size: [f64; 3], operation: &str| {
        run(s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": operation}));
    };
    block(&mut s, [0.0, -30.0, 0.0], [40.0, 30.0, 10.0], "new");
    block(&mut s, [0.0, -10.0, 10.0], [40.0, 10.0, 12.0], "join");
    block(&mut s, [0.0, -34.0, 0.0], [40.0, 4.0, 22.0], "join");
    let tube = [13.759, -15.15, 10.0];
    run(&mut s, "sketch.create", json!({"plane": {"origin": tube, "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Tube"}));
    let outline = [[0.801, 0.184], [0.801, 0.93], [0.0, 0.93], [0.0, -1.0], [0.985, -1.0], [0.985, 0.0]];
    run(&mut s, "sketch.line", json!({"points": outline}));
    // the flare, a quarter circle of radius 0.184 about (0.985, 0.184): its middle is
    // 0.184 / sqrt(2) = 0.130108 in from there each way
    let middle = 0.184 - 0.184 * 0.5_f64.sqrt();
    run(&mut s, "sketch.arc.three_point", json!({"start": [0.985, 0.0], "through": [0.801 + middle, middle], "end": [0.801, 0.184]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Tube", "axis": {"origin": tube, "dir": [0, 0, 1]}, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": tube, "radius": 0.4806, "height": 9, "axis": "Z", "operation": "cut"}));
    block(&mut s, [30.154, -17.157, -1.0], [3.435, 1.288, 60.0], "cut");
    run(&mut s, "solid.cylinder", json!({"base": [18.205, -15, -1], "radius": 0.8, "height": 40, "axis": "Z", "operation": "cut"}));

    let before = volume(&mut s);
    let e = s.execute("solid.fillet", &json!({"edges": [[3, -10, 10]], "radius": 5, "type": "curvature"})).unwrap_err().to_string();
    let named = solidcraft_kernel::named_fit(&e).unwrap_or_else(|| panic!("no size named: {e}"));
    assert!((named - 4.155).abs() < 1e-3, "{named}: {e}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part stays as it was");
}

/// Runs the steps `steps`, each its command and parameters.
fn run_all(s: &mut Session, steps: &Value) {
    for step in steps.as_array().unwrap() {
        run(s, step["command"].as_str().unwrap(), step["params"].clone());
    }
}

/// #38510: two rounds of one open edge that fit, and that only the second try, at the looser
/// tolerance, builds. The two volumes are main's results before the change, checked by scaling:
/// with the sizes scaled by a few percent, the volume changes smoothly. By hand only roughly:
///
/// - Varying radii, 0.423 to 9.4, along the 17.8 foot of a boss with bulging ends, on a plate that
///   runs on for over 40 beside it. The plate and the boss are `127.6^2 10 + (142.4 + 2 4.443)
///   17.2` = 165419.80 (each end a segment of chord 8 and height 0.826496), and the round's fill,
///   `(1 - pi/4) r^2` over the foot less what the boss's ends, carried on, cut off it, is some 165
///   with its sections taken square to the edge. A radius law has no one size to hold against the
///   room, so it is tried again.
/// - A G2 round of 1.274 at the foot of a boss 6.089 tall. The base's edge nearest across the
///   foot's face, from (24.215, 18.426) to (-0.535, 21.542), is 4.72 from the foot's line at the
///   foot's end (11.8368, 16.356): the room is over three times the size.
#[test]
fn rounds_of_one_open_edge_that_fit_still_build_at_the_looser_tolerance() {
    let mut s = Session::default();
    run_all(
        &mut s,
        &json!([
            {"command": "solid.box", "params": {"corner": [-63.8, -63.8, 0], "length": 127.6, "width": 127.6, "height": 10, "operation": "new", "body_name": "P"}},
            {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 10], "x_dir": [0.7562817414753555, -0.6542460756557914, 0], "y_dir": [0.6542460756557914, 0.7562817414753555, 0]}, "name": "S"}},
            {"command": "sketch.line", "params": {"points": [[-8.9, -4.0], [8.9, -4.0]]}},
            {"command": "sketch.arc.three_point", "params": {"start": [8.9, -4.0], "through": [9.72649604688285, 0], "end": [8.9, 4.0]}},
            {"command": "sketch.line", "params": {"points": [[8.9, 4.0], [-8.9, 4.0]]}},
            {"command": "sketch.arc.three_point", "params": {"start": [-8.9, 4.0], "through": [-9.72649604688285, 0], "end": [-8.9, -4.0]}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"sketch": "S", "distance": 17.2, "operation": "join"}},
            {"command": "solid.fillet", "params": {"edges": [[-2.6169843026231656, -3.025126965901422, 10]], "body": "P", "radius": 9.335, "tangent_chain": false, "type": "spline", "start": [-9.34789180175383, 2.7976631074351213, 10], "radii": [7.007, 9.4, 3.5, 0.423], "knots": [0, 0, 0, 0.333333, 0.666667, 1, 1, 1]}},
        ]),
    );
    let varying = volume(&mut s);
    assert!((varying - 165_572.923).abs() < 0.01, "{varying}");

    let mut s = Session::default();
    run_all(
        &mut s,
        &json!([
            {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"}},
            {"command": "sketch.spline.fit_point", "params": {"points": [[0, 0], [10.522, -2.0244], [21.1952, -2.6937], [32.169, -3.587]]}},
            {"command": "sketch.line", "params": {"points": [[32.169, -3.587], [24.215, 18.426]]}},
            {"command": "sketch.line", "params": {"points": [[24.215, 18.426], [-0.535, 21.542]]}},
            {"command": "sketch.spline.fit_point", "params": {"points": [[-0.535, 21.542], [-1.8315, 14.3966], [-4.4718, 7.2177], [0, 0]]}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"sketch": "A", "distance": 21.2, "body_name": "B"}},
            {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 21.2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "D"}},
            {"command": "sketch.arc.three_point", "params": {"start": [0, 0], "through": [8.1587, -1.3569], "end": [15.3348, 2.755]}},
            {"command": "sketch.spline.fit_point", "params": {"points": [[15.3348, 2.755], [15.3468, 7.5433], [13.3422, 11.813], [11.8368, 16.356]]}},
            {"command": "sketch.line", "params": {"points": [[11.8368, 16.356], [2.208, 10.080599999999999]]}},
            {"command": "sketch.line", "params": {"points": [[2.208, 10.080599999999999], [0, 0]]}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"sketch": "D", "distance": 6.089, "operation": "join", "targets": ["B"]}},
            {"command": "solid.fillet", "params": {"edges": [[7.0224, 13.2183, 21.2]], "body": "B", "radius": 1.274, "tangent_chain": false, "type": "curvature"}},
        ]),
    );
    let g2 = volume(&mut s);
    assert!((g2 - 15_253.731).abs() < 0.01, "{g2}");
}
