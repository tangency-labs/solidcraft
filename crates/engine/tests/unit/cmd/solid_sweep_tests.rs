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

/// How far apart two points are along x, y or z, the most of the three.
fn apart(a: cad_values::Vec3, b: cad_values::Vec3) -> f64 {
    (a.x - b.x).abs().max((a.y - b.y).abs()).max((a.z - b.z).abs())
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

/// The volume and centroid of the body named `name`.
struct Measured {
    volume: f64,
    centroid: [f64; 3],
}
fn measured(s: &Session, name: &str) -> Measured {
    let st = s.model.state();
    let b = st.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
    let m = solidcraft_kernel::measure(&b.body).unwrap();
    Measured { volume: m.volume, centroid: [m.centroid.x, m.centroid.y, m.centroid.z] }
}

/// A cut that names no target works on the bodies of its component but the tool: the mill of
/// the slot above stays whole and the plate loses the same stadium, `6(2·3·30 + 9π)`. Named as a
/// target, the tool is refused in words, nothing built.
#[test]
fn a_solid_sweep_cut_with_no_targets_leaves_its_tool_alone() {
    let mut s = plate();
    run(&mut s, "solid.cylinder", json!({"base": [15, 20, 4], "radius": 3, "height": 20, "body_name": "Mill"}));
    let (plate, mill) = (volume_of(&s, "Plate"), volume_of(&s, "Mill"));
    let features = s.doc.features.len();
    let e = s
        .execute(
            "solid.solid_sweep",
            &json!({"tool": "Mill", "motion": "slide", "direction": [1, 0, 0], "distance": 30, "operation": "cut", "targets": ["Plate", "Mill"]}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("is the tool"), "{e}");
    assert_eq!(s.doc.features.len(), features, "a refused sweep leaves the design as it was");
    let reply =
        run(&mut s, "solid.solid_sweep", json!({"tool": "Mill", "motion": "slide", "direction": [1, 0, 0], "distance": 30, "operation": "cut"}));
    assert!(reply.get("warning").is_none_or(Value::is_null), "{reply}");
    let slot = 6.0 * (2.0 * 3.0 * 30.0 + std::f64::consts::PI * 9.0);
    let after = volume_of(&s, "Plate");
    assert!((plate - slot - after).abs() < 1e-6 * plate, "{plate} - {slot} != {after}");
    assert!((volume_of(&s, "Mill") - mill).abs() < 1e-9 * mill, "the mill must stay as it was");
}

/// A tool in another, moved component is carried from where it is shown. The mill is made 96
/// above where it shows, in a component moved down 96 into the plate: swept from where it is
/// stored it would miss the plate; swept from where it is shown it mills the stadium.
#[test]
fn a_tool_in_a_moved_component_is_swept_from_where_it_is_shown() {
    let mut s = plate();
    let made = run(&mut s, "component.create", json!({"name": "Tools", "parent": "root", "grounded": true}));
    let occurrence = made["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"base": [15, 20, 100], "radius": 3, "height": 20, "body_name": "Mill"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, -96], "move_grounded": true}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let plate = volume_of(&s, "Plate");
    run(
        &mut s,
        "solid.solid_sweep",
        json!({"tool": "Mill", "motion": "slide", "direction": [1, 0, 0], "distance": 30, "operation": "cut", "targets": ["Plate"]}),
    );
    let slot = 6.0 * (2.0 * 3.0 * 30.0 + std::f64::consts::PI * 9.0);
    let after = volume_of(&s, "Plate");
    assert!((plate - slot - after).abs() < 1e-6 * plate, "{plate} - {slot} != {after}");
}

/// A round post, radius 2 and 5 high, 10 from Z, turned a quarter turn about Z: across, the
/// annular sector its section sweeps, 2θRr with θ = π/2, R = 10, r = 2, and its two half-ends,
/// π r²: 5(20π + 4π) = 120π in all. It is symmetric about the line half way round, so its
/// centroid lies on x = y; turned the other way (a negative angle) on x = -y.
#[test]
fn a_post_turned_a_quarter_turn_sweeps_an_annular_sector() {
    for (angle, name) in [("90 deg", "Ahead"), ("-90 deg", "Back")] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"base": [10, 0, 0], "radius": 2, "height": 5, "body_name": "Post"}));
        let post = volume_of(&s, "Post");
        run(&mut s, "solid.solid_sweep", json!({"tool": "Post", "motion": "turn", "axis": [0, 0, 1], "angle": angle, "body_name": name}));
        let m = measured(&s, name);
        let want = 120.0 * std::f64::consts::PI;
        assert!((m.volume - want).abs() < 1e-6 * want, "{angle}: {} != {want}", m.volume);
        let [x, y, z] = m.centroid;
        let side = if name == "Ahead" { y - x } else { y + x };
        assert!(side.abs() < 1e-6 && x > 5.0 && (z - 2.5).abs() < 1e-6, "{angle}: {:?}", m.centroid);
        assert!((volume_of(&s, "Post") - post).abs() < 1e-9 * post, "the post must stay as it was");
    }
}

