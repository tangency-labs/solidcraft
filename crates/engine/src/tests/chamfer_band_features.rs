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

/// `chamfers-lost-pin-and-hole-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): "Pinned", whose chamfer of 2.5 removed its pin, and "Drilled", whose chamfer filled
/// its hole, both saved with no error as the block with its chamfer alone, `9000 + 2.5^2 / 2 * 20`.
/// Opened, both are shown as saved. The rebuild says both came out differently and keeps the
/// saved ones. Undo shows the rebuild: the pin 6 high, the hole 4 deep, and the chamfer 1.5 high
/// over the middle of each.
#[test]
fn chamfers_0_69_0_lost_a_pin_and_a_hole_to_say_so_when_opened() {
    let volume_of = |s: &mut Session, name: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
        body["volume_mm3"].as_f64().unwrap()
    };
    let lost = 9062.5;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfers-lost-pin-and-hole-0.69.0.sc");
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
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
    let circle = PI * 0.25;
    let pinned = volume_of(&mut s, "Pinned");
    assert!((pinned - (lost + (6.0 - 1.5) * circle)).abs() < 1e-5, "{pinned}");
    let drilled = volume_of(&mut s, "Drilled");
    assert!((drilled - (lost - (4.0 + 1.5) * circle)).abs() < 1e-5, "{drilled}");
}

/// #36808: a hole beside the corner of a square post, its feet chamfered all round: the two
/// chamfers meet over the hole, which the kernel cannot keep yet. Refused naming the hole, not
/// with what the other ways to build the chamfer failed at, and the part stays as it was. It was
/// filled with no message.
#[test]
fn a_chamfer_that_would_fill_a_hole_at_a_corner_is_refused_naming_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 10}));
    run(&mut s, "solid.box", json!({"corner": [-7, -7, 10], "length": 14, "width": 14, "height": 12, "operation": "join"}));
    run(&mut s, "solid.box", json!({"corner": [8.2, 8, 6], "length": 1.2, "width": 1.2, "height": 40, "operation": "cut"}));
    let before = volume(&mut s);
    let feet = json!({"edges": [[7, 0, 10], [0, 7, 10], [-7, 0, 10], [0, -7, 10]], "distance": 2.5, "angle": "20 deg"});
    let e = s.execute("solid.chamfer", &feet).unwrap_err().to_string();
    assert!(e.contains("the chamfer would remove the hole inside its band"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9);
}
