//! A shell beside a wall that is short over a part of its height only, in a design saved by
//! 0.71.0, which made its wall too thin (#38871).

use super::*;

/// The one body's volume.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, volume) < 1e-8, "{when}: {got} against {volume}");
}

/// A 30 x 24 x 20 block with three slots that cross, two 3 high and one 2 high, shelled 2 with
/// the bottom open. 0.71.0 made 5660.8336 mm³, with a wall of 1.635 mm beside the lower slot. The
/// block less its hollow, every slot moved out by 2, is 5661.299498 mm³ (`shell_slots_meet.rs` in
/// solidcore-ops works it out). Opened, the body is shown and kept as saved, the note says it came
/// out differently, and Undo shows the right one.
#[test]
fn a_wall_made_too_thin_by_0_71_0_is_right_when_its_design_is_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-short-wall-part-height-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let saved = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((saved - 5660.8336).abs() < 1e-3, "{saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 5_661.299_497_698);
}

/// A slot turned about the vertical: its middle, half its length and width, its angle in degrees,
/// and the heights it runs between.
type Slot = ([f64; 2], [f64; 2], f64, [f64; 2]);

/// The outline of `slot` moved out by `by`.
fn outline(slot: &Slot, by: f64) -> Vec<[f64; 2]> {
    let ([x, y], [a, b], turn, _) = slot;
    let (c, s) = (cad_geom::det::cos(turn.to_radians()), cad_geom::det::sin(turn.to_radians()));
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|(u, v)| (u * (a + by), v * (b + by)))
        .map(|(u, v)| [x + u * c - v * s, y + u * s + v * c])
        .to_vec()
}

/// Cuts each of `slots`, moved out by `by`, from the body `name`.
fn cut_slots(s: &mut Session, name: &str, slots: &[Slot], by: f64) {
    for slot in slots {
        let [from, to] = slot.3;
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, from - by], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(s, "sketch.line", json!({"points": outline(slot, by), "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"distance": to - from + 2.0 * by, "operation": "cut", "targets": [name]}));
    }
}

/// Two blocks only the second try beside a short wall shells (#38871). With Certify geometry off the
/// fast run leaves that try to the certified run after it, whatever it was refused for: the first is
/// refused for a flat face narrower than the wall, the second for walls that would meet along a line,
/// which on its own would end the feature before the certified run. Both build as with Certify
/// geometry on, the block less its hollow: the inside moved in by the wall, less each slot moved out
/// by it.
#[test]
fn a_shell_only_the_second_try_builds_is_built_with_certify_geometry_off_too() {
    let first: [Slot; 3] = [
        ([29.856155, 12.511245], [5.087191, 9.225802], 3.360917, [9.0, 12.0]),
        ([30.876264, 11.611659], [9.127583, 5.402662], -31.971555, [9.0, 12.0]),
        ([30.776587, 18.980914], [15.0, 4.161286], 116.775363, [9.0, 11.0]),
    ];
    let second: [Slot; 3] = [
        ([28.561649, 13.174811], [6.952624, 5.269106], 20.0, [7.37, 10.23]),
        ([26.762597, 10.376612], [9.667081, 3.242207], 65.0, [7.11, 10.19]),
        ([28.506519, 19.853044], [12.93079, 4.665079], 70.0, [5.47, 7.51]),
    ];
    let bottom_and_front = json!([[2, 2, 0], [2, 0, 2]]);
    let bottom = json!([[2, 2, 0]]);
    solidcraft_kernel::rigor::following_designs(|| {
        for (slots, wall, open, y) in [(first, 2.0, &bottom_and_front, -3.0), (second, 2.19, &bottom, 2.19)] {
            let block = |s: &mut Session| {
                run(s, "solid.box", json!({"length": 30, "width": 24, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
                cut_slots(s, "Block", &slots, 0.0);
            };
            let mut s = Session::default();
            block(&mut s);
            let inside =
                json!({"length": 30.0 - 2.0 * wall, "width": 24.0 - wall - y, "height": 23.0 - wall, "corner": [wall, y, -3], "body_name": "Inside"});
            run(&mut s, "solid.box", inside);
            cut_slots(&mut s, "Inside", &slots, wall);
            run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Inside"], "operation": "cut"}));
            let want = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
            for certify in [false, true] {
                let mut s = Session::default();
                run(&mut s, "document.certify_geometry", json!({"on": certify}));
                block(&mut s);
                run(&mut s, "solid.shell", json!({"faces": open, "thickness": wall, "body": "Block"}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "wall {wall}, certify {certify}: {:?}", s.model.results);
                holds(&mut s, &format!("wall {wall}, certify {certify}"), want);
            }
        }
    });
}