/// A bar 2 x 1 x 1 standing out from Z (x 4 to 6, y -0.5 to 0.5, z 0 to 1) screwed two turns
/// about Z at a pitch of 4 rises 8: half a turn of the symmetry that swaps its start and its end
/// (a half turn about the X axis at z = 4.5) maps the swept volume onto itself, so its centroid is
/// at y = 0, z = 0.5 + 8/2. Screwed two turns the other way (a negative angle) it goes down 8,
/// its centroid at z = 0.5 - 4, and is the same volume, its mirror image.
#[test]
fn a_bar_screwed_two_turns_rises_two_pitches() {
    let mut volumes = Vec::new();
    for (angle, name, mid) in [("720 deg", "Up", 4.5), ("-720 deg", "Down", -3.5)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [4, -0.5, 0], "length": 2, "width": 1, "height": 1, "body_name": "Bar"}));
        run(&mut s, "solid.solid_sweep", json!({"tool": "Bar", "motion": "screw", "axis": [0, 0, 1], "angle": angle, "pitch": 4, "body_name": name}));
        let m = measured(&s, name);
        let [_, y, z] = m.centroid;
        assert!(y.abs() < 1e-6 && (z - mid).abs() < 1e-6, "{angle}: {:?}", m.centroid);
        assert!(m.volume > 2.0 * 8.0, "{angle}: {} is less than the bar's two turns", m.volume);
        assert!((volume_of(&s, "Bar") - 2.0).abs() < 1e-9, "the bar must stay as it was");
        volumes.push(m.volume);
    }
    assert!((volumes[0] - volumes[1]).abs() < 1e-6 * volumes[0], "{volumes:?}");
}

/// New Component: the swept volume is a new body in a new component under the active one, as a
/// pipe's is, and a cut keeps what it took as a body when asked.
#[test]
fn a_solid_sweep_makes_a_new_component_and_keeps_what_it_cut() {
    let mut s = plate();
    run(&mut s, "solid.cylinder", json!({"base": [15, 20, 4], "radius": 3, "height": 20, "body_name": "Mill"}));
    let reply = run(
        &mut s,
        "solid.solid_sweep",
        json!({"tool": "Mill", "motion": "slide", "direction": [0, 1, 0], "distance": 5, "operation": "new_component", "body_name": "Reach"}),
    );
    let component = reply["component"].as_u64().unwrap_or_else(|| panic!("{reply}"));
    let st = s.model.state();
    assert_eq!(st.bodies.iter().find(|b| b.name == "Reach").map(|b| b.component), Some(component), "{reply}");
    drop(st);
    let bodies = s.model.state().bodies.len();
    run(
        &mut s,
        "solid.solid_sweep",
        json!({"tool": "Mill", "motion": "slide", "direction": [1, 0, 0], "distance": 30, "operation": "cut", "targets": ["Plate"], "keep_removed": true}),
    );
    assert_eq!(s.model.state().bodies.len(), bodies + 1, "the slot's material is kept as a body");
}

