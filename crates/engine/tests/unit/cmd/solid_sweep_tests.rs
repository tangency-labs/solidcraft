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
/// own way in): what the ball carves is the union of what it carves along each piece. The path
/// is `L = 20 + 7.5π + 13` long, its pieces tangent, and it crosses itself once, square: a tube
/// `πr²L` with a ball's worth at its ends, less the `16r³/3` two crossing cylinders share.
#[test]
fn a_tool_path_that_crosses_itself_is_the_union_of_its_pieces() {
    let mut s = plate();
    run(&mut s, "solid.sphere", json!({"center": [10, 10, 10], "radius": 1, "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Loop"}));
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [30, 10]], "ids": ["in"]}));
    // three quarters of a turn about (30, 15), from (30, 10) round to (25, 15), heading down
    run(&mut s, "sketch.arc.three_point", json!({"start": [30, 10], "end": [25, 15], "through": [30.0 + h, 15.0 + h], "id": "turn"}));
    run(&mut s, "sketch.line", json!({"points": [[25, 15], [25, 2]], "ids": ["back"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.solid_sweep", json!({"tool": "Ball", "path_sketch": "Loop", "path": ["in", "turn", "back"], "body_name": "Carved"}));
    let pi = std::f64::consts::PI;
    let expected = pi * (33.0 + 7.5 * pi) + 4.0 * pi / 3.0 - 16.0 / 3.0;
    let volume = volume_of(&s, "Carved");
    assert!((volume - expected).abs() < 1e-6 * expected, "{volume}, closed form {expected}");
}

/// What the command cannot take is refused in words: no tool, an unknown motion, a slide with no
/// distance, more than a whole turn.
#[test]
fn a_solid_sweep_refuses_what_it_cannot_take() {
    let mut s = plate();
    run(&mut s, "solid.cylinder", json!({"base": [15, 20, 4], "radius": 3, "height": 20, "body_name": "Mill"}));
    for (p, words) in [
        (json!({"tool": "Nothing", "motion": "slide", "direction": [1, 0, 0], "distance": 5}), "no body"),
        (json!({"tool": "Mill", "motion": "wobble"}), "motion"),
        (json!({"tool": "Mill", "motion": "slide", "direction": [1, 0, 0]}), "distance"),
        (json!({"tool": "Mill", "motion": "turn", "angle": "361 deg"}), "whole turn"),
    ] {
        let e = s.execute("solid.solid_sweep", &p).unwrap_err().to_string();
        assert!(e.contains(words), "{p}: {e}");
    }
}

/// A ball round two arcs whose stretches the kernel does not join: what is refused is said in
/// words, never as a status alone.
#[test]
fn a_path_whose_parts_do_not_join_says_so() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"center": [2.47, 0, 0], "radius": 2.91, "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let mid = [3.4205291127384734, -3.38963377129872];
    for (id, start, through, end) in [
        ("c0", [0.0, 0.0], [6.609660232674198, 3.2492350905631575], mid),
        ("c1", mid, [1.1987404063664249, -4.624936642708447], [-0.9725318377024434, -3.302856810772557]),
    ] {
        run(&mut s, "sketch.arc.three_point", json!({"start": start, "through": through, "end": end, "id": id}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let swept = s.execute("solid.solid_sweep", &json!({"tool": "Ball", "path_sketch": "Path", "path": ["c0", "c1"], "body_name": "Swept"}));
    // one that builds is as good
    if let Err(e) = swept {
        let e = e.to_string();
        assert!(e.contains("could not be joined"), "{e}");
    }
}

/// A tool that no turn takes, here a box that meets the axis at one corner alone, says so at a whole
/// turn too, not that less than one would do. About one of its own edges the same box, 6 by 1 by 1,
/// builds: each radius up to `√37` is covered over one arc, longer by the turn, so a quarter turn
/// makes `6 + 37 π / 4` and a whole one the disc of that radius.
#[test]
fn a_whole_turn_is_refused_for_what_stops_any_turn() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 6, "width": 1, "height": 1, "body_name": "Bar"}));
    let mut said = Vec::new();
    for angle in ["359 deg", "360 deg"] {
        let turn = json!({"tool": "Bar", "motion": "turn", "axis": [1, -1, 0], "angle": angle, "body_name": "Swept"});
        said.push(s.execute("solid.solid_sweep", &turn).unwrap_err().to_string());
    }
    assert!(said[1].contains("corner on the axis"), "{said:?}");
    assert_eq!(said[0], said[1]);
    let pi = std::f64::consts::PI;
    for (angle, name, closed) in [("90 deg", "Quarter", 6.0 + 37.0 * pi / 4.0), ("360 deg", "Whole", 37.0 * pi)] {
        run(&mut s, "solid.solid_sweep", json!({"tool": "Bar", "motion": "turn", "axis": [0, 0, 1], "angle": angle, "body_name": name}));
        let volume = volume_of(&s, name);
        assert!((volume - closed).abs() < 1e-6 * closed, "{angle}: {volume}, closed form {closed}");
    }
}

/// A ball turned a whole turn about an axis clear of it is a torus: `2π²Rr²`. A hair of rounding
/// in the angle's degrees does not refuse it.
#[test]
fn a_whole_turn_of_a_ball_is_a_torus() {
    let mut s = plate();
    run(&mut s, "solid.sphere", json!({"center": [20, 0, 0], "radius": 5, "body_name": "Ball"}));
    run(&mut s, "solid.solid_sweep", json!({"tool": "Ball", "motion": "turn", "angle": "360 deg", "body_name": "Ring"}));
    let pi = std::f64::consts::PI;
    let expected = 2.0 * pi * pi * 20.0 * 25.0;
    let volume = volume_of(&s, "Ring");
    assert!((volume - expected).abs() < 1e-6 * expected, "{volume}, closed form {expected}");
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

/// `timeline.redefine` takes a sweep's direction, axis and point in its component's coordinates,
/// the ones `timeline.inspect` returns: in a component turned a quarter turn about Z and moved,
/// what is read and sent back keeps the sweep to the letter and where it stands, whichever
/// component is active.
#[test]
fn a_sweep_in_a_turned_component_keeps_its_axis_when_read_and_sent_back() {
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
        // A new sweep is given in the world: the ball's middle half way along is 15 back along x.
        assert!((before.0.x + 5.0).abs() < 1e-6 && (before.0.y - 5.0).abs() < 1e-6, "{:?}", before.0);
        for (id, mut params) in made {
            let read = |s: &mut Session| run(s, "timeline.inspect", json!({"feature": id}))["definition"].clone();
            let was = read(&mut s);
            assert!(was["axis"].is_array() && was["origin"].is_array(), "{was}");
            if params["motion"] == json!("slide") {
                params["direction"] = was["axis"].clone();
            } else {
                params["axis"] = was["axis"].clone();
                params["origin"] = was["origin"].clone();
            }
            run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.solid_sweep", "params": params}));
            let now = read(&mut s);
            assert_eq!(now["axis"], was["axis"], "{active:?}: {params}");
            // A slide has no point on an axis.
            if params["motion"] == json!("turn") {
                assert_eq!(now["origin"], was["origin"], "{active:?}: {params}");
            }
        }
        let after = (middle(&s, "Slid"), middle(&s, "Turned"));
        assert!(apart(after.0, before.0) < 1e-6 && apart(after.1, before.1) < 1e-6, "{active:?}: {before:?} {after:?}");
    }
}

/// A torus along a path of one line keeps what its hole passes over: 3 / 1 along 9, longer than it
/// is wide, so nothing of the hole is left: `4RrL + πr²L + π(2R²r + πRr² + 4r³/3)`, as its slide
/// gives (#36423).
#[test]
fn a_torus_carried_along_a_line_keeps_its_holes_track() {
    let mut s = crate::session();
    run(&mut s, "solid.torus", json!({"major": 3, "minor": 1, "body_name": "Ring"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [9, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.solid_sweep", json!({"tool": "Ring", "motion": "path", "path_sketch": "Path", "path": ["a"], "body_name": "Swept"}));
    run(&mut s, "solid.solid_sweep", json!({"tool": "Ring", "motion": "slide", "direction": [1, 0, 0], "distance": 9, "body_name": "Slid"}));
    let pi = std::f64::consts::PI;
    let expected = 108.0 + 9.0 * pi + pi * (18.0 + 3.0 * pi + 4.0 / 3.0);
    for name in ["Swept", "Slid"] {
        let v = volume_of(&s, name);
        assert!((v - expected).abs() < 1e-6 * expected, "{name}: {v} (closed form {expected})");
    }
}

/// A mill made the usual way, a cylinder with its rim filleted, is carried along a line and an arc
/// and slid. R 3, 6 high, the bottom rim rounded by 1: its volume is `54π` less the corner the
/// round takes off, turned about the axis (Pappus), and each millimetre of the way adds its
/// silhouette, `36 - 2(1 - π/4)`.
#[test]
fn a_mill_with_a_filleted_rim_is_swept() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 3, "height": 6, "body_name": "Mill"}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, 0, 0]], "radius": 1, "body": "Mill"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [9, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 12], "start": [0, 0], "end": [12, 12], "id": "b"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.solid_sweep", json!({"tool": "Mill", "motion": "path", "path_sketch": "Line", "path": ["a"], "body_name": "Along"}));
    run(&mut s, "solid.solid_sweep", json!({"tool": "Mill", "motion": "path", "path_sketch": "Arc", "path": ["b"], "body_name": "Round"}));
    run(&mut s, "solid.solid_sweep", json!({"tool": "Mill", "motion": "slide", "direction": [1, 0, 0], "distance": 9, "body_name": "Slid"}));
    let pi = std::f64::consts::PI;
    // the corner's moment about the axis: a unit square at 2.5 less a quarter disc at 2 + 4/3π
    let corner = 2.5 - pi / 4.0 * (2.0 + 4.0 / (3.0 * pi));
    let mill = 54.0 * pi - 2.0 * pi * corner;
    let side = 36.0 - 2.0 * (1.0 - pi / 4.0);
    for (name, way) in [("Along", 9.0), ("Round", 6.0 * pi), ("Slid", 9.0)] {
        let (v, expected) = (volume_of(&s, name), mill + way * side);
        assert!((v - expected).abs() < 1e-6 * expected, "{name}: {v} (closed form {expected})");
    }
}
