use super::*;
use solidcraft_derive::json;

/// The body `name` at `x`: a block 20 x 30 x 12 with a wall 9 tall along its back, whose foot (y
/// -10, z 12) the tests chamfer.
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

/// A chamfer's sizes, and how far back it lies on the block's top and up the wall.
struct Sizes {
    asked: Value,
    top: f64,
    wall: f64,
}

/// One distance, two, and a distance and an angle (30 degrees to the top: `2.5 tan 30` up).
fn sizes() -> [Sizes; 4] {
    [
        Sizes { asked: json!({"distance": 2.5}), top: 2.5, wall: 2.5 },
        Sizes { asked: json!({"distance": 2.5, "distance2": 3.5}), top: 2.5, wall: 3.5 },
        Sizes { asked: json!({"distance": 2, "distance2": 3.5, "flip": true}), top: 3.5, wall: 2.0 },
        Sizes { asked: json!({"distance": 2.5, "angle": "30 deg"}), top: 2.5, wall: 2.5 / 3f64.sqrt() },
    ]
}

impl Sizes {
    fn chamfer(&self, s: &mut Session) -> std::result::Result<Value, String> {
        let mut params = self.asked.clone();
        params["edges"] = json!([[5, -10, 12]]);
        s.execute("solid.chamfer", &params).map_err(|e| e.to_string())
    }

    /// What the chamfer adds to the block alone: its triangle, 20 long.
    fn fill(&self) -> f64 {
        self.top * self.wall / 2.0 * 20.0
    }

    /// How much of it stands over a circle of radius 0.5 on the top whose middle is `off` from the
    /// wall: `wall (1 - t / top)` high at `t` from the wall, none past `top`, over the circle's strips.
    fn over(&self, off: f64) -> f64 {
        let n = 20_000;
        let step = std::f64::consts::PI / f64::from(n);
        (0..n)
            .map(|i| {
                let a = (f64::from(i) + 0.5) * step;
                let t = off - 0.5 * a.det_cos();
                0.5 * a.det_sin() * a.det_sin() * (self.wall * (1.0 - t / self.top)).max(0.0) * step
            })
            .sum()
    }
}

/// #36808: a chamfer over a blind hole keeps the hole, running up through the chamfer, as a fillet
/// does. It filled the hole with no message, up to 0.69.1.
#[test]
fn chamfers_keep_a_blind_hole_they_run_over() {
    for size in sizes() {
        for off in [0.8, 1.0, 1.7] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            hole(&mut s, off);
            let before = volume(&mut s);
            size.chamfer(&mut s).unwrap_or_else(|e| panic!("{}, {off} from the wall: {e}", size.asked));
            let (added, want) = (volume(&mut s) - before, size.fill() - size.over(off));
            assert!((added - want).abs() < 1e-5, "{}, {off} from the wall: {added} against {want}", size.asked);
        }
    }
}

/// #36808: a chamfer over a pin taller than it is refused, naming the pin, as a fillet is, and the
/// part stays as it was. It removed the pin with no message.
#[test]
fn chamfers_that_would_remove_a_pin_are_refused() {
    for size in sizes() {
        for off in [0.8, 1.0] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, 6.0);
            let before = volume(&mut s);
            let e = size.chamfer(&mut s).unwrap_err();
            assert!(e.contains("boss inside its band"), "{}, {off} from the wall: {e}", size.asked);
            assert!((volume(&mut s) - before).abs() < 1e-9, "{}, {off} from the wall", size.asked);
        }
    }
}

/// #36808: a chamfer round a boss's foot over a hole is refused naming the hole, and the part stays
/// as it was, whatever else was tried after the check: at 1.51 the message was about the walls'
/// rims, at 2.66 it named the hole. The boss is 8 in radius, the hole 0.5, 0.9 from the boss's side.
#[test]
fn a_chamfer_round_a_boss_that_would_fill_a_hole_names_the_hole() {
    for distance in [1.51, 2.66] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-25, -25, 0], "length": 50, "width": 50, "height": 12, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 12, "base": [0, 0, 10], "axis": [0, 0, 1], "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 3.57, "base": [8.9, 0, 8.93], "axis": [0, 0, 1], "operation": "cut"}));
        let before = volume(&mut s);
        let e = s.execute("solid.chamfer", &json!({"edges": [[-8, 0, 12]], "distance": distance})).unwrap_err().to_string();
        assert!(e.contains("hole inside its band"), "{distance}: {e}");
        assert!((volume(&mut s) - before).abs() < 1e-9, "{distance}");
    }
}

/// #36808: pins and holes the chamfer doesn't reach, or reaches in part, and a pin lower than the
/// chamfer all over it, build as before.
#[test]
fn chamfers_beside_pins_and_holes_build_as_before() {
    for size in sizes() {
        for off in [size.top - 0.1, size.top + 0.6, size.top + 2.0] {
            for is_pin in [true, false] {
                let mut s = Session::default();
                block(&mut s, 0.0, "B");
                if is_pin {
                    pin(&mut s, off, 6.0);
                } else {
                    hole(&mut s, off);
                }
                let before = volume(&mut s);
                size.chamfer(&mut s).unwrap_or_else(|e| panic!("{}, {off} from the wall, pin {is_pin}: {e}", size.asked));
                let (added, want) = (volume(&mut s) - before, size.fill() - size.over(off));
                assert!((added - want).abs() < 1e-5, "{}, {off} from the wall, pin {is_pin}: {added} against {want}", size.asked);
            }
        }
        let mut s = Session::default();
        block(&mut s, 0.0, "B");
        pin(&mut s, 0.8, 0.25);
        let before = volume(&mut s);
        size.chamfer(&mut s).unwrap();
        let (added, want) = (volume(&mut s) - before, size.fill() - std::f64::consts::PI * 0.25 * 0.25);
        assert!((added - want).abs() < 1e-5, "{}, the low pin: {added} against {want}", size.asked);
    }
}

/// The volume of the body called `name`.
fn volume_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
    body["volume_mm3"].as_f64().unwrap()
}

/// `chamfers-lost-pin-and-hole-0.69.0.sc` and `-0.70.0.sc`, the same two parts saved by SolidCraft
/// 0.69.0 and by 0.70.0 (`solidcraft-cli run --save`): "Pinned", whose chamfer removed its pin, and "Drilled", whose chamfer filled its hole,
/// both saved with no error as the block with its chamfer alone, `9000 + 62.5`. Opened, both are
/// shown as saved. The rebuild says both came out differently and keeps the saved ones. Undo shows
/// the rebuild: the one chamfer refused, the pin there, and the other with the hole through it.
#[test]
fn chamfers_0_69_0_and_0_70_0_lost_a_pin_and_a_hole_to_say_so_when_opened() {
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
        let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.len() == 1 && errors[0].contains("boss inside its band"), "{saved_by}: {errors:?}");
        let circle = std::f64::consts::PI * 0.25;
        let (pinned, drilled) = (volume_of(&mut s, "Pinned"), volume_of(&mut s, "Drilled"));
        assert!((pinned - (9000.0 + 6.0 * circle)).abs() < 1e-5, "{saved_by}: {pinned}");
        assert!((drilled - (lost - 4.0 * circle - 1.5 * circle)).abs() < 1e-5, "{saved_by}: {drilled}");
    }
}
