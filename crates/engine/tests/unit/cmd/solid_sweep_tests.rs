use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// The volume of the body named `name`.
fn volume_of(s: &Session, name: &str) -> f64 {
    let st = s.model.state();
    let b = st.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
    solidcraft_kernel::measure(&b.body).unwrap().volume
}

/// A 60 x 40 x 10 plate, `Plate`, its top face at z = 10.
fn plate() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"}));
    s
}

/// A slot milled by a flat end mill: a cylinder of radius 3 standing 6 deep in the plate, slid
/// 30 along x and cut from the plate. The slot is a stadium `2r L + π r²` across, 6 deep. The
/// mill stays as it was.
#[test]
fn a_flat_end_mill_slid_across_a_plate_mills_a_slot() {
    let mut s = plate();
    run(&mut s, "solid.cylinder", json!({"base": [15, 20, 4], "radius": 3, "height": 20, "body_name": "Mill"}));
    let (plate, mill) = (volume_of(&s, "Plate"), volume_of(&s, "Mill"));
    let reply = run(
        &mut s,
        "solid.solid_sweep",
        json!({"tool": "Mill", "motion": "slide", "direction": [1, 0, 0], "distance": 30, "operation": "cut", "targets": ["Plate"], "name": "Slot"}),
    );
    assert_eq!(reply["name"], "Slot", "{reply}");
    let (r, l, depth) = (3.0, 30.0, 6.0);
    let slot = depth * (2.0 * r * l + std::f64::consts::PI * r * r);
    let after = volume_of(&s, "Plate");
    assert!((plate - slot - after).abs() < 1e-6 * plate, "{plate} - {slot} != {after}");
    assert!((volume_of(&s, "Mill") - mill).abs() < 1e-9 * mill, "the mill must stay as it was");
}

/// A ball-nose groove along a tool path round a corner: a ball of radius 2, its centre in the
/// plate's top face, carried along a straight 20, a quarter arc of radius 10 and a straight 10,
/// tangent at both joints. Half of its canal is below the face: `½(π r² L + 4π r³ / 3)`,
/// L = 30 + 5π.
#[test]
fn a_ball_carried_along_a_tool_path_mills_a_groove() {
    let mut s = plate();
    run(&mut s, "solid.sphere", json!({"center": [10, 10, 10], "radius": 2, "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "ToolPath"}));
    let h = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [30, 10]], "ids": ["in"]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [30, 10], "end": [40, 20], "through": [30.0 + h, 20.0 - h], "id": "corner"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 20], [40, 30]], "ids": ["out"]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume_of(&s, "Plate");
    run(
        &mut s,
        "solid.solid_sweep",
        json!({"tool": "Ball", "path_sketch": "ToolPath", "path": ["in", "corner", "out"], "operation": "cut", "targets": ["Plate"]}),
    );
    let (r, l) = (2.0, 30.0 + 5.0 * std::f64::consts::PI);
    let groove = 0.5 * (std::f64::consts::PI * r * r * l + 4.0 * std::f64::consts::PI * r * r * r / 3.0);
    let after = volume_of(&s, "Plate");
    assert!((before - groove - after).abs() < 1e-6 * before, "{before} - {groove} != {after}");
}

/// A tool path that runs back across itself (into a three-quarter turn, then down through its
/// own way in) would carry the ball through its own groove: refused by name, nothing built.
#[test]
fn a_tool_path_that_comes_back_on_itself_is_refused() {
    let mut s = plate();
    run(&mut s, "solid.sphere", json!({"center": [10, 10, 10], "radius": 1, "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Loop"}));
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [30, 10]], "ids": ["in"]}));
    // three quarters of a turn about (30, 15), from (30, 10) round to (25, 15), heading down
    run(&mut s, "sketch.arc.three_point", json!({"start": [30, 10], "end": [25, 15], "through": [30.0 + h, 15.0 + h], "id": "turn"}));
    run(&mut s, "sketch.line", json!({"points": [[25, 15], [25, 2]], "ids": ["back"]}));
    run(&mut s, "sketch.finish", json!({}));
    let features = s.doc.features.len();
    let e = s
        .execute(
            "solid.solid_sweep",
            &json!({"tool": "Ball", "path_sketch": "Loop", "path": ["in", "turn", "back"], "operation": "cut", "targets": ["Plate"]}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("swept volume along a curve"), "{e}");
    assert_eq!(s.doc.features.len(), features, "a refused sweep leaves the design as it was");
}

/// What the command cannot take is refused in words: no tool, an unknown motion, a slide with no
/// distance, a whole turn.
#[test]
fn a_solid_sweep_refuses_what_it_cannot_take() {
    let mut s = plate();
    run(&mut s, "solid.cylinder", json!({"base": [15, 20, 4], "radius": 3, "height": 20, "body_name": "Mill"}));
    for (p, words) in [
        (json!({"tool": "Nothing", "motion": "slide", "direction": [1, 0, 0], "distance": 5}), "no body"),
        (json!({"tool": "Mill", "motion": "wobble"}), "motion"),
        (json!({"tool": "Mill", "motion": "slide", "direction": [1, 0, 0]}), "distance"),
        (json!({"tool": "Mill", "motion": "turn", "angle": "360 deg"}), "whole turn"),
    ] {
        let e = s.execute("solid.solid_sweep", &p).unwrap_err().to_string();
        assert!(e.contains(words), "{p}: {e}");
    }
}
