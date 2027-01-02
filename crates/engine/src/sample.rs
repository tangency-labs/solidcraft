//! A sample design (used by `solidcraft --sample` and demos): a parametric plate with rounded
//! corners, two holes and a boss.

use serde_json::{Value, json};

pub fn script() -> Value {
    json!({"commands": [
        {"command": "parameters.change", "params": {"name": "width", "expression": "80 mm", "comment": "plate width"}},
        {"command": "parameters.change", "params": {"name": "depth", "expression": "50 mm"}},
        {"command": "parameters.change", "params": {"name": "thickness", "expression": "8 mm"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Base"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [80, 50]}},
        {"command": "sketch.constraint.coincident", "params": {"a": "p1", "b": "origin"}},
        {"command": "sketch.dimension", "params": {"entities": ["l1"], "value": "width"}},
        {"command": "sketch.dimension", "params": {"entities": ["l2"], "value": "depth"}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": "thickness", "body_name": "Plate"}},
        {"command": "solid.fillet", "params": {"edges": [[0, 0, 4], [80, 0, 4], [80, 50, 4], [0, 50, 4]], "radius": "6 mm"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Holes"}},
        {"command": "sketch.circle.center", "params": {"center": ["12 mm", "depth / 2"], "diameter": 8}},
        {"command": "sketch.circle.center", "params": {"center": ["width - 12 mm", "depth / 2"], "diameter": 8}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": "thickness", "operation": "cut", "name": "Holes"}},
        {"command": "sketch.create", "params": {"plane": "XY", "offset": "thickness", "name": "Boss"}},
        {"command": "sketch.circle.center", "params": {"center": ["width / 2", "depth / 2"], "diameter": 24}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 14, "operation": "join", "name": "Boss"}},
        {"command": "sketch.create", "params": {"plane": "XY", "offset": "thickness + 14 mm", "name": "Bore"}},
        {"command": "sketch.circle.center", "params": {"center": ["width / 2", "depth / 2"], "diameter": 12}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": "thickness + 14 mm", "direction": "negative", "operation": "cut", "name": "Bore"}},
    ]})
}

/// A built-in sample design: its name, a line about what it shows, and the script that builds it.
pub struct Sample {
    pub name: &'static str,
    pub about: &'static str,
    pub script: fn() -> Value,
}

/// The built-in samples (the start page lists them), each built through commands.
pub fn samples() -> Vec<Sample> {
    vec![
        Sample { name: "Sample Plate", about: "Parametric plate with fillets, holes and a bored boss", script },
        Sample { name: "Sheet Metal Bracket", about: "Base flange with edge flanges and a hem on a 2 mm rule", script: bracket },
        Sample { name: "Hinge Assembly", about: "Two components and a revolute joint, driven to 60°", script: hinge },
        Sample { name: "Plastic Enclosure", about: "Shelled box with a lip, screw bosses, a rest and a snap fit", script: enclosure },
        Sample { name: "Bolted Flange", about: "Hub and flange with a circular pattern driven by a parameter", script: flange },
        Sample { name: "Vent Plate", about: "Slots in a rectangular pattern: rows, columns and pitch are parameters", script: vents },
    ]
}

/// The base's two corners by the hem are cut back 8 along the side flanges and 6 along the hem, so
/// that the hem ends clear of their bends, which start 4 mm (radius and thickness) from the edge.
fn bracket() -> Value {
    let base = [[8, 0], [120, 0], [120, 60], [8, 60], [8, 54], [0, 54], [0, 6], [8, 6]];
    json!({"commands": [
        {"command": "sheet.manage_rules", "params": {"name": "Steel 2mm", "thickness": "2 mm", "bend_radius": "Thickness", "active": true}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Base"}},
        {"command": "sketch.line", "params": {"points": base, "closed": true}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sheet.flange", "params": {"sketch": "Base"}},
        {"command": "sheet.flange", "params": {"edges": [[60, 0, 2], [60, 60, 2]], "height": 30}},
        {"command": "sheet.flange", "params": {"edges": [[120, 30, 2]], "height": 20, "angle": "60 deg"}},
        {"command": "sheet.hem", "params": {"edges": [[0, 30, 2]], "length": 8}},
    ]})
}

fn hinge() -> Value {
    let mut cmds = Vec::new();
    for name in ["Leaf A", "Leaf B"] {
        cmds.extend([
            json!({"command": "component.activate", "params": {"component": "root"}}),
            json!({"command": "component.create", "params": {"name": name}}),
            json!({"command": "solid.box", "params": {"length": 40, "width": 30, "height": 3, "corner": [0, 0, 0]}}),
            json!({"command": "solid.cylinder", "params": {"base": [0, 33, 4], "axis": [1, 0, 0], "radius": 4, "height": 40, "operation": "new"}}),
        ]);
    }
    cmds.extend([
        json!({"command": "component.activate", "params": {"component": "root"}}),
        json!({"command": "occurrence.ground", "params": {"occurrence": "Leaf A:1", "grounded": true}}),
        json!({"command": "joint.create", "params": {"type": "revolute", "name": "Hinge",
            "a": {"occurrence": "Leaf A:1", "circle": [1, 37, 4]}, "b": {"occurrence": "Leaf B:1", "circle": [1, 37, 4]},
            "limits": [["0 deg", "180 deg"]]}}),
        json!({"command": "joint.drive", "params": {"joint": "Hinge", "value": 60}}),
        // (captured: a design just opened has no move of the user's to ask about, #31977)
        json!({"command": "component.capture_position", "params": {}}),
    ]);
    json!({ "commands": cmds })
}

fn enclosure() -> Value {
    json!({"commands": [
        {"command": "solid.box", "params": {"length": 80, "width": 50, "height": 30, "body_name": "Enclosure"}},
        {"command": "solid.shell", "params": {"faces": [[40, 25, 30]], "thickness": 2}},
        {"command": "plastic.lip", "params": {"face": [1, 25, 30], "width": "1 mm", "height": "2 mm"}},
        {"command": "plastic.snap_fit", "params": {"position": [40, 44, 2], "hook": [0, -1, 0], "length": "14 mm", "thickness": "1.5 mm", "width": "6 mm", "catch_depth": "1 mm", "catch_length": "2 mm"}},
        {"command": "plastic.boss", "params": {"position": [10, 10, 2], "diameter": "7 mm", "height": "12 mm", "hole_diameter": "2.5 mm"}},
        {"command": "plastic.boss", "params": {"position": [70, 40, 2], "diameter": "7 mm", "height": "12 mm", "hole_diameter": "2.5 mm"}},
        {"command": "plastic.rest", "params": {"position": [40, 25, 2], "width": "16 mm", "length": "24 mm", "height": "3 mm"}},
    ]})
}

fn flange() -> Value {
    json!({"commands": [
        {"command": "parameters.change", "params": {"name": "bolts", "expression": "6", "unit": "", "comment": "number of bolt holes"}},
        {"command": "parameters.change", "params": {"name": "pcd", "expression": "70 mm", "comment": "bolt circle diameter"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Disc"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "diameter": 100}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 10, "body_name": "Flange", "name": "Disc"}},
        {"command": "sketch.create", "params": {"plane": {"face": [0, 0, 10]}, "name": "Hub"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "diameter": 44}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 16, "operation": "join", "name": "Hub"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Bore"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "diameter": 24}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"through_all": true, "operation": "cut", "name": "Bore"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Bolt"}},
        {"command": "sketch.circle.center", "params": {"center": ["pcd / 2", 0], "diameter": 9}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"through_all": true, "operation": "cut", "name": "BoltHole"}},
        {"command": "solid.pattern.circular", "params": {"features": ["BoltHole"], "axis": "Z", "count": "bolts"}},
    ]})
}

fn vents() -> Value {
    json!({"commands": [
        {"command": "parameters.change", "params": {"name": "cols", "expression": "6", "unit": ""}},
        {"command": "parameters.change", "params": {"name": "rows", "expression": "3", "unit": ""}},
        {"command": "parameters.change", "params": {"name": "pitch", "expression": "16 mm", "comment": "slot spacing"}},
        {"command": "solid.box", "params": {"length": 120, "width": 80, "height": 4, "body_name": "Plate"}},
        {"command": "solid.fillet", "params": {"edges": [[0, 0, 2], [120, 0, 2], [120, 80, 2], [0, 80, 2]], "radius": "8 mm"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Slot"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [18, 12], "p1": [24, 26]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"through_all": true, "operation": "cut", "name": "Vent"}},
        {"command": "solid.pattern.rectangular", "params": {"features": ["Vent"], "dir1": [1, 0, 0], "count1": "cols", "spacing1": "pitch",
            "dir2": [0, 1, 0], "count2": "rows", "spacing2": "22 mm"}},
    ]})
}

#[cfg(test)]
mod tests {
    use solidcraft_geom::MeshGeom;

    /// Refs #11296: an open line becomes a sheet, then a solid by extruding its face.
    #[test]
    fn line_surface_face_extrudes_to_a_solid() {
        let mut session = crate::Session::default();
        session
            .run_script(&serde_json::json!({"commands": [
                {"command": "sketch.create", "params": {"plane": "XY"}},
                {"command": "sketch.line", "params": {"points": [[0, 0], [20, 0]]}},
                {"command": "sketch.finish", "params": {}},
                {"command": "surface.extrude", "params": {"curves": ["l1"], "distance": 10}},
                {"command": "solid.extrude", "params": {"face": [10, 0, 5], "face_body": "Body1", "distance": -11, "operation": "join"}}
            ]}))
            .unwrap();
        let measured = session.execute("inspect.measure", &serde_json::json!({})).unwrap();
        let bodies = measured["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["closed"], true);
        // Rectangular prism: line length 20 × surface height 10 × extrusion depth 11.
        assert!((bodies[0]["volume_mm3"].as_f64().unwrap() - 2200.0).abs() < 1e-6);
    }

    /// Refs #11389: split the flange with its own annular face, rather than a plane.
    #[test]
    fn flange_splits_at_its_own_ten_mm_face() {
        let mut session = crate::Session::default();
        session.run_script(&super::flange()).unwrap();
        session
            .execute(
                "solid.split_body",
                &serde_json::json!({
                    "body": "Flange", "tool": {"body": "Flange", "point": [30, 0, 10]}
                }),
            )
            .unwrap();
        let measured = session.execute("inspect.measure", &serde_json::json!({})).unwrap();
        let bodies = measured["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 2);
        let mut volumes: Vec<f64> = bodies
            .iter()
            .map(|body| {
                assert_eq!(body["closed"], true);
                body["volume_mm3"].as_f64().unwrap()
            })
            .collect();
        volumes.sort_by(f64::total_cmp);
        // Hub annulus (r22, bore r12) × 16; flange annulus (r50, bore r12)
        // × 10, less six r4.5 through-holes. The split conserves both pieces.
        let pi = std::f64::consts::PI;
        let expected = [pi * (22.0 * 22.0 - 12.0 * 12.0) * 16.0, pi * (50.0 * 50.0 - 12.0 * 12.0 - 6.0 * 4.5 * 4.5) * 10.0];
        for (actual, expected) in volumes.iter().zip(expected) {
            assert!((actual - expected).abs() < 0.01, "{actual} vs {expected}");
        }
    }

    /// Refs #11487: replay the reported pick on the assembled hinge, including its placement.
    #[test]
    fn hinge_chamfer_accepts_the_reported_edge_pick() {
        let mut session = crate::Session::default();
        session.run_script(&super::hinge()).unwrap();
        session
            .execute(
                "solid.chamfer",
                &serde_json::json!({
                    "edges": [[20, 0, 3]], "distance": "1 mm"
                }),
            )
            .unwrap();
        let measured = session.execute("inspect.measure", &serde_json::json!({})).unwrap();
        let bodies = measured["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 4);
        assert!(bodies.iter().all(|body| body["closed"] == true));
        // The 40 × 30 × 3 leaf loses a triangular prism: 40 × 1 × 1 / 2.
        let leaf = bodies.iter().find(|body| body["name"] == "Body1").unwrap();
        assert!((leaf["volume_mm3"].as_f64().unwrap() - 3580.0).abs() < 1e-6);
    }

    /// A sample opens with every position captured, so its first command does not ask about a move
    /// that the person never made (#31977). The hinge stays at the 60° its script drives it to.
    #[test]
    fn no_sample_opens_with_a_position_to_capture() {
        for sample in super::samples() {
            let mut session = crate::Session::default();
            session.run_script(&(sample.script)()).unwrap();
            assert!(!session.has_uncaptured_positions(), "{}", sample.name);
            if sample.name == "Hinge Assembly" {
                let angle = session.doc.assembly.joints[0].values[0].to_degrees();
                assert!((angle - 60.0).abs() < 1e-9, "{angle}");
            }
        }
    }

    // Refs #2686: restoring a face extrusion after suppressing its earlier fillet.
    #[test]
    fn vent_top_extrusion_survives_fillet_suppression_and_restore() {
        let mut session = crate::Session::default();
        session.run_script(&super::vents()).unwrap();
        session
            .execute(
                "solid.extrude",
                &serde_json::json!({
                    "face": [60, 40, 4], "distance": 12, "operation": "join", "name": "Top"
                }),
            )
            .unwrap();
        // (120*80 - 18*6*14)*16; four R8 corner cutouts span that same height.
        let square = 129408.0;
        let rounded = square - (4.0 - std::f64::consts::PI) * cad_geom::det::powi(8.0_f64, 2) * 16.0;
        for (feature, suppressed, expected) in
            [("Top", true, None), ("Fillet1", true, None), ("Top", false, Some(square)), ("Fillet1", false, Some(rounded))]
        {
            session
                .execute(
                    "timeline.suppress",
                    &serde_json::json!({
                        "feature": feature, "suppressed": suppressed
                    }),
                )
                .unwrap();
            if let Some(expected) = expected {
                let state = session.model.state();
                assert_eq!(state.bodies.len(), 1);
                let volume = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
                assert!((volume - expected).abs() < 0.01, "{feature}: {volume} vs {expected}");
            }
        }
    }

    /// The flange sample's "bolt circle diameter" parameter moves all the bolt holes.
    #[test]
    fn flange_bolt_holes_follow_the_bolt_circle_diameter() {
        // For each diameter: where the six hole centres are.
        let cases = [
            (80.0, [(40.0, 0.0), (20.0, 34.641), (-20.0, 34.641), (-40.0, 0.0), (-20.0, -34.641), (20.0, -34.641)]),
            (60.0, [(30.0, 0.0), (15.0, 25.981), (-15.0, 25.981), (-30.0, 0.0), (-15.0, -25.981), (15.0, -25.981)]),
            (70.0, [(35.0, 0.0), (17.5, 30.311), (-17.5, 30.311), (-35.0, 0.0), (-17.5, -30.311), (17.5, -30.311)]),
        ];
        let mut session = crate::Session::default();
        session.run_script(&super::flange()).unwrap();
        for (diameter, centres) in cases {
            session.execute("parameters.change", &serde_json::json!({"name": "pcd", "expression": format!("{diameter} mm")})).unwrap();
            assert!(session.model.results.iter().all(|result| result.error.is_none()));
            let world = session.world_state().unwrap();
            let flange = world.body("Flange").unwrap().mesh();
            for (x, y) in centres {
                assert!(!flange.contains(solidcraft_kernel::api::record::Vec3::new(x, y, 5.0)), "pcd {diameter}: no hole at {x}, {y}");
            }
        }
    }

    /// The plate sample's "width" and "depth" move its holes and boss with the outline.
    #[test]
    fn plate_holes_and_boss_follow_width_and_depth() {
        let mut session = crate::Session::default();
        session.run_script(&super::script()).unwrap();
        for (width, depth) in [(80.0, 50.0), (60.0, 30.0), (160.0, 100.0), (40.0, 75.0)] {
            for (name, value) in [("width", width), ("depth", depth)] {
                session.execute("parameters.change", &serde_json::json!({"name": name, "expression": format!("{value} mm")})).unwrap();
            }
            assert!(session.model.results.iter().all(|result| result.error.is_none()), "{width} x {depth}");
            let world = session.world_state().unwrap();
            let plate = world.body("Plate").unwrap().mesh();
            let inside = |x: f64, y: f64, z: f64| plate.contains(solidcraft_kernel::api::record::Vec3::new(x, y, z));
            // Both holes, 12 from each end, and the bore through the boss are empty.
            for x in [12.0, width - 12.0, width / 2.0] {
                assert!(!inside(x, depth / 2.0, 4.0), "{width} x {depth}: no hole at x {x}");
            }
            // The boss stands around the bore.
            assert!(inside(width / 2.0 + 9.0, depth / 2.0, 15.0), "{width} x {depth}: no boss");
        }
    }

    #[test]
    fn plate_boss_and_bore_planes_follow_thickness_without_weak_face_references() {
        let mut session = crate::Session::default();
        session.run_script(&super::script()).unwrap();
        let boss = session
            .doc
            .features
            .iter()
            .find(|feature| feature.name == "Boss" && matches!(feature.kind, solidcraft_doc::FeatureKind::Sketch { .. }))
            .unwrap()
            .id;
        let bore = session
            .doc
            .features
            .iter()
            .find(|feature| feature.name == "Bore" && matches!(feature.kind, solidcraft_doc::FeatureKind::Sketch { .. }))
            .unwrap()
            .id;
        session.execute("parameters.change", &serde_json::json!({"name":"thickness","expression":"12 mm"})).unwrap();
        assert!(session.model.results.iter().all(|result| result.error.is_none()));
        assert!((session.model.state().sketch(boss).unwrap().plane.origin.z - 12.).abs() < 1e-6);
        assert!((session.model.state().sketch(bore).unwrap().plane.origin.z - 26.).abs() < 1e-6);
        let world = session.world_state().unwrap();
        let plate = world.body("Plate").unwrap().mesh();
        assert!((plate.bounds().max.z - 26.).abs() < 1e-6);
        assert!(plate.contains(solidcraft_kernel::api::record::Vec3::new(5., 25., 10.)));
        assert!(plate.contains(solidcraft_kernel::api::record::Vec3::new(40., 35., 24.)));
        assert!(!plate.contains(solidcraft_kernel::api::record::Vec3::new(40., 25., 24.)));
        assert!(!plate.contains(solidcraft_kernel::api::record::Vec3::new(40., 25., 2.)));
        assert!(plate.contains(solidcraft_kernel::api::record::Vec3::new(40., 35., 2.)));
        let reopened = crate::Session::new(solidcraft_doc::Document::from_json(&session.doc.to_json()).unwrap());
        assert!((reopened.model.state().sketch(bore).unwrap().plane.origin.z - 26.).abs() < 1e-6);
        let reopened_world = reopened.world_state().unwrap();
        let reopened_plate = reopened_world.body("Plate").unwrap().mesh();
        assert!(!reopened_plate.contains(solidcraft_kernel::api::record::Vec3::new(40., 25., 2.)));
        assert!(reopened_plate.contains(solidcraft_kernel::api::record::Vec3::new(40., 35., 2.)));
    }

    /// Every built-in sample builds without a failing feature or joint, and without a panic on
    /// the way: panics inside the kernel are caught natively, but abort the web build (wasm
    /// can't unwind; the Plastic Enclosure's bosses used to panic 8 times).
    #[test]
    fn samples_build_cleanly_without_panics() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let me = std::thread::current().id();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |_| {
            if std::thread::current().id() == me {
                seen.fetch_add(1, Ordering::SeqCst);
            }
        }));
        let mut failed = Vec::new();
        for s in super::samples() {
            let mut session = crate::Session::default();
            let built = session.run_script(&(s.script)());
            let panics = count.swap(0, Ordering::SeqCst);
            if panics > 0 {
                failed.push(format!("{}: {panics} panic(s)", s.name));
            }
            if let Err(e) = built {
                failed.push(format!("{}: {e}", s.name));
                continue;
            }
            failed.extend(session.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {}: {e}", s.name, r.name))));
            if session.model.state().bodies.is_empty() {
                failed.push(format!("{}: no bodies", s.name));
            }
        }
        std::panic::set_hook(prev);
        assert!(failed.is_empty(), "{failed:?}");
    }

    /// The bracket's hem used to run on beside the bends of both side flanges (#36248).
    #[test]
    fn the_sheet_metal_bracket_opens_without_a_warning() {
        let bracket = super::samples().into_iter().find(|s| s.name == "Sheet Metal Bracket").unwrap();
        let mut session = crate::Session::default();
        session.run_script(&(bracket.script)()).unwrap();
        for r in &session.model.results {
            assert!(r.error.is_none() && r.warning.is_none(), "{r:?}");
        }
    }

    /// The Vent Plate's slots and the Bolted Flange's bore and bolt holes are cut right
    /// through, however thick the part is made.
    #[test]
    fn sample_cuts_stay_through_when_thickened() {
        // (sample, the feature and input that set a thickness, the new value, body, points that lie in a slot or hole)
        let cases = [
            (super::vents(), "Box1", "Height", 12, "Plate", vec![[21.0, 19.0, 11.0], [101.0, 63.0, 11.0]]),
            (super::flange(), "Disc", "Distance", 20, "Flange", vec![[35.0, 0.0, 19.0], [0.0, 0.0, 29.0]]),
            (super::flange(), "Hub", "Distance", 30, "Flange", vec![[0.0, 0.0, 39.0]]),
        ];
        for (script, feature, input, thickness, body, points) in cases {
            let mut session = crate::Session::default();
            session.run_script(&script).unwrap();
            let list = session.execute("parameters.list", &serde_json::json!({})).unwrap();
            let parameter = list["parameters"].as_array().unwrap().iter().find(|p| p["feature"] == feature && p["input"] == input).unwrap();
            session.execute("parameters.change", &serde_json::json!({"name": parameter["name"], "expression": format!("{thickness} mm")})).unwrap();
            assert!(session.model.results.iter().all(|result| result.error.is_none()), "{body} {feature}");
            let world = session.world_state().unwrap();
            let mesh = world.body(body).unwrap().mesh();
            for [x, y, z] in points {
                assert!(!mesh.contains(solidcraft_kernel::api::record::Vec3::new(x, y, z)), "{body} {feature}: material at {x}, {y}, {z}");
            }
        }
    }
}