/// A sweep in a component turned a quarter turn about Z and moved is given in the world, new and
/// edited alike: redefined with the same direction or axis it is saved the same to the letter, and
/// one slid along -X stands on that side of its tool, whichever component is active. A redefine
/// given the saved numbers, which are the component's, is a sweep along those in the world.
#[test]
fn a_sweep_in_a_turned_component_redefines_from_world_directions() {
    for active in [None, Some(0)] {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Fixture", "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Fixture:1", "translate": [100, 20, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        run(&mut s, "solid.sphere", json!({"center": [10, 5, 5], "radius": 2, "body_name": "Ball"}));
        let slide = json!({"tool": "Ball", "motion": "slide", "direction": [-1, 0, 0], "distance": 30, "body_name": "Slid"});
        let turn = json!({"tool": "Ball", "motion": "turn", "axis": [0, 0, 1], "origin": [50, 0, 0], "angle": "30 deg", "body_name": "Turned"});
        let made: Vec<_> = [slide, turn].map(|p| (run(&mut s, "solid.solid_sweep", p.clone())["feature"].as_u64().unwrap(), p)).into();
        if let Some(component) = active {
            run(&mut s, "component.activate", json!({"component": component}));
        }
        let middle = |s: &Session, name: &str| {
            let world = s.world_state().unwrap();
            let b = world.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
            solidcraft_kernel::measure(&b.body).unwrap().centroid
        };
        let before = (middle(&s, "Slid"), middle(&s, "Turned"));
        // The ball's middle half way along: 15 back along x.
        assert!((before.0.x + 5.0).abs() < 1e-6 && (before.0.y - 5.0).abs() < 1e-6, "{:?}", before.0);
        let saved = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
            solidcraft_doc::FeatureKind::SolidSweep { axis, origin, .. } => (axis.clone(), origin.clone()),
            _ => panic!("no solid sweep"),
        };
        for (id, params) in &made {
            let was = saved(&s, *id);
            for _ in 0..3 {
                run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.solid_sweep", "params": params}));
                assert_eq!(saved(&s, *id), was, "{active:?}: {params}");
            }
        }
        let after = (middle(&s, "Slid"), middle(&s, "Turned"));
        assert!(apart(after.0, before.0) < 1e-6 && apart(after.1, before.1) < 1e-6, "{active:?}: {before:?} {after:?}");
        // The component's x is the world's y: -X is saved as (0, 1, 0), which in the world is +Y.
        let (id, mut params) = made.into_iter().next().unwrap();
        params["direction"] = json!([0, 1, 0]);
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.solid_sweep", "params": params}));
        let along = middle(&s, "Slid");
        assert!((along.x - 10.0).abs() < 1e-6 && (along.y - 20.0).abs() < 1e-6, "{active:?}: {along:?}");
    }
}

/// Numbers that match the saved ones are still the world's: in a turned and moved component, a
/// slide saved along the component's x and redefined along (1, 0, 0) turns to the world's x, and a
/// turn saved about the component's (10, 0, 0) and redefined about (10, 0, 0) moves there. Each is
/// then the sweep a new one with those numbers makes.
#[test]
fn a_redefine_with_the_saved_numbers_is_read_in_the_world() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Fixture", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Fixture:1", "translate": [100, 20, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "solid.sphere", json!({"center": [40, 5, 5], "radius": 2, "body_name": "Ball"}));
    let frame = s.active_component_frame();
    let x = solidcraft_doc::apply_vector(&frame, cad_values::Vec3::X);
    let at = solidcraft_doc::apply_point(&frame, cad_values::Vec3::X * 10.0);
    let slide = |d: Value, name: &str| json!({"tool": "Ball", "motion": "slide", "direction": d, "distance": 30, "body_name": name});
    let turn = |o: Value, name: &str| json!({"tool": "Ball", "motion": "turn", "axis": [0, 0, 1], "origin": o, "angle": "30 deg", "body_name": name});
    let cases = [
        (slide(json!([x.x, x.y, x.z]), "Slid"), slide(json!([1, 0, 0]), "Slid"), slide(json!([1, 0, 0]), "Slid new"), "Slid"),
        (turn(json!([at.x, at.y, at.z]), "Turned"), turn(json!([10, 0, 0]), "Turned"), turn(json!([10, 0, 0]), "Turned new"), "Turned"),
    ];
    for (first, edit, new, name) in cases {
        let id = run(&mut s, "solid.solid_sweep", first)["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::SolidSweep { axis, origin, .. } = &s.doc.feature(id).unwrap().kind else { panic!("no solid sweep") };
        let saved = if name == "Slid" { solidcraft_doc::literal_dir(axis).unwrap() } else { cad_values::Vec3::X * origin[0].trim().parse().unwrap() };
        let want = cad_values::Vec3::X * if name == "Slid" { 1.0 } else { 10.0 };
        assert!(apart(saved, want) < 1e-9, "{name}: saved {axis:?} {origin:?}");
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.solid_sweep", "params": edit}));
        run(&mut s, "solid.solid_sweep", new);
        let world = s.world_state().unwrap();
        let middle = |name: &str| {
            let b = world.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
            solidcraft_kernel::measure(&b.body).unwrap().centroid
        };
        let (edited, made) = (middle(name), middle(&format!("{name} new")));
        assert!(apart(edited, made) < 1e-6, "{name}: {edited:?}, a new one {made:?}");
    }
}
