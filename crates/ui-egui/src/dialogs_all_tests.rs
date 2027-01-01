//! Each ribbon feature form keeps its parameter builder while sharing the dense layout.
// solidcore's own test support, read as it is: its expected volumes, not a design's geometry.
#[allow(clippy::disallowed_methods)]
#[path = "../../../solidcore/crates/solidcore/tests/support/annular_samples.rs"]
mod annular_samples;

use super::*;
use crate::scenario::{self, Harness};

fn repeated_profile_fixture() -> (Harness, u64, u64) {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    for x in [0, 4] {
        h.app.run("sketch.rectangle.two_point", json!({"p0":[x,0],"p1":[x+2,2]})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    let path = h.app.run("sketch.create", json!({"plane":"XZ"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,10]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    (h, sketch, path)
}

/// Twins picked by their numbers are saved by the sides of their curves (#22548). After a change
/// of the sketch's regions the dialog refills with the regions the feature builds, not none: two
/// circles of radius `r` and a fixed line through both centres, the halves of the lens and of
/// the lower crescent picked on r = 3.04 mm; on 3.45 the line no longer cuts the lens.
#[test]
fn profile_refill_of_sided_twins_follows_a_change_of_the_regions() {
    use solidcraft_engine::doc::FeatureKind;
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "r", "expression": "3.04 mm"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "s"})).unwrap()["sketch"].as_u64().unwrap();
    for (id, y) in [("c1", 19.4), ("c2", 20.0)] {
        h.app.run("sketch.circle.center", json!({"center": [0, y], "radius": 3.04})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": [id], "type": "diameter", "value": "2*r"})).unwrap();
        h.app.run("sketch.constraint.fix", json!({"entity": format!("{id}.center"), "fixed": true})).unwrap();
    }
    h.app.run("sketch.line", json!({"points": [[0, 1.75], [0, 22.5]]})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entity": "l1", "fixed": true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let picks = [(-1.26, 19.7), (1.26, 19.7), (-0.5, 16.5), (0.5, 16.5)].map(|(x, y)| cad_values::Vec2::new(x, y));
    let at = |h: &Harness, points: &[cad_values::Vec2]| {
        let state = h.app.session.world_state().unwrap();
        let ss = state.sketch(sketch).unwrap();
        let mut found: Vec<usize> = points.iter().map(|q| solidcraft_engine::doc::sketch::profile_at_point(&ss.profiles, *q).unwrap()).collect();
        found.sort_unstable();
        found.dedup();
        found
    };
    let indices = at(&h, &picks);
    assert_eq!(indices.len(), 4);
    let feature = h.app.run("solid.extrude", json!({"sketch": sketch, "profiles": indices, "distance": 2})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("parameters.change", json!({"name": "r", "expression": "3.45 mm"})).unwrap();
    let Some(FeatureKind::Extrude { profiles, .. }) = h.app.session.doc.feature(feature).map(|f| f.kind.clone()) else { panic!("an extrude") };
    assert!(matches!(profiles, ProfileSel::SidedCurves { .. }), "{profiles:?}");
    let state = h.app.session.world_state().unwrap();
    let mut refilled = profile_indices(state.sketch(sketch).unwrap(), &profiles);
    refilled.sort_unstable();
    assert_eq!(refilled, at(&h, &picks[1..]), "the lens and the crescent's two halves");
}

/// A region picked by a point is saved by its curves and the sides it lies on (#23291). When a
/// change makes a twin bounded by the same curves, the dialog refills with the region the feature
/// builds: a circle of radius 10, a fixed line through it, and a circle of radius r2 at (3, 10)
/// that crosses the line on r2 = 4 mm.
#[test]
fn profile_refill_of_a_curve_pick_follows_its_sides_when_a_change_makes_a_twin() {
    use solidcraft_engine::doc::FeatureKind;
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "r2", "expression": "2 mm"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "s"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entity": "c1", "fixed": true})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, -15], [0, 15]]})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entity": "l1", "fixed": true})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [3, 10], "radius": 2})).unwrap();
    h.app.run("sketch.dimension", json!({"entities": ["c2"], "type": "diameter", "value": "2*r2"})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entity": "c2.center", "fixed": true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let made = h.app.run("solid.extrude", json!({"sketch": sketch, "profiles": [{"point": [5, 0]}], "distance": 2})).unwrap();
    let feature = made["feature"].as_u64().unwrap();
    h.app.run("parameters.change", json!({"name": "r2", "expression": "4 mm"})).unwrap();
    let Some(FeatureKind::Extrude { profiles, .. }) = h.app.session.doc.feature(feature).map(|f| f.kind.clone()) else { panic!("an extrude") };
    assert!(matches!(&profiles, ProfileSel::Curves { sides, .. } if !sides.is_empty()), "{profiles:?}");
    let state = h.app.session.world_state().unwrap();
    let ss = state.sketch(sketch).unwrap();
    let here = solidcraft_engine::doc::sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(5.0, 0.0)).unwrap();
    assert_eq!(profile_indices(ss, &profiles), vec![here]);
}

/// A loop that no region has exactly any more, as after a sketch pattern grows, is built from its
/// closest match; the dialog refills with that region instead of none (#29098).
#[test]
fn profile_refill_of_a_curve_loop_follows_its_closest_match() {
    use solidcraft_engine::doc::FeatureKind;
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [4, 4]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let made = h.app.run("solid.extrude", json!({"sketch": sketch, "profiles": [0], "distance": 2})).unwrap();
    let feature = made["feature"].as_u64().unwrap();
    let Some(FeatureKind::Extrude { profiles, .. }) = h.app.session.doc.feature(feature).map(|f| f.kind.clone()) else { panic!("an extrude") };
    let mut loops = match profiles {
        ProfileSel::Curves { loops, .. } => loops,
        _ => vec![h.app.session.world_state().unwrap().sketch(sketch).unwrap().profiles[0].outer_curves.clone()],
    };
    // One of its sides is now a curve the sketch no longer has.
    loops[0][0] = "gone".into();
    let state = h.app.session.world_state().unwrap();
    let selection = ProfileSel::Curves { loops, sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
    assert_eq!(profile_indices(state.sketch(sketch).unwrap(), &selection), vec![0]);
}

/// A saved curve pick whose region split at a line-arc touch refills with every recovered piece,
/// so accepting the unchanged edit dialog does not drop the disc (#40159).
#[test]
fn profile_refill_of_a_saved_split_pick_keeps_every_piece() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    h.app.run("sketch.arc.center_point", json!({"center": [0, 0], "start": [5, -0.002], "end": [-5, 0]})).unwrap();
    h.app.run("sketch.line", json!({"points": [[5, -10], [5, 0]]})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, -5], [20, -5], [20, 5], [0, 5]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let saved = ["c1", "c1", "c1", "c1", "l1", "l2", "l3", "l4", "c1"].map(String::from).to_vec();
    let selection = ProfileSel::Curves { loops: vec![saved], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
    let state = h.app.session.world_state().unwrap();
    let ss = state.sketch(sketch).unwrap();
    let mut refilled = profile_indices(ss, &selection);
    refilled.sort_unstable();
    let disc = solidcraft_engine::doc::sketch::profile_at_point(&ss.profiles, cad_values::Vec2::ZERO).unwrap();
    let plate = solidcraft_engine::doc::sketch::profile_at_point(&ss.profiles, cad_values::Vec2::new(10.0, 0.0)).unwrap();
    let mut expected = vec![disc, plate];
    expected.sort_unstable();
    assert_eq!(refilled, expected);
    // Round-tripping the refilled indices through timeline.redefine keeps both pieces.
    let made = h.app.run("solid.extrude", json!({"sketch": sketch, "profiles": [plate], "distance": 5})).unwrap();
    let feature = made["feature"].as_u64().unwrap();
    h.app
        .run(
            "timeline.redefine",
            json!({"feature": feature, "command": "solid.extrude", "params": {"sketch": sketch, "profiles": refilled, "distance": 5}}),
        )
        .unwrap();
    let measure = h.app.run("inspect.measure", json!({})).unwrap();
    let volume = measure["total"]["volume_mm3"].as_f64().unwrap();
    let disc_area = 25.0 * std::f64::consts::PI;
    let want = 5.0 * (175.0 - disc_area / 4.0 + disc_area);
    assert!((volume - want).abs() < 1e-3, "got {volume}, want {want}");
}

#[test]
fn profile_refill_resolves_each_region_once_for_extrude_and_sweep() {
    for command in ["solid.extrude", "solid.sweep"] {
        let (mut h, sketch, path) = repeated_profile_fixture();
        let state = h.app.session.world_state().unwrap();
        let ss = state.sketch(sketch).unwrap();
        assert_eq!(ss.profiles.len(), 2);
        // Distinct saved places can name the same region after a divider disappears: two places
        // in the square at x 4..6, two in the square at x 0..2, alternating.
        let points: Vec<_> = [(5.0, 1.0), (1.01, 1.0), (5.02, 1.0), (1.03, 1.0)].map(|(x, y)| cad_values::Vec2::new(x, y)).to_vec();
        let order: Vec<usize> = points.iter().map(|q| solidcraft_engine::doc::sketch::profile_at_point(&ss.profiles, *q).unwrap()).collect();
        let (right, left) = (order[0], order[1]);
        assert_ne!(right, left);
        let loops = order.iter().map(|&i| ss.profiles[i].outer_curves.clone()).collect();
        let curve = &state.sketch(path).unwrap().sketch.curves[0].id;
        let made = h.app.run(command, json!({"sketch":sketch,"profiles":[1,0],"distance":10,"path_sketch":path,"path":[curve]})).unwrap();
        let feature = made["feature"].as_u64().unwrap();
        for selection in [
            ProfileSel::Points { points },
            ProfileSel::Curves { loops, sides: Vec::new(), holes: Vec::new(), beside: Vec::new() },
            ProfileSel::Indices { indices: order.clone() },
        ] {
            let kind = &mut h.app.session.doc_mut().feature_mut(feature).unwrap().kind;
            match kind {
                FeatureKind::Extrude { profiles, .. } | FeatureKind::Sweep { profiles, .. } => *profiles = selection,
                _ => panic!("a profile feature"),
            }
            let d = for_feature(&h.app, feature, None).unwrap();
            assert_eq!(d.inputs[0].items, vec![Sel::Profile { sketch, index: right }, Sel::Profile { sketch, index: left }], "{command}");
            let commands = apply_commands(&h.app, &d).unwrap();
            assert_eq!(commands[0].1["params"]["profiles"], json!([right, left]), "{command}");
        }
    }
}

#[test]
fn profile_commands_send_each_region_once_for_extrude_and_sweep() {
    for command in ["solid.extrude", "solid.sweep"] {
        // Repeated picks can also arrive from older saved selections or external callers.
        for (order, expected) in [(vec![1, 0, 1, 0], vec![1, 0]), (vec![0; 6], vec![0])] {
            let (mut h, sketch, path) = repeated_profile_fixture();
            let state = h.app.session.world_state().unwrap();
            let curve = &state.sketch(path).unwrap().sketch.curves[0].id;
            let mut d = Dialog::for_command(&h.app, command).unwrap();
            d.inputs[0].items = order.into_iter().map(|index| Sel::Profile { sketch, index }).collect();
            if command == "solid.sweep" {
                d.inputs[1].items = vec![Sel::SketchCurve { sketch: Some(path), id: curve.clone() }];
            }
            let commands = apply_commands(&h.app, &d).unwrap();
            assert_eq!(commands[0].1["profiles"], json!(expected), "{command}");
            assert_eq!(commands[0].1["exact_regions"], json!(true), "{command}");
            h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
            // Each 2 x 2 mm square travels 10 mm: 40 mm³ per selected region.
            let volume = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
            assert!((volume - 40.0 * expected.len() as f64).abs() < 1e-6, "{command}: {volume}");
        }
    }
}

#[test]
fn profile_commands_keep_loft_section_order_when_removing_repeats() {
    let (mut h, sketch, _) = repeated_profile_fixture();
    let other = h.app.run("sketch.create", json!({"plane":"XY","offset":20})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[2,2]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.loft").unwrap();
    d.inputs[0].items = [(sketch, 1), (sketch, 1), (sketch, 0), (other, 0), (sketch, 1), (sketch, 1)]
        .into_iter()
        .map(|(sketch, index)| Sel::Profile { sketch, index })
        .collect();
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(
        commands[0].1["sections"],
        json!([
            {"sketch":sketch,"profiles":[1,0]},
            {"sketch":other,"profiles":[0]},
            {"sketch":sketch,"profiles":[1]}
        ])
    );
}

#[test]
fn profile_batch_picks_keep_one_sketch_for_extrude_and_sweep() {
    let (mut h, first, path) = repeated_profile_fixture();
    let mut sketches = vec![first];
    for z in 1..6 {
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","offset":z*20})).unwrap()["sketch"].as_u64().unwrap();
        for x in [0, 4] {
            h.app.run("sketch.rectangle.two_point", json!({"p0":[x,0],"p1":[x+2,2]})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        sketches.push(sketch);
    }
    let last = *sketches.last().unwrap();
    let state = h.app.session.world_state().unwrap();
    let curve = &state.sketch(path).unwrap().sketch.curves[0].id;
    for command in ["solid.extrude", "solid.sweep"] {
        for indices in [vec![1, 0], vec![0]] {
            let picks: Vec<_> = sketches.iter().flat_map(|&sketch| indices.iter().map(move |&index| Sel::Profile { sketch, index })).collect();
            let expected: Vec<_> = indices.iter().map(|&index| Sel::Profile { sketch: last, index }).collect();
            for source in ["preselection", "box", "add_box", "click"] {
                h.app.session.selection = if source == "preselection" { picks.clone() } else { vec![] };
                let mut d = Dialog::for_command(&h.app, command).unwrap();
                match source {
                    "box" => d.take_box(&h.app.session, picks.clone(), false),
                    "add_box" => {
                        d.pick(&h.app.session, picks[0].clone());
                        d.take_box(&h.app.session, picks.clone(), true);
                    }
                    "click" => {
                        for pick in &picks {
                            d.pick(&h.app.session, pick.clone());
                        }
                    }
                    _ => {}
                }
                assert_eq!(d.inputs[0].items, expected, "{command}: {source}");
                if command == "solid.sweep" {
                    d.inputs[1].items = vec![Sel::SketchCurve { sketch: Some(path), id: curve.clone() }];
                }
                let commands = apply_commands(&h.app, &d).unwrap();
                assert_eq!(commands[0].1["sketch"], json!(last), "{command}: {source}");
                assert_eq!(commands[0].1["profiles"], json!(indices), "{command}: {source}");
                assert_eq!(commands[0].1["exact_regions"], json!(true));
            }
        }
    }
}

#[test]
fn measure_input_fits_external_sketch_geometry() {
    let mut h = Harness::new();
    let curve = Sel::ExternalSketchCurve { sketch: 17, id: "line1".into() };
    let point = Sel::ExternalSketchPoint { sketch: 17, id: "p1".into() };
    h.app.session.selection = vec![curve.clone(), point.clone()];
    let mut d = Dialog::for_command(&h.app, "inspect.measure").unwrap();
    let accept = d.inputs.first().unwrap().accept;
    assert!(fits(accept, &curve));
    assert!(fits(accept, &point));
    assert_eq!(d.items(), vec![curve.clone(), point.clone()]);
    assert_eq!(
        d.candidate(
            &h.app.session,
            &Hit::SketchCurve { sketch: 17, id: "line1".into(), straight: true, point: cad_values::Vec3::ZERO, ink_frame: None }
        ),
        Some(curve.clone())
    );
    assert_eq!(
        d.candidate(&h.app.session, &Hit::SketchPoint { sketch: 17, id: "p1".into(), at: cad_values::Vec2::new(0.0, 0.0) }),
        Some(point.clone())
    );
    d.take_box(&h.app.session, vec![curve.clone(), point.clone()], false);
    assert_eq!(d.items(), vec![curve, point]);
}

#[test]
fn feature_inputs_reject_external_sketch_geometry() {
    let h = Harness::new();
    for (command, sel) in [
        ("solid.pipe", Sel::ExternalSketchCurve { sketch: 17, id: "line1".into() }),
        ("solid.hole", Sel::ExternalSketchPoint { sketch: 17, id: "p1".into() }),
    ] {
        let d = Dialog::for_command(&h.app, command).unwrap();
        assert!(!fits(d.inputs.first().unwrap().accept, &sel), "{command}");
    }
}

/// Boundary Fill's Tools also take planes, and still start from the body of a selected vertex.
#[test]
fn boundary_fill_tools_keep_the_body_of_a_preselected_vertex() {
    let mut h = Harness::new();
    h.app.session.selection = vec![Sel::Vertex { body: "Box".into(), point: Vec3::ZERO }];
    let d = Dialog::for_command(&h.app, "solid.boundary_fill").unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Box".into() }]);
}

#[test]
fn point_at_edge_and_plane_accepts_preselected_axes() {
    for (name, expected) in [("TestAxis", Vec3::new(20.0, 10.0, 0.0)), ("Z", Vec3::ZERO)] {
        let mut h = Harness::new();
        h.app.run("construct.axis.two_points", json!({"a":{"point":[20,10,-20]},"b":{"point":[20,10,20]},"name":"TestAxis"})).unwrap();
        let axis = Sel::Axis { name: name.into(), feature: None };
        h.app.session.selection = vec![axis.clone(), Sel::Plane { name: "XY".into(), feature: None }];
        let d = Dialog::for_command(&h.app, "construct.point.edge_plane").unwrap();
        assert_eq!(d.inputs[0].items, vec![axis], "{name}: the preselected axis fills Edge");
        let commands = apply_commands(&h.app, &d).unwrap();
        assert_eq!(commands[0].1["edge"], json!({"axis":name}));
        for (command, params) in commands {
            h.app.run(&command, params).unwrap();
        }
        let points = solidcraft_engine::view::construction_points(&h.app.session);
        assert_eq!(points.len(), 1);
        assert!(points[0].2.dist(expected) < 1e-9, "{name}: {:?}", points[0].2);
    }
}

/// The origin picked in Axis Through Two Points is the origin (#31991). It went as a vertex at
/// (0, 0, 0), which reads as the nearest body corner: on a 60 mm cube centred on the origin, one
/// of its eight corners, so an axis to the corner (-30, 30, 30) was refused ("the two points
/// coincide") or ran from another corner.
#[test]
fn axis_through_two_points_takes_the_picked_origin_as_the_origin() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 60, "height": 60, "center": [0, 0, 0]})).unwrap();
    let body = h.app.session.model.state().bodies[0].name.clone();
    let corner = Vec3::new(-30.0, 30.0, 30.0);
    let origin = Sel::Vertex { body: String::new(), point: Vec3::ZERO };
    assert_eq!(construct_ref(&h.app, &origin).unwrap(), json!({"type": "origin"}));
    // A snap woken at the origin keeps its own reference, which follows what it was woken on:
    // the middle of a sketch line from (-10, 0) to (10, 0) on XY is the line's middle, not the
    // origin. The origin is only the pick that nothing was woken at.
    {
        use solidcraft_engine::snap::{SnapKind, SnapPoint};
        let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["l"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let line = Sel::ExternalSketchCurve { sketch, id: "l".into() };
        h.app.viewport.snapped = vec![(line, SnapPoint { at: Vec3::ZERO, kind: SnapKind::Middle, body: String::new() })];
        let woken = construct_ref(&h.app, &origin).unwrap();
        assert_eq!(woken["type"], "snap", "{woken}");
        assert_eq!(woken["kind"], "middle", "{woken}");
        assert_eq!(woken["of"], json!({"type": "sketch_curve", "sketch": sketch, "curve": "l"}), "{woken}");
        h.app.viewport.snapped.clear();
    }
    h.app.session.selection = vec![origin, Sel::Vertex { body, point: corner }];
    let d = Dialog::for_command(&h.app, "construct.axis.two_points").unwrap();
    for (command, mut params) in apply_commands(&h.app, &d).unwrap() {
        params["name"] = json!("Diagonal");
        h.app.run(&command, params).unwrap();
    }
    let (_, _, at, dir) = solidcraft_engine::view::construction_axes(&h.app.session).into_iter().find(|a| a.1 == "Diagonal").expect("Diagonal");
    // Through the origin and the corner: the corner lies on the line, and so does the origin.
    for p in [Vec3::ZERO, corner] {
        let off = (p - at) - dir * (p - at).dot(dir);
        assert!(off.len() < 1e-9, "{p:?} is {} mm off the axis ({at:?}, {dir:?})", off.len());
    }
}

#[test]
fn point_at_edge_and_plane_picks_a_construction_axis() {
    for browser in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.tree.collapsed.insert("c0/features".into());
        let id =
            h.app.run("construct.axis.two_points", json!({"a":{"point":[20,10,-20]},"b":{"point":[20,10,20]},"name":"TestAxis"})).unwrap()["feature"]
                .as_u64();
        h.app.session.selection = vec![Sel::Plane { name: "XY".into(), feature: None }];
        h.app.start("construct.point.edge_plane");
        h.frames(4);
        let axis = Sel::Axis { name: "TestAxis".into(), feature: id };
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.candidate(&h.app.session, &Hit::Axis { name: "TestAxis".into(), feature: id }), Some(axis.clone()));
        assert!(fits(d.inputs[0].accept, &Sel::Edge { body: "Body1".into(), index: 0, point: Vec3::ZERO }));
        assert!(fits(d.inputs[0].accept, &Sel::SketchCurve { id: "l1".into(), sketch: None }));
        let target = if browser { json!({"handle":"row:TestAxis"}) } else { json!({"world":[20,10,-20]}) };
        h.step(&json!({"click":target})).unwrap();
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![axis], "browser: {browser}");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        let points = solidcraft_engine::view::construction_points(&h.app.session);
        assert_eq!(points.len(), 1);
        assert!(points[0].2.dist(Vec3::new(20.0, 10.0, 0.0)) < 1e-9, "{:?}", points[0].2);
    }
}

#[test]
fn point_through_two_edges_accepts_preselected_axes() {
    for (first, second, expected) in [("DiagA", "DiagB", Vec3::new(30.0, 20.0, 20.0)), ("X", "Y", Vec3::ZERO)] {
        let mut h = Harness::new();
        h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,20]},"b":{"point":[60,40,20]},"name":"DiagA"})).unwrap();
        h.app.run("construct.axis.two_points", json!({"a":{"point":[60,0,20]},"b":{"point":[0,40,20]},"name":"DiagB"})).unwrap();
        // A construction axis as the view picks it, with its feature id (#28984); X and Y have none.
        let feature = |name: &str| h.app.session.doc.find_feature(name).map(|f| f.id);
        let (fa, fb) = (feature(first), feature(second));
        let a = Sel::Axis { name: first.into(), feature: fa };
        let b = Sel::Axis { name: second.into(), feature: fb };
        h.app.session.selection = vec![a.clone(), b.clone()];
        let d = Dialog::for_command(&h.app, "construct.point.two_edges").unwrap();
        assert_eq!(d.inputs[0].items, vec![a], "{first}, {second}: First edge takes axis");
        assert_eq!(d.inputs[1].items, vec![b], "{first}, {second}: Second edge takes axis");
        let commands = apply_commands(&h.app, &d).unwrap();
        assert_eq!(commands[0].1["a"], json!({"axis": Sel::pick_key(first, fa)}));
        assert_eq!(commands[0].1["b"], json!({"axis": Sel::pick_key(second, fb)}));
        for (command, params) in commands {
            h.app.run(&command, params).unwrap();
        }
        let points = solidcraft_engine::view::construction_points(&h.app.session);
        assert_eq!(points.len(), 1);
        assert!(points[0].2.dist(expected) < 1e-9, "{first}, {second}: {:?}", points[0].2);
    }
}

#[test]
fn point_through_two_edges_picks_construction_axes() {
    for browser in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.tree.collapsed.insert("c0/features".into());
        h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,20]},"b":{"point":[60,40,20]},"name":"DiagA"})).unwrap();
        h.app.run("construct.axis.two_points", json!({"a":{"point":[60,0,20]},"b":{"point":[0,40,20]},"name":"DiagB"})).unwrap();
        let feature = |name: &str| h.app.session.doc.find_feature(name).map(|f| f.id);
        let (diag_a, diag_b) = (feature("DiagA"), feature("DiagB"));
        h.app.session.selection = vec![Sel::Axis { name: "DiagA".into(), feature: diag_a }];
        h.app.start("construct.point.two_edges");
        h.frames(4);
        let axis_b = Sel::Axis { name: "DiagB".into(), feature: diag_b };
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.candidate(&h.app.session, &Hit::Axis { name: "DiagB".into(), feature: diag_b }), Some(axis_b.clone()));
        assert!(fits(d.inputs[0].accept, &Sel::Edge { body: "Body1".into(), index: 0, point: Vec3::ZERO }));
        assert!(fits(d.inputs[0].accept, &Sel::SketchCurve { id: "l1".into(), sketch: None }));
        let target = if browser { json!({"handle":"row:DiagB"}) } else { json!({"world":[60,0,20]}) };
        h.step(&json!({"click":target})).unwrap();
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, vec![axis_b], "browser: {browser}");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        let points = solidcraft_engine::view::construction_points(&h.app.session);
        assert_eq!(points.len(), 1);
        assert!(points[0].2.dist(Vec3::new(30.0, 20.0, 20.0)) < 1e-9, "{:?}", points[0].2);
    }
}

#[test]
fn command_dialog_remembers_values_for_the_same_command_only_in_this_session() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut pattern = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    if let Kind::PatternRect { count, spacing, count2, spacing2, .. } = &mut pattern.kind {
        *count = "7".into();
        *spacing = "12 mm".into();
        *count2 = "3".into();
        *spacing2 = "8 mm".into();
    } else {
        panic!("rectangular pattern dialog has the wrong kind");
    }
    remember(&mut h.app, &pattern);

    let recalled = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    assert!(matches!(
        &recalled.kind,
        Kind::PatternRect { count, spacing, count2, spacing2, .. }
            if count == "7" && spacing == "12 mm" && count2 == "3" && spacing2 == "8 mm"
    ));

    let fresh_app = Harness::new();
    let fresh = Dialog::for_command(&fresh_app.app, "solid.pattern.rectangular").unwrap();
    assert!(matches!(
        &fresh.kind,
        Kind::PatternRect { count, count2, .. } if count == "3" && count2 == "1"
    ));
}

#[test]
fn extrude_recall_keeps_a_from_object_offset_visible_without_reusing_its_pick() {
    for (value, shown) in [("", false), ("0 mm", true), ("5 mm", true)] {
        let mut h = Harness::new();
        h.app.preferences.remember_dialog_values = true;
        let mut extrude = Dialog::for_command(&h.app, "solid.extrude").unwrap();
        let Kind::Extrude { start, offset_start, .. } = &mut extrude.kind else { panic!("extrude") };
        *start = value.into();
        *offset_start = false;
        set_object(&mut extrude.inputs, &mut extrude.active, FROM_OBJECT, true);
        remember(&mut h.app, &extrude);

        let recalled = Dialog::for_command(&h.app, "solid.extrude").unwrap();
        assert!(!object_on(&recalled.inputs, FROM_OBJECT));
        assert!(matches!(&recalled.kind, Kind::Extrude { start, .. } if start == value));
        h.app.dialog = Some(recalled);
        h.frames(4);
        assert_eq!(scenario::handle_at("dialog:Offset").is_some(), shown, "offset {value:?}");
    }
}

/// Editing a saved feature shows that feature's own options, not the ones last applied.
#[test]
fn editing_a_feature_does_not_take_remembered_options() {
    let cases = [
        ("solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 2}), json!({"direction": "outside", "tangent_chain": false})),
        ("solid.hole", json!({"position": [10, 10, 20], "diameter": 8, "depth": 8}), json!({"all_points": true, "flip": true})),
        ("solid.pattern.rectangular", json!({"bodies": ["Body1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}), json!({"join": true})),
        ("solid.pattern.circular", json!({"bodies": ["Body1"], "axis": "Z", "count": 3}), json!({"join": true})),
        ("solid.revolve", json!({"sketch": "Sketch1", "axis": "X", "angle": "90 deg"}), json!({"angle2": "30 deg", "direction": "symmetric"})),
        ("solid.coil", json!({"diameter": 20, "section_size": 1, "pitch": 8, "revolutions": 2}), json!({"section": "square", "clockwise": true})),
    ];
    let mut wrong = Vec::new();
    for (command, params, last) in cases {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        if command == "solid.revolve" {
            h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 40], "p1": [10, 50]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
        }
        h.app.run(command, params).unwrap();
        let feature = h.app.session.doc.features.last().unwrap().id;
        let saved = for_feature(&h.app, feature, None).unwrap();

        h.app.preferences.remember_dialog_values = true;
        let mut applied = Dialog::for_command(&h.app, command).unwrap();
        applied.extra.extend(last.as_object().unwrap().clone());
        remember(&mut h.app, &applied);
        let edit = for_feature(&h.app, feature, None).unwrap();

        if edit.extra != saved.extra || format!("{:?}", edit.kind) != format!("{:?}", saved.kind) {
            wrong.push(format!("{command}: {:?} instead of {:?}", edit.extra, saved.extra));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The next component mirror starts with the Copy As and Keep Mirrored of the one applied before.
#[test]
fn component_mirror_dialog_remembers_its_options() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut mirror = Dialog::for_command(&h.app, "solid.mirror").unwrap();
    mirror.extra.insert("as".into(), json!("opposite_hand"));
    mirror.extra.insert("follow".into(), json!(false));
    remember(&mut h.app, &mirror);
    let next = Dialog::for_command(&h.app, "solid.mirror").unwrap();
    assert_eq!(next.extra.get("as"), Some(&json!("opposite_hand")));
    assert_eq!(next.extra.get("follow"), Some(&json!(false)));
}

/// A remembered Combine brings back whether to place the tool and the next rule's values, not the
/// rules it added: those were picked on that Combine's bodies (#23542).
#[test]
fn combine_recall_keeps_place_tool_but_not_its_rules() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut combine = Dialog::for_command(&h.app, "solid.combine").unwrap();
    let Kind::Combine { placement, .. } = &mut combine.kind else { panic!("combine") };
    placement.on = true;
    placement.flip = true;
    placement.rules.push(serde_json::json!({"type": "flush", "target": {"face": [80, 50, 10]}, "tool": {"face": [200, 200, 30]}}));
    remember(&mut h.app, &combine);
    let recalled = Dialog::for_command(&h.app, "solid.combine").unwrap();
    let Kind::Combine { placement, .. } = &recalled.kind else { panic!("combine") };
    assert!(placement.on && placement.flip, "the choices come back");
    assert!(placement.rules.is_empty(), "{:?}", placement.rules);
}

/// A remembered Boundary Surface brings back its Continuity row and Join, not the continuity and
/// strength set on its curves: those were kept on that dialog's picks (#24168 review).
#[test]
fn boundary_recall_keeps_the_rows_but_not_the_curves_settings() {
    use crate::boundary_curves::CurveSetting;
    use crate::dialogs_surface::Surf;
    use solidcraft_engine::kernel::Continuity;
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut boundary = Dialog::for_command(&h.app, "surface.boundary").unwrap();
    let Kind::Surface(Surf::Boundary { continuity, join, curves, .. }) = &mut boundary.kind else { panic!("boundary") };
    *continuity = Continuity::G2;
    *join = true;
    curves.push(CurveSetting { input: 0, body: "Sheet".into(), point: Vec3::new(5.0, 0.0, 0.0), continuity: None, strength: "2".into() });
    remember(&mut h.app, &boundary);
    let recalled = Dialog::for_command(&h.app, "surface.boundary").unwrap();
    let Kind::Surface(Surf::Boundary { continuity, join, curves, .. }) = &recalled.kind else { panic!("boundary") };
    assert!(*continuity == Continuity::G2 && *join, "the rows come back");
    assert!(curves.is_empty(), "{curves:?}");
}

#[test]
fn primitive_dialog_remembers_values_without_reusing_its_picked_placement() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut box_dialog = Dialog::for_command(&h.app, "solid.box").unwrap();
    if let Kind::Primitive { fields, operation, at, .. } = &mut box_dialog.kind {
        fields[0].1 = "42 mm".into();
        *operation = 2;
        *at = Some((Vec3::ZERO, None));
    } else {
        panic!("box dialog has the wrong kind");
    }
    remember(&mut h.app, &box_dialog);

    let recalled = Dialog::for_command(&h.app, "solid.box").unwrap();
    assert!(matches!(
        &recalled.kind,
        Kind::Primitive { fields, operation: 2, at: None, .. } if fields[0].1 == "42 mm"
    ));

    let different_command = Dialog::for_command(&h.app, "solid.cylinder").unwrap();
    assert!(matches!(
        &different_command.kind,
        Kind::Primitive { fields, operation: 0, .. } if fields[0].1 == "20 mm"
    ));
}

#[test]
fn end_cap_dialog_remembers_its_sizes() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut cap = Dialog::for_command(&h.app, "frame.end_cap").unwrap();
    let Kind::EndCap(c) = &mut cap.kind else { panic!("end cap dialog has the wrong kind") };
    c.thickness = "8 mm".into();
    c.direction = 1;
    c.use_offset = true;
    c.inset_kind = 1;
    c.offset = "2 mm".into();
    c.chamfer = "1 mm".into();
    c.unresolved = vec![2];
    remember(&mut h.app, &cap);
    let recalled = Dialog::for_command(&h.app, "frame.end_cap").unwrap();
    assert!(
        matches!(
            &recalled.kind,
            Kind::EndCap(c) if c.thickness == "8 mm" && c.direction == 1 && c.use_offset && c.inset_kind == 1
                && c.offset == "2 mm" && c.chamfer == "1 mm" && c.unresolved.is_empty()
        ),
        "{:?}",
        recalled.kind
    );
}

/// Frame Member remembers its values, but opens with Ghost Frame Members unticked and no tubes
/// picked for Remove Tube (#15705).
#[test]
fn frame_member_dialog_recalls_values_but_not_ghosting_or_picked_tubes() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut d = Dialog::for_command(&h.app, "frame.member").unwrap();
    let Kind::Frame(m) = &mut d.kind else { panic!("not the Frame Member dialog") };
    m.mirror = true;
    m.ghost = true;
    m.picked_tubes = vec!["pair1".into()];
    remember(&mut h.app, &d);
    let recalled = Dialog::for_command(&h.app, "frame.member").unwrap();
    let Kind::Frame(m) = &recalled.kind else { panic!("not the Frame Member dialog") };
    assert!(m.mirror, "values are remembered");
    assert!(!m.ghost, "unticked whenever the dialog opens");
    assert!(m.picked_tubes.is_empty());
}

#[test]
fn command_dialog_remembers_option_fields() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut shell = Dialog::for_command(&h.app, "solid.shell").unwrap();
    shell.extra.insert("direction".into(), json!("outside"));
    shell.extra.insert("tangent_chain".into(), json!(false));
    remember(&mut h.app, &shell);

    let recalled = Dialog::for_command(&h.app, "solid.shell").unwrap();
    assert_eq!(recalled.extra.get("direction"), Some(&json!("outside")));
    assert_eq!(recalled.extra.get("tangent_chain"), Some(&json!(false)));
}

#[test]
fn fillet_and_chamfer_dialogs_remember_their_options() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let knots = json!([0.0, 0.0, 0.0, 0.0, 0.3, 1.0, 1.0, 1.0, 1.0]);
    let mut fillet = Dialog::for_command(&h.app, "solid.fillet").unwrap();
    for (key, value) in [("type", json!("spline")), ("radii", json!(["2 mm", "3 mm", "4 mm", "5 mm"])), ("knots", knots.clone())] {
        fillet.extra.insert(key.into(), value);
    }
    fillet.extra.insert("turn".into(), json!("swept"));
    fillet.extra.insert("overflow".into(), json!("roll_past"));
    remember(&mut h.app, &fillet);
    let mut recalled = Dialog::for_command(&h.app, "solid.fillet").unwrap();
    assert_eq!(spline_radii(&mut recalled.extra, "1 mm"), ["2 mm", "3 mm", "4 mm", "5 mm"], "the spline's own radii");
    assert_eq!(recalled.extra.get("knots"), Some(&knots));
    assert_eq!(recalled.extra.get("turn"), Some(&json!("swept")));
    assert_eq!(recalled.extra.get("overflow"), Some(&json!("roll_past")));

    let mut chamfer = Dialog::for_command(&h.app, "solid.chamfer").unwrap();
    chamfer.extra.insert("corner".into(), json!("chamfer"));
    remember(&mut h.app, &chamfer);
    let recalled = Dialog::for_command(&h.app, "solid.chamfer").unwrap();
    assert_eq!(recalled.extra.get("corner"), Some(&json!("chamfer")));
}

/// Editing a saved fillet or chamfer shows that feature's own options, not the ones last applied.
#[test]
fn editing_a_fillet_or_chamfer_does_not_take_remembered_options() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.chamfer", json!({"edges": [[20, 0, 20]], "distance": 2})).unwrap();
    let mitre = h.app.session.doc.features.last().unwrap().id;
    h.app.run("solid.fillet", json!({"edges": [[20, 30, 20]], "radius": 2})).unwrap();
    let plain = h.app.session.doc.features.last().unwrap().id;

    let mut chamfer = Dialog::for_command(&h.app, "solid.chamfer").unwrap();
    chamfer.extra.insert("corner".into(), json!("chamfer"));
    remember(&mut h.app, &chamfer);
    let edit = for_feature(&h.app, mitre, None).unwrap();
    assert_eq!(edit.extra.get("corner"), None, "the saved chamfer is a mitre");

    let mut fillet = Dialog::for_command(&h.app, "solid.fillet").unwrap();
    for (key, value) in [("type", json!("variable")), ("radius2", json!("5 mm")), ("fit", json!("reduce")), ("turn", json!("swept"))] {
        fillet.extra.insert(key.into(), value);
    }
    remember(&mut h.app, &fillet);
    let edit = for_feature(&h.app, plain, None).unwrap();
    for key in ["type", "radius2", "fit", "turn"] {
        assert_eq!(edit.extra.get(key), None, "{key}: the saved fillet is a plain one");
    }
}

#[test]
fn thread_recall_drops_a_remembered_suggestion_but_keeps_an_authored_size() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut thread = Dialog::for_command(&h.app, "solid.thread").unwrap();
    if let Kind::Thread { designation, suggested, .. } = &mut thread.kind {
        *designation = "M6x1".into();
        *suggested = Some("M6x1".into());
    }
    remember(&mut h.app, &thread);
    let recalled = Dialog::for_command(&h.app, "solid.thread").unwrap();
    assert!(matches!(&recalled.kind, Kind::Thread { designation, .. } if designation.is_empty()), "{:?}", recalled.kind);

    if let Kind::Thread { designation, .. } = &mut thread.kind {
        *designation = "M8x1.25".into();
    }
    remember(&mut h.app, &thread);
    let recalled = Dialog::for_command(&h.app, "solid.thread").unwrap();
    assert!(matches!(&recalled.kind, Kind::Thread { designation, .. } if designation == "M8x1.25"));
}

#[test]
fn move_and_hole_recall_rebuild_the_inputs_of_the_remembered_mode() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut rotate = Dialog::for_command(&h.app, "solid.move").unwrap();
    rotate.kind = crate::dialogs_move::kind(crate::dialogs_move::ROTATE, &h.app.session.doc);
    rotate.inputs = crate::dialogs_move::inputs(crate::dialogs_move::ROTATE);
    remember(&mut h.app, &rotate);
    let recalled = Dialog::for_command(&h.app, "solid.move").unwrap();
    let labels: Vec<&str> = recalled.inputs.iter().map(|i| i.label).collect();
    assert_eq!(labels, ["Selection", "Axis", "Pivot"], "Rotate's own inputs: its Pivot is the optional one");

    let mut hole = Dialog::for_command(&h.app, "solid.hole").unwrap();
    if let Kind::Hole { opts, .. } = &mut hole.kind {
        opts.multiple = true;
    }
    remember(&mut h.app, &hole);
    let recalled = Dialog::for_command(&h.app, "solid.hole").unwrap();
    let hole_labels: Vec<&str> = recalled.inputs.iter().map(|i| i.label).collect();
    assert_eq!(hole_labels, vec!["Points", "Target Bodies"]);
}

#[test]
fn applying_a_hole_clears_the_inactive_placement_for_the_next_hole() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point":[15,10],"id":"p"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("solid.hole");
    let face = face_sel(&h.app.session, Vec3::new(20.0, 15.0, 20.0)).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    set_hole_placement(d, true);
    d.pick(&h.app.session, Sel::SketchPoint { id: format!("{sketch}:p") });
    assert_eq!(d.inputs[0].items.len(), 1);
    set_hole_placement(d, false);
    d.pick(&h.app.session, face);
    let before = h.app.session.doc.features.len();
    h.frames_after_preview(3);
    h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
    if let Some(job) = h.app.applying.as_mut()
        && job.ready.is_none()
    {
        job.ready = Some(job.done.recv_timeout(std::time::Duration::from_secs(30)).unwrap());
    }
    h.frames(3);
    assert_eq!(h.app.session.doc.features.len(), before + 1);
    let d = h.app.dialog.as_mut().expect("Apply starts a fresh hole");
    assert!(d.inputs[0].items.is_empty());
    set_hole_placement(d, true);
    assert!(d.inputs[0].items.is_empty(), "the preceding hole's sketch points must not return");
}

#[test]
fn command_dialog_value_memory_is_off_by_default_and_resets_each_time() {
    let mut h = Harness::new();
    assert!(!h.app.preferences.remember_dialog_values);
    let mut pattern = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    if let Kind::PatternRect { count, .. } = &mut pattern.kind {
        *count = "7".into();
    } else {
        panic!("rectangular pattern dialog has the wrong kind");
    }
    remember(&mut h.app, &pattern);

    let recalled = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    assert!(matches!(&recalled.kind, Kind::PatternRect { count, .. } if count == "3"));
}

#[test]
fn new_fillet_opens_at_the_last_applied_radius_without_remember_dialog_values() {
    let mut h = Harness::new();
    assert!(!h.app.preferences.remember_dialog_values);
    let first = Dialog::for_command(&h.app, "solid.fillet").unwrap();
    let Kind::Fillet { radius, chamfer: false, .. } = &first.kind else { panic!("a fillet dialog") };
    let shipped = radius.clone();
    h.app.last_fillet_radius = "5 mm".into();

    let next = Dialog::for_command(&h.app, "solid.fillet").unwrap();
    assert!(matches!(&next.kind, Kind::Fillet { radius, chamfer: false, .. } if radius == "5 mm"));
    assert_ne!(shipped, "5 mm");
}

/// Allow acceptance of failed features (#34504): with it on, OK in a fillet's Edit Feature window
/// stays enabled while the preview fails, and keeps the edit with the fillet in its failed state,
/// saying so; off, OK is refused and the design stays as it was.
#[test]
fn ok_keeps_a_failing_fillet_only_with_allow_acceptance_of_failed_features() {
    for keep in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let id = h.app.run("solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 2})).unwrap()["feature"].as_u64().unwrap();
        h.app.preferences.accept_failed_features = keep;
        h.app.edit_feature(id);
        h.frames(2);
        let Some(Kind::Fillet { radius, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a fillet window") };
        *radius = "100 mm".into();
        for _ in 0..500 {
            if h.app.preview.error.is_some() {
                break;
            }
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(h.app.preview.error.is_some(), "the preview fails");
        let before = h.app.session.doc.clone();
        // Off, OK is disabled: the click does nothing.
        let _ = h.step(&json!({"widget": "OK"}));
        for _ in 0..500 {
            if h.app.dialog.is_none() && h.app.applying.is_none() {
                break;
            }
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if keep {
            assert!(h.app.dialog.is_none(), "OK applies: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
            assert_ne!(h.app.session.doc, before, "the edit is kept");
            assert!(h.app.session.model.result(id).is_some_and(|r| r.error.is_some()), "the fillet is kept failing");
            assert!(
                h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.starts_with("Feature kept, though it fails: ")),
                "{:?}",
                h.app.status
            );
        } else {
            assert!(h.app.dialog.is_some(), "off, OK applies nothing");
            assert_eq!(h.app.session.doc, before, "off, the design stays as it was");
        }
    }
}

fn fixture() -> Harness {
    let mut h = Harness::new();
    for (name, x) in [("A", 0), ("B", 30), ("C", 60), ("D", 90)] {
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        h.app.run("component.create", json!({"name":name})).unwrap();
        h.app.run("solid.cylinder", json!({"base":[x,0,0],"radius":10,"height":5})).unwrap();
    }
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    h.app.run("occurrence.ground", json!({"occurrence":"A:1","grounded":true})).unwrap();
    for (name, kind) in [("B", "revolute"), ("C", "cylindrical"), ("D", "slider")] {
        h.app.run("joint.as_built", json!({"name":name,"type":kind,"a":"A","b":name})).unwrap();
    }
    for (name, offset) in [("Base", 0), ("Top", 10)] {
        h.app.run("sketch.create", json!({"plane":"XY","offset":offset,"name":name})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[12,0],"p1":[16,4]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.run("sketch.create", json!({"plane":"XZ","name":"Path"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,20]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h
}

fn representative(h: &Harness, command: &str) -> Dialog {
    let mut d = Dialog::for_command(&h.app, command).unwrap();
    let s = &h.app.session;
    let profiles: Vec<_> = s.world_state().unwrap().sketches.iter().take(2).map(|sk| Sel::Profile { sketch: sk.feature, index: 0 }).collect();
    let path = s.world_state().unwrap().sketches.last().unwrap().sketch.curves.first().unwrap().id.clone();
    for (index, input) in d.inputs.iter_mut().enumerate() {
        if command == "joint.gear" {
            continue;
        }
        if command == "solid.coil" {
            continue; // an empty Profile input keeps the primitive section, which this form checks
        }
        if crate::hole_refs::stands(command) {
            continue; // its face and reference edges place it (cylinder and cone reference tests); this form checks its fields
        }
        if matches!(input.label, "Rail" | "Second Rail" | "Pass through" | "Direction" | "Roller (optional)" | "Tip (optional)") {
            continue;
        }
        let name = if index == 1 && command != "surface.ruled" { "Body2" } else { "Body1" };
        let point = if index == 1 && command != "surface.ruled" { Vec3::new(30.0, 0.0, 5.0) } else { Vec3::new(0.0, 0.0, 5.0) };
        input.items = if command == "construct.point.along_path" {
            vec![edge_sel(s, Vec3::new(10.0, 0.0, 5.0)).unwrap()]
        } else if input.accept & PROFILES != 0 {
            if matches!(d.kind, Kind::Loft { .. } | Kind::Surface(crate::dialogs_surface::Surf::Loft { .. })) {
                profiles.clone()
            } else {
                vec![profiles[0].clone()]
            }
        } else if command == "solid.split_body" && index == 1 {
            // Its tool takes a surface body too; a plane stands for every tool here.
            vec![Sel::Plane { name: "XZ".into(), feature: None }]
        } else if input.accept & BODIES != 0 {
            if matches!(command, "joint.as_built" | "joint.rigid_group") {
                vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }]
            } else {
                vec![Sel::Body { name: name.into() }]
            }
        } else if input.accept == crate::dialogs_assembly::SNAPS {
            // A joint origin takes datums too now (PLANES, AXES), but a joint's two sides must
            // sit on different components: face snaps keep each side on its own component.
            vec![face_sel(s, point).unwrap()]
        } else if input.accept & PLANES != 0 {
            vec![Sel::Plane { name: if index == 1 { "XZ" } else { "XY" }.into(), feature: None }]
        } else if input.accept & crate::selection::SKETCH_LINES != 0 {
            vec![Sel::ExternalSketchCurve { sketch: crate::open_meshing::session_world(s).sketches.last().unwrap().feature, id: path.clone() }]
        } else if input.accept & CURVES != 0 || matches!(command, "sheet.fold" | "sheet.jog") && index == 0 {
            vec![Sel::SketchCurve { id: path.clone(), sketch: None }]
        } else if input.accept & AXES != 0 {
            // The Revolve fixture's profile is in XY; its preview needs an axis in that plane.
            let axis = if command == "solid.revolve" { "Y" } else { "Z" };
            vec![Sel::Axis { name: axis.into(), feature: None }]
        } else if input.accept & (FACES | PLANAR_FACES) != 0 {
            vec![face_sel(s, point).unwrap()]
        } else if command == "surface.match" && index == 2 {
            vec![edge_sel(s, Vec3::new(40.0, 0.0, 5.0)).unwrap()]
        } else if input.accept & EDGES != 0 {
            vec![edge_sel(s, Vec3::new(10.0, 0.0, 5.0)).unwrap()]
        } else {
            Vec::new()
        };
    }
    if let Kind::PathPlane { sketch, .. } = &mut d.kind {
        *sketch = Some(s.world_state().unwrap().sketches.last().unwrap().feature);
    }
    if let Kind::Mirror = &d.kind {
        d.extra.insert("combine".into(), json!(false));
    }
    if let Kind::BoundaryFill { cells, .. } = &mut d.kind {
        cells.push((Vec3::new(0.0, 0.0, 2.0), "Cell".into(), true));
    }
    if let Kind::Thread { designation, .. } = &mut d.kind {
        *designation = "M20x2.5".into();
    }
    if let Kind::JointPlate(k) = &mut d.kind {
        // A joint as finding them lists it for the picked face: drawing doesn't find them again.
        k.found_for = crate::dialogs_joint_plate::face_pick(&d.inputs);
        let face = k.found_for.clone().unwrap_or_default();
        let members = vec!["Body1".into(), "Body2".into()];
        k.joints.push(crate::dialogs_joint_plate::JointRow {
            face,
            members,
            reach: vec![String::new(); 2],
            on: true,
            found: true,
            missing: Vec::new(),
            loaded: vec![true; 2],
        });
    }
    if let Kind::Assembly(crate::dialogs_assembly::Asm::Cam(f)) = &mut d.kind {
        f.b = s.doc.assembly.joints[2].id;
    }
    d
}

#[test]
fn extrude_target_bodies_follow_operation_in_the_form() {
    for operation in [1, 2, 3] {
        let mut h = fixture();
        let mut d = representative(&h, "solid.extrude");
        if let Kind::Extrude { operation: op, auto_op, .. } = &mut d.kind {
            *op = operation;
            *auto_op = false;
        }
        super::targets::set_input(&mut d.inputs, &mut d.active, &mut d.extra, operation);
        for _ in 0..2 {
            scenario::clear_handles();
            let mut out = h.ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 1600.0))), ..Default::default() },
                |ui| {
                    ui_kit::scope(ui, |ui| {
                        rows(&mut h.app, &h.ctx, &mut d, ui);
                    });
                },
            );
            out.textures_delta.clear();
        }
        let op = scenario::rect_of("dialog:row:Operation").unwrap();
        let targets = scenario::rect_of(&format!("dialog:row:{}", super::targets::TARGETS)).unwrap();
        assert!(targets.top() >= op.bottom(), "the target picker follows Operation");
        assert!(targets.top() - op.bottom() < Tokens::get().control_height, "the rows are adjacent");
    }
}

fn check_form(command: &str, labels: &[&str]) {
    check_form_with(command, labels, &[], |_| {});
}

/// [`check_form`] on the representative dialog after `set` changed it; the `absent` rows are not drawn.
/// Draw the dialog's form three times, as the card does, with its header and footer.
fn draw_form(h: &mut Harness, d: &mut Dialog, command: &str) {
    let spec = solidcraft_engine::find_command(command).unwrap();
    // Align folds Options (Bodies, Object Type, the axes) until the user opens it: click it open, one
    // pointer step a frame.
    let mut clicking = (command == "solid.align").then_some(0);
    for _ in 0..if clicking.is_some() { 6 } else { 3 } {
        let at = scenario::rect_of("dialog:section:Options").map(|r| r.center());
        scenario::clear_handles();
        let events = match (clicking, at) {
            (Some(step @ 0..=2), Some(pos)) => {
                clicking = Some(step + 1);
                let button =
                    |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                match step {
                    0 => vec![egui::Event::PointerMoved(pos)],
                    1 => vec![button(true)],
                    _ => vec![button(false)],
                }
            }
            _ => Vec::new(),
        };
        let mut out = h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 1600.0))),
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(264.0);
                ui_kit::scope(ui, |ui| {
                    ui_kit::header(ui, spec.icon, tr(spec.label), || {});
                    rows(&mut h.app, &h.ctx, d, ui);
                    ui_kit::footer(ui, "OK", "Cancel", true, ui_kit::Footer::default());
                });
            },
        );
        out.textures_delta.clear();
        h.output = out.platform_output;
    }
}

#[test]
fn extrude_help_keeps_the_full_label_and_explains_the_control() {
    let mut h = fixture();
    let mut d = representative(&h, "solid.extrude");
    if let Kind::Extrude { taper_present, .. } = &mut d.kind {
        *taper_present = true;
    }
    draw_form(&mut h, &mut d, "solid.extrude");
    let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
    for (label, help) in [
        ("Extent Type", tr!("ui.extrude_extent_tip")),
        ("Thin Extrude", tr!("ui.extrude_thin_tip")),
        ("Reverse Direction", tr!("ui.extrude_reverse_tip")),
        ("Taper Angle", tr!("ui.extrude_taper_tip")),
    ] {
        let expected = format!("{}\n{help}", solidcraft_ui_text::tr_label(label));
        assert!(nodes.iter().any(|(_, node)| node.description() == Some(expected.as_str())), "{expected}");
    }
}

/// A pick box a control shows opens right under that control (Extrude's To Object under its
/// Extent Type), not in the pick list at the top of the form.
#[test]
fn pick_boxes_open_under_the_control_that_shows_them() {
    use crate::dialogs_surface::Surf;
    type Set = fn(&mut Dialog);
    let to_object: Set = |d| set_to_object(&mut d.inputs, &mut d.active, true);
    // A Join shows Target Bodies under Operation, in every window with one.
    let join: Set = |d| {
        if let Kind::Revolve { operation, .. } | Kind::Pipe { operation, .. } = &mut d.kind {
            *operation = 1;
        }
        d.op_auto.manual = true;
        super::targets::set_input(&mut d.inputs, &mut d.active, &mut d.extra, 1);
    };
    let square_to_faces: Set = |d| {
        if let Kind::Sweep { opts, .. } | Kind::Surface(Surf::Sweep(opts)) = &mut d.kind {
            opts.orientation = crate::dialogs_sweep::SQUARE_TO_FACES;
        }
    };
    let cases: [(&str, &str, &str, Set); 19] = [
        ("solid.extrude", "dialog:row:Extent Type", TO_OBJECT, to_object),
        ("solid.extrude", "dialog:row:ui.extrude_extent_type_2", TO_OBJECT2, |d| {
            if let Kind::Extrude { direction, .. } = &mut d.kind {
                *direction = TWO_SIDES;
            }
            set_object(&mut d.inputs, &mut d.active, TO_OBJECT2, true);
        }),
        ("solid.extrude", "dialog:row:Start", FROM_OBJECT, |d| set_object(&mut d.inputs, &mut d.active, FROM_OBJECT, true)),
        ("solid.extrude", "dialog:row:Operation", super::targets::TARGETS, |d| {
            if let Kind::Extrude { operation, auto_op, .. } = &mut d.kind {
                (*operation, *auto_op) = (1, false);
            }
        }),
        ("solid.hole", "dialog:row:Extents", TO_OBJECT, to_object),
        ("solid.revolve", "dialog:row:Type", TO_OBJECT, to_object),
        ("solid.revolve", "dialog:row:Operation", super::targets::TARGETS, join),
        ("solid.pipe", "dialog:row:Operation", super::targets::TARGETS, join),
        ("surface.extend", "dialog:row:Extent Type", TO_OBJECT, |d| {
            if let Kind::Surface(Surf::Extend { to_object, .. }) = &mut d.kind {
                *to_object = true;
            }
        }),
        ("surface.extrude", "dialog:row:Extent Type", TO_OBJECT, |d| {
            if let Kind::Surface(Surf::Extrude { to_object, .. }) = &mut d.kind {
                *to_object = true;
            }
        }),
        ("surface.extrude", "dialog:row:Start", FROM_OBJECT, |d| set_object(&mut d.inputs, &mut d.active, FROM_OBJECT, true)),
        ("construct.plane.at_angle", "dialog:plane_axis_relation", "Pivot", |d| {
            if let Kind::AnglePlane { direction_only, through_axis, .. } = &mut d.kind {
                (*direction_only, *through_axis) = (true, false);
            }
        }),
        ("solid.combine", "dialog:row:ui.combine_offset_which", COMBINE_OFFSET_FACES, |d| {
            if let Kind::Combine { operation, picked_faces, .. } = &mut d.kind {
                (*operation, *picked_faces) = (2, true);
            }
        }),
        ("solid.thread", "dialog:row:Extent", "Up to", |d| {
            if let Kind::Thread { options, .. } = &mut d.kind {
                options.extent = 2;
            }
        }),
        ("solid.thread", "dialog:row:Offset", "Start side (optional)", |d| {
            if let Kind::Thread { options, .. } = &mut d.kind {
                options.extent = 2;
            }
        }),
        ("solid.cell_grid", "dialog:row:Shape", "ui.cell_grid.cell_sketch", |d| {
            if let Kind::CellGrid(c) = &mut d.kind {
                c.shape = 5;
            }
        }),
        ("solid.pattern.rectangular", "dialog:row:ui.pattern_distance_type", "ui.pattern_reference_1", |d| set_pattern_reference(d, 0, true)),
        ("solid.sweep", "dialog:row:Orientation", crate::dialogs_sweep::PATH_FACES, square_to_faces),
        ("surface.sweep", "dialog:row:Orientation", crate::dialogs_sweep::PATH_FACES, square_to_faces),
    ];
    for (command, control, pick, set) in cases {
        let mut h = fixture();
        let mut d = representative(&h, command);
        set(&mut d);
        draw_form(&mut h, &mut d, command);
        assert_eq!(scenario::count_of("dialog:unplaced_picks"), Some(0.0), "{command}: a pick box no control drew");
        let control_rect = scenario::rect_of(control).unwrap_or_else(|| panic!("{command}: {control} not drawn"));
        let row = scenario::rect_of(&format!("dialog:row:{pick}")).unwrap_or_else(|| panic!("{command}: {pick} not drawn"));
        let gap = row.top() - control_rect.bottom();
        assert!(gap >= -0.5 && gap < Tokens::get().control_height, "{command}: {pick} {row:?} right under {control} {control_rect:?}");
    }
    // Joint Origin's Mode chooses all its picks: it stands above them.
    let mut h = fixture();
    let mut d = representative(&h, "joint.origin");
    draw_form(&mut h, &mut d, "joint.origin");
    let mode = scenario::rect_of(&format!("dialog:row:{}", tr!("joint_origin.mode"))).unwrap();
    let first = scenario::rect_of(&format!("dialog:row:{}", d.inputs[0].label)).unwrap();
    assert!(mode.bottom() <= first.top() + 0.5, "Mode {mode:?} above {first:?}");
}

/// A pick box that no longer shows (Cell Grid's cell sketch once the shape is not Sketch) stops
/// being the active pick, so the next click in the view goes to a box the user can see.
#[test]
fn a_pick_box_that_stops_showing_hands_the_next_pick_on() {
    let mut h = fixture();
    let mut d = representative(&h, "solid.cell_grid");
    let cell = d.inputs.iter().position(|input| input.label == "ui.cell_grid.cell_sketch").unwrap();
    if let Kind::CellGrid(c) = &mut d.kind {
        c.shape = 5;
    }
    d.active = cell;
    draw_form(&mut h, &mut d, "solid.cell_grid");
    assert_eq!(d.active, cell, "the cell sketch shows with the Sketch shape and keeps the next pick");
    if let Kind::CellGrid(c) = &mut d.kind {
        c.shape = 0;
    }
    draw_form(&mut h, &mut d, "solid.cell_grid");
    assert_ne!(d.active, cell, "a hidden cell sketch box takes no pick");
    assert!(scenario::rect_of("dialog:field:ui.cell_grid.cell_sketch").is_none());
}

fn check_form_with(command: &str, labels: &[&str], absent: &[&str], set: impl FnOnce(&mut Dialog)) {
    let mut h = fixture();
    let mut d = representative(&h, command);
    set(&mut d);
    assert_eq!(super::command(&d.kind), Some(command));
    let spec = solidcraft_engine::find_command(command).unwrap();
    assert!(!spec.icon.is_empty());
    let expected = apply_commands(&h.app, &d).unwrap_or_else(|e| panic!("{command}: representative parameters: {e}"));
    // Rendering must never discard an optional/default value or add a new parameter.
    draw_form(&mut h, &mut d, command);
    assert_eq!(scenario::count_of("dialog:unplaced_picks"), Some(0.0), "{command}: a pick box no control drew");
    let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
    for (i, input) in d.inputs.iter().enumerate() {
        // Cell Grid's cell profile shows with the Sketch shape only.
        if matches!(&d.kind, Kind::CellGrid(c) if !crate::dialogs_cell_grid::shown_picks(c).contains(&i)) {
            assert!(scenario::rect_of(&format!("dialog:field:{}", input.label)).is_none(), "{command}: hidden selection field {}", input.label);
            continue;
        }
        assert!(scenario::rect_of(&format!("dialog:field:{}", input.label)).is_some(), "{command}: selection field {}", input.label);
        assert!(
            nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(solidcraft_ui_text::tr_label(input.label))),
            "{command}: picker {} is a button",
            input.label
        );
    }
    for label in labels {
        if let Some(role) = control_role(command, label) {
            if *label == "Animate" || *label == "Radius" && command == "joint.rack_pinion" {
                let control = scenario::rect_of(&format!("dialog:control:{label}")).unwrap();
                assert!(
                    nodes.iter().any(|(_, n)| n.role() == role
                        && n.bounds().is_some_and(|b| control.contains(egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)))),
                    "{command}: {label} uses {role:?}"
                );
                continue;
            }
            assert!(nodes.iter().any(|(_, n)| n.role() == role && n.label() == Some(tr(label))), "{command}: {label} uses {role:?}");
        }
    }
    let checks: &[&str] = match command {
        "solid.shell" => &["Tangent Chain"],
        "solid.rib" | "solid.web" | "solid.align" | "sheet.flange" | "sheet.hem" | "sheet.fold" | "sheet.jog" | "joint.create" => &["Flip"],
        "inspect.section" => &["Hatch lines", "Show Planes", "Face the View"],
        "solid.move" => &["Create Copy"],
        "solid.combine" => &["Keep Tools", "New Component"],
        "sheet.convert" => &["Keep Original Body"],
        "solid.thread" => &["Modeled", "Automatic size"],
        "solid.boundary_fill" => &["Remove Tools"],
        "surface.offset" | "construct.point.along_path" | "construct.plane.along_path" => &["Tangent chain"],
        "surface.fair" => &["Keep edges"],
        "surface.trim" => &["Extend to meet", "Stitch the kept pieces"],
        "surface.fillet" | "surface.chamfer" => &["Extend to meet"],
        "surface.ruled" => &["Flip"],
        "surface.untrim" => &["Restore outer boundary", "In place (surfaces)"],
        "surface.stitch" => &["Keep as surface", "Open edges are intended"],
        "component.create" => &["Activate"],
        "joint.gear" => &["Reverse", "Internal gear"],
        "joint.rack_pinion" | "joint.screw" => &["Reverse"],
        "joint.cam" => &["Other side"],
        "frame.member" => &["All Lines", "Mirror"],
        "solid.pattern.path" => &["Flip direction"],
        _ => &[],
    };
    if command == "construct.plane.at_angle" {
        assert!(scenario::handle_at("dialog:plane_axis_relation").is_some(), "the plane axis relationship is a single choice");
    }
    for label in checks {
        assert!(nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::CheckBox && n.label() == Some(*label)), "{command}: option {label}");
    }
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(1.0), "{command}");
    assert_eq!(apply_commands(&h.app, &d).unwrap(), expected, "{command}: drawing is lossless");
    let mut label_width: Option<f32> = None;
    // Cell Grid's cell profile has a row only with the Sketch shape.
    let shown = |i: usize| !matches!(&d.kind, Kind::CellGrid(c) if !crate::dialogs_cell_grid::shown_picks(c).contains(&i));
    let rows = d.inputs.iter().enumerate().filter(|(i, _)| shown(*i)).map(|(_, i)| i.label);
    for label in rows.chain(labels.iter().copied()) {
        let row = scenario::rect_of(&format!("dialog:row:{label}")).unwrap_or_else(|| panic!("{command}: missing dense row {label}"));
        let control = scenario::rect_of(&format!("dialog:control:{label}")).unwrap_or_else(|| panic!("{command}: missing control {label}"));
        assert_eq!(row.height(), Tokens::get().control_height, "{command}: {label}");
        if scenario::rect_of(&format!("dialog:checkbox:{label}")) == Some(row) {
            assert_eq!(control, row, "{command}: the whole {label} checkbox row is interactive");
            assert!(
                nodes
                    .iter()
                    .any(|(_, node)| node.role() == egui::accesskit::Role::CheckBox && node.label() == Some(solidcraft_ui_text::tr_label(label)))
            );
            continue;
        }
        let label_rect = scenario::rect_of(&format!("dialog:label:{label}")).unwrap_or_else(|| panic!("{command}: missing label {label}"));
        // The label column is the design's width, widened to the longest label, equally for every row.
        let t = Tokens::get();
        assert!(label_rect.width() >= t.form_label_width && label_rect.width() <= t.form_label_width * 1.6, "{command}: {label}");
        if let Some(first) = label_width {
            assert_eq!(label_rect.width(), first, "{command}: {label} lines up with the other rows");
        }
        label_width = Some(label_rect.width());
        assert!(row.contains_rect(control), "{command}: {label}");
        assert!(scenario::handle_at(&format!("dialog:{label}")).is_some() || scenario::rect_of(&format!("dialog:control:{label}")).is_some());
    }
    for label in absent {
        assert!(scenario::rect_of(&format!("dialog:row:{label}")).is_none(), "{command}: {label} is not drawn");
    }
    assert!(scenario::rect_of("dialog:footer").is_some());
    assert!(scenario::handle_at("dialog:ok").is_some());
    assert!(scenario::handle_at("dialog:cancel").is_some());
    let mut out = h.ctx.run_ui(egui::RawInput::default(), |ui| {
        ui_kit::scope(ui, |ui| {
            assert_eq!(ui_kit::footer(ui, "OK", "Cancel", false, ui_kit::Footer::default()), ui_kit::Action::None);
        });
    });
    out.textures_delta.clear();
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0), "{command}");
}

fn control_role(command: &str, label: &str) -> Option<egui::accesskit::Role> {
    use egui::accesskit::Role;
    Some(match label {
        "Type" if matches!(command, "sheet.flange" | "sheet.hem" | "solid.revolve" | "solid.emboss" | "solid.scale") => return None,
        "Direction" | "pattern.start_point" => return None, // segmented buttons, labelled by each choice
        "ui.pattern_distance_type" if command == "solid.pattern.path" => return None, // Spacing | Extent
        "Target" if command == "mesh.reduce" => return None, // segmented target modes
        "ui.fair_strength" | "ui.fair_iterations" => return None,
        "Size" if matches!(command, "solid.cylinder" | "solid.sphere" | "solid.cone") => return None, // Diameter | Radius
        "Continuity" | "Start continuity" | "End continuity" | "Corners" | "Cells" | "Profile" => return None,
        "Operation" if command == "solid.mirror" => return None,
        "Operation" | "Type" | "Orientation" | "Move Type" | "Object Type" | "Rule" | "Rim Edge" | "Catch Direction" | "Shape" | "Holes" | "Size"
        | "Bend Line Position" | "From Snap" | "To Snap" | "Joint" | "Joint 1" | "Joint 2" | "Gear 1" | "Gear 2" | "Pinion" | "Rack" | "Screw"
        | "Nut" | "Cam" | "Follower" | "Anchor" | "Bolt Pattern" => Role::ComboBox,
        "Inset By" | "Extent Type" => Role::ComboBox,
        "ui.sheet_jog.measure" => Role::ComboBox,
        "Thickness Placement" if command == "frame.gusset" => return None, // icon buttons, checked by the gusset interaction test
        "Edges" | "Reach By" | "Sides" | "Hole Lines" | "Fixing" if command == "frame.joint_plate" => Role::ComboBox,
        "ui.start" | "ui.end" if matches!(command, "solid.rib" | "solid.web") => Role::ComboBox,
        "Outline" => Role::ComboBox,
        "Style" if command == "solid.dogbone" => Role::ComboBox,
        "ui.living_hinge.bend_axis" | "ui.living_hinge.clip" => Role::ComboBox,
        "ui.rib_thickness_side" => Role::ComboBox,
        "Radius" if command == "joint.rack_pinion" => Role::Label,
        "thread.series" | "Hand" | "thread.interleaved_grooves" | "Extent" | "Chamfer" | "End" if command == "solid.thread" => Role::ComboBox,
        "Automatic size" | "Reverse" | "Other side" | "All Lines" | "Mirror" => Role::CheckBox,
        "Flip alternate cells" if command == "solid.cell_grid" => Role::CheckBox,
        "Edge Offset" if command == "frame.end_cap" => Role::CheckBox,
        "Through all" if command == "solid.cell_grid" => Role::CheckBox,
        "Mode" | "Clip" | "Keep-out clip" | "Dot grid" if command == "solid.cell_grid" => Role::ComboBox,
        "Animate" => Role::Button,
        "Ratio" if command.starts_with("joint.") && command != "joint.motion_link" => return None,
        "Method" if command == "mesh.convert" => Role::ComboBox,
        "Chamfer Type" | "ui.trim" | "ui.surface_chamfer_reference" if matches!(command, "surface.fillet" | "surface.chamfer") => Role::ComboBox,
        _ => Role::TextInput,
    })
}

macro_rules! form_case {
    ($name:ident, $command:literal, [$($label:literal),*]) => {
        #[test] fn $name() { check_form($command, &[$($label),*]); }
    };
}
form_case!(revolve, "solid.revolve", ["Angle", "Direction", "Type"]);
form_case!(shell, "solid.shell", ["Thickness", "Direction"]);
form_case!(draft, "solid.draft", ["Angle"]);
form_case!(dogbone, "solid.dogbone", ["Bit diameter", "Style", "Largest angle"]);
form_case!(
    living_hinge,
    "solid.living_hinge",
    [
        "ui.living_hinge.bend_axis",
        "ui.living_hinge.slot_length",
        "ui.living_hinge.bridge",
        "ui.living_hinge.row_spacing",
        "ui.living_hinge.slot_width",
        "ui.living_hinge.clip",
        "ui.living_hinge.margin"
    ]
);

/// A remembered Living Hinge brings its sizes back; the Plate pre-fill and the Bend axis preset
/// belonged to that dialog's area, so the next dialog does both again for its own.
#[test]
fn living_hinge_recall_presets_the_plate_and_axis_for_its_own_area() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    let mut hinge = Dialog::for_command(&h.app, "solid.living_hinge").unwrap();
    let Kind::LivingHinge(l) = &mut hinge.kind else { panic!("living hinge") };
    assert!(!l.plate_filled && !l.axis_set, "a new dialog has done neither");
    l.bridge = "7 mm".into();
    (l.plate_filled, l.axis_set) = (true, true);
    remember(&mut h.app, &hinge);
    let recalled = Dialog::for_command(&h.app, "solid.living_hinge").unwrap();
    let Kind::LivingHinge(l) = &recalled.kind else { panic!("living hinge") };
    assert_eq!(l.bridge, "7 mm", "the sizes come back");
    assert!(!l.plate_filled && !l.axis_set, "{l:?}");
}

/// Clearing the Anchor of an edited Living Hinge drops the stored anchor: the command no longer
/// carries it. Untouched, the edit keeps it.
#[test]
fn living_hinge_cleared_anchor_drops_the_stored_anchor() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 120, "width": 80, "height": 3, "body_name": "Wall"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 3, "name": "HingeArea"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [80, 80]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let feature = h
        .app
        .run(
            "solid.living_hinge",
            json!({"sketch": "HingeArea", "slot_length": "20 mm", "bridge": "3 mm", "row_spacing": "1.5 mm", "targets": ["Wall"],
                "anchor": [60, 40, 3], "name": "Hinge"}),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let mut d = for_feature(&h.app, feature, None).unwrap();
    let args = |app: &SolveApp, d: &Dialog| {
        let Kind::LivingHinge(l) = &d.kind else { panic!("living hinge") };
        crate::dialogs_living_hinge::commands(app, l, &d.inputs, &d.extra).unwrap()[0].1.clone()
    };
    assert!(args(&h.app, &d).get("anchor").is_some(), "untouched: the stored anchor stays");
    crate::dialogs::clear_input(&mut d, 2);
    assert!(args(&h.app, &d).get("anchor").is_none(), "{:?}", d.extra);
}
form_case!(mirror, "solid.mirror", ["Operation"]);
form_case!(end_cap, "frame.end_cap", ["Thickness", "Direction", "Edge Offset", "Corner Chamfer"]);
form_case!(gusset, "frame.gusset", ["Outline", "First Leg", "Second Leg", "Thickness", "Corner Relief", "Joint Offset", "Thickness Placement"]);
form_case!(
    joint_plate,
    "frame.joint_plate",
    [
        "Edges",
        "Reach By",
        "Reach",
        "Thickness",
        "Sides",
        "Corner Cut-back",
        "Edge Set-back",
        "Hole Lines",
        "Plate hole diameter",
        "Member hole diameter",
        "Edge Distance",
        "Pitch",
        "End Clearance"
    ]
);

/// The Motion Study's and Motion Trace's hints read in the user's language: the dialogs drew them
/// as they got them, in English.
#[test]
fn motion_dialog_hints_are_translated() {
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            _ => {}
        }
    }
    let mut h = fixture();
    h.app.preferences.language = "ja".into();
    let _japanese = solidcraft_ui_text::scope("ja");
    for (command, english) in [("motion.study", "add a key for a joint first"), ("motion.trace", "select a point on a component")] {
        let mut d = Dialog::for_command(&h.app, command).unwrap();
        let mut painted = Vec::new();
        for _ in 0..2 {
            let mut out = h.ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 1600.0))), ..Default::default() },
                |ui| {
                    ui.set_width(264.0);
                    ui_kit::scope(ui, |ui| {
                        rows(&mut h.app, &h.ctx, &mut d, ui);
                    });
                },
            );
            out.textures_delta.clear();
            painted.clear();
            out.shapes.iter().for_each(|shape| texts(&shape.shape, &mut painted));
        }
        assert!(!painted.iter().any(|p| p == english), "{command} paints {english:?} in Japanese");
        assert!(painted.iter().any(|p| p == solidcraft_ui_text::tr_label(english)), "{command} paints {painted:?}");
    }
}

fn mirror_preselection() -> (Harness, Vec<Sel>) {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Sketch1"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[2,2],"p1":[6,6]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Sketch1","distance":5})).unwrap();
    let id = h.app.session.doc.features.iter().find(|f| f.name == "Extrude1").unwrap().id;
    let picked = vec![Sel::Feature { id }];
    h.app.session.selection = picked.clone();
    h.app.start("solid.mirror");
    h.frames(4);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked);
    (h, picked)
}

fn mirror_object_type(h: &mut Harness, choice: &str) {
    h.step(&json!({"click":{"handle":"dialog:Object Type"}})).unwrap();
    h.step(&json!({"click":{"handle":format!("dialog:Object Type:{choice}")}})).unwrap();
}

#[test]
fn mirror_object_type_switch_back_restores_preselected_feature() {
    let (mut h, picked) = mirror_preselection();
    mirror_object_type(&mut h, "Bodies");
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    mirror_object_type(&mut h, "Features");
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[0].items, picked);
    d.inputs[1].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["features"], json!(["Extrude1"]));
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 2);
}

/// The last cut crossed two bodies. Only one has a draft, and the spare is hidden.
/// The shortcut must repeat both steps on the picked plate alone, using the midplane.
#[test]
fn mirror_cut_keeps_the_draft_plane_and_picked_body() {
    let mut h = Harness::new();
    for body in ["Plate", "Spare"] {
        h.app.run("solid.box", json!({"length":100,"width":40,"height":10,"corner":[-50,-20,0],"body_name":body})).unwrap();
    }
    h.app.run("solid.box", json!({"operation":"cut","length":12,"width":22,"height":14,"corner":[-52,-2,-2],"name":"Notch"})).unwrap();
    h.app.run("solid.draft", json!({"body":"Plate","faces":[[-45,-2,5]],"angle":20,"neutral":"XY","name":"Side draft"})).unwrap();
    let plane = h.app.run("construct.plane.offset", json!({"base":"YZ","offset":0,"name":"Mid"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("browser.visibility", json!({"items":["Spare"],"visible":false})).unwrap();
    let before = h.app.session.model.state();
    let plate = Sel::Body { name: "Plate".into() };
    h.app.session.selection = vec![plate.clone(), Sel::Feature { id: plane }];
    h.app.start("solid.mirror");
    h.frames_after_preview(8);
    let commands = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1;
    assert_eq!(commands(&h)["combine"], true);
    h.step(&json!({"click":{"handle":"dialog:action:mirror_cut"}})).unwrap();
    h.frames_after_preview(5);
    let params = commands(&h);
    assert_eq!(params["plane"], plane.to_string());
    assert_eq!(params["features"], json!(["Notch", "Side draft"]));
    assert_eq!(params["participants"], json!(["Plate"]));
    assert!(params.get("bodies").is_none() && params.get("combine").is_none());
    let draft = h.app.dialog.as_mut().unwrap().inputs[0].items.pop().unwrap();
    assert_eq!(commands(&h)["participants"], json!(["Plate"]), "dropping the draft must not cut the hidden spare");
    let extra = Sel::Feature { id: h.app.session.doc.features[0].id };
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(extra);
    assert_eq!(commands(&h)["participants"], json!(["Plate"]), "adding a feature must not widen the cut either");
    let picks = &mut h.app.dialog.as_mut().unwrap().inputs[0].items;
    let notch = picks.remove(0);
    assert!(commands(&h).get("participants").is_none(), "an unrelated selection has its own scope");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![notch, draft];
    mirror_object_type(&mut h, "Bodies");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [plate]);
    assert!(commands(&h).get("participants").is_none());
    mirror_object_type(&mut h, "Features");
    h.frames_after_preview(5);
    assert_eq!(commands(&h), params);
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.step(&json!({"until":{"dialog":null,"features":6}})).unwrap();
    let after = h.app.session.model.state();
    assert_eq!(after.bodies.len(), 2);
    assert!(before.body("Spare").unwrap().body.same(&after.body("Spare").unwrap().body));
    let solid = &after.body("Plate").unwrap().body;
    for x in [-45.0, 45.0] {
        assert_eq!(solid.classify_point(Vec3::new(x, 10.0, 5.0)).unwrap(), solidcraft_engine::kernel::PointClass::Outside);
        // The drafted wall recedes between these two heights on both sides.
        assert_eq!(solid.classify_point(Vec3::new(x, -3.0, 2.0)).unwrap(), solidcraft_engine::kernel::PointClass::Inside);
        assert_eq!(solid.classify_point(Vec3::new(x, -3.0, 8.0)).unwrap(), solidcraft_engine::kernel::PointClass::Outside);
    }
}

/// Moving the plate puts its preview through the assembly scene. Only a current Join
/// through the plate offers the slot, and the result stays in the moved occurrence.
#[test]
fn mirror_cut_follows_the_plane_on_a_moved_plate() {
    use solidcraft_engine::kernel::PointClass;
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name":"Carrier","grounded":false})).unwrap();
    h.app.run("solid.box", json!({"length":80,"width":10,"height":5,"corner":[-40,20,0],"body_name":"Spare"})).unwrap();
    h.app.run("solid.box", json!({"length":80,"width":20,"height":5,"corner":[-40,-10,0],"body_name":"Plate"})).unwrap();
    h.app.run("solid.box", json!({"length":8,"width":6,"height":7,"corner":[-28,-3,-1],"operation":"cut","name":"Slot"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":part["occurrence"],"translate":[5,30,0]})).unwrap();
    h.app.run("component.activate", json!({"component":part["component"],"occurrence":part["occurrence"]})).unwrap();
    let middle = Sel::Plane { name: "YZ".into(), feature: None };
    let plate = Sel::Body { name: "Plate".into() };
    h.app.session.selection = vec![plate.clone(), middle.clone()];
    h.app.start("solid.mirror");
    h.frames_after_preview(8);
    let button = json!({"handle":"dialog:action:mirror_cut"});
    assert!(h.at(&button).is_ok());
    let commands = |h: &Harness| preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let join = commands(&h);
    let revision = h.app.session.revision;
    assert!(h.app.preview.evaluated_for(&join, revision + 1).is_none());
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Spare".into() }];
    assert!(h.app.preview.evaluated_for(&commands(&h), revision).is_none());
    h.frames_after_preview(8);
    assert!(h.at(&button).is_err(), "the slot belongs to Plate");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![plate];
    h.frames_after_preview(8);
    assert!(h.at(&button).is_ok());
    let side = face_sel(&h.app.session, Vec3::new(45.0, 30.0, 2.5)).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![side];
    assert!(h.app.preview.evaluated_for(&commands(&h), revision).is_none(), "the previous plane no longer matches");
    h.frames_after_preview(8);
    assert_eq!(commands(&h)[0].1["combine"], true, "touching sets Join");
    assert!(h.at(&button).is_err(), "touching cannot fill the slot");
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![middle];
    h.frames_after_preview(8);
    h.step(&json!({"click":{"handle":"dialog:Operation:New Body"}})).unwrap();
    h.frames_after_preview(5);
    assert!(h.at(&button).is_err());
    h.step(&json!({"click":{"handle":"dialog:Operation:Join"}})).unwrap();
    h.frames_after_preview(5);
    h.step(&json!({"click":button})).unwrap();
    h.frames_after_preview(5);
    let params = &commands(&h)[0].1;
    assert_eq!(params["plane"], join[0].1["plane"]);
    assert_eq!(params["features"], json!(["Slot"]));
    assert_eq!(params["participants"], json!(["Plate"]));
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.step(&json!({"until":{"dialog":null}})).unwrap();
    let world = h.app.session.world_state().unwrap();
    let plate = &world.body("Plate").unwrap().body;
    let at = |x| plate.classify_point(Vec3::new(x, 30.0, 2.5)).unwrap();
    assert_eq!(at(0.0), PointClass::Inside);
    // The slot moved from x = -24 to -19. Its copy is at +19 about world YZ.
    assert_eq!(at(-19.0), PointClass::Outside);
    assert_eq!(at(19.0), PointClass::Outside);
    assert_eq!(at(29.0), PointClass::Inside, "the component's own YZ would put the slot here");
}

/// A construction plane picked for Mirror goes to the command by its feature id, and the mirror
/// keeps that plane (#28984).
#[test]
fn mirror_sends_a_picked_construction_plane_by_its_id() {
    let (mut h, _) = mirror_preselection();
    let mid = h.app.session.execute("construct.plane.offset", &json!({"base":"YZ","offset":10,"name":"Mid"})).unwrap()["feature"].as_u64().unwrap();
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Plane { name: "Mid".into(), feature: Some(mid) }];
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["plane"], json!(mid.to_string()));
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    let mirror = h.app.session.doc.features.last().unwrap();
    let kept = serde_json::to_string(mirror).unwrap();
    assert!(kept.contains(&format!("\"plane\":{{\"type\":\"construction\",\"feature\":{mid}}}")), "{kept}");
}

#[test]
fn mirror_timeline_click_keeps_picked_feature() {
    for dock in ["bottom", "left", "under_browser"] {
        mirror_history_click_keeps_picked_feature(dock);
    }
}

fn mirror_history_click_keeps_picked_feature(dock: &str) {
    let (mut h, picked) = mirror_preselection();
    h.app.run("view.history_layout", json!({"dock": dock})).unwrap();
    h.frames(4);
    // Mirror moves on to the plane; the objects input takes timeline clicks once it is active.
    h.step(&json!({"click":{"handle":"dialog:Features"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0);
    h.step(&json!({"click":{"handle":"timeline:Extrude1"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked);
    // Wait out the double-click time: a double click opens the feature to edit.
    h.frames(30);
    h.step(&json!({"click":{"handle":"timeline:Extrude1"},"ctrl":true})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Mirror));
    assert!(d.inputs[0].items.is_empty());
}

#[test]
fn rectangular_pattern_takes_features_from_every_history_layout() {
    for dock in ["bottom", "left", "under_browser"] {
        let mut h = Harness::new();
        h.app.run("view.history_layout", json!({"dock": dock})).unwrap();
        h.app.run("solid.box", json!({"length": 80, "width": 60, "height": 20})).unwrap();
        h.app.run("solid.cylinder", json!({"base": [20, 20, 20], "radius": 5, "height": 10, "operation": "join"})).unwrap();
        let id = h.app.session.doc.find_feature("Cylinder1").unwrap().id;
        h.app.run("select.clear", json!({})).unwrap();
        h.app.start("solid.pattern.rectangular");
        h.frames(4);
        mirror_object_type(&mut h, "Features");
        h.step(&json!({"click": {"handle": "timeline:Cylinder1"}})).unwrap();

        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, vec![Sel::Feature { id }], "{dock}: the dialog receives the History feature");
        assert_eq!(d.active, 0, "{dock}: Features stays active so more features can be picked");
        assert!(h.app.session.selection.is_empty(), "{dock}: a dialog pick does not replace the ordinary selection");
        h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands[0].1["features"], json!(["Cylinder1"]), "{dock}: the command receives the chosen feature");
    }
}

/// #32080: Object Type Faces in Rectangular Pattern sends the picked faces and their body, Path
/// offers no Faces, and Edit Feature shows the picks again.
#[test]
fn a_rectangular_pattern_takes_picked_faces_and_edits_them() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 120, "width": 120, "height": 10, "center": [0, 0, 5], "body_name": "Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [40, 0, 6], "radius": 3, "height": 4, "operation": "cut"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("solid.pattern.rectangular");
    h.frames(4);
    mirror_object_type(&mut h, "Faces");
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[0].label, "Faces");
    assert!(d.pattern_reference_input(0).is_none());
    let wall = crate::dialogs::face_sel(&h.app.session, Vec3::new(43.0, 0.0, 8.0)).unwrap();
    d.inputs[0].items = vec![wall];
    d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["body"], json!("Plate"), "{commands:?}");
    assert_eq!(commands[0].1["faces"].as_array().map(Vec::len), Some(1), "{commands:?}");
    assert!(commands[0].1.get("bodies").is_none(), "{commands:?}");
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.dialog = None;
    h.app.edit_feature(id);
    h.frames(4);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.pattern_uses_faces());
    assert_eq!(d.inputs[0].items.len(), 1, "{:?}", d.inputs[0].items);
    let commands = apply_commands(&h.app, d).unwrap();
    assert_eq!(commands.last().and_then(|(_, p)| p["params"]["faces"].as_array()).map(Vec::len), Some(1), "{commands:?}");
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }

    h.app.dialog = None;
    h.app.start("solid.pattern.rectangular");
    h.frames(4);
    mirror_object_type(&mut h, "Faces");
    h.step(&json!({"click": {"handle": "dialog:Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Type:Path"}})).unwrap();
    h.frames(4);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].label, "Objects", "a path pattern copies no faces");
}

/// #13170: with the History in the Browser, a click on one of its feature rows goes to the open
/// Pattern or Mirror dialog like a click in the bottom or left History.
#[test]
fn a_dialog_takes_features_from_the_browser_history_rows() {
    let mut h = Harness::new();
    h.app.preferences.history_in_browser = true;
    h.app.run("solid.box", json!({"length": 80, "width": 60, "height": 20})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [20, 20, 20], "radius": 5, "height": 10, "operation": "join"})).unwrap();
    let id = h.app.session.doc.find_feature("Cylinder1").unwrap().id;
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("solid.pattern.rectangular");
    h.frames(4);
    mirror_object_type(&mut h, "Features");
    h.frames(3);
    h.step(&json!({"click": {"handle": format!("row:browser-feature:c0:{id}")}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Feature { id }], "the dialog receives the Browser History feature");
    assert!(h.app.session.selection.is_empty(), "a dialog pick does not replace the ordinary selection");
}

form_case!(loft, "solid.loft", ["Operation", "Start continuity", "End continuity"]);
form_case!(sweep, "solid.sweep", ["Orientation"]);
form_case!(offset_plane, "construct.plane.offset", ["Distance"]);
form_case!(midplane, "construct.plane.midplane", []);
form_case!(mesh_convert, "mesh.convert", ["Method", "Tolerance"]);
form_case!(mesh_reduce, "mesh.reduce", ["Target", "Retained percentage"]);

#[test]
fn mesh_reduce_builds_exactly_one_valid_target() {
    let h = Harness::new();
    let mut d = Dialog::for_command(&h.app, "mesh.reduce").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Mesh".into() }];
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1, json!({"body":"Mesh","percentage":50.0}));
    if let Kind::MeshReduce { percentage, .. } = &mut d.kind {
        *percentage = "12,5".into();
    }
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1, json!({"body":"Mesh","percentage":12.5}), "a decimal comma");
    if let Kind::MeshReduce { mode, count, percentage, .. } = &mut d.kind {
        *percentage = "100".into();
        *count = "42".into();
        assert_eq!(*mode, 0);
    }
    assert!(apply_commands(&h.app, &d).is_err());
    if let Kind::MeshReduce { mode, .. } = &mut d.kind {
        *mode = 1;
    }
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1, json!({"body":"Mesh","triangle_count":42}));
    // Replace source mesh is sent only when ticked.
    if let Kind::MeshReduce { replace_source, .. } = &mut d.kind {
        *replace_source = true;
    }
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1, json!({"body":"Mesh","triangle_count":42,"replace_source":true}));
    if let Kind::MeshReduce { count, .. } = &mut d.kind {
        *count = "0".into();
    }
    assert!(apply_commands(&h.app, &d).is_err());
}

/// Convert Mesh's Replace source mesh starts ticked, the command's default, and is sent only
/// when unticked.
#[test]
fn mesh_convert_sends_replace_source_only_when_unticked() {
    let h = Harness::new();
    let mut d = Dialog::for_command(&h.app, "mesh.convert").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Mesh".into() }];
    assert!(apply_commands(&h.app, &d).unwrap()[0].1.get("replace_source").is_none());
    if let Kind::MeshConvert { replace_source, .. } = &mut d.kind {
        assert!(*replace_source);
        *replace_source = false;
    }
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["replace_source"], json!(false));
}

form_case!(axis_two_planes, "construct.axis.two_planes", []);
form_case!(point_along_path, "construct.point.along_path", ["Position (0 to 1)"]);
form_case!(angle_plane, "construct.plane.at_angle", ["Angle"]);
form_case!(path_plane, "construct.plane.along_path", ["Position (0 to 1)", "Distance"]);
form_case!(split, "solid.split_body", []);
form_case!(scale, "solid.scale", ["Type", "Scale factor"]);

/// Scale per axis (#10782): the dialog's X, Y and Z rows build `factors`; a Scale made with
/// `factors` opens per axis with its three values and keeps them on OK, and switching it back to
/// Uniform scales the same in every direction again.
#[test]
fn scale_takes_a_factor_per_axis() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
    let body = h.app.session.model.state().bodies[0].name.clone();
    let mut d = Dialog::for_command(&h.app, "solid.scale").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: body.clone() }];
    let Kind::Scale { factor_x, by, factor_y, factor_z, .. } = &mut d.kind else { panic!("not the Scale dialog") };
    assert_eq!(*by, 0, "Scale opens uniform");
    *by = SCALE_PER_AXIS;
    (*factor_x, *factor_y, *factor_z) = ("2".into(), "1".into(), "0.5".into());
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        assert!(params.get("factor").is_none(), "{params}");
        h.app.run(&command, params).unwrap();
    }
    let scale = h.app.session.doc.features.last().unwrap().id;
    let kind = |h: &Harness| serde_json::to_value(&h.app.session.doc.feature(scale).unwrap().kind).unwrap();
    assert_eq!(kind(&h)["factors"], json!(["2", "1", "0.5"]));
    let size = |h: &Harness| h.app.session.model.state().bodies[0].mesh().bounds().size();
    assert!((size(&h) - Vec3::new(20.0, 10.0, 5.0)).len() < 1e-6, "{:?}", size(&h));
    let mut d = crate::dialogs::for_feature(&h.app, scale, None).unwrap();
    assert!(
        matches!(&d.kind, Kind::Scale { factor_x, by: SCALE_PER_AXIS, factor_y, factor_z, .. } if [factor_x, factor_y, factor_z] == ["2", "1", "0.5"]),
        "{:?}",
        d.kind
    );
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    assert_eq!(kind(&h)["factors"], json!(["2", "1", "0.5"]), "OK keeps the three factors");
    if let Kind::Scale { by, factor, .. } = &mut d.kind {
        (*by, *factor) = (0, "3".into());
    }
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    assert!(kind(&h).get("factors").is_none(), "{}", kind(&h));
    assert!((size(&h) - Vec3::new(30.0, 30.0, 30.0)).len() < 1e-6, "{:?}", size(&h));
}

/// Scale To size (#41676): the X, Y and Z rows open at the size of the picked box, 40 x 20 x 10,
/// and picking another adds it to every size nobody typed. The size typed is reached, the others
/// stay exactly; reopened, the Scale shows what was typed beside the size from before it, so OK
/// again changes nothing.
#[test]
fn scale_to_size_starts_at_the_picked_bodies_size_and_reopens_as_typed() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "B"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 5, "corner": [60, 0, 0], "body_name": "C"})).unwrap();
    let sizes = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Scale { by: SCALE_TO_SIZE, size, .. }) => size.clone(),
        other => panic!("not Scale to a size: {other:?}"),
    };
    let mut d = Dialog::for_command(&h.app, "solid.scale").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "B".into() }];
    let Kind::Scale { by, .. } = &mut d.kind else { panic!("not the Scale dialog") };
    *by = SCALE_TO_SIZE;
    h.app.dialog = Some(d);
    h.frames(3);
    assert_eq!(sizes(&h), ["40 mm", "20 mm", "10 mm"]);
    if let Some(Kind::Scale { size, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        size[0] = "100".into();
    }
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Body { name: "C".into() });
    h.frames(3);
    assert_eq!(sizes(&h), ["100", "30 mm", "10 mm"], "the typed size stays, the others are those of both");
    h.app.dialog.as_mut().unwrap().inputs[0].items.pop();
    h.frames(3);
    let sent = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(sent[0].1["size"], json!(["100", null, null]), "{sent:?}");
    h.app.dialog = None;
    for (command, params) in sent {
        h.app.run(&command, params).unwrap();
    }
    let size = |h: &Harness| h.app.session.model.state().body("B").unwrap().body.exact_bounds().unwrap().size();
    assert!((size(&h) - Vec3::new(100.0, 20.0, 10.0)).len() < 1e-6, "{:?}", size(&h));
    let scale = h.app.session.doc.features.last().unwrap().id;
    h.app.dialog = crate::dialogs::for_feature(&h.app, scale, None);
    h.frames(3);
    assert_eq!(sizes(&h), ["100 mm", "20 mm", "10 mm"], "reopened");
    let again = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.app.dialog = None;
    for (command, params) in again {
        h.app.run(&command, params).unwrap();
    }
    assert!((size(&h) - Vec3::new(100.0, 20.0, 10.0)).len() < 1e-6, "OK again: {:?}", size(&h));
}

/// A size typed in Scale's To size stays through every pick: 100, typed for a box 40 long, is also the
/// length of the next one picked, and stays when one 60 long follows. The sizes nobody typed follow.
#[test]
fn a_size_typed_for_a_scale_stays_when_a_picked_body_has_it() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, length, y) in [("A", 40, 0), ("B", 100, 40), ("C", 60, 80)] {
        h.app.run("solid.box", json!({"length": length, "width": length / 2, "height": 10, "corner": [0, y, 0], "body_name": name})).unwrap();
    }
    let mut d = Dialog::for_command(&h.app, "solid.scale").unwrap();
    let Kind::Scale { by, .. } = &mut d.kind else { panic!("not the Scale dialog") };
    *by = SCALE_TO_SIZE;
    h.app.dialog = Some(d);
    let mut shown = |name: &str, typed: Option<&str>| {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: name.into() }];
        h.frames(3);
        let Some(Kind::Scale { size, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no Scale") };
        if let Some(typed) = typed {
            size[0] = typed.into();
        }
        size.clone()
    };
    assert_eq!(shown("A", Some("100 mm")), ["100 mm", "20 mm", "10 mm"]);
    assert_eq!(shown("B", None), ["100 mm", "50 mm", "10 mm"]);
    assert_eq!(shown("C", None), ["100 mm", "30 mm", "10 mm"]);
    let sent = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(sent[0].1["size"], json!(["100 mm", null, null]), "{sent:?}");
}

/// The sizes shown follow the design while the window is open: the box grown from 40 to 80 by its
/// parameter shows 80, so 40 typed then is sent and not taken for the size it has.
#[test]
fn scale_to_size_follows_a_change_of_the_body() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "w", "expression": "40 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": "w", "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "B"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.scale").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "B".into() }];
    let Kind::Scale { by, .. } = &mut d.kind else { panic!("not the Scale dialog") };
    *by = SCALE_TO_SIZE;
    h.app.dialog = Some(d);
    h.frames(3);
    h.app.run("parameters.change", json!({"name": "w", "expression": "80 mm"})).unwrap();
    h.frames(3);
    let Some(Kind::Scale { size, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no Scale") };
    assert_eq!(*size, ["80 mm", "20 mm", "10 mm"]);
    size[0] = "40 mm".into();
    h.frames(3);
    let sent = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(sent[0].1["size"], json!(["40 mm", null, null]), "{sent:?}");
}

/// A Scale by the factor (100 mm) / (40 mm) = 2.5 whose box has grown from 40 to 80 opens with that
/// factor, not as the size 100: OK leaves the box at 80 x 2.5 = 200.
#[test]
fn a_scale_by_an_older_factor_opens_with_it_after_the_body_changed() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "w", "expression": "40 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": "w", "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "B"})).unwrap();
    h.app.run("solid.scale", json!({"bodies": ["B"], "factors": ["(100 mm) / (40 mm)", "1", "1"]})).unwrap();
    let scale = h.app.session.doc.features.last().unwrap().id;
    h.app.run("parameters.change", json!({"name": "w", "expression": "80 mm"})).unwrap();
    h.app.dialog = crate::dialogs::for_feature(&h.app, scale, None);
    h.frames(3);
    let sent = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.app.dialog = None;
    for (command, params) in sent {
        h.app.run(&command, params).unwrap();
    }
    let size = h.app.session.model.state().body("B").unwrap().body.exact_bounds().unwrap().size();
    assert!((size - Vec3::new(200.0, 20.0, 10.0)).len() < 1e-6, "{size:?}");
}

/// Scale's base point: with none picked, a new Scale grows the bodies about their centre, not the
/// world origin; a picked vertex is the point that stays put; reopening the Scale keeps its point.
#[test]
fn scale_about_a_base_point_or_the_bodies_centre() {
    // `on_box`: the base point is one of the box's vertices; otherwise it is the design origin,
    // which the viewport hands over as a vertex of no body.
    let scaled = |base: Option<Vec3>, on_box: bool| -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [10, 0, 0]})).unwrap();
        let body = h.app.session.model.state().bodies[0].name.clone();
        let mut d = Dialog::for_command(&h.app, "solid.scale").unwrap();
        d.inputs[0].items = vec![Sel::Body { name: body.clone() }];
        if let Some(point) = base {
            d.inputs[1].items = vec![Sel::Vertex { body: if on_box { body } else { String::new() }, point }];
        }
        let Kind::Scale { factor, .. } = &mut d.kind else { panic!("not the Scale dialog") };
        *factor = "2".into();
        for (command, params) in apply_commands(&h.app, &d).unwrap() {
            h.app.run(&command, params).unwrap();
        }
        let id = h.app.session.doc.features.last().unwrap().id;
        (h, id)
    };
    let bounds = |h: &Harness| h.app.session.model.state().bodies[0].mesh().bounds();
    let near = |a: Vec3, b: Vec3| (a - b).len() < 1e-6;

    // The box spans (10,0,0)..(20,10,10), centre (15,5,5): doubled about it.
    let (h, _) = scaled(None, true);
    let b = bounds(&h);
    assert!(near(b.min, Vec3::new(5.0, -5.0, -5.0)) && near(b.max, Vec3::new(25.0, 15.0, 15.0)), "{b:?}");

    // About its corner (10,0,0): that corner stays where it is.
    let (h, id) = scaled(Some(Vec3::new(10.0, 0.0, 0.0)), true);
    let b = bounds(&h);
    assert!(near(b.min, Vec3::new(10.0, 0.0, 0.0)) && near(b.max, Vec3::new(30.0, 20.0, 20.0)), "{b:?}");

    // Reopened and applied again, the Scale keeps the corner, as the vertex it was.
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let (_, params) = apply_commands(&h.app, &d).unwrap().into_iter().next().unwrap();
    assert_eq!(params["params"]["about"]["type"], json!("vertex"), "{params}");
    assert!(params["params"].get("origin").is_none_or(serde_json::Value::is_null), "{params}");
    // Its Base point shows that corner, and OK without a change leaves the box where it is (#44231).
    assert!(matches!(&d.inputs[1].items[..], [Sel::Vertex { point, .. }] if near(*point, Vec3::new(10.0, 0.0, 0.0))), "{:?}", d.inputs[1].items);
    // Its cross takes the point away: the Scale is about the box's centre.
    let mut cleared = d;
    cleared.inputs[1].items.clear();
    let (_, params) = apply_commands(&h.app, &cleared).unwrap().into_iter().next().unwrap();
    assert_eq!(params["params"]["about"], json!("centre"), "{params}");

    // About the design origin: the box doubles and moves away from it.
    let (h, _) = scaled(Some(Vec3::ZERO), false);
    let b = bounds(&h);
    assert!(near(b.min, Vec3::new(20.0, 0.0, 0.0)) && near(b.max, Vec3::new(40.0, 20.0, 20.0)), "{b:?}");

    // About the box's top face: the centre of that face, (15,5,10), stays put.
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [10, 0, 0]})).unwrap();
    let st = h.app.session.model.state();
    let body = st.bodies[0].name.clone();
    let b = &st.bodies[0].body;
    let top = b.faces((b.size() * 2e-3).max(1e-3)).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.scale").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: body.clone() }];
    d.inputs[1].items = vec![Sel::Face { body, index: top.index, point: Vec3::new(12.0, 3.0, 10.0) }];
    let Kind::Scale { factor, .. } = &mut d.kind else { panic!("not the Scale dialog") };
    *factor = "2".into();
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let b = bounds(&h);
    assert!(near(b.min, Vec3::new(5.0, -5.0, -10.0)) && near(b.max, Vec3::new(25.0, 15.0, 10.0)), "{b:?}");
    let id = h.app.session.doc.features.last().unwrap().id;
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert_eq!(d.inputs[1].items.len(), 1, "the face it scales about is named");
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let again = bounds(&h);
    assert!(near(again.min, b.min) && near(again.max, b.max), "{again:?}");

    // A shaft's side face stands for the centre of its nearer round end: picked near the bottom
    // of a cylinder standing on (10,0,0), that end's centre is the base point.
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"base": [10, 0, 0], "radius": 5, "height": 10})).unwrap();
    let st = h.app.session.model.state();
    let body = st.bodies[0].name.clone();
    let b = &st.bodies[0].body;
    let side = b.faces((b.size() * 2e-3).max(1e-3)).unwrap().into_iter().find(|f| f.plane_normal.is_none()).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.scale").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: body.clone() }];
    d.inputs[1].items = vec![Sel::Face { body, index: side.index, point: Vec3::new(15.0, 0.0, 2.0) }];
    let Kind::Scale { factor, .. } = &mut d.kind else { panic!("not the Scale dialog") };
    *factor = "2".into();
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let b = bounds(&h);
    assert!((b.min.z - 0.0).abs() < 1e-6 && (b.max.z - 20.0).abs() < 1e-6, "the bottom end stays: {b:?}");
}

/// In a component moved after the Scale, Base point still knows its saved corner or face: OK without
/// a change sends the saved reference, and the field's cross takes it away (#44231).
#[test]
fn a_saved_base_point_is_known_in_a_moved_component() {
    for on_face in [false, true] {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "A"})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [10, 0, 0], "body_name": "Cube"})).unwrap();
        let about = if on_face { json!({"face": [15, 5, 10]}) } else { json!({"vertex": [10, 0, 0]}) };
        h.app.run("solid.scale", json!({"bodies": ["Cube"], "factor": "2", "about": about})).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": "A:1", "translate": [100, 0, 0], "move_grounded": true})).unwrap();
        h.app.run("component.capture_position", json!({})).unwrap();

        let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
        assert_eq!(d.inputs[1].items.len(), 1, "on_face {on_face}");
        let (_, params) = apply_commands(&h.app, &d).unwrap().into_iter().next().unwrap();
        let kind = if on_face { "face" } else { "vertex" };
        assert_eq!(params["params"]["about"]["type"], json!(kind), "{params}");
        d.inputs[1].items.clear();
        let (_, params) = apply_commands(&h.app, &d).unwrap().into_iter().next().unwrap();
        assert_eq!(params["params"]["about"], json!("centre"), "on_face {on_face}: {params}");
    }
}

/// What a Scale grows its bodies about follows the features before it: the bodies' centre and a
/// picked vertex are found again when an earlier parameter changes, not kept as old coordinates.
#[test]
fn scale_about_follows_the_features_before_it() {
    let bounds = |h: &Harness| h.app.session.model.state().bodies[0].mesh().bounds();
    let near = |a: Vec3, b: Vec3| (a - b).len() < 1e-6;
    let scaled = |far_corner: bool| -> Harness {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "len", "expression": "10 mm"})).unwrap();
        h.app.run("solid.box", json!({"length": "len", "width": 10, "height": 10, "corner": [10, 0, 0]})).unwrap();
        let body = h.app.session.model.state().bodies[0].name.clone();
        let mut d = Dialog::for_command(&h.app, "solid.scale").unwrap();
        d.inputs[0].items = vec![Sel::Body { name: body.clone() }];
        if far_corner {
            d.inputs[1].items = vec![Sel::Vertex { body, point: Vec3::new(20.0, 10.0, 10.0) }];
        }
        let Kind::Scale { factor, .. } = &mut d.kind else { panic!("not the Scale dialog") };
        *factor = "2".into();
        for (command, params) in apply_commands(&h.app, &d).unwrap() {
            h.app.run(&command, params).unwrap();
        }
        h.app.run("parameters.change", json!({"name": "len", "expression": "20 mm"})).unwrap();
        h
    };
    // The box is now (10,0,0)..(30,10,10), centre (20,5,5): doubled about that, not the old (15,5,5).
    let b = bounds(&scaled(false));
    assert!(near(b.min, Vec3::new(0.0, -5.0, -5.0)) && near(b.max, Vec3::new(40.0, 15.0, 15.0)), "{b:?}");
    // The far corner moved to (30,10,10) and stays put there.
    let b = bounds(&scaled(true));
    assert!(near(b.min, Vec3::new(-10.0, -10.0, -10.0)) && near(b.max, Vec3::new(30.0, 10.0, 10.0)), "{b:?}");
}
form_case!(offset_faces, "solid.offset_face", ["Distance"]);
form_case!(section, "inspect.section", ["Distance"]);
form_case!(move_copy, "solid.move", ["Move Type", "X Distance", "Y Distance", "Z Distance", "X Angle", "Y Angle", "Z Angle"]);
form_case!(rib, "solid.rib", ["Direction", "Thickness", "ui.rib_thickness_side", "Depth", "ui.start", "ui.end", "ui.rib_root_fillet"]);

/// Extend ends is opt-in (#13019): a new Rib or Web starts with it off, so it builds as before
/// unless it is ticked.
#[test]
fn a_new_rib_starts_with_extend_ends_off() {
    let h = Harness::new();
    for command in ["solid.rib", "solid.web"] {
        let d = Dialog::for_command(&h.app, command).unwrap();
        assert!(matches!(&d.kind, Kind::Rib { extend: false, thickness_side: 0, .. }), "{command}");
    }
}

#[test]
fn rib_root_fillet_reopens_with_its_radius_and_can_be_cleared() {
    for command in ["solid.rib", "solid.web"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0]})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[5, 10], [35, 10]], "ids": ["l1"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let made = h.app.run(command, json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "direction": "normal", "fillet": "1 mm"})).unwrap();
        h.app.edit_feature(made["feature"].as_u64().unwrap());
        h.frames(4);
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::Rib { fillet, .. } = &mut d.kind else { panic!("a rib or web") };
        assert_eq!(fillet, "1 mm");
        fillet.clear();
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert!(commands.last().unwrap().1["params"].get("fillet").is_none());
    }
}

/// #36517: a new Rib or Web has its thickness at the sketch. The supporting face is sent only with a
/// draft, shows again in the edit window, and goes with the draft.
#[test]
fn rib_thickness_reference_needs_a_draft_and_reopens() {
    for command in ["solid.rib", "solid.web"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0]})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[10, 20], [30, 20]], "ids": ["l1"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        assert!(matches!(Dialog::for_command(&h.app, command).unwrap().kind, Kind::Rib { at_support: false, .. }));
        let given = json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "direction": "normal", "draft": "2 deg", "thickness_at": "support"});
        let made = h.app.run(command, given).unwrap();
        h.app.edit_feature(made["feature"].as_u64().unwrap());
        h.frames(4);
        let sent = |h: &Harness| {
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            commands.last().unwrap().1["params"].get("thickness_at").cloned()
        };
        assert_eq!(sent(&h), Some(json!("support")));
        let choice = |h: &mut Harness, support: bool, angle: &str| {
            let Kind::Rib { at_support, draft, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("a rib or web") };
            (*at_support, *draft) = (support, angle.into());
        };
        choice(&mut h, false, "2 deg");
        assert_eq!(sent(&h), None);
        choice(&mut h, true, "");
        assert_eq!(sent(&h), None);
    }
}

/// A wall kept as a body of its own has no root on the part: the radius typed before is not sent.
#[test]
fn rib_root_fillet_is_left_out_for_a_new_body() {
    let mut h = fixture();
    let mut d = representative(&h, "solid.rib");
    for (separate, sent) in [(false, Some("1 mm")), (true, None)] {
        if let Kind::Rib { new_body, fillet, .. } = &mut d.kind {
            (*new_body, *fillet) = (separate, "1 mm".into());
        }
        draw_form(&mut h, &mut d, "solid.rib");
        let p = apply_commands(&h.app, &d).unwrap()[0].1.clone();
        assert_eq!(p.get("fillet").and_then(Value::as_str), sent);
    }
}

#[test]
fn rib_and_web_default_to_join_and_can_keep_a_new_body() {
    let h = Harness::new();
    for command in ["solid.rib", "solid.web"] {
        let d = Dialog::for_command(&h.app, command).unwrap();
        assert!(matches!(d.kind, Kind::Rib { new_body: false, .. }));
    }
}

#[test]
fn rib_and_web_send_the_new_body_option() {
    for command in ["solid.rib", "solid.web"] {
        let mut h = fixture();
        let mut d = representative(&h, command);
        if let Kind::Rib { new_body, .. } = &mut d.kind {
            *new_body = true;
        }
        draw_form(&mut h, &mut d, command);
        let p = apply_commands(&h.app, &d).unwrap()[0].1.clone();
        assert_eq!(p["operation"], "new");
    }
}

#[test]
fn rib_path_ends_reopen_and_omit_hidden_offsets() {
    for command in ["solid.rib", "solid.web"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":60,"width":40,"height":5,"corner":[0,0,0]})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","offset":15,"name":"R"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,20],[50,20]],"ids":["l1"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let wall = h
            .app
            .run(
                command,
                json!({"sketch":"R","curves":["l1"],"direction":"normal","thickness":2,
            "start_mode":"distance","start_offset":3,"end_mode":"distance","end_offset":"5 mm"}),
            )
            .unwrap();
        h.app.edit_feature(wall["feature"].as_u64().unwrap());
        h.frames(4);
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::Rib { start_mode, start_offset, end_mode, end_offset, .. } = &mut d.kind else { panic!("expected Rib or Web") };
        assert_eq!((*start_mode, start_offset.as_str(), *end_mode, end_offset.as_str()), (2, "3 mm", 2, "5 mm"));
        *start_mode = 1;
        *end_mode = 3;
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let p = &commands.last().unwrap().1["params"];
        assert_eq!(p["start_mode"], "sketch");
        assert!(p.get("start_offset").is_none());
        assert_eq!(p["end_mode"], "support");
        assert_eq!(p["end_offset"], "5 mm");
    }
}

#[test]
fn inclined_rib_dialog_keeps_the_direction_and_releases_a_hidden_pick() {
    for (command, growth) in [("solid.rib", json!([0, 3, -4])), ("solid.web", json!({"axis":"Slope"}))] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner":[0,0,-5],"length":40,"width":40,"height":5})).unwrap();
        h.app.run("construct.axis.two_points", json!({"name":"Slope","a":{"point":[0,0,10]},"b":{"point":[0,3,6]}})).unwrap();
        h.app.run("sketch.create", json!({"name":"R","plane":"XY","offset":10})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[30,10]],"ids":["l1"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let made =
            h.app.run(command, json!({"sketch":"R","curves":["l1"],"direction":"custom","growth":growth,"thickness":2,"fillet":"0.5 mm","start_mode":"distance","start_offset":3})).unwrap();
        let mut d = for_feature(&h.app, made["feature"].as_u64().unwrap(), None).unwrap();
        let params = |dialog: &Dialog| apply_commands(&h.app, dialog).unwrap()[0].1["params"].clone();
        let after = params(&d);
        assert_eq!(after["direction"], "custom");
        assert_eq!(after["fillet"], "0.5 mm");
        assert_eq!((&after["start_mode"], &after["start_offset"]), (&json!("distance"), &json!("3 mm")));
        assert_eq!(preview_commands(&h.app, &d).unwrap()[0].1["params"]["growth"], after["growth"]);
        if command == "solid.rib" {
            assert_eq!(after["growth"], json!([0.0, 3.0, -4.0]));
        } else {
            assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Axis { name, .. }] if name == "Slope"));
            assert_eq!(after["growth"]["type"], "axis");
            clear_input(&mut d, 1);
            assert!(apply_commands(&h.app, &d).is_err());
        }
        let Kind::Rib { direction, .. } = &mut d.kind else { panic!("rib dialog") };
        *direction = 1;
        let normal = params(&d);
        assert_eq!(normal["direction"], "normal");
        assert!(normal.get("growth").is_none());
    }
}

form_case!(web, "solid.web", ["Direction", "Thickness", "ui.rib_thickness_side", "Depth", "ui.start", "ui.end", "ui.rib_root_fillet"]);
form_case!(emboss, "solid.emboss", ["Depth", "Type", "Offset X", "Offset Y", "Angle"]);
form_case!(
    cell_grid,
    "solid.cell_grid",
    ["Mode", "Shape", "Cell size", "Web", "Through all", "Depth", "Direction", "Clip", "Keep-out clip", "Inset rows", "Angle"]
);

/// The rows that come and go with the choices: Sides for polygon cells, Dot grid for circle and
/// polygon cells, Inset rows with snapped cells, Margin with whole cells at the field and the
/// keep-outs only.
#[test]
fn cell_grid_form_shows_the_rows_of_the_chosen_shape_and_clip() {
    // Indices into the dialog's shapes (hexagon, square, triangle, circle, polygon), clips (whole,
    // snap, free) and keep-out clips (same as clip, whole, snap, free).
    let cell = |shape: usize, clip: usize, keepout_clip: usize| {
        move |d: &mut Dialog| {
            if let Kind::CellGrid(c) = &mut d.kind {
                (c.shape, c.clip, c.keepout_clip) = (shape, clip, keepout_clip);
            }
        }
    };
    let always = ["Mode", "Shape", "Cell size", "Web", "Through all", "Depth", "Direction", "Clip", "Keep-out clip", "Angle"];
    check_form_with("solid.cell_grid", &[&always[..], &["Sides", "Dot grid", "Margin"]].concat(), &["Inset rows"], cell(4, 0, 0));
    check_form_with("solid.cell_grid", &[&always[..], &["Margin"]].concat(), &["Inset rows"], cell(0, 0, 1));
    check_form_with("solid.cell_grid", &always, &["Margin", "Inset rows"], cell(0, 0, 2));
    check_form_with("solid.cell_grid", &[&always[..], &["Dot grid", "Inset rows"]].concat(), &["Sides", "Margin"], cell(3, 1, 0));
    check_form_with("solid.cell_grid", &always, &["Sides", "Dot grid", "Margin", "Inset rows"], cell(0, 2, 3));
    // A sketched cell: its layout instead of the size, no Inset rows (no snap), a cell sketch pick.
    let layout = ["Pitch X", "Pitch Y", "Stagger", "Cell angle", "Flip alternate cells"];
    let sketched: Vec<&str> = always.iter().copied().filter(|l| *l != "Cell size").chain(layout).collect();
    check_form_with("solid.cell_grid", &[&sketched[..], &["Margin"]].concat(), &["Cell size", "Sides", "Dot grid", "Inset rows"], cell(5, 0, 0));
    check_form_with("solid.cell_grid", &sketched, &["Cell size", "Margin", "Inset rows"], cell(5, 2, 3));
    // A snap kept from another shape is whole cells for a sketched cell.
    check_form_with("solid.cell_grid", &[&sketched[..], &["Margin"]].concat(), &["Cell size", "Inset rows"], cell(5, 1, 2));
}

/// A sketched cell: the sketch of the picked profile is the cell sketch, the layout goes as typed
/// (defaults left out), Size is not sent and Snap never is; the cells cut the plate; and Edit
/// Feature refills every field, so OK makes the same feature.
#[test]
fn cell_grid_sketch_shape_sends_the_cell_sketch_and_layout_and_edits_back() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"})).unwrap();
    let field = h.app.run("sketch.create", json!({"plane": "XY", "name": "Field"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let cell = h.app.run("sketch.create", json!({"plane": "XY", "name": "Cell"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [4, 3]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.cell_grid").unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: field, index: 0 }];
    // No cell picked yet: refused with a message.
    if let Kind::CellGrid(c) = &mut d.kind {
        c.shape = 5;
    }
    assert_eq!(apply_commands(&h.app, &d).unwrap_err(), String::from(tr!(h.app, "error.cell_grid_cell_sketch")));
    d.inputs[3].items = vec![Sel::Profile { sketch: cell, index: 0 }];
    if let Kind::CellGrid(c) = &mut d.kind {
        // The default clip is snap: a sketched cell sends whole.
        (c.pitch_x, c.pitch_y, c.web, c.depth, c.through_all) = ("8 mm".into(), "6 mm".into(), "1 mm".into(), "1 mm".into(), false);
    }
    let p = apply_commands(&h.app, &d).unwrap()[0].1.clone();
    assert_eq!(p["shape"], json!("sketch"), "{p}");
    assert_eq!((&p["cell_sketch"], &p["pitch_x"], &p["pitch_y"], &p["clip"]), (&json!(cell), &json!("8 mm"), &json!("6 mm"), &json!("whole")), "{p}");
    for absent in ["size", "stagger", "cell_angle", "flip", "snap_inset", "sides", "dot_grid", "cell_origin"] {
        assert!(p.get(absent).is_none(), "{absent} in {p}");
    }
    if let Kind::CellGrid(c) = &mut d.kind {
        (c.stagger, c.cell_angle, c.flip, c.keepout_clip) = ("0.5".into(), "15 deg".into(), true, 2);
    }
    let p = apply_commands(&h.app, &d).unwrap()[0].1.clone();
    assert_eq!((&p["stagger"], &p["cell_angle"], &p["flip"]), (&json!("0.5"), &json!("15 deg"), &json!(true)), "{p}");
    assert!(p.get("keepout_clip").is_none(), "snap is not sent for the keep-outs: {p}");
    let (id, p) = apply_commands(&h.app, &d).unwrap()[0].clone();
    let volume = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let plate = volume(&mut h);
    h.app.run(&id, p).unwrap();
    assert!(volume(&mut h) < plate, "the sketched cells cut the plate");
    // Edit Feature refills the fields, the cell profile and the origin kept as typed.
    let kind = h.app.session.doc.find_feature("CellGrid1").unwrap().kind.clone();
    let (Kind::CellGrid(c), inputs, extra) = crate::dialogs_cell_grid::for_feature(&h.app, &kind).unwrap() else { panic!() };
    assert_eq!(c.shape, 5, "{c:?}");
    assert_eq!((c.pitch_x.as_str(), c.pitch_y.as_str(), c.flip, c.clip), ("8 mm", "6 mm", true, 0), "{c:?}");
    assert_eq!(inputs[3].items, [Sel::Profile { sketch: cell, index: 0 }], "{inputs:?}");
    let commands = crate::dialogs_cell_grid::commands(&h.app, &c, &inputs, &extra).unwrap();
    let [(id, p)] = commands.as_slice() else { panic!("{commands:?}") };
    h.app.run(id, p.clone()).unwrap();
    let again = h.app.session.doc.find_feature("CellGrid2").unwrap().kind.clone();
    let without_profiles = |k: &FeatureKind| {
        let mut v = serde_json::to_value(k).unwrap();
        if let Some(o) = v.as_object_mut() {
            o.remove("profiles");
        }
        v
    };
    assert_eq!(without_profiles(&again), without_profiles(&kind));
}

/// The keep-outs' clip is sent only when it differs from "same as clip", and the snap inset only
/// with snapped cells and when it is not the default 0.
#[test]
fn cell_grid_sends_the_keepout_clip_and_the_snap_inset() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.cell_grid").unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    let sent = |d: &Dialog| apply_commands(&h.app, d).unwrap()[0].1.clone();
    let p = sent(&d);
    assert!(p.get("keepout_clip").is_none() && p.get("snap_inset").is_none(), "{p}");
    if let Kind::CellGrid(c) = &mut d.kind {
        (c.clip, c.keepout_clip, c.snap_inset) = (1, 3, "2".into());
    }
    let p = sent(&d);
    assert_eq!((p.get("keepout_clip"), p.get("snap_inset")), (Some(&json!("free")), Some(&json!("2"))), "{p}");
    if let Kind::CellGrid(c) = &mut d.kind {
        c.clip = 2;
    }
    let p = sent(&d);
    assert!(p.get("snap_inset").is_none(), "{p}");
}

/// Seed, Irregularity and Corner radius are the Voronoi cells' rows: shown with that shape only.
#[test]
fn cell_grid_form_shows_the_voronoi_rows_for_voronoi_cells_only() {
    let voronoi = |d: &mut Dialog| {
        if let Kind::CellGrid(c) = &mut d.kind {
            c.shape = 6;
        }
    };
    let rows = ["Seed", "Irregularity", "Corner radius"];
    check_form_with("solid.cell_grid", &rows, &["Sides", "Dot grid"], voronoi);
    check_form_with("solid.cell_grid", &[], &rows, |d: &mut Dialog| {
        if let Kind::CellGrid(c) = &mut d.kind {
            c.shape = 0;
        }
    });
}

/// The Voronoi rows go into the command call with that shape only, and Edit Feature refills them.
#[test]
fn cell_grid_sends_the_voronoi_values_and_edit_restores_them() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.cell_grid").unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    let sent = |d: &Dialog| apply_commands(&h.app, d).unwrap()[0].clone();
    let keys = ["seed", "irregularity", "corner_radius"];
    let (_, p) = sent(&d);
    assert!(keys.iter().all(|k| p.get(k).is_none()), "other shapes send none: {p}");
    if let Kind::CellGrid(c) = &mut d.kind {
        (c.shape, c.seed, c.irregularity, c.corner_radius) = (6, "7".into(), "0.4".into(), "0.5 mm".into());
    }
    let (_, p) = sent(&d);
    assert_eq!(
        (p["shape"].as_str(), p.get("seed"), p.get("irregularity"), p.get("corner_radius")),
        (Some("voronoi"), Some(&json!("7")), Some(&json!("0.4")), Some(&json!("0.5 mm"))),
        "{p}"
    );
    // The kernel does not build Voronoi cells yet: the stored feature is a hexagon grid with the
    // Voronoi values set, which is what Edit Feature reads.
    let hexagons = json!({"sketch": sketch, "size": "6 mm", "web": "1.5 mm", "depth": "2 mm"});
    h.app.run("solid.cell_grid", hexagons).unwrap();
    let mut kind = h.app.session.doc.find_feature("CellGrid1").unwrap().kind.clone();
    if let FeatureKind::CellGrid { shape, seed, irregularity, corner_radius, .. } = &mut kind {
        *shape = serde_json::from_value(json!("voronoi")).unwrap();
        *seed = Some("7".into());
        *irregularity = Some("0.4".into());
        *corner_radius = Some("0.5 mm".into());
    }
    let Some((Kind::CellGrid(c), ..)) = crate::dialogs_cell_grid::for_feature(&h.app, &kind) else { panic!() };
    assert_eq!((c.shape, c.seed.as_str(), c.irregularity.as_str(), c.corner_radius.as_str()), (6, "7", "0.4", "0.5 mm"));
}

/// Mode is Cut unless Raised is chosen: Cut sends no mode, Raised sends `raised`, the body grows
/// by the cells (a cut shrinks it), and Through all is not offered, nor sent, with raised cells.
#[test]
fn cell_grid_mode_cut_by_default_and_raised_adds_the_cells() {
    let volume = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let plate = volume(&mut h);
    let mut d = Dialog::for_command(&h.app, "solid.cell_grid").unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    assert!(matches!(&d.kind, Kind::CellGrid(c) if c.mode == 0));
    let p = apply_commands(&h.app, &d).unwrap()[0].1.clone();
    assert!(p.get("mode").is_none(), "{p}");
    if let Kind::CellGrid(c) = &mut d.kind {
        (c.mode, c.through_all, c.direction) = (1, true, 1);
    }
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands.len(), 1, "one command");
    let (id, p) = commands[0].clone();
    assert_eq!((p.get("mode"), p.get("through_all")), (Some(&json!("raised")), None), "{p}");
    h.app.run(&id, p).unwrap();
    assert!(volume(&mut h) > plate, "raised cells add material");
    // A cut of the same field takes material away.
    let mut cut = Dialog::for_command(&h.app, "solid.cell_grid").unwrap();
    cut.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    let before = volume(&mut h);
    let commands = apply_commands(&h.app, &cut).unwrap();
    assert_eq!(commands.len(), 1, "one command");
    let (id, p) = commands[0].clone();
    h.app.run(&id, p).unwrap();
    assert!(volume(&mut h) < before, "a cut removes material");
    // Edit Feature shows a raised feature as Raised.
    let kind = h.app.session.doc.find_feature("CellGrid1").unwrap().kind.clone();
    let Some((Kind::CellGrid(c), ..)) = crate::dialogs_cell_grid::for_feature(&h.app, &kind) else { panic!() };
    assert_eq!(c.mode, 1);
}

/// #37557: with the sketch on a face, Cut starts into the part and Raised away from it, on its top
/// and its bottom alike, until the user sets the direction; a stored direction is left alone.
#[test]
fn cell_grid_direction_follows_the_mode_until_it_is_set() {
    let volume = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let state = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::CellGrid(c)) => (c.mode, c.direction),
        other => panic!("cell grid dialog: {other:?}"),
    };
    // The window opens with nothing picked: what was drawn is picked in it.
    let start_on = |h: &mut Harness, sketch: u64| {
        h.step(&json!({"start": "solid.cell_grid"})).unwrap();
        let drawn = crate::dialogs::sketch_profiles(&h.app.session, sketch);
        assert_eq!(drawn.len(), 1, "one drawn profile");
        h.app.dialog.as_mut().unwrap().inputs[0].items = drawn;
        h.frames(3);
    };
    let choose = |h: &mut Harness, row: &str, choice: &str| {
        h.step(&json!({"click": {"handle": format!("dialog:{row}")}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": format!("dialog:{row}:{choice}")}})).unwrap();
        h.frames(3);
    };
    // The sketch's height, and the direction of a cut into the box from there: up from the bottom,
    // down from the top. Beside the box there is nothing to cut: along the normal, as before.
    for (z, x, cut, raised) in [(10, 5, 1, 0), (0, 5, 0, 1), (10, 105, 0, 0)] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10})).unwrap();
        let plane = json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let sketch = h.app.run("sketch.create", json!({"plane": plane})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [x, 5], "p1": [x + 30, 35]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        let start = volume(&mut h);
        start_on(&mut h, sketch);
        assert_eq!(state(&h), (0, cut), "z {z}, x {x}: cut");
        choose(&mut h, "Mode", "Raised");
        assert_eq!(state(&h), (1, raised), "z {z}, x {x}: raised");
        choose(&mut h, "Mode", "Cut");
        assert_eq!(state(&h), (0, cut), "z {z}, x {x}: cut again");
        if x > 40 {
            continue;
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "z {z}: OK");
        assert!(volume(&mut h) < start - 1.0, "z {z}: the cells are cut");
    }
    // Set by hand, it stays when the mode changes, and Edit Feature shows it as stored.
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [35, 35]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    start_on(&mut h, sketch);
    choose(&mut h, "Direction", "Reversed");
    assert_eq!(state(&h), (0, 1), "chosen by hand");
    choose(&mut h, "Mode", "Raised");
    choose(&mut h, "Mode", "Cut");
    assert_eq!(state(&h), (0, 1), "kept");
    h.app.dialog = None;
    h.app.run("solid.cell_grid", json!({"size": "6 mm", "web": "1.5 mm", "depth": "2 mm", "direction": "negative"})).unwrap();
    let id = h.app.session.doc.find_feature("CellGrid1").unwrap().id;
    h.app.dialog = crate::dialogs::for_feature(&h.app, id, None);
    h.frames(3);
    assert_eq!(state(&h), (0, 1), "a stored direction is left alone");
}

/// #37557: the starting direction looks at every picked profile, whatever their order, at a body
/// picked as its feature, and at a plate thinner than a tenth of a millimetre. Choosing the
/// direction that is already shown sets it.
#[test]
fn cell_grid_direction_looks_at_every_profile_and_target() {
    // A box above the sketch plane and one below it.
    let mut h = Harness::new();
    for (x, distance) in [(0, 10), (60, -10)] {
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 40, 40]})).unwrap();
        h.app.run("solid.extrude", json!({"distance": distance, "operation": "new"})).unwrap();
    }
    let below = h.app.session.doc.features.iter().rev().find(|f| f.name.starts_with("Extrude")).unwrap().id;
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    for x in [5, 65] {
        h.app.run("sketch.rectangle.two_point", json!({"p0": [x, 5], "p1": [x + 30, 35]})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    let drawn = crate::dialogs::sketch_profiles(&h.app.session, sketch);
    assert_eq!(drawn.len(), 2);
    let open = |h: &mut Harness, profiles: &[Sel], bodies: Vec<Sel>, mode: usize| {
        h.app.dialog = None;
        h.step(&json!({"start": "solid.cell_grid"})).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = profiles.to_vec();
        d.inputs[1].items = bodies;
        if let Kind::CellGrid(c) = &mut d.kind {
            c.mode = mode;
        }
        h.frames(3);
    };
    let direction = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::CellGrid(c)) => c.direction,
        other => panic!("cell grid dialog: {other:?}"),
    };
    let turned = [drawn[1].clone(), drawn[0].clone()];
    for mode in [0, 1] {
        let alone = [0, 1].map(|i| {
            open(&mut h, &drawn[i..=i], Vec::new(), mode);
            direction(&h)
        });
        assert_ne!(alone[0], alone[1], "mode {mode}: one profile on each side");
        for profiles in [&drawn[..], &turned[..]] {
            open(&mut h, profiles, Vec::new(), mode);
            assert_eq!(direction(&h), 0, "mode {mode}: material on both sides");
        }
    }
    // More profiles than are looked at: the order they are picked in still changes nothing.
    let many: Vec<Sel> = (0..70).map(|i| drawn[usize::from(i == 69)].clone()).collect();
    let many_turned: Vec<Sel> = many.iter().rev().cloned().collect();
    let [forward, back] = [many, many_turned].map(|profiles| {
        open(&mut h, &profiles, Vec::new(), 1);
        direction(&h)
    });
    assert_eq!(forward, back, "70 profiles, first and last to be picked");
    // Only the lower box, picked as its feature: a cut goes down into it.
    open(&mut h, &drawn, vec![Sel::Feature { id: below }], 0);
    assert_eq!(direction(&h), 1, "the target is picked as its feature");
    h.step(&json!({"click": {"handle": "dialog:Direction"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Direction:Reversed"}})).unwrap();
    h.frames(3);
    if let Some(Kind::CellGrid(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        c.mode = 1;
    }
    h.frames(3);
    assert_eq!(direction(&h), 1, "chosen, though it was shown already");

    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 0.05})).unwrap();
    let plane = json!({"origin": [0, 0, 0.05], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let sketch = h.app.run("sketch.create", json!({"plane": plane})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [35, 35]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    let drawn = crate::dialogs::sketch_profiles(&h.app.session, sketch);
    open(&mut h, &drawn, Vec::new(), 0);
    assert_eq!(direction(&h), 1, "a plate 0.05 mm thick");
}

/// Cell Grid fills one sketch: a box over two sketches keeps the last sketch's profiles, as
/// Extrude does, and profiles of two sketches in the input are refused, not dropped.
#[test]
fn cell_grid_takes_the_profiles_of_one_sketch() {
    let (mut h, first, _) = repeated_profile_fixture();
    let second = h.app.run("sketch.create", json!({"plane":"XY","offset":20})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[2,2]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let picks = vec![Sel::Profile { sketch: first, index: 0 }, Sel::Profile { sketch: second, index: 0 }];
    let mut d = Dialog::for_command(&h.app, "solid.cell_grid").unwrap();
    d.take_box(&h.app.session, picks.clone(), false);
    assert_eq!(d.inputs[0].items, [Sel::Profile { sketch: second, index: 0 }]);
    d.inputs[0].items = picks;
    assert_eq!(apply_commands(&h.app, &d).unwrap_err(), String::from(tr!(h.app, "error.cell_grid_one_sketch")));
}

/// Living Hinge cuts one sketch's area: a box over two sketches keeps the last sketch's profiles,
/// as Cell Grid and Extrude do, so the dialog never shows an area the command would drop.
#[test]
fn living_hinge_takes_the_profiles_of_one_sketch() {
    let (mut h, first, _) = repeated_profile_fixture();
    let second = h.app.run("sketch.create", json!({"plane":"XY","offset":20})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[2,2]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let picks = vec![Sel::Profile { sketch: first, index: 0 }, Sel::Profile { sketch: second, index: 0 }];
    let mut d = Dialog::for_command(&h.app, "solid.living_hinge").unwrap();
    d.take_box(&h.app.session, picks, false);
    assert_eq!(d.inputs[0].items, [Sel::Profile { sketch: second, index: 0 }]);
}

/// A cell grid, sweep or sheet made from every profile of its sketch (a command with no
/// `profiles`) stays so through Edit Feature and an unchanged OK, as an extrude does: an area
/// drawn in the sketch afterwards is used too, as it is when the feature was never edited.
#[test]
fn an_unchanged_edit_keeps_every_profile_of_a_cell_grid_sweep_and_sheet() {
    use solidcraft_engine::doc::FeatureKind;
    let volume = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let plate = vec![("solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"}))];
    let path = vec![
        ("sketch.create", json!({"plane": "XZ", "name": "Path"})),
        ("sketch.line", json!({"points": [[0, 0], [0, 30]]})),
        ("sketch.finish", json!({})),
    ];
    let grid = json!({"sketch": "Field", "shape": "square", "size": 10, "web": 2, "clip": "whole", "anchor": [6, 6, 0], "depth": 1.5});
    let cases = [
        (plate, "solid.cell_grid", grid),
        (path, "solid.sweep", json!({"sketch": "Field", "path_sketch": "Path", "path": ["l1"]})),
        (Vec::new(), "sheet.flange", json!({"sketch": "Field"})),
    ];
    for (setup, command, params) in cases {
        let mut volumes = Vec::new();
        for edit in [false, true] {
            let mut h = Harness::new();
            h.app.run("sketch.create", json!({"plane": "XY", "name": "Field"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 62]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            for (id, p) in &setup {
                h.app.run(id, p.clone()).unwrap();
            }
            let id = h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap();
            if edit {
                h.app.edit_feature(id);
                let d = h.app.dialog.take().expect("an editor");
                crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
                let kind = &h.app.session.doc.feature(id).unwrap().kind;
                let all = matches!(
                    kind,
                    FeatureKind::CellGrid { profiles: ProfileSel::All, .. }
                        | FeatureKind::Sweep { profiles: ProfileSel::All, .. }
                        | FeatureKind::SheetBase { profiles: ProfileSel::All, .. }
                );
                assert!(all, "{command}: {kind:?}");
            }
            h.app.run("sketch.edit", json!({"sketch": "Field"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [32, 0], "p1": [62, 62]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            volumes.push(volume(&mut h));
        }
        assert!((volumes[0] - volumes[1]).abs() < 1e-6, "{command}: {volumes:?}");
    }
}
/// The anchor takes a construction point as well as a vertex: the command gets its point; a
/// pick that names no point in the model is refused.
#[test]
fn cell_grid_anchor_takes_a_construction_point() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("construct.point.vertex", json!({"point": {"point": [5, 7, 0]}, "name": "Peg"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.cell_grid").unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[2].items = vec![Sel::ConstructionPoint { name: "Peg".into(), feature: None }];
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1.get("anchor"), Some(&crate::selection::point_value(Vec3::new(5.0, 7.0, 0.0))), "{commands:?}");
    d.inputs[2].items = vec![Sel::ConstructionPoint { name: "Nowhere".into(), feature: None }];
    assert_eq!(apply_commands(&h.app, &d).unwrap_err(), String::from(tr!(h.app, "error.cell_grid_anchor")));
}

/// A construction point in a moved component is the anchor where the view shows it: the session's
/// world has it placed already, so it is not moved by the placement a second time.
#[test]
fn cell_grid_anchor_takes_a_construction_point_of_a_moved_component_where_it_shows() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Bracket", "grounded": false})).unwrap();
    h.app.run("construct.point.vertex", json!({"point": {"point": [5, 7, 0]}, "name": "Peg"})).unwrap();
    let occurrence = h.app.session.doc.occurrences.last().map(|o| o.id).unwrap_or_default();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [20, 0, 0]})).unwrap();
    let shown = solidcraft_engine::view::construction_points(&h.app.session).into_iter().find(|(_, n, _)| n == "Peg").map(|(_, _, p)| p).unwrap();
    assert!((shown.x - 25.0).abs() < 1e-9, "the point is placed by the move: {shown:?}");
    let mut d = Dialog::for_command(&h.app, "solid.cell_grid").unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[2].items = vec![Sel::ConstructionPoint { name: "Peg".into(), feature: None }];
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1.get("anchor"), Some(&crate::selection::point_value(shown)), "{commands:?}");
}

/// Editing a grid whose anchor is an expression: a parameter changed while the dialog is open
/// moves the anchor, and OK keeps the expression; a new pick still replaces it with numbers.
#[test]
fn cell_grid_edit_keeps_an_anchor_expression_after_a_parameter_change() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"})).unwrap();
    h.app.run("parameters.add", json!({"name": "Inset", "expression": "4 mm"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Field"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app
        .run(
            "solid.cell_grid",
            json!({"sketch": "Field", "shape": "hexagon", "size": 6, "web": 1.5, "anchor": ["Inset", "2 mm", "0 mm"], "through_all": true}),
        )
        .unwrap();
    let kind = h.app.session.doc.find_feature("CellGrid1").unwrap().kind.clone();
    let (Kind::CellGrid(c), inputs, extra) = crate::dialogs_cell_grid::for_feature(&h.app, &kind).unwrap() else { panic!() };
    let typed = extra.get("anchor").cloned().unwrap();
    assert_eq!(typed[0], json!("Inset"), "{typed}");
    h.app.run("parameters.change", json!({"name": "Inset", "expression": "9 mm"})).unwrap();
    let commands = crate::dialogs_cell_grid::commands(&h.app, &c, &inputs, &extra).unwrap();
    assert_eq!(commands[0].1.get("anchor"), Some(&typed), "{commands:?}");
    assert!(commands[0].1.get("anchor_shown").is_none(), "{commands:?}");
    let mut moved = inputs.clone();
    moved[2].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(9.0, 2.0, 0.0) }];
    let commands = crate::dialogs_cell_grid::commands(&h.app, &c, &moved, &extra).unwrap();
    assert_eq!(commands[0].1.get("anchor"), Some(&crate::selection::point_value(Vec3::new(9.0, 2.0, 0.0))), "{commands:?}");
}

/// The same grid, edited through the dialog: after a parameter change the user clears the anchor
/// and picks the vertex at the point the field first showed. That is a new anchor, so numbers go.
#[test]
fn cell_grid_edit_sends_a_re_picked_anchor_even_at_the_point_it_showed() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"})).unwrap();
    h.app.run("parameters.add", json!({"name": "Inset", "expression": "4 mm"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Field"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let feature = h
        .app
        .run(
            "solid.cell_grid",
            json!({"sketch": "Field", "shape": "hexagon", "size": 6, "web": 1.5, "anchor": ["Inset", "2 mm", "0 mm"], "through_all": true}),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let mut d = for_feature(&h.app, feature, None).unwrap();
    let anchor =
        |app: &SolveApp, d: &Dialog| crate::dialogs_cell_grid::commands(app, &cell_grid(d), &d.inputs, &d.extra).unwrap()[0].1["anchor"].clone();
    fn cell_grid(d: &Dialog) -> crate::dialogs_cell_grid::CellGrid {
        let Kind::CellGrid(c) = &d.kind else { panic!() };
        c.clone()
    }
    assert_eq!(anchor(&h.app, &d)[0], json!("Inset"), "untouched: the expressions stay");
    h.app.run("parameters.change", json!({"name": "Inset", "expression": "9 mm"})).unwrap();
    assert_eq!(anchor(&h.app, &d)[0], json!("Inset"), "a parameter change alone keeps them");
    let shown = Vec3::new(4.0, 2.0, 0.0);
    crate::dialogs::clear_input(&mut d, 2);
    d.pick(&h.app.session, Sel::Vertex { body: String::new(), point: shown });
    assert_eq!(anchor(&h.app, &d), crate::selection::point_value(shown), "{:?}", d.extra);
}

form_case!(replace_face, "solid.replace_face", []);
form_case!(boundary_fill, "solid.boundary_fill", ["Cells", "Operation"]);
form_case!(align, "solid.align", ["Object Type"]);

/// Edit Feature opens Cell Grid with every stored value, and OK without a change makes the same
/// feature again: the shape, the grid, the clip, the anchor and the targets.
#[test]
fn cell_grid_edit_refills_every_stored_value() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Field"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let stored = json!({
        "sketch": "Field", "shape": "polygon", "sides": "6", "dot_grid": "square", "size": "8 mm", "web": "2 mm",
        "clip": "whole", "margin": "1 mm", "through_all": true, "direction": "negative", "angle": "30 deg",
        "anchor": ["1 mm", "2 mm", "0 mm"], "targets": ["Plate"],
    });
    h.app.run("solid.cell_grid", stored).unwrap();
    let kind = h.app.session.doc.find_feature("CellGrid1").unwrap().kind.clone();
    let (Kind::CellGrid(c), inputs, extra) = crate::dialogs_cell_grid::for_feature(&h.app, &kind).unwrap() else { panic!() };
    assert_eq!((c.shape, c.dot_grid, c.clip, c.direction), (4, 1, 0, 1), "{c:?}");
    assert!(c.through_all, "{c:?}");
    assert!(!inputs[0].items.is_empty() && inputs[1].items == [Sel::Body { name: "Plate".into() }], "{inputs:?}");
    assert!(extra.contains_key("anchor"), "{extra:?}");
    // The field shows the stored anchor's point; emptied, it is the sketch origin: no anchor is sent.
    assert_eq!(inputs[2].items, [Sel::Vertex { body: String::new(), point: Vec3::new(1.0, 2.0, 0.0) }], "{inputs:?}");
    let mut cleared = inputs.clone();
    cleared[2].items.clear();
    let to_origin = crate::dialogs_cell_grid::commands(&h.app, &c, &cleared, &extra).unwrap();
    assert!(to_origin[0].1.get("anchor").is_none(), "{to_origin:?}");
    let commands = crate::dialogs_cell_grid::commands(&h.app, &c, &inputs, &extra).unwrap();
    let [(id, p)] = commands.as_slice() else { panic!("{commands:?}") };
    h.app.run(id, p.clone()).unwrap();
    let again = h.app.session.doc.find_feature("CellGrid2").unwrap().kind.clone();
    // The first feature took the sketch's profiles by default, the dialog names the picked one:
    // the region is the same, the way the record writes it may differ.
    let without_profiles = |k: &FeatureKind| {
        let mut v = serde_json::to_value(k).unwrap();
        if let Some(o) = v.as_object_mut() {
            o.remove("profiles");
        }
        v
    };
    assert_eq!(without_profiles(&again), without_profiles(&kind));
}

/// Edit Feature refills the keep-outs' clip and the snap inset, and OK makes the same feature.
/// The dialog always sends the angle (as the first-time form does), so the stored record names one.
#[test]
fn cell_grid_edit_refills_the_keepout_clip_and_the_snap_inset() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Field"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let stored = json!({
        "sketch": "Field", "size": "6 mm", "web": "1.5 mm", "depth": "2 mm", "clip": "snap", "keepout_clip": "whole",
        "snap_inset": "1", "angle": "15 deg", "targets": ["Plate"],
    });
    h.app.run("solid.cell_grid", stored).unwrap();
    let kind = h.app.session.doc.find_feature("CellGrid1").unwrap().kind.clone();
    let (Kind::CellGrid(c), inputs, extra) = crate::dialogs_cell_grid::for_feature(&h.app, &kind).unwrap() else { panic!() };
    assert_eq!((c.clip, c.keepout_clip, c.snap_inset.as_str()), (1, 1, "1"), "{c:?}");
    let commands = crate::dialogs_cell_grid::commands(&h.app, &c, &inputs, &extra).unwrap();
    let [(id, p)] = commands.as_slice() else { panic!("{commands:?}") };
    h.app.run(id, p.clone()).unwrap();
    let again = h.app.session.doc.find_feature("CellGrid2").unwrap().kind.clone();
    let without_profiles = |k: &FeatureKind| {
        let mut v = serde_json::to_value(k).unwrap();
        if let Some(o) = v.as_object_mut() {
            o.remove("profiles");
        }
        v
    };
    assert_eq!(without_profiles(&again), without_profiles(&kind));
}

#[test]
fn align_components_mode_switches_and_aligns_only_selected_instance() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name": "Extrusion"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 60, "body_name": "Beam"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();

    // Preselecting an occurrence opens Align in Components mode and advances to From.
    let picked = vec![Sel::Occurrence { path: vec![second] }];
    h.app.session.selection = picked.clone();
    h.app.start("solid.align");
    h.frames(4);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].label, "Components");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked);
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1);

    // Object Type is under Options, which start folded.
    h.step(&json!({"click":{"handle":"dialog:section:Options"}})).unwrap();
    h.frames(2);
    // Switching Object Type to Bodies and back restores the preselected occurrence.
    mirror_object_type(&mut h, "Bodies");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].label, "Bodies");
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    mirror_object_type(&mut h, "Components");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].label, "Components");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked);

    let from = face_sel(&h.app.session, Vec3::new(45.0, 5.0, 0.0)).unwrap();
    let to = face_sel(&h.app.session, Vec3::new(10.0, 5.0, 30.0)).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[1].items = vec![from];
        d.inputs[2].items = vec![to];
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].0, "occurrence.align");
    assert_eq!(commands[0].1["paths"], json!([[second]]));
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }

    let st = crate::open_meshing::session_world(&h.app.session);
    let b1 = st.body("Beam").unwrap().mesh().bounds();
    assert!((b1.min.x - 0.0).abs() < 1e-5 && (b1.max.x - 10.0).abs() < 1e-5, "{b1:?}");
    let b2 = st.body("Beam (Extrusion:2)").unwrap().mesh().bounds();
    assert!((b2.min.x - 10.0).abs() < 1e-5 && (b2.max.x - 70.0).abs() < 1e-5, "{b2:?}");
}
form_case!(remove, "solid.remove", []);
form_case!(
    path_pattern,
    "solid.pattern.path",
    ["Type", "Object Type", "Quantity", "ui.pattern_distance_type", "Spacing", "pattern.start_point", "Orientation"]
);
form_case!(pipe, "solid.pipe", ["Diameter", "Type", "Wall", "Operation"]);

#[test]
fn pipe_type_governs_the_command_and_keeps_the_inactive_wall_draft() {
    let mut h = fixture();
    h.app.home.open = false;
    h.app.dialog = Some(representative(&h, "solid.pipe"));
    h.frames(2);
    for mode in ["Hollow", "Solid", "Hollow"] {
        h.step(&json!({"click": {"handle": "dialog:Type"}})).unwrap();
        h.step(&json!({"click": {"handle": format!("dialog:Type:{mode}")}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        let Kind::Pipe { hollow, wall, .. } = &d.kind else { panic!("no pipe") };
        assert_eq!(*hollow == 1, mode == "Hollow");
        if wall.is_empty() {
            assert!(apply_commands(&h.app, d).is_err());
            h.step(&json!({"click": {"handle": "dialog:Wall"}})).unwrap();
            h.step(&json!({"text":"2 mm"})).unwrap();
            h.frames(2);
        }
        let d = h.app.dialog.as_ref().unwrap();
        assert!(matches!(&d.kind, Kind::Pipe { wall, .. } if wall == "2 mm"));
        assert_eq!(apply_commands(&h.app, d).unwrap()[0].1.get("wall").and_then(Value::as_str), (mode == "Hollow").then_some("2 mm"));
    }
}
form_case!(stock, "solid.bounding_solid", ["Margin"]);
form_case!(frame_plate, "frame.plate", ["Shape", "Width", "Height", "Thickness", "Offset", "Bolt Pattern"]);
form_case!(frame_member, "frame.member", ["All Lines", "Anchor", "Angle", "Mirror", "Name"]);
#[test]
fn thread() {
    for modeled in [false, true] {
        let mut labels = vec!["thread.series", "Size", "Designation", "Hand", "thread.interleaved_grooves", "Extent", "Offset", "Chamfer"];
        if modeled {
            labels.push("End");
        }
        let absent: &[&str] = if modeled { &["Fade Length"] } else { &["End", "Fade Length"] };
        check_form_with("solid.thread", &labels, absent, |d| {
            d.extra.insert("modeled".into(), json!(modeled));
        });
    }
}
form_case!(primitive_box, "solid.box", ["ui.length", "ui.width", "ui.height", "Operation"]);
form_case!(cylinder, "solid.cylinder", ["Size", "ui.diameter", "ui.height", "Operation"]);
form_case!(sphere, "solid.sphere", ["Size", "ui.diameter", "Operation"]);
form_case!(torus, "solid.torus", ["ui.major_radius", "ui.minor_radius", "Operation"]);
form_case!(cone, "solid.cone", ["ui.diameter", "ui.top_diameter", "ui.height", "Operation"]);
form_case!(
    wedge,
    "solid.wedge",
    ["ui.length", "ui.width", "ui.height", "ui.wedge_top_x_min", "ui.wedge_top_x_max", "ui.wedge_top_z_min", "ui.wedge_top_z_max", "Operation"]
);
form_case!(coil, "solid.coil", ["ui.diameter", "ui.revolutions", "ui.pitch", "ui.section_size", "ui.direction", "Operation"]);
form_case!(combine, "solid.combine", ["Operation"]);
form_case!(surface_extrude, "surface.extrude", ["Distance", "Direction"]);
form_case!(surface_revolve, "surface.revolve", ["Angle", "Direction"]);
form_case!(surface_sweep, "surface.sweep", ["Orientation"]);
form_case!(surface_loft, "surface.loft", ["Start continuity", "End continuity"]);
form_case!(surface_patch, "surface.patch", ["Continuity"]);
form_case!(surface_unstitch, "surface.unstitch", []);
form_case!(surface_reverse, "surface.reverse_normal", []);
form_case!(surface_offset, "surface.offset", ["Distance"]);
form_case!(surface_ruled, "surface.ruled", ["Distance", "Type", "Corners"]);
form_case!(surface_stitch, "surface.stitch", ["Tolerance"]);
form_case!(surface_fair, "surface.fair", ["ui.fair_strength", "ui.fair_iterations", "Tolerance"]);
form_case!(surface_match, "surface.match", ["Continuity"]);
/// Surface Fillet with no hold line picked: the type is chosen and the radius typed.
#[test]
fn surface_fillet() {
    check_form_with("surface.fillet", &["Type", "Radius", "ui.trim"], &[], |d| d.inputs[2].items.clear());
}
/// Surface Fillet with a hold line picked: the line sets the radius, and its round is circular, so there
/// is no Radius and no Type row.
#[test]
fn surface_fillet_with_a_hold_line() {
    check_form_with("surface.fillet", &["ui.trim"], &["Type", "Radius"], |d| {
        assert!(!d.inputs[2].items.is_empty(), "the representative fills the hold line")
    });
}
form_case!(surface_chamfer, "surface.chamfer", ["Chamfer Type", "Distance", "ui.trim"]);
/// Surface Chamfer asks which surface is the reference only where its two sizes differ (#32436).
#[test]
fn surface_chamfer_asks_for_its_reference_surface_with_two_sizes_only() {
    let of_type = |to: usize| {
        move |d: &mut Dialog| {
            let Kind::Surface(crate::dialogs_surface::Surf::Chamfer { ctype, .. }) = &mut d.kind else { panic!("a Surface Chamfer dialog") };
            *ctype = to;
        }
    };
    let reference = "ui.surface_chamfer_reference";
    check_form_with("surface.chamfer", &["Chamfer Type", "Distance", "ui.trim"], &[reference, "ui.distance_2", "ui.angle"], of_type(0));
    check_form_with("surface.chamfer", &["Chamfer Type", "Distance 1", "ui.distance_2", reference, "ui.trim"], &["ui.angle"], of_type(1));
    check_form_with("surface.chamfer", &["Chamfer Type", "Distance 1", "ui.angle", reference, "ui.trim"], &["ui.distance_2"], of_type(2));
}
form_case!(thicken, "surface.thicken", ["Thickness", "Direction", "Operation"]);
form_case!(surface_extend, "surface.extend", ["Extent Type", "Distance", "Continuity"]);
/// Extend's rows per Extent Type: Back to Bounds has nothing more to choose, and Each Other its
/// Continuity only.
#[test]
fn surface_extend_rows_follow_the_extent_type() {
    use crate::dialogs_surface::Surf;
    let own = ["Angle", "Flip", "ui.extend_target_too"];
    let extent = |back: bool, mutual: bool| {
        move |d: &mut Dialog| {
            if let Kind::Surface(Surf::Extend { bounds, each_other, .. }) = &mut d.kind {
                (*bounds, *each_other) = (back, mutual);
            }
        }
    };
    check_form_with("surface.extend", &["Extent Type", "Distance", "Type", "Continuity"], &own, extent(false, false));
    check_form_with("surface.extend", &["Extent Type"], &[&["Distance", "Type", "Continuity"][..], &own].concat(), extent(true, false));
    check_form_with("surface.extend", &["Extent Type", "Continuity"], &[&["Distance", "Type"][..], &own].concat(), extent(false, true));
}
form_case!(surface_trim, "surface.trim", []);
form_case!(surface_untrim, "surface.untrim", ["Holes"]);
form_case!(split_face, "solid.split_face", []);
form_case!(flange, "sheet.flange", ["Type", "Rule"]);
form_case!(path_flange, "sheet.path_flange", ["Bend Radius"]);
form_case!(tab, "sheet.tab", []);
form_case!(hem, "sheet.hem", ["Type", "Length", "ui.sheet_gap"]);
form_case!(fold, "sheet.fold", ["Bend Line Position", "Angle", "Bend Radius"]);
form_case!(jog, "sheet.jog", ["Offset", "ui.sheet_jog.measure", "Bend Line Position", "Angle", "Bend Radius"]);
form_case!(unfold, "sheet.unfold", []);
form_case!(refold, "sheet.refold", []);
form_case!(sheet_convert, "sheet.convert", ["Rule"]);
form_case!(sheet_recognize, "sheet.recognize", ["Rule", "New Rule"]);
form_case!(boss, "plastic.boss", ["Diameter", "Height", "Hole Diameter", "Hole Depth"]);
form_case!(lip, "plastic.lip", ["Type", "Rim Edge", "Width", "Height"]);
form_case!(snap_fit, "plastic.snap_fit", ["Catch Direction", "Length", "Thickness", "Width", "Catch Depth", "Catch Length"]);
form_case!(rest, "plastic.rest", ["Shape", "Diameter", "Height"]);
form_case!(plastic_assign, "plastic.assign_rule", ["Rule"]);
form_case!(component, "component.create", ["Name"]);
form_case!(joint, "joint.create", ["Type", "Angle"]);
form_case!(as_built, "joint.as_built", ["Type"]);
form_case!(joint_origin, "joint.origin", ["Name"]);
form_case!(rigid_group, "joint.rigid_group", []);
form_case!(motion_link, "joint.motion_link", ["Joint 1", "Joint 2", "Ratio", "Offset"]);
form_case!(gear, "joint.gear", ["Gear 1", "Radius 1", "Gear 2", "Radius 2", "Ratio", "Animate"]);
form_case!(rack, "joint.rack_pinion", ["Pinion", "Radius", "Rack", "Ratio", "Animate"]);
form_case!(screw, "joint.screw", ["Screw", "Nut", "Pitch", "Ratio", "Animate"]);
form_case!(cam, "joint.cam", ["Cam", "Follower", "Type", "Animate"]);
form_case!(trace, "motion.trace", ["Joint", "From", "To", "Samples"]);

#[test]
fn registry_dialog_inventory_has_no_unclassified_feature_forms() {
    let h = fixture();
    for spec in solidcraft_engine::command_specs() {
        let Some(d) = Dialog::for_command(&h.app, spec.id) else { continue };
        assert!(super::command(&d.kind).is_some(), "{}: {:?}", spec.id, d.kind);
    }
}

/// Texts these dialogs draw themselves read in the user's language: the joints' Play button, the
/// Motion Study's Loop, the Stitch tolerance hint, the Flange type and the Emboss note.
#[test]
fn hand_drawn_dialog_texts_are_translated() {
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            _ => {}
        }
    }
    let mut h = fixture();
    h.app.preferences.language = "ja".into();
    let _japanese = solidcraft_ui_text::scope("ja");
    for (command, english) in [
        ("joint.gear", "▶ Play"),
        ("motion.study", "Loop"),
        ("surface.stitch", "tight"),
        ("sheet.flange", "Base"),
        (
            "solid.emboss",
            "Leave Target Face empty to use the face the sketch lies on, or the cylinder it touches. Pick a face if Emboss chooses the wrong one.",
        ),
    ] {
        let mut d = Dialog::for_command(&h.app, command).unwrap();
        let mut painted = Vec::new();
        for _ in 0..2 {
            let mut out = h.ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 1600.0))), ..Default::default() },
                |ui| {
                    ui.set_width(264.0);
                    ui_kit::scope(ui, |ui| {
                        rows(&mut h.app, &h.ctx, &mut d, ui);
                    });
                },
            );
            out.textures_delta.clear();
            painted.clear();
            out.shapes.iter().for_each(|shape| texts(&shape.shape, &mut painted));
        }
        assert!(!painted.iter().any(|p| p == english), "{command} paints {english:?} in Japanese: {painted:?}");
    }
}

#[test]
fn revolve_layout_fixture_builds_a_valid_solid() {
    let mut h = fixture();
    let d = representative(&h, "solid.revolve");
    let before = h.app.session.model.results.len();
    let commands = crate::dialogs::preview_commands(&h.app, &d).unwrap();
    assert!(!commands.is_empty());
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    assert!(h.app.session.model.results.len() > before);
    assert!(h.app.session.model.results.iter().all(|result| result.error.is_none()));
}

#[test]
fn new_cards_settle_before_the_first_click_in_both_layouts() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        for command in ["solid.box", "solid.revolve", "solid.shell", "joint.create"] {
            let mut h = fixture();
            h.call("ui.set", json!({"layout":mode}));
            h.call("ui.resize", json!({"width":1400,"height":950}));
            // The system's fallback faces are read on a thread (slow where large CJK faces are
            // installed) and the fonts are set up again once they are in, which can change the
            // card's text: on CI that landed between the two reads below (#21495). Read them now
            // (this waits for that thread's search) and let the app set its fonts up with them.
            crate::fonts::setup_fonts_for(&h.ctx, "en", &h.app.preferences.ui_font);
            h.frames(2);
            h.app.dialog = Some(representative(&h, command));
            // The card settles on its own; its preview (joint.create's is an error row here)
            // comes from a worker, which a loaded machine can finish a frame later.
            h.frames_after_preview(2);
            let first = scenario::rect_of("dialog:footer").unwrap();
            h.frames_after_preview(1);
            let settled = scenario::rect_of("dialog:footer").unwrap();
            assert_eq!(first, settled, "{command} {mode:?}: footer moved under the first click");
        }
    }
}

#[test]
fn the_loft_dialog_widens_its_label_column_for_the_current_language() {
    // #10620: German "Anpassung an Leitkurve" (Rail Fit) clipped to "Anpassung an Leit…" in
    // the fixed-width Loft card. The label column now measures the dialog's labels in the
    // active language and the card widens by the same amount, so the label fits and the
    // control column keeps its design width. English, whose labels fit the design, is unchanged.
    let t = Tokens::get();
    let shoot = |language: &str| {
        let mut h = fixture();
        h.call("ui.resize", json!({"width": 1400, "height": 950}));
        h.app.preferences.language = language.into();
        h.app.dialog = Some(representative(&h, "solid.loft"));
        h.frames(4);
        (h, scenario::rect_of("dialog:card").unwrap(), scenario::rect_of("dialog:label:Rail Fit").unwrap())
    };
    let (h, card, label) = shoot("de");
    let (_, english_card, english_label) = shoot("en");
    assert!(card.width() > english_card.width(), "the German card widened: {card:?} vs {english_card:?}");
    assert!(label.width() > t.form_label_width * 1.6, "past the ordinary cap: {label:?}");
    assert!(english_label.width() <= t.form_label_width * 1.6, "English keeps the design's label column: {english_label:?}");
    // The drawn galley holds the whole translation: no ellipsis.
    let drawn = h
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text.contains("Anpassung") => Some(text.galley.job.text.to_string()),
            _ => None,
        })
        .expect("the Rail Fit row drew its German label");
    assert!(drawn.contains("Leitkurve") && !drawn.contains('…'), "the label is not ellipsized: {drawn:?}");
}

#[test]
fn remaining_dialogs_keep_kit_chrome_and_cancel_restores_preview() {
    for command in [
        "weld.part.place",
        "contact.create",
        "motion.study",
        "explode.create",
        "parts.insert",
        "joint.drive",
        "inspect.interference",
        "inspect.socket_reach",
        "file.save_mesh",
        "file.export_view_dxf",
        "sheet.flat_pattern",
    ] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        let design = h.app.session.doc.to_json();
        let moves = h.app.session.pending_moves.clone();
        h.app.start(command);
        h.frames(4);
        for key in ["dialog:header", "dialog:footer", "dialog:outer"] {
            let rect = scenario::rect_of(key).unwrap_or_else(|| panic!("{command}: missing {key}"));
            assert!(rect.is_finite() && rect.is_positive() && h.ctx.content_rect().contains_rect(rect), "{command}: {key} {rect:?}");
        }
        let footer = scenario::rect_of("dialog:footer").unwrap();
        assert!(footer.contains(scenario::handle_at("dialog:cancel").unwrap()), "{command}: cancel remains in the pinned footer");
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}");
        assert_eq!(h.app.session.doc.to_json(), design, "{command}: opening/cancelling keeps the design");
        assert_eq!(h.app.session.pending_moves, moves, "{command}: cancel restores display-only moves");
    }
}

/// Interface › Dialog buttons › Top (#6708): every card made by the shared panel moves its
/// actions into the header row, with the footer's enabled states, handles and close behaviour.
#[test]
fn top_dialog_buttons_keep_every_cards_states_handles_and_close() {
    for command in [
        "weld.part.place",
        "solid.revolve",
        "solid.shell",
        "solid.box",
        "joint.create",
        "solid.thread",
        "inspect.measure",
        "contact.create",
        "motion.study",
        "explode.create",
        "parts.insert",
        "joint.drive",
        "inspect.interference",
        "inspect.socket_reach",
        "file.save_mesh",
        "file.export_view_dxf",
        "sheet.flat_pattern",
    ] {
        let mut seen = Vec::new();
        for placement in ["bottom", "top"] {
            let mut h = fixture();
            h.call("ui.resize", json!({"width":1600,"height":1200}));
            h.call("ui.prefs", json!({"dialog_buttons": placement}));
            let design = h.app.session.doc.to_json();
            h.app.start(command);
            h.frames(4);
            let header = scenario::rect_of("dialog:header").unwrap_or_else(|| panic!("{command} {placement}: no header"));
            let cancel = scenario::handle_at("dialog:cancel").unwrap_or_else(|| panic!("{command} {placement}: no cancel"));
            seen.push((
                scenario::count_of("dialog:ok:enabled"),
                scenario::rect_of("dialog:ok").is_some(),
                scenario::rect_of("dialog:apply").is_some(),
            ));
            if placement == "top" {
                assert!(scenario::rect_of("dialog:footer").is_none(), "{command}: no footer row");
                assert!(header.contains(cancel), "{command}: cancel in the header {header:?}");
                assert!(scenario::rect_of("dialog:ok").is_none_or(|ok| header.contains_rect(ok)), "{command}: OK in the header");
                assert_eq!(scenario::handle_at("dialog:close"), Some(cancel), "{command}: Cancel is the close");
            } else {
                assert!(scenario::rect_of("dialog:footer").unwrap().contains(cancel), "{command}: cancel in the footer");
            }
            h.step(&json!({"click":{"handle":"dialog:close"}})).unwrap();
            assert!(h.app.dialog.is_none(), "{command} {placement}: closed");
            assert_eq!(h.app.session.doc.to_json(), design, "{command} {placement}: closing keeps the design");
        }
        assert_eq!(seen.first(), seen.get(1), "{command}: OK and Apply as at the bottom");
    }
}

/// With the buttons at the top, OK, Enter and Esc do what they do with them at the bottom.
#[test]
fn top_dialog_buttons_apply_and_cancel_like_the_footer() {
    for how in ["click", "enter", "escape"] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.call("ui.prefs", json!({"dialog_buttons": "top"}));
        h.app.dialog = Some(representative(&h, "solid.revolve"));
        h.settle();
        assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(1.0));
        let (design, bodies) = (h.app.session.doc.to_json(), h.app.session.world_state().unwrap().bodies.len());
        let step = match how {
            "click" => json!({"click":{"handle":"dialog:OK"}}),
            "enter" => json!({"key":"Enter"}),
            _ => json!({"key":"Escape"}),
        };
        h.step(&step).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{how}: the dialog closes");
        if how == "escape" {
            assert_eq!(h.app.session.doc.to_json(), design, "Esc leaves the design as it was");
        } else {
            assert_eq!(h.app.session.world_state().unwrap().bodies.len(), bodies + 1, "{how}: the revolve is made");
        }
    }
}

/// OK and Cancel in the view's corner (#6709) do what the dialog's own do: the check applies and
/// closes, the cross cancels without a change, and the check is grey (and does nothing) whenever
/// the dialog's OK is.
#[test]
fn view_corner_ok_and_cancel_answer_the_dialog_like_its_own_buttons() {
    for how in ["ok", "cancel"] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.call("ui.prefs", json!({"view_confirm_corner": true}));
        h.app.dialog = Some(representative(&h, "solid.revolve"));
        h.settle();
        assert_eq!(scenario::count_of("view:confirm:ok:enabled"), scenario::count_of("dialog:ok:enabled"));
        assert_eq!(scenario::count_of("view:confirm:ok:enabled"), Some(1.0));
        let (design, bodies) = (h.app.session.doc.to_json(), crate::open_meshing::session_world(&h.app.session).bodies.len());
        h.step(&json!({"click":{"handle":format!("view:confirm:{how}")}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{how}: the dialog closes");
        if how == "ok" {
            assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), bodies + 1, "the check made the revolve");
        } else {
            assert_eq!(h.app.session.doc.to_json(), design, "the cross leaves the design as it was");
        }
        assert!(scenario::rect_of("view:confirm").is_none(), "{how}: no dialog and no sketch, no pair");
    }

    // A dialog whose OK is grey: so is the check, and clicking it changes nothing.
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1600,"height":1200}));
    h.call("ui.prefs", json!({"view_confirm_corner": true}));
    h.app.start("solid.shell");
    h.settle();
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0));
    assert_eq!(scenario::count_of("view:confirm:ok:enabled"), Some(0.0));
    let design = h.app.session.doc.to_json();
    h.step(&json!({"click":{"handle":"view:confirm:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_some(), "a grey check does nothing");
    assert_eq!(h.app.session.doc.to_json(), design);
    // Measure only closes: its check stays grey and the cross is its Close.
    h.app.start("inspect.measure");
    h.settle();
    assert_eq!(scenario::count_of("view:confirm:ok:enabled"), Some(0.0));
    h.step(&json!({"click":{"handle":"view:confirm:cancel"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "the cross closes Measure");
}

/// Both options at once (#6708 with #6709): the check in the view's corner greys out with the OK
/// in the title row, the pair keeps clear of the dialog, and either OK applies it.
#[test]
fn top_dialog_buttons_and_the_view_corner_agree() {
    let open = |command: &str| {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.call("ui.prefs", json!({"dialog_buttons": "top", "view_confirm_corner": true}));
        if command == "solid.revolve" {
            h.app.dialog = Some(representative(&h, command));
        } else {
            h.app.start(command);
        }
        h.settle();
        h
    };
    for (command, enabled) in [("solid.revolve", 1.0), ("solid.shell", 0.0)] {
        let _h = open(command);
        let header = scenario::rect_of("dialog:header").unwrap();
        assert!(scenario::rect_of("dialog:footer").is_none(), "{command}");
        assert!(header.contains_rect(scenario::rect_of("dialog:ok").unwrap()), "{command}: OK in the title row");
        assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(enabled), "{command}");
        assert_eq!(scenario::count_of("view:confirm:ok:enabled"), Some(enabled), "{command}: the check follows the title row's OK");
        assert!(!scenario::rect_of("view:confirm").unwrap().intersects(header), "{command}: the pair keeps clear of the dialog");
    }
    for handle in ["dialog:ok", "view:confirm:ok"] {
        let mut h = open("solid.revolve");
        let bodies = h.app.session.world_state().unwrap().bodies.len();
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{handle}: the dialog closes");
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), bodies + 1, "{handle}: the revolve is made");
    }
}

fn resized_box_editor(command: &str, params: Value) -> (Harness, u64) {
    let mut h = Harness::new();
    for (id, params) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]})),
        ("sketch.dimension", json!({"entities":["l1"],"value":40})),
        ("sketch.dimension", json!({"entities":["l2"],"value":20})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance":20})),
        (command, params),
        ("parameters.change", json!({"name":"d2","expression":"30"})),
    ] {
        h.app.run(id, params).unwrap();
    }
    let id = h.app.session.doc.features.last().unwrap().id;
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
    h.app.edit_feature(id);
    (h, id)
}

#[test]
fn blend_editor_refills_named_edges_after_sketch_resize() {
    for command in ["solid.fillet", "solid.chamfer"] {
        let (mut h, id) = resized_box_editor(command, json!({"edges":[[40,10,20],[20,20,20],[20,0,20],[0,10,20]],"radius":4,"distance":4}));
        let d = h.app.dialog.as_ref().unwrap();
        let picks = &d.inputs[0].items;
        assert_eq!(picks.len(), 4);
        assert_eq!(&d.picked_edges, picks);
        let s = &h.app.session;
        let body = s.model.state().bodies.first().unwrap().clone();
        let names = &s.doc.feature(id).unwrap().edge_names;
        for (pick, name) in picks.iter().zip(names) {
            let Sel::Edge { point, index, .. } = pick else { panic!("{pick:?}") };
            let hit = solidcraft_engine::doc::naming::locate_edge(&body, name, *point).unwrap();
            assert_eq!(*index, hit.edge);
            assert!(hit.on_point, "{command}: {point:?} must lie on the resized edge");
        }
        let commands = apply_commands(&h.app, d).unwrap();
        crate::dialogs::roll_marker(&mut h.app, None).unwrap();
        for (command, params) in commands {
            h.app.run(&command, params).unwrap();
        }
        assert_eq!(h.app.session.doc.features.last().unwrap().id, id);
        assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
    }
}

/// A surface lies on a solid's face: Edit Feature of a feature on the surface keeps it there, not
/// on the solid under the same point.
#[test]
fn surface_editor_keeps_the_surface_where_it_lies_on_a_solid() {
    for (command, params) in [
        ("surface.reverse_normal", json!({"faces": [[20, 15, 20]]})),
        ("surface.offset", json!({"faces": [[20, 15, 20]], "distance": 1})),
        ("surface.untrim", json!({"holes": [], "outer": true})),
        ("solid.split_face", json!({"faces": [[20, 15, 20]], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}})),
    ] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        h.app.run("surface.offset", json!({"faces": [[20, 15, 20]], "body": "Block", "distance": 0})).unwrap();
        let copy = h.app.session.model.state().bodies.last().unwrap().name.clone();
        let mut params = params;
        if command == "surface.untrim" {
            params["face"] = json!({"body": copy, "point": [20, 15, 20]});
        } else {
            params["body"] = json!(copy);
        }
        let id = h.app.run(command, params).unwrap()["feature"].as_u64().unwrap();
        h.app.edit_feature(id);
        let sent = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1["params"].clone();
        let body = sent.get("body").or_else(|| sent.pointer("/face/body")).and_then(Value::as_str);
        assert_eq!(body, Some(copy.as_str()), "{command}: {sent}");
    }
}

/// A plane given as origin and normal is a fixed plane, not a pick of a face near its origin:
/// Edit Feature keeps it, and OK without a change leaves the model as it was. The origin here
/// lies on another face of the box, or on none.
#[test]
fn editors_keep_a_plane_given_as_origin_and_normal() {
    let plane = |origin: [f64; 3], normal: [f64; 3]| json!({"origin": origin, "normal": normal});
    let sheet = ("surface.offset", json!({"faces": [[20, 15, 20]], "body": "Block", "distance": 5, "body_name": "Sheet"}));
    for (command, params) in [
        ("solid.split_face", json!({"faces": [[20, 15, 20]], "body": "Block", "plane": plane([5.0, 0.0, 0.0], [1.0, 0.0, 0.0])})),
        ("solid.split_face", json!({"faces": [[20, 15, 20]], "body": "Block", "plane": plane([5.0, 80.0, 80.0], [1.0, 0.0, 0.0])})),
        ("solid.draft", json!({"faces": [[0, 15, 10]], "body": "Block", "angle": 5, "neutral": plane([0.0, 0.0, 5.0], [0.0, 0.0, 1.0])})),
        ("solid.draft", json!({"faces": [[0, 15, 10]], "body": "Block", "angle": 5, "neutral": plane([80.0, 80.0, 0.0], [0.0, 0.0, 1.0])})),
        ("solid.replace_face", json!({"faces": [[20, 15, 20]], "body": "Block", "target": plane([0.0, 0.0, 25.0], [0.0, 0.0, 1.0])})),
        ("surface.trim", json!({"body": "Sheet", "keep": [20, 15, 25], "plane": plane([5.0, 0.0, 0.0], [1.0, 0.0, 0.0])})),
        ("surface.extend", json!({"body": "Sheet", "edges": [[40, 15, 25]], "up_to": plane([50.0, 0.0, 0.0], [1.0, 0.0, 0.0])})),
    ] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        if params["body"] == "Sheet" {
            h.app.run(sheet.0, sheet.1.clone()).unwrap();
        }
        let id = h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap();
        let shown = |h: &mut Harness| {
            let measured = h.app.run("inspect.measure", json!({})).unwrap();
            measured["bodies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| format!("{} {} {}", b["name"], b["kernel"]["faces"], b["area_mm2"].as_f64().unwrap().round()))
                .collect::<Vec<_>>()
        };
        let before = shown(&mut h);
        h.app.edit_feature(id);
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
        crate::dialogs::roll_marker(&mut h.app, None).unwrap();
        for (name, sent) in commands {
            h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("{command} {params}: {sent}: {e:?}"));
        }
        assert_eq!(shown(&mut h), before, "{command} {params}");
    }
}

/// Edit Feature of a Surface Extend inside a component placed away from the origin keeps its fixed
/// target plane in the frame `surface.extend` stores, so OK without a change leaves the extension
/// where it was.
#[test]
fn surface_extend_editor_keeps_a_fixed_plane_in_a_placed_component() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    h.app.run("surface.offset", json!({"faces": [[20, 15, 20]], "body": "Block", "distance": 5, "body_name": "Sheet"})).unwrap();
    let plane = json!({"origin": [50.0, 0.0, 0.0], "normal": [1.0, 0.0, 0.0]});
    h.app.run("surface.extend", json!({"body": "Sheet", "edges": [[40, 15, 25]], "up_to": plane})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    let occurrence = h.app.session.doc.occurrences.last().map(|o| o.id).unwrap_or_default();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0]})).unwrap();
    let shown = |h: &mut Harness| {
        let measured = h.app.run("inspect.measure", json!({})).unwrap();
        measured["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| format!("{} {} {}", b["name"], b["kernel"]["faces"], b["area_mm2"].as_f64().unwrap().round()))
            .collect::<Vec<_>>()
    };
    let before = shown(&mut h);
    h.app.edit_feature(id);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_or_else(|e| panic!("edit extend: {e}"));
    crate::dialogs::roll_marker(&mut h.app, None).unwrap();
    for (name, sent) in commands {
        h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("{name} {sent}: {e:?}"));
    }
    assert_eq!(shown(&mut h), before, "OK without a change moved the placed component's extension");
}

/// Edit Feature, with the root active, of a Surface Extend made from the root on a sheet in a
/// component moved 50 mm along x (#32918): the sheet (x 0...40 in its part, shown at 50...90) is
/// extended up to a fixed plane or a root block's face at x = 100. The edge and the plane are kept
/// in the sheet's frame and the face's point in the block's; the window gives them back where
/// they are shown, so OK without a change leaves the extension where it was.
#[test]
fn surface_extend_editor_from_the_root_keeps_its_picks_on_a_moved_sheet() {
    for target in ["plane", "face"] {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        h.app.run("surface.offset", json!({"faces": [[20, 15, 20]], "body": "Block", "distance": 5, "body_name": "Sheet"})).unwrap();
        let occurrence = h.app.session.doc.occurrences.last().map(|o| o.id).unwrap_or_default();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0]})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 40, "height": 20, "corner": [100, -5, 15], "body_name": "Stop"})).unwrap();
        let up_to = if target == "plane" {
            json!({"origin": [100.0, 0.0, 0.0], "normal": [1.0, 0.0, 0.0]})
        } else {
            json!({"body": "Stop", "point": [100, 15, 25]})
        };
        let id = h.app.run("surface.extend", json!({"body": "Sheet", "edges": [[90, 15, 25]], "up_to": up_to})).unwrap()["feature"].as_u64().unwrap();
        let shown = |h: &mut Harness| {
            let measured = h.app.run("inspect.measure", json!({})).unwrap();
            measured["bodies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| format!("{} {} {}", b["name"], b["kernel"]["faces"], b["area_mm2"].as_f64().unwrap().round()))
                .collect::<Vec<_>>()
        };
        let before = shown(&mut h);
        assert!(before.iter().any(|b| b.starts_with("\"Sheet\"") && b.ends_with(" 1500")), "{target}: 50 x 30: {before:?}");
        h.app.edit_feature(id);
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_or_else(|e| panic!("{target}: edit extend: {e}"));
        crate::dialogs::roll_marker(&mut h.app, None).unwrap();
        for (name, sent) in commands {
            h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("{target}: {name} {sent}: {e:?}"));
        }
        assert_eq!(shown(&mut h), before, "{target}: OK without a change moved the extension");
    }
}

/// The window filled its Edges with the point picked before a parameter raised the sheet (#38231),
/// which lay on no edge or on another one. It shows the edge the extension follows, so OK without
/// a change leaves the sheet as it was.
#[test]
fn surface_extend_editor_keeps_the_edge_a_parameter_moved() {
    for rise in ["8 mm", "10 mm", "20 mm"] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "z0", "expression": "0 mm"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": "z0", "name": "S"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [40, 0]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 20, "body_name": "Sheet"})).unwrap();
        let id = h.app.run("surface.extend", json!({"body": "Sheet", "edges": [[20, 0, 20]], "distance": 5})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("parameters.change", json!({"name": "z0", "expression": rise})).unwrap();
        let shown = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["bodies"][0]["bbox"].clone();
        let before = shown(&mut h);
        h.app.edit_feature(id);
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_or_else(|e| panic!("{rise}: edit extend: {e}"));
        crate::dialogs::roll_marker(&mut h.app, None).unwrap();
        for (name, sent) in commands {
            h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("{rise}: {name} {sent}: {e:?}"));
        }
        assert_eq!(shown(&mut h), before, "{rise}: OK without a change moved the extension");
    }
}

/// Made higher than wide, the sheet gives its top edge's number to the right-hand edge, and an
/// extension that holds its pick by that number, as releases up to 0.77.0 saved it, warns
/// of it (#37158). The window shows the edge the extension uses, through its middle (100, 0, 70). OK takes the edge shown as picked, as picking it again would: the sheet, extended
/// by 10 mm to x = 110, stays, and the warning goes.
#[test]
fn surface_extend_editor_takes_the_edge_it_shows_as_picked() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "H", "expression": "60 mm"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [100, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": "H", "body_name": "Sheet"})).unwrap();
    let id = h.app.run("surface.extend", json!({"body": "Sheet", "edges": [[50, 0, 60]], "distance": 10})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("parameters.change", json!({"name": "H", "expression": "140 mm"})).unwrap();
    let mut saved: serde_json::Value = serde_json::from_str(&h.app.session.doc.to_json()).unwrap();
    let extend = saved["features"].as_array_mut().unwrap().last_mut().unwrap();
    let name = extend["edge_names"][0].as_str().and_then(|n| n.split_once("#[rim:4:")).unwrap().0.to_string();
    extend["edge_names"] = json!([format!("{name}~3")]);
    extend.as_object_mut().unwrap().remove("numbered_edges");
    h.app.session = solidcraft_engine::Session::new(solidcraft_engine::doc::Document::from_json(&saved.to_string()).unwrap());
    let warning = |h: &Harness| h.app.session.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warning(&h).contains("[50, 0, 60] (now the edge through [100, 0, 70])"), "{}", warning(&h));
    h.app.edit_feature(id);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    crate::dialogs::roll_marker(&mut h.app, None).unwrap();
    for (name, sent) in commands {
        h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("{name} {sent}: {e:?}"));
    }
    let measured = h.app.run("inspect.measure", json!({})).unwrap();
    let max = |axis: usize| measured["bodies"][0]["bbox"]["max"][axis].as_f64().unwrap();
    assert!((max(0) - 110.0).abs() < 1e-6 && (max(2) - 140.0).abs() < 1e-6, "{measured}");
    assert_eq!(warning(&h), "");
}

/// Edit Feature of a Draft in a turned component sends its pull direction in the same world
/// frame as its fixed neutral plane, so OK without a change keeps the faces and areas.
#[test]
fn draft_editor_keeps_a_fixed_plane_in_a_turned_component() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let plane = json!({"origin": [0.0, 0.0, 5.0], "normal": [0.0, 0.0, 1.0]});
    let id = h.app.run("solid.draft", json!({"faces": [[0, 15, 10]], "body": "Block", "angle": 5, "neutral": plane})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    let occurrence = h.app.session.doc.occurrences.last().map(|o| o.id).unwrap_or_default();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "axis": [1, 0, 0], "angle": "90 deg"})).unwrap();
    let shown = |h: &mut Harness| {
        let measured = h.app.run("inspect.measure", json!({})).unwrap();
        measured["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| format!("{} {} {}", b["name"], b["kernel"]["faces"], b["area_mm2"].as_f64().unwrap().round()))
            .collect::<Vec<_>>()
    };
    let before = shown(&mut h);
    h.app.edit_feature(id);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_or_else(|e| panic!("edit draft: {e}"));
    crate::dialogs::roll_marker(&mut h.app, None).unwrap();
    for (name, sent) in commands {
        h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("{name} {sent}: {e:?}"));
    }
    assert_eq!(shown(&mut h), before, "OK without a change moved the turned component's draft");
}

/// The root owns the trim, but the moved sheet owns its fixed plane (#32940). A move of the part
/// that is not captured yet (`nudged`) places the plane too: the trim read it where the sheet is shown.
#[test]
fn trim_editor_keeps_a_fixed_plane_on_a_sheet_in_another_component() {
    use solidcraft_engine::doc::{apply_point, apply_vector};

    for (turned, nudged) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"corner":[0,0,0],"body_name":"Block"})).unwrap();
        h.app.run("surface.offset", json!({"faces":[[20,15,20]],"body":"Block","distance":5,"body_name":"Sheet"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence":"Part:1","translate":[50,0,0],"capture":true})).unwrap();
        if turned {
            h.app.run("occurrence.move", json!({"occurrence":"Part:1","axis":[0,0,1],"angle":"90 deg","capture":true})).unwrap();
        }
        if nudged {
            h.app.run("occurrence.move", json!({"occurrence":"Part:1","translate":[4,4,0],"capture":false})).unwrap();
        }
        let frame = h.app.session.active_component_frame();
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        let origin = apply_point(&frame, Vec3::new(5.0, 0.0, 0.0));
        let normal = apply_vector(&frame, Vec3::new(1.0, 0.0, 0.0));
        let keep = apply_point(&frame, Vec3::new(20.0, 15.0, 25.0));
        let plane = json!({"origin":pt(origin),"normal":pt(normal)});
        let id = h.app.run("surface.trim", json!({"body":"Sheet","keep":pt(keep),"plane":plane})).unwrap()["feature"].as_u64().unwrap();
        let area = |h: &mut Harness| {
            let measured = h.app.run("inspect.measure", json!({})).unwrap();
            let sheet = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Sheet").unwrap();
            sheet["area_mm2"].as_f64().unwrap()
        };
        assert!((area(&mut h) - 1050.0).abs() < 1e-5, "new trim: turned {turned}, nudged {nudged}");
        assert_eq!(!h.app.session.uncaptured_moves().is_empty(), nudged, "turned {turned}: only the nudge is uncaptured");
        h.app.edit_feature(id);
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        crate::dialogs::roll_marker(&mut h.app, None).unwrap();
        for (name, sent) in commands {
            h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("{name} {sent}: {e:?}"));
        }
        let after = area(&mut h);
        assert!((after - 1050.0).abs() < 1e-5, "turned {turned}, nudged {nudged}: {after} mm2 after OK");
    }
}

/// Edit Feature, from the root, of a trim of three sheets (#34049) that sit in a moved part:
/// the third sheet's point to keep is saved in the trimmed sheet's frame, as the first other
/// sheet's is, and the window sends it back where it is shown. OK without a change keeps the
/// same corner: X0 and Y0 keep their 20 x 20 quarter each, 400.
#[test]
fn trim_editor_keeps_the_further_sheets_points_in_a_moved_part() {
    use solidcraft_engine::doc::apply_point;

    for (turned, nudged) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        for (plane, name) in [("XY", "Z0"), ("YZ", "X0"), ("XZ", "Y0")] {
            let sketch = format!("{name} sketch");
            h.app.run("sketch.create", json!({"plane": plane, "name": sketch})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("surface.patch", json!({"sketch": sketch, "body_name": name})).unwrap();
        }
        h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0], "capture": true})).unwrap();
        if turned {
            h.app.run("occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "capture": true})).unwrap();
        }
        if nudged {
            h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [4, 4, 0], "capture": false})).unwrap();
        }
        let frame = h.app.session.active_component_frame();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let shown = |x: f64, y: f64, z: f64| pt(apply_point(&frame, Vec3::new(x, y, z)));
        let trim = json!({
            "body": "Z0",
            "keep": shown(5.0, 5.0, 0.0),
            "with": ["X0", "Y0"],
            "keep_with": [shown(0.0, 5.0, 5.0), shown(5.0, 0.0, 5.0)],
        });
        let id = h.app.run("surface.trim", trim).unwrap()["feature"].as_u64().unwrap();
        let areas = |h: &mut Harness| {
            let measured = h.app.run("inspect.measure", json!({})).unwrap();
            ["Z0", "X0", "Y0"].map(|name| {
                let body = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name);
                body.and_then(|b| b["area_mm2"].as_f64()).unwrap_or(f64::NAN)
            })
        };
        let quarters = |a: [f64; 3]| a.iter().all(|x| (x - 400.0).abs() < 1e-6);
        let before = areas(&mut h);
        assert!(quarters(before), "new trim: turned {turned}, nudged {nudged}: {before:?}");
        h.app.edit_feature(id);
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_or_else(|e| panic!("turned {turned}, nudged {nudged}: {e}"));
        crate::dialogs::roll_marker(&mut h.app, None).unwrap();
        for (name, sent) in commands {
            h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("turned {turned}, nudged {nudged}: {name} {sent}: {e:?}"));
        }
        assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "turned {turned}, nudged {nudged}: a feature failed");
        let after = areas(&mut h);
        assert!(quarters(after), "turned {turned}, nudged {nudged}: {after:?} after OK");
    }
}

/// Edit Feature of a trim by a solid whose points to keep are not all on a face: the box can't show
/// those, and OK without a change still keeps what the trim kept. The 40 x 40 sheet at z = 10 is
/// cut by the cube (0..20)³: 400 inside, 1200 outside. Dropping the point 50 above the sheet would
/// leave one point, which keeps the inside alone; the list of one point above the cube picks the
/// square under it, and the same point by itself keeps the outside. A new pick replaces them, and
/// taking it out again does not bring them back: OK then keeps what the box shows, the inside (400)
/// for the point still there, and asks for a point where the box is empty.
#[test]
fn trim_editor_keeps_points_that_are_on_no_face() {
    for (keep, shown, kept) in [(json!([[5, 5, 10], [-5, -5, 60]]), 1, 1600.0), (json!([[10, 10, 21]]), 0, 400.0), (json!([10, 10, 21]), 0, 1200.0)] {
        for change in ["none", "pick", "pick and unpick", "box and remove", "box and clear", "Esc and pick"] {
            let mut h = Harness::new();
            h.app.run("sketch.create", json!({"plane": "XY", "offset": 10, "name": "S"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [30, 30]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("surface.patch", json!({"sketch": "S", "body_name": "Sheet"})).unwrap();
            h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Cube"})).unwrap();
            let trim = json!({"body": "Sheet", "tool": {"body": "Cube"}, "keep": keep});
            let id = h.app.run("surface.trim", trim).unwrap()["feature"].as_u64().unwrap();
            let area = |h: &mut Harness| {
                let measured = h.app.run("inspect.measure", json!({})).unwrap();
                let sheet = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Sheet").unwrap();
                sheet["area_mm2"].as_f64().unwrap()
            };
            assert!((area(&mut h) - kept).abs() < 1e-6, "{keep}: new trim");
            h.app.edit_feature(id);
            assert_eq!(h.app.dialog.as_ref().unwrap().inputs[2].items.len(), shown, "{keep}: the points on a face are shown");
            let outside = crate::dialogs::face_sel_on(&h.app.session, Some("Sheet"), Vec3::new(-5.0, 15.0, 10.0)).unwrap();
            let s = &h.app.session;
            let d = h.app.dialog.as_mut().unwrap();
            d.active = 2;
            // The area after OK; none where the box is left empty, which OK refuses.
            let want = match change {
                "none" => Some(kept),
                "pick" => {
                    d.pick(s, outside);
                    // Beside the point still shown inside the cube, it keeps both parts.
                    Some(if shown == 1 { 1600.0 } else { 1200.0 })
                }
                "pick and unpick" => {
                    d.pick(s, outside.clone());
                    d.pick(s, outside);
                    (shown == 1).then_some(400.0)
                }
                "box and remove" => {
                    d.take_box(s, vec![outside.clone()], false);
                    d.remove_listed(s, 2, 0, &outside);
                    None
                }
                "box and clear" => {
                    d.take_box(s, vec![outside], false);
                    crate::dialogs::clear_input(d, 2);
                    None
                }
                // Esc empties a box that shows points; the same point picked again is a new pick.
                _ if shown == 1 => {
                    let was = d.inputs[2].items[0].clone();
                    assert!(d.cancel_pending_places());
                    d.pick(s, was);
                    Some(400.0)
                }
                _ => continue,
            };
            assert_eq!(d.extra.contains_key("saved_keep_points"), change == "none", "{keep}, {change}");
            let made = apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
            let Some(want) = want else {
                assert!(made.is_err(), "{keep}, {change}: an empty box must ask for a point: {made:?}");
                continue;
            };
            let commands = made.unwrap_or_else(|e| panic!("{keep}, {change}: {e}"));
            crate::dialogs::roll_marker(&mut h.app, None).unwrap();
            for (name, sent) in commands {
                assert!(sent.get("saved_keep_points").is_none(), "{sent}");
                h.app.run(&name, sent.clone()).unwrap_or_else(|e| panic!("{name} {sent}: {e:?}"));
            }
            let after = area(&mut h);
            assert!((after - want).abs() < 1e-6, "{keep}, {change}: {after}, not {want}, after OK");
        }
    }
}

/// A mutual trim has two boxes to keep, and a change to one drops its saved points alone: two
/// crossing 40 x 40 sheets, each kept by a point 3 off it.
#[test]
fn trim_editor_drops_the_saved_points_of_the_changed_box_alone() {
    for (changed, body, on, saved, other) in [
        (2, "Z0", [5.0, 5.0, 0.0], "saved_keep_points", "saved_keep_with_points"),
        (4, "X0", [0.0, 5.0, 5.0], "saved_keep_with_points", "saved_keep_points"),
    ] {
        let mut h = Harness::new();
        for (plane, name) in [("XY", "Z0"), ("YZ", "X0")] {
            let sketch = format!("{name} sketch");
            h.app.run("sketch.create", json!({"plane": plane, "name": sketch})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("surface.patch", json!({"sketch": sketch, "body_name": name})).unwrap();
        }
        let trim = json!({"body": "Z0", "keep": [5, 5, 3], "with": "X0", "keep_with": [3, 5, 5]});
        let id = h.app.run("surface.trim", trim).unwrap()["feature"].as_u64().unwrap();
        h.app.edit_feature(id);
        let pick = crate::dialogs::face_sel_on(&h.app.session, Some(body), Vec3::new(on[0], on[1], on[2])).unwrap();
        let s = &h.app.session;
        let d = h.app.dialog.as_mut().unwrap();
        assert!(d.extra.contains_key(saved) && d.extra.contains_key(other), "{body}: both points are off their sheets");
        d.active = changed;
        d.pick(s, pick.clone());
        d.pick(s, pick);
        assert!(d.inputs[changed].items.is_empty(), "{body}: the pick was taken out");
        assert!(!d.extra.contains_key(saved), "{body}: its saved points are gone");
        assert!(d.extra.contains_key(other), "{body}: the other box is as it was");
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "{body}: an empty box must ask for a point");
    }
}

/// Trim's kept fixed plane is dropped when another tool is picked, by a click or a box, so
/// deselecting the replacement does not bring the old plane back.
#[test]
fn trim_editor_drops_a_kept_fixed_plane_when_a_replacement_tool_is_picked() {
    for source in ["click", "box"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        h.app.run("surface.offset", json!({"faces": [[20, 15, 20]], "body": "Block", "distance": 5, "body_name": "Sheet"})).unwrap();
        let plane = json!({"origin": [5.0, 0.0, 0.0], "normal": [1.0, 0.0, 0.0]});
        h.app.run("surface.trim", json!({"body": "Sheet", "keep": [20, 15, 25], "plane": plane})).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        h.app.edit_feature(id);
        {
            let d = h.app.dialog.as_mut().unwrap();
            assert_eq!(d.inputs[1].items.len(), 0);
            assert!(d.extra.get("plane").is_some(), "{source}: the kept plane must be there first");
            d.active = 1;
            let tool = Sel::Plane { name: "XY".into(), feature: None };
            match source {
                "click" => d.pick(&h.app.session, tool.clone()),
                _ => d.take_box(&h.app.session, vec![tool.clone()], false),
            }
            assert!(d.extra.get("plane").is_none(), "{source}: a replacement tool drops the kept plane");
            d.pick(&h.app.session, tool);
            assert!(d.inputs[1].items.is_empty(), "{source}: the replacement was deselected");
        }
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "{source}: no tool and no kept plane must refuse");
    }
}

/// Edit Feature of a fillet on a moved part hands the command its saved setback corner where the
/// part is shown, as it hands the edges: OK without a change keeps the fillet as it was.
#[test]
fn fillet_editor_keeps_a_setback_on_a_moved_part() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let occurrence = h.app.session.doc.occurrences.last().map(|o| o.id).unwrap_or_default();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0]})).unwrap();
    // Three edges meeting at the corner shown at (80, 0, 10), a G2 patch there set back 4 mm.
    let fillet =
        json!({"edges": [[65, 0, 10], [80, 10, 10], [80, 0, 5]], "radius": 2, "corner": "g2", "setbacks": [{"vertex": [80, 0, 10], "distance": 4}]});
    let id = h.app.run("solid.fillet", fillet).unwrap()["feature"].as_u64().unwrap();
    let volume = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let before = volume(&mut h);
    h.app.edit_feature(id);
    let d = h.app.dialog.as_ref().unwrap();
    let commands = apply_commands(&h.app, d).unwrap();
    let vertex = commands.iter().find_map(|(_, p)| p.pointer("/params/setbacks/0/vertex").or_else(|| p.pointer("/setbacks/0/vertex")).cloned());
    let vertex: Option<Vec<f64>> = vertex.and_then(|v| v.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()));
    assert!(
        vertex.as_ref().is_some_and(|v| v.len() == 3 && (v[0] - 80.0).abs() < 1e-9 && v[1].abs() < 1e-9 && (v[2] - 10.0).abs() < 1e-9),
        "{commands:?}"
    );
    crate::dialogs::roll_marker(&mut h.app, None).unwrap();
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
    assert!((volume(&mut h) - before).abs() < 1e-6 * before, "the edit changed the fillet");
}

/// Edit Feature of a fillet with a radius per edge keeps each edge's own radius on OK; a changed
/// Radius field gives every edge that radius.
#[test]
fn fillet_editor_keeps_each_edges_radius() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0]})).unwrap();
    let fillet = json!({"edges": [[20, 0, 20], [20, 30, 20]], "radius": 2, "edge_radii": [2, 5], "tangent_chain": false});
    let id = h.app.run("solid.fillet", fillet).unwrap()["feature"].as_u64().unwrap();
    let params = |h: &Harness, radius: Option<&str>| {
        let mut d = h.app.dialog.clone().unwrap();
        if let (Some(typed), Kind::Fillet { radius, .. }) = (radius, &mut d.kind) {
            *radius = typed.into();
        }
        apply_commands(&h.app, &d).unwrap().remove(0).1["params"].clone()
    };
    h.app.edit_feature(id);
    assert_eq!(params(&h, None)["edge_radii"], json!(["2", "5"]));
    assert!(params(&h, Some("3 mm")).get("edge_radii").is_none());
    // A face added in the window: the command finds its edges, so no radius per edge goes.
    let face = crate::dialogs::face_sel(&h.app.session, Vec3::new(20.0, 15.0, 0.0)).unwrap();
    let mut d = h.app.dialog.clone().unwrap();
    d.inputs[0].items.push(face);
    let sent = apply_commands(&h.app, &d).unwrap().remove(0).1["params"].clone();
    assert!(sent.get("faces").is_some() && sent.get("edge_radii").is_none(), "{sent}");
}

/// Edit Feature of a bounding solid with a margin for each side keeps them on OK; a changed
/// Margin field gives every side that margin.
#[test]
fn bounding_solid_editor_keeps_each_sides_margin() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let margins = json!(["1", "2", "3", "4", "5", "6"]);
    let made = h.app.run("solid.bounding_solid", json!({"bodies": ["Block"], "margins": margins})).unwrap();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    let params = |h: &Harness, typed: Option<&str>| {
        let mut d = h.app.dialog.clone().unwrap();
        if let (Some(typed), Kind::Stock { margin }) = (typed, &mut d.kind) {
            *margin = typed.into();
        }
        apply_commands(&h.app, &d).unwrap().remove(0).1["params"].clone()
    };
    assert_eq!(params(&h, None)["margins"], margins);
    assert!(params(&h, Some("2 mm")).get("margins").is_none());
    // In an inch design OK rewords a field's bare sum; the field itself is unchanged.
    h.app.dialog = None;
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    let id = h.app.run("solid.bounding_solid", json!({"bodies": ["Block"], "margin": "1 + 1", "margins": margins})).unwrap();
    h.app.edit_feature(id["feature"].as_u64().unwrap());
    // The margins were saved with the design's unit.
    assert_eq!(params(&h, None)["margins"], json!(["1 in", "2 in", "3 in", "4 in", "5 in", "6 in"]));
}

#[test]
fn face_editor_refills_named_faces_after_sketch_resize() {
    for (command, params) in
        [("solid.shell", json!({"faces":[[20,20,10]],"thickness":2})), ("solid.draft", json!({"faces":[[20,20,10]],"neutral":"XY","angle":3}))]
    {
        let (mut h, id) = resized_box_editor(command, params);
        let d = h.app.dialog.as_ref().unwrap();
        let picks = &d.inputs[0].items;
        assert_eq!(picks.len(), 1, "{command}: the moved face must refill");
        let Sel::Face { point, .. } = picks.first().unwrap() else { panic!("{picks:?}") };
        assert!((point.y - 30.0).abs() < 1e-6, "{command}: {point:?}");
        let commands = apply_commands(&h.app, d).unwrap();
        crate::dialogs::roll_marker(&mut h.app, None).unwrap();
        for (command, params) in commands {
            h.app.run(&command, params).unwrap();
        }
        assert_eq!(h.app.session.doc.features.last().unwrap().id, id);
        assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
    }
}

/// A 40 x 20 x 20 block with a pocket 10 deep from x 10 to 30 and y 5 to `d2 - 5`, relieved by
/// `params`; then `d2` goes from 20 to 30, so the pocket's far wall moves from y 15 to y 25, and
/// the Dogbone feature is opened for editing.
fn resized_pocket_dogbone_editor(params: Value) -> (Harness, u64) {
    let mut h = Harness::new();
    for (id, params) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]})),
        ("sketch.dimension", json!({"entities":["l1"],"value":40})),
        ("sketch.dimension", json!({"entities":["l2"],"value":20})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance":20})),
        ("solid.box", json!({"corner":[10,5,10],"length":20,"width":"d2 - 10","height":10,"operation":"cut"})),
        ("solid.dogbone", params),
        ("parameters.change", json!({"name":"d2","expression":"30"})),
    ] {
        h.app.run(id, params).unwrap();
    }
    let id = h.app.session.doc.features.last().unwrap().id;
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
    h.app.edit_feature(id);
    (h, id)
}

fn apply_dogbone_editor(mut h: Harness, id: u64) {
    let d = h.app.dialog.as_ref().unwrap();
    let commands = apply_commands(&h.app, d).unwrap();
    crate::dialogs::roll_marker(&mut h.app, None).unwrap();
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    assert_eq!(h.app.session.doc.features.last().unwrap().id, id);
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
}

/// The stored bare diameter 3 (millimetres) refills as "3 mm" in an inch design, not "3", which OK
/// would read as 3 in. A bit diameter and gap typed as bare numbers there are inches: OK hands the
/// command 3.175 mm and 0.254 mm, not 0.125 mm and 0.01 mm.
#[test]
fn dogbone_editor_reads_bare_lengths_in_the_design_unit() {
    let (mut h, id) = resized_pocket_dogbone_editor(json!({"faces":[[20,10,10]],"diameter":3}));
    crate::dialogs::cancel(&mut h.app);
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.app.edit_feature(id);
    let Some(crate::dialogs::Kind::Dogbone(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no Dogbone editor") };
    assert_eq!(k.diameter, "3 mm");
    k.diameter = "0.125".into();
    // Minimal, the style with a gap.
    k.style = 1;
    k.gap = "0.01".into();
    // An edit is applied as a redefine of the feature, with the command's parameters inside.
    let (command, redefine) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().into_iter().next().unwrap();
    assert_eq!(command, "timeline.redefine", "{redefine}");
    let params = &redefine["params"];
    for (key, mm) in [("diameter", 3.175), ("gap", 0.254)] {
        let text = params[key].as_str().unwrap_or_default();
        let got = h.app.session.doc.eval(text, solidcraft_engine::doc::expr::Kind::Length).unwrap();
        assert!(text.ends_with(" in") && (got - mm).abs() < 1e-9, "{key}: {text} is {got} mm");
    }
}

/// Features made in a millimetre design keep their bare numbers, which are millimetres. After the
/// design is switched to inches, Edit Feature and OK with nothing changed must keep every size:
/// a perforation's holes, a stock's per-side margins and a tapped hole's thread depth were sent
/// back as bare numbers and read as inches (3 mm holes became 3 in).
#[test]
fn an_unchanged_edit_after_switching_to_inches_keeps_saved_millimetres() {
    let plate = [
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
        ("sketch.finish", json!({})),
        ("sheet.flange", json!({"sketch": "Base"})),
    ];
    let block = [("solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "Block"}))];
    let cases: [(&[(&str, Value)], &str, Value); 3] = [
        (&plate, "sheet.perforate", json!({"diameter": 3, "pitch": 6, "margin": 4, "pattern": "square", "cut": "model"})),
        (&block, "solid.bounding_solid", json!({"bodies": ["Block"], "margins": [1, 2, 3, 4, 5, 6]})),
        (&block, "solid.hole", json!({"position": [30, 20, 20], "thread": "M6", "depth": 12, "thread_depth": 8})),
    ];
    for (setup, command, params) in cases {
        let mut h = Harness::new();
        for (id, p) in setup {
            h.app.run(id, p.clone()).unwrap();
        }
        let id = h.app.run(command, params).unwrap()["feature"].as_u64().unwrap();
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        let sizes = |h: &Harness| {
            let doc = &h.app.session.doc;
            let inputs = doc.feature(id).unwrap().kind.inputs();
            inputs.into_iter().map(|(label, e, kind)| (label, doc.eval(&e, kind).unwrap())).collect::<Vec<_>>()
        };
        let volume = |h: &Harness| -> f64 {
            let state = h.app.session.world_state().unwrap();
            state.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum()
        };
        let (before, volume_before) = (sizes(&h), volume(&h));
        h.app.edit_feature(id);
        let d = h.app.dialog.take().expect("an editor");
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
        assert_eq!(sizes(&h), before, "{command}");
        assert!((volume(&h) - volume_before).abs() < 1e-6, "{command}: {} became {}", volume_before, volume(&h));
    }
}

#[test]
fn dogbone_editor_refills_named_edges_after_sketch_resize() {
    let (h, id) = resized_pocket_dogbone_editor(json!({"edges":[[10,5,15],[30,5,15],[30,15,15],[10,15,15]],"diameter":3}));
    let d = h.app.dialog.as_ref().unwrap();
    let picks = &d.inputs[0].items;
    assert_eq!(picks.len(), 4);
    let s = &h.app.session;
    let body = s.model.state().bodies.first().unwrap().clone();
    let names = &s.doc.feature(id).unwrap().edge_names;
    assert_eq!(names.len(), 4);
    for (pick, name) in picks.iter().zip(names) {
        let Sel::Edge { point, index, .. } = pick else { panic!("{pick:?}") };
        let hit = solidcraft_engine::doc::naming::locate_edge(&body, name, *point).unwrap();
        assert_eq!(*index, hit.edge);
        assert!(hit.on_point, "{point:?} must lie on the moved corner edge");
    }
    let far: Vec<f64> = picks[2..].iter().map(|p| if let Sel::Edge { point, .. } = p { point.y } else { f64::NAN }).collect();
    assert!(far.iter().all(|y| (y - 25.0).abs() < 1e-6), "{far:?}");
    apply_dogbone_editor(h, id);
}

#[test]
fn dogbone_editor_refills_named_faces_after_sketch_resize() {
    let (h, id) = resized_pocket_dogbone_editor(json!({"faces":[[20,10,10]],"diameter":3}));
    let d = h.app.dialog.as_ref().unwrap();
    let picks = &d.inputs[0].items;
    assert_eq!(picks.len(), 1, "the pocket's floor must refill");
    let Sel::Face { point, .. } = picks.first().unwrap() else { panic!("{picks:?}") };
    assert!((point.z - 10.0).abs() < 1e-6, "{point:?}");
    apply_dogbone_editor(h, id);
}

/// A face pick Edit Feature cannot bring back (no stored name, and its point 2 mm above the
/// pocket's floor, on no face) is not dropped: OK hands it to the command as stored, beside the
/// edge pick that did come back, and it counts as a pick, so there is no "no corners" refusal.
#[test]
fn dogbone_editor_keeps_a_pick_it_cannot_bring_back() {
    use solidcraft_engine::doc::FeatureKind;

    let (h, id) = resized_pocket_dogbone_editor(json!({"edges":[[10,5,15]],"faces":[[20,10,10]],"diameter":3}));
    let mut f = h.app.session.doc.feature(id).unwrap().clone();
    let FeatureKind::Dogbone { faces, .. } = &mut f.kind else { panic!("{:?}", f.kind) };
    faces[0].0 = Vec3::new(20.0, 10.0, 12.0);
    f.face_names.clear();
    let (crate::dialogs::Kind::Dogbone(k), inputs, extra) = crate::dialogs_dogbone::for_feature(&h.app, &f).unwrap() else {
        panic!("no Dogbone editor")
    };
    assert!(inputs[0].items.iter().all(|p| matches!(p, Sel::Edge { .. })), "{:?}", inputs[0].items);
    assert_eq!(inputs[0].items.len(), 1, "the edge comes back, the face does not");
    let commands = crate::dialogs_dogbone::commands(&h.app, &k, &inputs, &extra).unwrap();
    let [(command, params)] = commands.as_slice() else { panic!("{commands:?}") };
    assert_eq!(command, "solid.dogbone");
    assert_eq!(params["faces"], json!([[20.0, 10.0, 12.0]]), "{params}");
    assert_eq!(params["edges"].as_array().map(Vec::len), Some(1), "{params}");
    for key in ["kept_edges", "kept_faces", "kept_body"] {
        assert!(params.get(key).is_none(), "{key} must not reach the command: {params}");
    }
}

/// The dialog shows a kept pick with a button that drops it (a kept point the command refuses
/// would fail every OK): after the click, OK sends the edge that came back and no kept face, and
/// the button is gone.
#[test]
fn dogbone_editor_drops_a_kept_pick_on_request() {
    use solidcraft_engine::doc::FeatureKind;

    let (mut h, id) = resized_pocket_dogbone_editor(json!({"edges":[[10,5,15]],"faces":[[20,10,10]],"diameter":3}));
    let mut f = h.app.session.doc.feature(id).unwrap().clone();
    let FeatureKind::Dogbone { faces, .. } = &mut f.kind else { panic!("{:?}", f.kind) };
    faces[0].0 = Vec3::new(20.0, 10.0, 12.0);
    f.face_names.clear();
    let (kind, inputs, extra) = crate::dialogs_dogbone::for_feature(&h.app, &f).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    (d.kind, d.inputs, d.extra) = (kind, inputs, extra);
    h.frames(2);
    assert!(h.widget("Remove stored picks").is_some(), "the kept pick must show with its button");
    h.step(&json!({"widget":"Remove stored picks"})).unwrap();
    h.frames(2);
    assert!(h.widget("Remove stored picks").is_none(), "nothing kept is left to remove");
    let d = h.app.dialog.as_ref().unwrap();
    for key in ["kept_edges", "kept_faces", "kept_body"] {
        assert!(!d.extra.contains_key(key), "{key} must be dropped: {:?}", d.extra);
    }
    // An edit is applied as a redefine of the feature, with the command's parameters inside.
    let commands = apply_commands(&h.app, d).unwrap();
    let [(command, redefine)] = commands.as_slice() else { panic!("{commands:?}") };
    assert_eq!(command, "timeline.redefine", "{redefine}");
    let params = &redefine["params"];
    assert!(params.get("faces").is_none(), "the kept face must not reach the command: {params}");
    assert_eq!(params["edges"].as_array().map(Vec::len), Some(1), "{params}");
}

#[test]
fn draft_uses_the_picked_solid_beside_a_hidden_overlapping_mesh() {
    use solidcraft_engine::doc::{Document, MeshData, naming};

    let mesh = solidcraft_engine::kernel::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0))
        .unwrap()
        .mesh(&solidcraft_engine::kernel::MeshTolerance::chord(0.01))
        .unwrap();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "overlapping-box.stl".into(),
            meshes: vec![MeshData {
                name: "Hidden mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    let mut h = Harness::new();
    h.app.session = Session::new(doc);
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10})).unwrap();
    h.app.run("browser.visibility", json!({"items":["Hidden mesh"],"visible":false})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let hidden_mesh = state.body("Hidden mesh").unwrap().mesh();
    let body = state.bodies.iter().find(|body| !body.body.is_mesh()).unwrap();
    let target = body.name.clone();
    let point = Vec3::new(20.0, 10.0, 5.0);
    let name = naming::face_name_at_body(body, point).unwrap();
    let (index, _) = naming::face_on_body(body, &name, point).unwrap();
    h.app.session.selection = vec![Sel::Face { body: target.clone(), index, point }];
    let mut d = Dialog::for_command(&h.app, "solid.draft").unwrap();
    d.inputs[1].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    d.kind = Kind::Draft { angle: "5 deg".into(), tangent: false };
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(preview_commands(&h.app, &d).unwrap(), commands);
    let (command, params) = &commands[0];
    h.app.run(command, params.clone()).unwrap();
    assert_eq!(params["body"], target);
    let state = h.app.session.model.state();
    assert_eq!(state.bodies.len(), 2);
    assert!(state.body("Hidden mesh").unwrap().body.is_mesh());
    assert_eq!(state.body("Hidden mesh").unwrap().mesh().positions, hidden_mesh.positions);
    assert_eq!(state.body("Hidden mesh").unwrap().mesh().triangles, hidden_mesh.triangles);
    let volume = state.body(&target).unwrap().body.volume_at(0.01).unwrap();
    assert!((volume - 4000.0).abs() > 50.0, "the picked wall should taper: {volume}");
    assert!(matches!(
        &h.app.session.doc.features.last().unwrap().kind,
        FeatureKind::Draft { body: Some(body), .. } if *body == target
    ));
}

/// Draft's Angle says that it adds to the slope a wall already has (#29743), and the command's own
/// help says so in the same words. With Tangent on it does not, so there is no tip.
#[test]
fn drafts_angle_says_it_adds_to_the_walls_own_slope() {
    let h = Harness::new();
    let mut d = Dialog::for_command(&h.app, "solid.draft").unwrap();
    let fields = super::tool_definitions::fields(&mut d).unwrap();
    let tip = fields.iter().find(|field| field.id == "angle").and_then(|field| field.help).unwrap();
    assert_eq!(tip, "Added to the wall's own slope.");
    let schema = solidcraft_engine::find_command("solid.draft").unwrap().contract.unwrap().input_schema().to_value();
    assert!(schema["properties"]["angle"].to_string().contains(tip), "{schema}");
    let Kind::Draft { tangent, .. } = &mut d.kind else { panic!("expected Draft") };
    *tangent = true;
    let fields = super::tool_definitions::fields(&mut d).unwrap();
    assert_eq!(fields.iter().find(|field| field.id == "angle").unwrap().help, None);
}

#[test]
fn tangent_draft_is_optional_in_preview_and_when_editing() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Roll"})).unwrap();
    h.app.session.selection = vec![face_pick(&h, "Roll", Vec3::new(0.0, 10.0, 10.0))];
    h.app.start("solid.draft");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    let Kind::Draft { angle, .. } = &mut d.kind else { panic!("expected Draft") };
    *angle = "15 deg".into();
    h.frames(4);
    let ordinary = preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(ordinary[0].1.get("tangent").is_none());

    let toggle = json!({"click": {"handle": "dialog:ui.continuity_tangent"}});
    h.step(&toggle).unwrap();
    let d = h.app.dialog.take().unwrap();
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(preview_commands(&h.app, &d).unwrap(), commands);
    let (command, params) = &commands[0];
    assert_eq!(params["tangent"], true);
    let id = h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap();

    h.app.edit_feature(id);
    h.frames(4);
    let edited = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(edited[0].1["params"]["tangent"], true);
    h.step(&toggle).unwrap();
    let cleared = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(cleared[0].1["params"].get("tangent").is_none());
}

/// Reopening a Parting Draft keeps what it was made with: a plane given by its origin and normal
/// (inside the body, on no face) stays the plane, and a Keep undrafted wall that an upstream
/// edit moved is still kept, found by its name rather than its old point. Changing only the
/// angle then rebuilds.
#[test]
fn a_reopened_parting_draft_keeps_its_explicit_plane_and_moved_kept_wall() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [-20, -15, -10], "body_name": "Part"})).unwrap();
    let block = h.app.session.doc.features.last().unwrap().id;
    let plane = json!({"origin": [0, 0, 0], "normal": [0, 0, 1]});
    h.app.run("solid.parting_draft", json!({"plane": plane, "angle": 3, "exclude": [[20, 0, 0]]})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    // The +X wall moves from x = 20 to x = 24: its old point is now inside the block.
    h.app.run("timeline.edit", json!({"feature": block, "set": {"length": "48"}})).unwrap();
    let mut d = for_feature(&h.app, id, None).unwrap();
    assert_eq!(d.inputs[2].items.len(), 1, "the moved wall is still kept: {:?}", d.inputs[2].items);
    if let Kind::PartingDraft { angle, .. } = &mut d.kind {
        *angle = "5 deg".into();
    }
    let commands = apply_commands(&h.app, &d).unwrap();
    let (command, params) = &commands[0];
    let sent = &params["params"]["plane"];
    assert!(sent.get("origin").is_some(), "the explicit plane is sent as it was: {params}");
    h.app.run(command, params.clone()).unwrap();
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
}

#[test]
fn parting_draft_dialog_shares_the_angle_until_the_other_side_is_set() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [-20, -15, -10]})).unwrap();
    h.app.start("solid.parting_draft");
    let d = h.app.dialog.as_mut().unwrap();
    d.pick(&h.app.session, Sel::Plane { name: "XY".into(), feature: None });
    h.frames(4);
    let shared = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(shared[0].1.get("angle2").is_none());

    h.step(&json!({"click": {"handle": "dialog:ui.parting_draft.other_side"}})).unwrap();
    h.step(&json!({"text": "2 * 3 deg"})).unwrap();
    let d = h.app.dialog.take().unwrap();
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(preview_commands(&h.app, &d).unwrap(), commands);
    let (command, params) = &commands[0];
    assert_eq!(params["angle"], shared[0].1["angle"]);
    assert_eq!(params["angle2"], "2 * 3 deg");
    let id = h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap();

    let mut edit = for_feature(&h.app, id, None).unwrap();
    let Kind::PartingDraft { angle2, .. } = &mut edit.kind else { panic!("expected Parting Draft") };
    assert_eq!(angle2.as_str(), "2 * 3 deg");
    angle2.clear();
    let commands = apply_commands(&h.app, &edit).unwrap();
    let (command, params) = &commands[0];
    assert!(params["params"].get("angle2").is_none());
    h.app.run(command, params.clone()).unwrap();
    assert!(matches!(h.app.session.doc.feature(id).unwrap().kind, FeatureKind::PartingDraft { angle2: None, .. }));
}

/// With several bodies, a planar face selected before starting Parting Draft is the parting
/// plane, and its body is the body to draft.
#[test]
fn a_selected_face_is_the_parting_plane_when_there_are_several_bodies() {
    use solidcraft_engine::doc::naming;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "A"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "B"})).unwrap();
    let state = h.app.session.model.state();
    let a = state.body("A").unwrap();
    let point = Vec3::new(10.0, 10.0, 0.0);
    let name = naming::face_name_at_body(a, point).unwrap();
    let (index, _) = naming::face_on_body(a, &name, point).unwrap();
    h.app.session.selection = vec![Sel::Face { body: "A".into(), index, point }];
    let d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Face { .. }]), "{:?}", d.inputs[0].items);
    assert_eq!(d.inputs[1].items, vec![Sel::Body { name: "A".into() }]);
}

/// A face picked on a body, by a point on it.
fn face_pick(h: &Harness, body: &str, point: Vec3) -> Sel {
    use solidcraft_engine::doc::naming;
    let state = h.app.session.model.state();
    let b = state.body(body).unwrap();
    let name = naming::face_name_at_body(b, point).unwrap();
    let (index, _) = naming::face_on_body(b, &name, point).unwrap();
    Sel::Face { body: body.into(), index, point }
}

/// Parting Draft's dialog: a preselected curved face isn't taken as the parting plane; a kept
/// face of another body is refused; a reopened explicit plane shows as a fixed plane and decides
/// whether Split has two sides; and the design's XY in a moved component is the one shown.
#[test]
fn parting_draft_dialog_planes_and_kept_faces() {
    // a cylinder's side, preselected, is not a parting plane
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 0, 0], "axis": "Z", "body_name": "Post"})).unwrap();
    h.app.session.selection = vec![face_pick(&h, "Post", Vec3::new(5.0, 0.0, 5.0))];
    let d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    assert!(d.inputs[0].items.is_empty(), "{:?}", d.inputs[0].items);

    // a kept face of the body touching the drafted one is refused, not applied to it
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "A"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [20, 0, 0], "body_name": "B"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    d.inputs[1].items = vec![Sel::Body { name: "A".into() }];
    d.inputs[2].items = vec![face_pick(&h, "B", Vec3::new(20.0, 10.0, 5.0))];
    let e = apply_commands(&h.app, &d).unwrap_err();
    assert!(e.contains("Keep undrafted"), "{e}");

    // reopened with its explicit plane on the bottom face: a fixed plane, and one side only
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 30, "corner": [0, 0, 0], "body_name": "Part"})).unwrap();
    h.app.run("solid.parting_draft", json!({"plane": {"origin": [10, 10, 0], "normal": [0, 0, 1]}, "angle": 3})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    let d = for_feature(&h.app, id, None).unwrap();
    assert!(d.extra.contains_key("plane") && d.inputs[0].items.is_empty());
    let text = pick_text(&d, &h.app.session, h.app.preferences.origin_plane_names, 0, &d.inputs[0], None, false);
    assert!(!text.prompt.to_lowercase().contains("axis"), "{}", text.prompt);
    assert!(crate::dialogs::parting_draft_flat_back(&h.app, &d.inputs, d.extra.get("plane"), d.editing.map(|(id, _)| id)));

    // the design's XY picked in a component moved 10 up parts at world z = 0 (local z = -10)
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 30, "corner": [-10, -10, -15], "body_name": "Box"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 10]})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    if let Kind::PartingDraft { split, .. } = &mut d.kind {
        *split = true;
    }
    let commands = apply_commands(&h.app, &d).unwrap();
    let (command, params) = &commands[0];
    h.app.run(command, params.clone()).unwrap();
    let state = h.app.session.model.state();
    let low = state.body("Box (pos)").unwrap().body.exact_bounds().unwrap().min.z;
    assert!((low + 10.0).abs() < 1e-6, "the pos side starts at {low}, want local -10");

    // Split is offered where the command would split: the design's XY picked with the moved
    // component active crosses its block (0 to 30 locally, moved 10 down) at local z = 10,
    // though the component's own XY lies on the block's bottom
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 30, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, -10]})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    assert!(!crate::dialogs::parting_draft_flat_back(&h.app, &d.inputs, d.extra.get("plane"), d.editing.map(|(id, _)| id)));
    // the row keeps the answer for the picks it was worked out for, and works it out again when
    // they change: a saved plane at the block's own bottom only touches it
    let cache = std::cell::RefCell::new(None);
    assert!(!crate::dialogs::parting_draft_flat_back_kept(&h.app, &cache, &d.inputs, None, None));
    assert!(!crate::dialogs::parting_draft_flat_back_kept(&h.app, &cache, &d.inputs, None, None));
    // a saved explicit plane is where the view shows it: the block's bottom is 10 below XY
    let bottom = json!({"origin": [0, 0, -10], "normal": [0, 0, 1]});
    assert!(crate::dialogs::parting_draft_flat_back_kept(&h.app, &cache, &d.inputs, Some(&bottom), None));
    // and the design's XY saved as an explicit plane (local z = 10) crosses it, though read in the
    // block's own frame it would lie on the block's bottom
    let middle = json!({"origin": [0, 0, 0], "normal": [0, 0, 1]});
    assert!(!crate::dialogs::parting_draft_flat_back_kept(&h.app, &cache, &d.inputs, Some(&middle), None));
    // A placement move without capturing it works the answer out again, with the same picks and
    // saved plane: once one move is pending, a second (which leaves the count of pending moves
    // as it was) carries the block's bottom off the plane at z = 0.
    h.app.run("occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 10], "capture": false})).unwrap();
    let floor = json!({"origin": [0, 0, 0], "normal": [0, 0, 1]});
    assert!(crate::dialogs::parting_draft_flat_back_kept(&h.app, &cache, &d.inputs, Some(&floor), None), "the bottom lies on z = 0");
    h.app.run("occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 5], "capture": false})).unwrap();
    assert!(!crate::dialogs::parting_draft_flat_back_kept(&h.app, &cache, &d.inputs, Some(&floor), None), "moved off it");
}

/// The Offset Face dialog sends the body clicked where two bodies touch flush, so that body moves.
#[test]
fn offset_face_dialog_moves_the_body_clicked_where_two_bodies_touch_flush() {
    use solidcraft_engine::doc::naming;
    let mut h = Harness::new();
    // Big (40 × 30 × 20, made first) and Small (10 × 10 × 5) touch flush at Y=0.
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "operation": "new", "body_name": "Big"})).unwrap();
    h.app
        .run("solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [10, -10, 5], "operation": "new", "body_name": "Small"}))
        .unwrap();
    let state = h.app.session.model.state();
    let small = state.body("Small").unwrap();
    let point = Vec3::new(15.0, 0.0, 7.5);
    let name = naming::face_name_at_body(small, point).unwrap();
    let (index, _) = naming::face_on_body(small, &name, point).unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Small".into(), index, point }];
    let mut d = Dialog::for_command(&h.app, "solid.offset_face").unwrap();
    d.kind = Kind::OffsetFaces { distance: "2".into() };
    let commands = apply_commands(&h.app, &d).unwrap();
    let (command, params) = &commands[0];
    assert_eq!(params["body"], "Small");
    h.app.run(command, params.clone()).unwrap();
    let state = h.app.session.model.state();
    let volume = |n: &str| solidcraft_engine::kernel::measure(&state.body(n).unwrap().body).unwrap().volume;
    // Small grows to 10 × 12 × 5; Big keeps 40 × 30 × 20.
    assert!((volume("Small") - 600.0).abs() < 1e-6, "{}", volume("Small"));
    assert!((volume("Big") - 24000.0).abs() < 1e-6, "{}", volume("Big"));
}

/// #38788: a face picked before its body was hidden is not taken, and faces of two bodies are
/// refused by naming the bodies.
#[test]
fn offset_face_dialog_leaves_hidden_picks_and_names_several_bodies() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "A"})).unwrap();
    h.app
        .run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new_body", "body_name": "B"}))
        .unwrap();
    let face = |body: &str| Sel::Face { body: body.into(), index: 0, point: Vec3::ZERO };
    h.app.session.selection = vec![face("A"), face("B")];
    let d = Dialog::for_command(&h.app, "solid.offset_face").unwrap();
    assert_eq!(apply_commands(&h.app, &d).unwrap_err(), "The faces are on A, B. Pick faces of one body.");
    h.app.run("browser.visibility", json!({"items": ["B"], "visible": false})).unwrap();
    h.app.session.selection = vec![face("A"), face("B")];
    let d = Dialog::for_command(&h.app, "solid.offset_face").unwrap();
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["body"], "A");
}

/// Mouse hits on curved faces are triangle points. The dialog keeps their face identity so
/// neither name capture nor evaluation asks the approximate point to pick another face.
#[test]
fn offset_face_dialog_accepts_a_curved_display_triangle_hit() {
    use solidcraft_engine::doc::naming;
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Cylinder"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let body = state.body("Cylinder").unwrap();
    let index = body.body.face_at_point(Vec3::new(10.0, 0.0, 10.0)).unwrap().unwrap();
    let name = naming::face_names(body)[index].clone();
    let mesh = body.mesh();
    let triangle = mesh.triangles.iter().zip(&mesh.tri_face).find_map(|(t, f)| if *f as usize == index { mesh.tri(t) } else { None }).unwrap();
    let point = Vec3::from(annular_samples::triangle_centroid(triangle.map(|p| [p.x, p.y, p.z])));
    assert_eq!(body.body.face_at_point(point).unwrap(), None, "the display hit is beyond modelling tolerance");
    h.app.session.selection = vec![Sel::Face { body: "Cylinder".into(), index, point }];
    let mut d = Dialog::for_command(&h.app, "solid.offset_face").unwrap();
    d.kind = Kind::OffsetFaces { distance: "2".into() };
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(preview_commands(&h.app, &d).unwrap(), commands);
    let (command, params) = &commands[0];
    assert_eq!(params["faces"], json!([name]));
    assert_eq!(params["body"], "Cylinder");
    h.app.run(command, params.clone()).unwrap();
    let state = h.app.session.model.state();
    let body = &state.body("Cylinder").unwrap().body;
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
    assert!((0..body.face_count()).any(|f| matches!(
        solidcraft_engine::kernel::face_surface(body, f),
        Some(solidcraft_engine::kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 12.0).abs() < 1e-6
    )));
}

#[test]
fn transform_face_accepts_a_curved_display_pick_and_disables_ok_for_invalid_fields() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius":10,"height":20,"body_name":"Cylinder"})).unwrap();
    h.app.start("solid.transform_face");
    h.frames(3);
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0), "a face is required");
    let state = crate::open_meshing::session_world(&h.app.session);
    let body = state.body("Cylinder").unwrap();
    let index = body.body.face_at_point(Vec3::new(10.0, 0.0, 10.0)).unwrap().unwrap();
    let mesh = body.mesh();
    let triangle = mesh.triangles.iter().zip(&mesh.tri_face).find_map(|(t, f)| if *f as usize == index { mesh.tri(t) } else { None }).unwrap();
    let point = Vec3::from(annular_samples::triangle_centroid(triangle.map(|p| [p.x, p.y, p.z])));
    assert_eq!(body.body.face_at_point(point).unwrap(), None);
    let d = h.app.dialog.as_mut().unwrap();
    d.pick(&h.app.session, Sel::Face { body: "Cylinder".into(), index, point });
    h.frames(3);
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(1.0), "a curved pick and explicit zero motion are valid");
    let base = h.app.dialog.as_ref().unwrap().clone();
    let cmds = apply_commands(&h.app, &base).unwrap();
    assert_eq!(cmds[0].1["body"], "Cylinder");
    assert!(cmds[0].1.get("origin").is_none(), "the default pivot follows the picked face");
    h.app.session.preview(&cmds).unwrap();
    for invalid in ["empty length", "angle dimension", "zero axis", "pivot length"] {
        let mut d = base.clone();
        let Kind::TransformFace { translate, angle, axis, custom_axis, explicit_pivot, origin } = &mut d.kind else { panic!("expected face form") };
        match invalid {
            "empty length" => translate[1].clear(),
            "angle dimension" => *angle = "5 mm".into(),
            "zero axis" => {
                *axis = 3;
                *custom_axis = ["0"; 3].map(String::from);
            }
            _ => {
                *explicit_pivot = true;
                origin[0] = "bad_length".into();
            }
        }
        h.app.dialog = Some(d);
        h.frames(3);
        assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0), "{invalid}");
    }
}

/// #33734: a face of a mesh body in the Transform Face dialog gets a message that names the body
/// and Convert Mesh, not one that asks for another point.
#[test]
fn transform_face_on_a_mesh_body_names_convert_mesh() {
    let mut h = crate::preselect_tests::mesh_conversion_harness();
    h.app.start("solid.transform_face");
    h.frames(3);
    let point = Vec3::new(5.0, 10.0, 30.0);
    let d = h.app.dialog.as_mut().unwrap();
    d.pick(&h.app.session, Sel::Face { body: "Mesh".into(), index: 0, point });
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items.len(), 1, "the dialog takes the mesh face that was clicked");
    assert_eq!(apply_commands(&h.app, d).unwrap_err(), "Mesh is a mesh body. Use Convert Mesh to make it a solid first.");
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0));
}

#[test]
fn draft_rejects_faces_from_different_bodies() {
    let h = Harness::new();
    let mut d = Dialog::for_command(&h.app, "solid.draft").unwrap();
    d.inputs[0].items =
        vec![Sel::Face { body: "First".into(), index: 0, point: Vec3::ZERO }, Sel::Face { body: "Second".into(), index: 0, point: Vec3::X }];
    d.inputs[1].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    assert_eq!(apply_commands(&h.app, &d).unwrap_err(), "pick faces of one body");
}

#[test]
fn solid_pattern_quantity_arrows_step_the_count_the_command_receives() {
    let mut h = fixture();
    h.app.run("parameters.add", json!({"name":"copies","expression":"3","unit":""})).unwrap();
    for (command, key, label) in [
        ("solid.pattern.circular", "count", "Quantity"),
        ("solid.pattern.rectangular", "count1", "Quantity"),
        ("solid.pattern.path", "count", "Quantity"),
    ] {
        let mut d = representative(&h, command);
        if command == "solid.pattern.rectangular" {
            d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
        }
        h.app.dialog = Some(d);
        h.settle();
        let sent = |h: &Harness| {
            let cmds = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_or_else(|e| panic!("{command}: {e}"));
            cmds.iter().find(|(id, _)| id == command).map(|(_, p)| p[key].clone()).unwrap_or_else(|| panic!("{command}: {cmds:?}"))
        };
        let before = sent(&h).as_str().unwrap().parse::<i64>().unwrap();
        h.step(&json!({"click":{"handle":format!("dialog:{label} up")}})).unwrap();
        assert_eq!(sent(&h), json!((before + 1).to_string()), "{command}");
        let set = |h: &mut Harness, text: &str| {
            if let Some(Kind::PatternRect { count, .. } | Kind::PatternCirc { count, .. } | Kind::PathPattern { count, .. }) =
                h.app.dialog.as_mut().map(|d| &mut d.kind)
            {
                *count = text.into();
            }
            h.frames(2);
        };
        // From 1 to the document's 1000 instances.
        set(&mut h, "1");
        h.step(&json!({"click":{"handle":format!("dialog:{label} down")}})).unwrap();
        assert_eq!(sent(&h), json!("1"), "{command}");
        set(&mut h, "1000");
        h.step(&json!({"click":{"handle":format!("dialog:{label} up")}})).unwrap();
        assert_eq!(sent(&h), json!("1000"), "{command}");
        set(&mut h, "copies");
        h.step(&json!({"click":{"handle":format!("dialog:{label} up")}})).unwrap();
        assert_eq!(sent(&h), json!("copies + 1"), "{command}");
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        h.settle();
    }
}

#[test]
fn path_pattern_accepts_edges_and_offers_tangent_chain_from_each_entry() {
    let h = Harness::new();
    let direct = Dialog::for_command(&h.app, "solid.pattern.path").unwrap();
    let path = &direct.inputs[1];
    assert_eq!((path.accept, path.multi, path.chain), (CURVES | EDGES, true, Some(false)));
    for (mode, command) in [(0, "solid.pattern.rectangular"), (1, "solid.pattern.circular")] {
        let mut d = Dialog::for_command(&h.app, command).unwrap();
        switch_pattern_type(&mut d, &h.app.session, mode, 2);
        assert_eq!(&d.inputs[1], path);
        d.inputs[1].chain = Some(true);
        switch_pattern_type(&mut d, &h.app.session, 2, mode);
        switch_pattern_type(&mut d, &h.app.session, mode, 2);
        assert_eq!(d.inputs[1].chain, Some(true));
    }
}

/// #6054: the Pattern on Path dialog sends its start point (a distance, or a fraction of the
/// path's length), Orientation and Flip, and editing the pattern opens it with them again.
#[test]
fn path_pattern_dialog_sends_the_start_point_orientation_and_flip_and_reopens_with_them() {
    let mut h = fixture();
    let mut d = representative(&h, "solid.pattern.path");
    // The pattern's parameters, also when an edit sends them through timeline.redefine.
    fn sent(app: &SolveApp, d: &Dialog) -> Value {
        let commands = apply_commands(app, d).unwrap();
        let (id, p) = commands.first().cloned().unwrap();
        if id == "timeline.redefine" { p["params"].clone() } else { p }
    }
    fn set(d: &mut Dialog, to: (&str, &str, &str, bool)) {
        if let Kind::PathPattern { count, spacing, start, start_fraction, fraction } = &mut d.kind {
            (*count, *spacing, *fraction) = (to.0.into(), to.1.into(), to.3);
            *(if *fraction { start_fraction } else { start }) = to.2.into();
        }
    }
    // By default none of them is sent: the command's defaults keep today's result.
    let p = sent(&h.app, &d);
    for key in ["start", "start_fraction", "orientation", "flip"] {
        assert!(p.get(key).is_none(), "{key}: {p}");
    }
    set(&mut d, ("2", "5 mm", "10 mm", false));
    d.extra.insert("orientation".into(), json!("path"));
    d.extra.insert("flip".into(), json!(true));
    let p = sent(&h.app, &d);
    assert_eq!((&p["start"], &p["orientation"], &p["flip"]), (&json!("10 mm"), &json!("path"), &json!(true)), "{p}");
    assert!(p.get("start_fraction").is_none(), "{p}");
    set(&mut d, ("2", "5 mm", "0.25", true));
    let p = sent(&h.app, &d);
    assert_eq!(p["start_fraction"], json!("0.25"), "{p}");
    assert!(p.get("start").is_none(), "{p}");

    h.app.run("solid.pattern.path", p.clone()).unwrap();
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    let reopened = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(
        matches!(&reopened.kind, Kind::PathPattern { count, spacing, start_fraction, fraction: true, .. } if count == "2" && spacing == "5 mm" && start_fraction == "0.25"),
        "{:?}",
        reopened.kind
    );
    let again = sent(&h.app, &reopened);
    for key in ["path", "path_sketch", "count", "spacing", "start_fraction", "orientation", "flip"] {
        assert_eq!(again[key], p[key], "{key}: {again} vs {p}");
    }
}

/// A Pattern on Path made with `even_spacing`, opened in its dialog and OK'd, stays evenly
/// spaced: the dialog has no step to type, and sends `even_spacing` instead of a spacing or a
/// distance (the command refuses both together).
#[test]
fn path_pattern_dialog_edit_keeps_even_spacing() {
    let mut h = fixture();
    let d = representative(&h, "solid.pattern.path");
    let (_, mut p) = apply_commands(&h.app, &d).unwrap().first().cloned().unwrap();
    if let Value::Object(m) = &mut p {
        m.remove("spacing");
        m.remove("distance");
        m.insert("even_spacing".into(), json!(true));
    }
    h.app.run("solid.pattern.path", p).unwrap();
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    let even = |app: &SolveApp| {
        matches!(
            app.session.doc.feature(id).map(|f| &f.kind),
            Some(FeatureKind::Pattern { pattern: PatternKind::Path { even_spacing: true, .. }, .. })
        )
    };
    assert!(even(&h.app), "made evenly spaced");
    let mut reopened = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(reopened.primary().is_none(), "no step to type");
    let (cmd, full) = apply_commands(&h.app, &reopened).unwrap().first().cloned().unwrap();
    let sent = if cmd == "timeline.redefine" { full["params"].clone() } else { full.clone() };
    assert_eq!(sent["even_spacing"], json!(true), "{sent}");
    assert!(sent.get("spacing").is_none() && sent.get("distance").is_none(), "{sent}");
    h.app.run(&cmd, full).unwrap();
    assert!(even(&h.app), "still evenly spaced after the edit");
}

/// A Pattern on Path saved before the rotation-minimising frame (no `follow_frame`), opened in
/// its dialog and OK'd unchanged, keeps building what it built: the edit does not give it the
/// frame. Choosing Identical there is a new choice, and gives it.
#[test]
fn path_pattern_dialog_edit_keeps_an_older_designs_orientation() {
    let mut h = fixture();
    let mut d = representative(&h, "solid.pattern.path");
    if let Kind::PathPattern { count, spacing, .. } = &mut d.kind {
        (*count, *spacing) = ("2".into(), "5 mm".into());
    }
    d.extra.insert("orientation".into(), json!("path"));
    let (_, p) = apply_commands(&h.app, &d).unwrap().first().cloned().unwrap();
    h.app.run("solid.pattern.path", p).unwrap();
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    let follows = |app: &SolveApp| match app.session.doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Pattern { pattern: PatternKind::Path { follow_frame, .. }, .. }) => *follow_frame,
        other => panic!("not a path pattern: {other:?}"),
    };
    assert!(follows(&h.app), "a pattern made now follows the frame");
    if let Some(FeatureKind::Pattern { pattern: PatternKind::Path { follow_frame, .. }, .. }) =
        h.app.session.doc_mut().feature_mut(id).map(|f| &mut f.kind)
    {
        *follow_frame = false;
    }
    h.app.session.refresh();
    let ok = |app: &mut SolveApp, orientation: &str| {
        let mut d = crate::dialogs::for_feature(app, id, None).unwrap();
        d.extra.insert("orientation".into(), json!(orientation));
        for (command, p) in apply_commands(app, &d).unwrap() {
            assert_eq!(command, "timeline.redefine");
            app.run(&command, p).unwrap();
        }
    };
    ok(&mut h.app, "path");
    assert!(!follows(&h.app), "OK on the older pattern kept its orientation");
    ok(&mut h.app, "identical");
    assert!(follows(&h.app), "a newly chosen orientation is the one patterns get now");
}

/// The Rectangular Pattern dialog shows each direction as its own group, with its pick, Quantity,
/// Spacing and Alignment in the same order for both directions, for bodies and features alike
/// (#36068), under a heading that separates the two (#9634).
#[test]
fn rectangular_pattern_groups_each_direction_in_the_same_order() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    for features in [false, true] {
        h.app.start("solid.pattern.rectangular");
        h.frames(4);
        if features {
            mirror_object_type(&mut h, "Features");
            h.frames(2);
        }
        let objects = h.app.dialog.as_ref().unwrap().inputs[0].label;
        let group = |n: &str, rows: [&str; 3]| {
            let mut keys = vec![format!("dialog:section:Direction {n}")];
            keys.extend(rows.iter().map(|row| format!("dialog:row:{row}")));
            keys.push(format!("dialog:row:{}", if n == "1" { "Alignment" } else { "Alignment 2" }));
            keys
        };
        let mut order = vec![format!("dialog:row:{objects}")];
        order.extend(group("1", ["Direction", "Quantity", "ui.pattern_pitch"]));
        order.extend(group("2", ["Direction 2", "Quantity 2", "ui.pattern_pitch_2"]));
        let tops: Vec<f32> =
            order.iter().map(|key| scenario::rect_of(key).unwrap_or_else(|| panic!("features {features}: {key} is shown")).top()).collect();
        for (pair, keys) in tops.windows(2).zip(order.windows(2)) {
            assert!(pair[0] < pair[1], "features {features}: {} shows above {}", keys[0], keys[1]);
        }
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        h.settle();
    }
}

#[test]
fn rectangular_pattern_spacing_editors_keep_separate_focus_and_values() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
    h.app.start("solid.pattern.rectangular");
    h.frames(4);
    let mut focus_ids = Vec::new();
    for (label, text) in [("ui.pattern_pitch", "13 mm"), ("ui.pattern_pitch_2", "29 mm"), ("ui.pattern_pitch", "41 mm")] {
        h.step(&json!({"click":{"handle":format!("dialog:{label}")}})).unwrap();
        focus_ids.push(h.ctx.memory(|m| m.focused()).expect("spacing expression received focus"));
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":text})).unwrap();
        h.frames(2);
    }
    assert_ne!(focus_ids[0], focus_ids[1]);
    assert_eq!(focus_ids[0], focus_ids[2]);
    let Kind::PatternRect { spacing, spacing2, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected a rectangular pattern") };
    assert_eq!((spacing.as_str(), spacing2.as_str()), ("41 mm", "29 mm"));
}

/// w531: a coloured pick box low in a dense form (the Weld panel's), with next to no room left under it:
/// the box whole in its row, its three rows all in view, the colour bars beside their text. A row is 28 and
/// takes the spacing of 8 twice, so the third ends 2 x 44 + 28 = 116 under the first's top (it showed 64).
#[test]
fn coloured_pick_box_and_list_are_whole_low_in_a_dense_form_w531() {
    use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickColour, PickList, PickOutcome};
    let h = Harness::new();
    let label = |index: usize| format!("Face {index}");
    let mut output = h.ctx.run_ui(egui::RawInput::default(), |ui| {
        let mut outcome = PickOutcome::default();
        let pick = GeometryPick {
            label: "Faces",
            prompt: "Selected",
            help: "",
            active: false,
            filled: true,
            available: true,
            clearable: true,
            expanded: None,
            chain: None,
            listed: Some(PickList {
                count: 3,
                label: &label,
                detail: None,
                tone: None,
                missing: 0,
                lit: None,
                turn: None,
                flip: false,
                rows: Some(4),
            }),
            colour: Some(PickColour::FirstAxis),
        };
        let room = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(300.0, 60.0));
        let mut form = crate::tool_form::groups::region(ui, room, "dense");
        crate::tool_form::render(&mut form, [Field::accessory("test_pick", Accessory::GeometryPick(&pick, &mut outcome))]);
    });
    output.textures_delta.clear();
    let at = |key: &str| scenario::rect_of(key).unwrap_or_else(|| panic!("{key} is shown"));
    let (row, field) = (at("dialog:control:Faces"), at("dialog:field:Faces"));
    assert!(row.expand(0.5).contains_rect(field), "the box {field:?} is cut by its row {row:?}");
    let (first, third, view) = (at("dialog:list:Faces:0"), at("dialog:list:Faces:2"), at("dialog:list_view:Faces"));
    assert!((third.bottom() - first.top() - 116.0).abs() < 0.5, "{first:?} {third:?}");
    assert!(third.bottom() <= view.bottom() + 0.5, "the third row {third:?} is cut by the list {view:?}");
    let ink = solidcraft_theme::Tokens::get().principal_axis_1;
    let bars: Vec<egui::Rect> = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(bar) if bar.fill == ink => Some(bar.rect),
            _ => None,
        })
        .collect();
    assert_eq!(bars.len(), 4, "the box's and one for each row");
    assert!(bars.iter().skip(1).all(|bar| bar.right() < first.left()), "over the first letter of {first:?}: {bars:?}");
}

#[test]
fn picked_geometry_list_resolves_only_visible_labels() {
    use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickList, PickOutcome};
    let h = Harness::new();
    let count = 50_000;
    let calls = std::cell::Cell::new(0);
    let label = |index: usize| {
        calls.set(calls.get() + 1);
        format!("Face {index}")
    };
    for expanded in [false, true] {
        let mut output = h.ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut outcome = PickOutcome::default();
            let pick = GeometryPick {
                label: "Faces",
                prompt: "Selected",
                help: "",
                active: true,
                filled: true,
                available: true,
                clearable: true,
                expanded: Some(expanded),
                chain: None,
                listed: expanded.then_some(PickList {
                    count,
                    label: &label,
                    detail: None,
                    tone: None,
                    missing: 0,
                    lit: None,
                    turn: None,
                    flip: false,
                    rows: None,
                }),
                colour: None,
            };
            crate::tool_form::render(ui, [Field::accessory("test_pick", Accessory::GeometryPick(&pick, &mut outcome))]);
        });
        output.textures_delta.clear();
        if expanded {
            assert!((1..=16).contains(&calls.get()), "{} labels resolved for {count} picks", calls.get());
        } else {
            assert_eq!(calls.get(), 0);
        }
    }
}

fn coil_plane_coordinates(h: &Harness, point: &Value) -> [f64; 3] {
    std::array::from_fn(|k| {
        let value = point.get(k).or_else(|| point.get(["x", "y", "z"][k])).expect("a point or direction coordinate");
        value.as_f64().unwrap_or_else(|| {
            h.app.session.doc.eval(value.as_str().expect("a coordinate expression"), solidcraft_engine::doc::expr::Kind::Length).unwrap()
        })
    })
}

/// Plane picks place a primitive Coil; they are not sketch profiles. Both Browser rows and
/// viewport picks must reach the same preview and the command run by the dialog's OK button.
fn assert_coil_plane_pick(plane: &str, z: f64) {
    for browser in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.set_origin_shown(true);
        if plane == "Plane1" {
            h.app.run("construct.plane.offset", json!({"base":"XY", "offset":z, "name":plane})).unwrap();
        }
        h.call("ui.camera", json!({"target":[0,0,z], "distance":150}));
        h.step(&json!({"start":"solid.coil"})).unwrap();
        h.frames(4);
        if browser {
            let row = format!("row:{plane}");
            if scenario::handle_at(&row).is_none() {
                let folder = if plane == "Plane1" { "Construction" } else { "Origin" };
                h.step(&json!({"click":{"handle":format!("fold:{folder}")}})).unwrap();
                h.frames(2);
            }
            h.step(&json!({"click":{"handle":row}})).unwrap();
        } else {
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("a visible viewport"));
            let target = if plane == "XY" {
                crate::viewport::origin_plane_target(&h.app, &proj, plane).expect("the visible XY origin plane")
            } else {
                let (_, _, quad) =
                    crate::viewport::construction_quads(&h.app).into_iter().find(|(name, _, _)| name == plane).expect("the construction plane quad");
                let middle = (quad[0] + quad[1] + quad[2] + quad[3]) / 4.0;
                // Quarter centres stay well inside the rendered quad and clear of its axes.
                quad.into_iter()
                    .map(|corner| (middle + corner) / 2.0)
                    .find(|point| {
                        proj.to_screen(*point).is_some_and(|pixel| {
                            matches!(crate::viewport::pick(&h.app, &proj, pixel).first(), Some(crate::viewport::Hit::Plane { name, .. }) if name == plane)
                        })
                    })
                    .expect("an unobscured interior of the construction plane")
            };
            let pixel = proj.to_screen(target).expect("the plane target projects into the view");
            assert!(
                matches!(crate::viewport::pick(&h.app, &proj, pixel).first(), Some(crate::viewport::Hit::Plane { name, .. }) if name == plane),
                "the viewport click must hit {plane} before testing Coil placement"
            );
            h.step(&json!({"click":{"world":[target.x,target.y,target.z]}})).unwrap();
        }
        h.settle();
        let dialog = h.app.dialog.as_ref().expect("Coil remains open after the plane pick");
        let commands = crate::dialogs::preview_commands(&h.app, dialog).unwrap();
        let (command, params) = commands.iter().find(|(id, _)| id == "solid.coil").expect("Coil preview command");
        assert_eq!(command, "solid.coil");
        let base = coil_plane_coordinates(&h, params.get("base").expect("the picked plane places the Coil base"));
        for (value, expected) in base.into_iter().zip([0.0, 0.0, z]) {
            assert!((value - expected).abs() < 1e-9, "{plane}, Browser={browser}: {params}");
        }
        let axis = coil_plane_coordinates(&h, params.get("axis").expect("the picked plane supplies the Coil axis"));
        assert_eq!(axis, [0.0, 0.0, 1.0], "{plane}, Browser={browser}: {params}");
        assert!(params.get("sketch").is_none(), "a placement plane must not become a profile: {params}");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{plane}, Browser={browser}: OK applies the Coil");
        let measured = h.app.run("inspect.measure", json!({})).unwrap();
        assert_eq!(measured["body_count"], json!(1));
        let body = &measured["bodies"][0];
        assert_eq!(body["closed"], json!(true));
        // Default four turns at pitch 8, centred circular section of diameter 3: the
        // coil extends 1.5 below the base and 32 + 1.5 above it, translated by the pick.
        for (side, expected) in [("min", z - 1.5), ("max", z + 33.5)] {
            let actual = body["bbox"][side][2].as_f64().unwrap();
            assert!((actual - expected).abs() < 1e-6, "{plane}, Browser={browser}: {measured}");
        }
    }
}

#[test]
fn coil_plane_pick_uses_the_xy_origin_plane() {
    assert_coil_plane_pick("XY", 0.0);
}

#[test]
fn coil_plane_pick_uses_an_offset_construction_plane() {
    assert_coil_plane_pick("Plane1", 50.0);
}

/// A stale plane pick is refused by the real Coil command builder in the interface language.
#[test]
fn coil_missing_plane_error_uses_the_interface_language() {
    let h = Harness::new();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "RemovedCoilPlane".into(), feature: None }];
    for (language, expected) in
        [("en", "The selected plane is unavailable. Pick a plane again."), ("ja", "選択した平面は使用できません。平面を選び直してください。")]
    {
        let _language = solidcraft_ui_text::scope(language);
        let error = apply_commands(&h.app, &d).unwrap_err();
        assert_eq!(error, expected, "{language}: the Coil command builder localizes its refusal");
        assert_eq!(crate::dialogs::shown_error(&error), expected, "{language}: the dialog keeps the localized refusal");
    }
}

/// Plane placement supplies the Direction shown in the existing field. A later typed direction
/// overrides that normal; clearing the field restores it, for each shared selection entry point.
#[test]
fn coil_plane_direction_shows_its_normal_and_keeps_a_later_typed_direction() {
    for selection in 0..3 {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("construct.plane.offset", json!({"base":"YZ", "offset":50, "name":"Plane1"})).unwrap();
        let plane = Sel::Plane { name: "Plane1".into(), feature: None };
        let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
        d.extra.insert("axis".into(), json!("Y"));
        match selection {
            0 => d.pick(&h.app.session, plane),
            1 => d.take_box(&h.app.session, vec![plane], false),
            _ => {
                h.app.session.selection = vec![plane];
                d = Dialog::for_command(&h.app, "solid.coil").unwrap();
            }
        }
        assert!(d.extra.get("axis").is_none(), "a new plane replaces the saved direction, selection={selection}");
        h.app.dialog = Some(d);
        h.frames(4);
        let params = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
        let original = params(&h);
        assert_eq!(coil_plane_coordinates(&h, &original["base"]), [50.0, 0.0, 0.0], "{original}");
        assert_eq!(coil_plane_coordinates(&h, &original["axis"]), [1.0, 0.0, 0.0], "{original}");
        h.step(&json!({"expect":{"shown":json!([1.0,0.0,0.0]).to_string()}})).unwrap();
        let design = h.app.session.doc.to_json();
        h.step(&json!({"click":{"handle":"dialog:ui.direction"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"Z"})).unwrap();
        h.frames(2);
        let typed = params(&h);
        assert_eq!(typed["axis"], json!("Z"), "typing Direction must affect the command: {typed}");
        assert_eq!(coil_plane_coordinates(&h, &typed["base"]), [50.0, 0.0, 0.0], "{typed}");
        h.step(&json!({"click":{"handle":"dialog:ui.direction"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"key":"Backspace"})).unwrap();
        h.frames(2);
        let cleared = params(&h);
        assert_eq!(coil_plane_coordinates(&h, &cleared["axis"]), [1.0, 0.0, 0.0], "clearing restores the plane normal: {cleared}");
        assert_eq!(coil_plane_coordinates(&h, &cleared["base"]), [50.0, 0.0, 0.0], "{cleared}");
        assert_eq!(h.app.session.doc.to_json(), design, "Direction edits change only the preview");
    }
}

/// An explicit Axis pick keeps supplying its own line when the placement input holds a plane.
#[test]
fn coil_axis_pick_keeps_its_origin_and_direction_with_a_plane_selected() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("construct.plane.offset", json!({"base":"XY", "offset":50, "name":"Plane1"})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a":{"point":[20,10,-20]},"b":{"point":[40,10,-20]},"name":"CoilAxis"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "Plane1".into(), feature: None }];
    d.active = 1;
    d.pick(&h.app.session, Sel::Axis { name: "CoilAxis".into(), feature: None });
    assert_eq!(d.inputs[0].items, vec![Sel::Plane { name: "Plane1".into(), feature: None }]);
    for commands in [crate::dialogs::preview_commands(&h.app, &d).unwrap(), apply_commands(&h.app, &d).unwrap()] {
        let (_, p) = commands.iter().find(|(id, _)| id == "solid.coil").expect("the Coil command");
        assert_eq!(p["axis"], json!("CoilAxis"), "the explicit axis stays linked: {p}");
        assert_eq!(coil_plane_coordinates(&h, &p["base"]), [20.0, 10.0, -20.0], "{p}");
        assert!(p.get("sketch").is_none(), "the placement plane is not a profile: {p}");
    }
}

/// A newly picked world plane is distinct from an unchanged saved component-local placement,
/// even when both serialise to the same numbers. Preview and OK must use the picked plane.
#[test]
fn editing_a_coil_in_a_moved_component_uses_the_picked_world_plane() {
    use solidcraft_engine::doc::{FeatureKind, apply_point, apply_vector};

    for turned in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        let owner = h.app.run("component.create", json!({"name":"Owner", "grounded":false})).unwrap();
        let component = owner["component"].as_u64().unwrap();
        h.app
            .run(
                "solid.coil",
                json!({"name":"Coil", "body_name":"Spring", "base":[0,0,0], "axis":[0,0,1],
                   "diameter":40, "revolutions":4, "pitch":8, "section_size":3}),
            )
            .unwrap();
        let id = h.app.session.doc.find_feature("Coil").unwrap().id;
        assert_eq!(h.app.session.doc.feature(id).unwrap().component, component, "the Coil belongs to the component being moved");
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        h.app
            .run(
                "occurrence.move",
                json!({"occurrence":owner["occurrence"], "translate":[10,0,0], "axis":[0,1,0],
                   "angle":if turned { "90 deg" } else { "0 deg" }}),
            )
            .unwrap();
        let frame = h.app.session.placed_document().component_transform(component);
        assert!((apply_point(&frame, Vec3::ZERO) - Vec3::new(10.0, 0.0, 0.0)).len() < 1e-9);
        if turned {
            assert!((apply_vector(&frame, Vec3::Z) - Vec3::X).len() < 1e-9);
        }
        h.app.edit_feature(id);
        h.frames(3);
        let plane = crate::dialogs::plane_by_name(&h.app.session, "XY").expect("the picked world XY plane");
        assert_eq!(plane.origin, Vec3::ZERO, "Edit Feature resolves XY at the world origin");
        assert_eq!(plane.normal(), Vec3::Z, "the picked plane has the world Z normal");
        let saved = h.app.dialog.as_ref().expect("the Coil editor");
        assert_eq!(coil_plane_coordinates(&h, &saved.extra["base"]), [0.0, 0.0, 0.0]);
        assert_eq!(coil_plane_coordinates(&h, &saved.extra["axis"]), [0.0, 0.0, 1.0]);
        {
            let dialog = h.app.dialog.as_mut().expect("the Coil editor");
            assert!(dialog.editing.is_some_and(|(edited, _)| edited == id));
            assert_eq!(dialog.extra["base"].as_array().map(Vec::len), Some(3), "saved placement uses its existing coordinate-list form");
            assert_eq!(dialog.extra["axis"].as_array().map(Vec::len), Some(3));
            dialog.pick(&h.app.session, Sel::Plane { name: "XY".into(), feature: None });
            assert_eq!(dialog.inputs[0].items, vec![Sel::Plane { name: "XY".into(), feature: None }]);
        }
        let commands = preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, "timeline.redefine");
        let params = &commands[0].1["params"];
        assert_eq!(coil_plane_coordinates(&h, &params["base"]), [0.0, 0.0, 0.0]);
        assert_eq!(coil_plane_coordinates(&h, &params["axis"]), [0.0, 0.0, 1.0]);
        let before = h.app.session.doc.to_json();
        let preview = h.app.session.preview_world(&commands).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before, "preview preserves the design");
        assert_eq!(preview.after.bodies.len(), 1);
        let bounds = preview.after.bodies[0].mesh().bounds();
        assert!(bounds.center().x.abs() < 1e-5 && bounds.center().y.abs() < 1e-5, "world-plane preview, turned={turned}: {bounds:?}");
        assert!((bounds.min.z + 1.5).abs() < 1e-5 && (bounds.max.z - 33.5).abs() < 1e-5, "world Z preview, turned={turned}: {bounds:?}");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "OK applies the Coil edit");
        let FeatureKind::Coil { base, axis, .. } = &h.app.session.doc.feature(id).unwrap().kind else { panic!("the edited Coil") };
        let local = h.app.session.doc.eval_point(base).unwrap();
        let frame = h.app.session.placed_document().component_transform(component);
        assert!(apply_point(&frame, local).len() < 1e-9, "the applied base lies at world XY, turned={turned}");
        let local_axis = axis.each_ref().map(|component| h.app.session.doc.eval(component, solidcraft_engine::doc::expr::Kind::Unitless).unwrap());
        let local_axis = solidcraft_engine::doc::unit_direction(Vec3::from(local_axis)).unwrap();
        assert!((apply_vector(&frame, local_axis) - Vec3::Z).len() < 1e-9, "the applied axis follows world XY, turned={turned}");
        assert_eq!(h.app.session.world_state().unwrap().bodies[0].mesh().bounds(), bounds, "OK matches the actual world preview");
    }
}

/// Total length is a solid pattern choice and keeps its value when reopened.
#[test]
fn rectangular_pattern_total_length_sends_and_reopens() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
    d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    d.extra.insert("distance1".into(), json!("count_total"));
    if let Kind::PatternRect { count, extent, .. } = &mut d.kind {
        *count = "3".into();
        *extent = "59.74 mm".into();
    }
    let commands = apply_commands(&h.app, &d).unwrap();
    let (id, p) = &commands[0];
    assert_eq!(p["distance1"], "count_total");
    assert_eq!(p["extent1"], "59.74 mm");
    assert!(p.get("spacing1").is_none());
    h.app.dialog = Some(d);
    h.settle();
    assert!(scenario::rect_of("dialog:extent1").is_some());
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.app.run(id, p.clone()).unwrap();
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.call("ui.editFeature", json!({"feature": name}));
    h.settle();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.extra.get("distance1"), Some(&json!("count_total")));
    assert!(matches!(&d.kind, Kind::PatternRect { count, extent, .. } if count == "3" && extent == "59.74 mm"));
}

/// Each direction's Distance Type (#8523): the dialog shows the rows that type takes and sends
/// only the values it uses (Quantity and Extent: Quantity and Extent; Spacing and Extent:
/// Spacing, Extent and Copy at the end), and a pattern made with them opens with them again.
#[test]
fn rectangular_pattern_distance_type_sends_what_it_uses_and_reopens() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
    d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    d.inputs[2].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    d.extra.insert("distance1".into(), json!("count_extent"));
    d.extra.insert("distance2".into(), json!("spacing_extent"));
    d.extra.insert("copy_at_end2".into(), json!(true));
    if let Kind::PatternRect { count, extent, spacing2, extent2, .. } = &mut d.kind {
        *count = "5".into();
        *extent = "80 mm".into();
        *spacing2 = "15 mm".into();
        *extent2 = "40 mm".into();
    }
    let commands = apply_commands(&h.app, &d).unwrap();
    let (id, p) = &commands[0];
    assert_eq!(id, "solid.pattern.rectangular");
    assert_eq!((&p["distance1"], &p["count1"], &p["extent1"]), (&json!("count_extent"), &json!("5"), &json!("80 mm")), "{p}");
    assert_eq!((&p["distance2"], &p["spacing2"], &p["extent2"]), (&json!("spacing_extent"), &json!("15 mm"), &json!("40 mm")), "{p}");
    assert_eq!(p["copy_at_end2"], json!(true), "{p}");
    assert!(p.get("spacing1").is_none() && p.get("count2").is_none(), "only the values each type uses: {p}");
    h.app.dialog = Some(d);
    h.settle();
    for row in ["ui.pattern_distance_type", "ui.pattern_extent", "ui.pattern_distance_type_2", "ui.pattern_extent_2", "ui.pattern_copy_at_end_2"] {
        assert!(scenario::rect_of(&format!("dialog:row:{row}")).is_some(), "{row} is shown");
    }
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.settle();
    // Made and opened again: the same distance types, values and Copy at the end.
    h.app.run(id, p.clone()).unwrap();
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.call("ui.editFeature", json!({"feature": name}));
    h.settle();
    let d = h.app.dialog.as_ref().expect("the pattern opens to edit");
    assert_eq!(d.extra.get("distance1"), Some(&json!("count_extent")));
    assert_eq!(d.extra.get("distance2"), Some(&json!("spacing_extent")));
    assert_eq!(d.extra.get("copy_at_end2"), Some(&json!(true)));
    assert!(
        matches!(&d.kind, Kind::PatternRect { count, extent, spacing2, extent2, .. }
            if count == "5" && extent == "80 mm" && spacing2 == "15 mm" && extent2 == "40 mm"),
        "{:?}",
        d.kind
    );
}

/// Quantity and List: the dialog shows a Spacing List row in place of Spacing and sends
/// the gaps typed between semicolons as a list, each with its unit; a pattern made with them
/// opens with them again, and with no canvas value (a list is no one length to drag).
#[test]
fn rectangular_pattern_spacing_list_sends_its_gaps_and_reopens() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
    d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    d.extra.insert("distance1".into(), json!("count_list"));
    if let Kind::PatternRect { count, list, .. } = &mut d.kind {
        *count = "5".into();
        *list = " 50 mm;60;; 70,5 mm ".into();
    }
    assert!(d.primary().is_none(), "no canvas value for a spacing list");
    let commands = apply_commands(&h.app, &d).unwrap();
    let (id, p) = &commands[0];
    assert_eq!(id, "solid.pattern.rectangular");
    assert_eq!(p["distance1"], json!("count_list"), "{p}");
    assert_eq!(p["count1"], json!("5"), "{p}");
    let gaps = p["spacing_list1"].as_array().cloned().unwrap_or_default();
    assert_eq!(gaps.len(), 3, "empty entries are dropped: {p}");
    assert_eq!(gaps[0], json!("50 mm"), "{p}");
    assert!(p.get("spacing1").is_none() && p.get("extent1").is_none(), "only the values the type uses: {p}");
    h.app.dialog = Some(d);
    h.settle();
    assert!(scenario::rect_of("dialog:row:ui.pattern_spacing_list").is_some(), "the Spacing List row is shown");
    assert!(scenario::rect_of("dialog:row:ui.pattern_pitch").is_none(), "no Pitch row");
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.settle();
    h.app.run(id, p.clone()).unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 5);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.call("ui.editFeature", json!({"feature": name}));
    h.settle();
    let d = h.app.dialog.as_ref().expect("the pattern opens to edit");
    assert_eq!(d.extra.get("distance1"), Some(&json!("count_list")));
    let Kind::PatternRect { list, .. } = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(list.split(';').count(), 3, "{list}");
    assert!(list.starts_with("50 mm; "), "{list}");
}

#[test]
fn editing_a_rectangular_pattern_previews_skipped_copies_and_keeps_them_omitted_on_ok() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Seed"})).unwrap();
    let result =
        h.app.run("solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "skip": [3]})).unwrap();
    let pattern = result["feature"].as_u64().unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 2);

    h.app.edit_feature(pattern);
    let dialog = h.app.dialog.as_ref().unwrap();
    assert!(dialog.pattern_skip_active(), "the saved exclusion is immediately available to restore");
    let commands = preview_commands(&h.app, dialog).unwrap();
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
    let preview = crate::preview::compute(&h.app.session, &commands, colors).unwrap();
    assert!((preview.bounds.max.x - 50.0).abs() < 1.0e-8, "the preview reaches the skipped last copy");

    let apply = apply_commands(&h.app, dialog).unwrap();
    // The third instance of a one-direction pattern is grid position (2, 0).
    assert_eq!(apply[0].1["params"]["skip"], json!([[[0, 2, 0]]]));
    assert_eq!(h.app.session.preview(&apply).unwrap().after.bodies.len(), 2);
}

/// #37664: a button per skipped instance, on one row, made the dialog as wide as all of them and
/// took OK out of the window. They wrap, and past a few rows they scroll.
#[test]
fn many_skipped_instances_leave_the_pattern_dialog_its_size() {
    let open = |skip: Vec<u32>| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Seed"})).unwrap();
        let params =
            json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 7, "spacing1": 5, "dir2": [0, 1, 0], "count2": 15, "spacing2": 5, "skip": skip});
        let made = h.app.run("solid.pattern.rectangular", params).unwrap();
        h.app.edit_feature(made["feature"].as_u64().unwrap());
        h.frames(4);
        h.settle();
        // Leave room for the Restore rows.
        h.step(&json!({"click": {"handle": "dialog:section:Direction 2"}})).unwrap();
        h.frames(2);
        h
    };
    let few = open(vec![2]).app.viewport.dialog_rect.expect("the pattern window");
    let mut h = open((2..=61).collect());
    let many = h.app.viewport.dialog_rect.expect("the pattern window");
    assert!((many.width() - few.width()).abs() < 1.0, "{} wide with one skipped, {} with 60", few.width(), many.width());
    let row = crate::ui_kit::row_height();
    assert!(many.height() < few.height() + 6.0 * row, "{} high with one skipped, {} with 60", few.height(), many.height());
    let [x, y] = h.at(&json!({"handle": "dialog:OK"})).unwrap();
    assert!(many.contains(egui::pos2(x as f32, y as f32)), "OK is in the dialog");
    // The first buttons stand whole beside or below each other.
    let rects: Vec<egui::Rect> = (2..=5).map(|n| solidcraft_ui_registry::rect_of(&format!("pattern:restore:{n}")).unwrap()).collect();
    assert!(rects.iter().all(|r| r.left() >= many.left() && r.right() <= many.right()), "{rects:?} in {many:?}");
    assert!(rects.iter().all(|r| (r.width() - rects[0].width()).abs() < 4.0), "none is cut short: {rects:?}");
    assert!(rects[3].top() > rects[0].top(), "they wrap: {rects:?}");
    // In a window tall enough to show them without scrolling the dialog, one is clicked.
    h.call("ui.resize", json!({"width": 1600, "height": 1600}));
    h.frames(6);
    h.settle();
    h.step(&json!({"click": {"handle": "pattern:restore:2"}})).unwrap();
    let left = crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap());
    assert_eq!((left.len(), left[0]), (59, 3));
}

#[test]
fn pattern_skip_uses_the_viewports_selection_shape_modifiers_and_navigation() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Seed"})).unwrap();
    h.app
        .run(
            "solid.pattern.rectangular",
            json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20, "skip": [4],
            "body_name_template": "Copy {i}", "body_name_start": 7, "name": "Copies"}),
        )
        .unwrap();
    h.call("ui.editFeature", json!({"feature": "Copies"}));
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [36, 5, 0], "distance": 150}));
    h.frames(4);
    // The new distance rows also take space in the open Direction 2 section.
    h.step(&json!({"click": {"handle": "dialog:section:Direction 2"}})).unwrap();
    let skipped = |h: &Harness| crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap());
    assert_eq!(skipped(&h), [4]);

    let two = json!({"handle": "pattern:instance:2"});
    let three = json!({"handle": "pattern:instance:3"});
    let [x, y] = h.at(&two).unwrap();
    let rect = h.app.viewport.rect.unwrap();
    let proj = crate::viewport::projection(&h.app, rect);
    assert!(matches!(
        crate::viewport::pick_cached(&mut h.app, &proj, egui::pos2(x as f32, y as f32)).as_slice(),
        [crate::viewport::Hit::PatternOpening { handle: 2 }]
    ));
    h.app.preferences.selection_shift_add_only = true;
    h.step(&json!({"click": two})).unwrap();
    h.step(&json!({"click": two, "shift": true})).unwrap();
    assert_eq!(skipped(&h), [2, 4], "add-only Shift keeps the skipped marker");
    h.step(&json!({"click": three, "shift": true})).unwrap();
    h.step(&json!({"click": two, "ctrl": true})).unwrap();
    assert_eq!(skipped(&h), [3, 4], "Primary toggles the marker off the list");
    h.app.preferences.selection_shift_add_only = false;
    h.step(&json!({"click": three, "shift": true})).unwrap();
    assert_eq!(skipped(&h), [4], "default Shift also toggles");

    let [x, y] = h.at(&two).unwrap();
    let [left, right, top, bottom] = [x - 14.0, x + 14.0, y - 14.0, y + 14.0];
    let diagonal = json!([[left, top], [right, bottom]]);
    h.call("ui.set", json!({"lassoSelect": true}));
    h.step(&json!({"drag": diagonal})).unwrap();
    assert_eq!(skipped(&h), [4], "a straight lasso encloses nothing");
    h.step(&json!({"drag": [[left, top], [right, top], [right, bottom], [left, bottom], [left, top]]})).unwrap();
    assert_eq!(skipped(&h), [2, 4], "the shared lasso takes the enclosed marker");
    h.call("ui.set", json!({"lassoSelect": false}));
    h.step(&json!({"drag": diagonal})).unwrap();
    assert_eq!(skipped(&h), [4], "the same diagonal now draws a box");
    h.step(&json!({"drag": [[right, y - 4.0], [x - 1.0, y + 4.0]]})).unwrap();
    assert_eq!(skipped(&h), [2, 4], "the shared crossing box takes the marker it touches");
    h.app.preferences.selection_shift_add_only = true;
    h.step(&json!({"drag": diagonal, "shift": true})).unwrap();
    assert_eq!(skipped(&h), [2, 4], "the add-only modifier also works for a box");
    h.app.preferences.selection_shift_add_only = false;
    h.step(&json!({"drag": diagonal, "shift": true})).unwrap();
    assert_eq!(skipped(&h), [4], "the toggle modifier can restore a boxed marker");
    h.step(&json!({"click": two})).unwrap();

    h.app.preferences.navigation.nav = "alias".into();
    let camera = h.app.cam;
    h.step(&json!({"drag": diagonal, "shift": true, "alt": true})).unwrap();
    assert_ne!(h.app.cam, camera, "Alias's navigation chord still moves the view");
    assert_eq!(skipped(&h), [2, 4], "navigation does not edit the skip list");
    h.step(&json!({"click": {"handle": "pattern:restore:2"}})).unwrap();
    assert_eq!(skipped(&h), [4]);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["body_name_template"], "Copy {i}");
    assert_eq!(commands[0].1["params"]["body_name_start"], 7);
}

#[test]
fn coil_axis_field_passes_named_and_custom_directions_with_a_profile() {
    let mut h = fixture();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    let sketch = crate::open_meshing::session_world(&h.app.session).sketches[0].feature;
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.app.dialog = Some(d);
    h.frames(3);
    let params = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    assert!(params(&h).get("axis").is_none(), "the command defaults to Z");
    for (text, expected) in [("X", json!("X")), ("Y", json!("Y")), ("Z", json!("Z")), ("[1, 2, 3]", json!([1, 2, 3]))] {
        h.step(&json!({"click":{"handle":"dialog:ui.direction"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":text})).unwrap();
        h.frames(2);
        let p = params(&h);
        assert_eq!(p["axis"], expected);
        assert_eq!(p["sketch"], json!(sketch));
        assert_eq!(p["profiles"], json!([0]));
    }
}

#[test]
fn coil_profile_stays_active_after_a_profile_pick() {
    let h = fixture();
    let sketch = crate::open_meshing::session_world(&h.app.session).sketches[0].feature;
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.active = 0;
    d.pick(&h.app.session, Sel::Profile { sketch, index: 0 });
    assert_eq!(d.active, 0, "the optional Axis is not visited, so the next profile click replaces this one");
    d.pick(&h.app.session, Sel::Profile { sketch, index: 0 });
    assert_eq!(d.inputs[0].items, vec![Sel::Profile { sketch, index: 0 }]);
    assert!(d.inputs[1].items.is_empty());
}

#[test]
fn coil_picks_reference_axes_in_the_browser_and_viewport() {
    for browser in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.placement_handles = true;
        h.app.tree.collapsed.insert("c0/features".into());
        let axis =
            h.app.run("construct.axis.two_points", json!({"a":{"point":[20,10,-20]},"b":{"point":[20,10,20]},"name":"CoilAxis"})).unwrap()["feature"]
                .as_u64()
                .unwrap();
        h.app.start("solid.coil");
        h.call("ui.dialogInput", json!({"index":1}));
        h.frames(4);
        let target = if browser { json!({"handle":"row:CoilAxis"}) } else { json!({"world":[20,10,-20]}) };
        h.step(&json!({"click":target})).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[1].items, vec![Sel::Axis { name: "CoilAxis".into(), feature: Some(axis) }], "browser: {browser}");
        let commands = apply_commands(&h.app, d).unwrap();
        assert_eq!(commands[0].1["axis"], axis.to_string());
        assert_eq!(commands[0].1["base"], json!([20.0, 10.0, -20.0]));
        h.call("ui.dialogInput", json!({"index":0}));
        h.frames(2);
        assert!(crate::scenario::handle_at("primitive:position").is_some(), "an axis pick is not a sketch profile");
    }
}

#[test]
fn coil_keeps_the_selected_edge_and_occurrence_when_the_occurrence_moves() {
    let mut h = Harness::new();
    let component = h.app.run("component.create", json!({"name":"Block"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Box"})).unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    let mut frame = solidcraft_engine::doc::IDENTITY;
    frame[3][0] = 150.0;
    let occurrence = h.app.session.doc_mut().add_occurrence(component, 0, frame).unwrap();
    let state = h.app.session.model.state();
    let world_body = h.app.session.doc.world_body_name(&state, "Box", component, &[occurrence]);
    let body = state.body("Box").unwrap();
    // The corner also lies on a horizontal edge that appears earlier than the named vertical edge.
    let mesh = body.mesh();
    let mut incident = mesh.edges.iter().enumerate().filter(|(_, points)| points.contains(&Vec3::ZERO));
    let (first, _) = incident.next().unwrap();
    let (index, _) = incident.find(|(_, points)| points.contains(&Vec3::new(0., 0., 10.))).unwrap();
    assert!(index > first);
    let axial_span = |body: &solidcraft_engine::doc::ModelBody| {
        let bounds = body.body.exact_bounds().unwrap();
        bounds.max.z - bounds.min.z
    };
    for (point, coil_name) in [(Vec3::new(150., 0., 5.), "Middle Coil"), (Vec3::new(150., 0., 0.), "Corner Coil")] {
        let edge = Sel::Edge { body: world_body.clone(), index, point };
        let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
        d.active = 1;
        d.pick(&h.app.session, edge);
        let mut commands = apply_commands(&h.app, &d).unwrap();
        let (command, params) = &mut commands[0];
        let axis = params["axis"].clone();
        assert_eq!(axis["type"], "placed_edge");
        assert_eq!(axis["body"], "Box");
        assert_eq!(axis["path"], json!([occurrence]));
        assert!(axis["name"].as_str().is_some_and(|name| !name.is_empty()), "{axis}");
        params["body_name"] = json!(coil_name);
        params["diameter"] = json!(40);
        params["section_size"] = json!(2);
        params["pitch"] = json!(8);
        params["revolutions"] = json!(2);
        let coil = h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap();

        let state = h.app.session.model.state();
        let body = state.body(coil_name).unwrap();
        assert!((axial_span(body) - 18.).abs() < 1e-6);
        assert!(body.body.exact_bounds().unwrap().min.x > 100.);
        let d = for_feature(&h.app, coil, None).unwrap();
        assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Edge { body, index: i, .. }] if body == &world_body && *i == index));
        assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["params"]["axis"], axis);
    }

    let name = solidcraft_engine::doc::naming::edge_names(body)[index].clone();
    let legacy = h
        .app
        .run(
            "solid.coil",
            json!({
                "axis": {"type":"edge","at":[150,0,0],"name":name},
                "diameter":40,"section_size":2,"pitch":8,"revolutions":2,"body_name":"Legacy Coil"
            }),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let state = h.app.session.model.state();
    let legacy_body = state.body("Legacy Coil").unwrap();
    assert!((axial_span(legacy_body) - 18.).abs() < 1e-6);
    assert!(legacy_body.body.exact_bounds().unwrap().min.x > 100.);
    let d = for_feature(&h.app, legacy, None).unwrap();
    assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Edge { body, index: i, .. }] if body == &world_body && *i == index));

    frame[3][0] += 100.0;
    h.app.session.doc_mut().occurrences.iter_mut().find(|item| item.id == occurrence).unwrap().transform = frame;
    h.app.session.refresh();
    let state = h.app.session.model.state();
    for name in ["Middle Coil", "Corner Coil"] {
        let body = state.body(name).unwrap();
        assert!((axial_span(body) - 18.).abs() < 1e-6);
        assert!(body.body.exact_bounds().unwrap().min.x > 200.);
    }

    h.app.run("component.activate", json!({"component":component,"occurrence":occurrence,"path":[occurrence]})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.active = 1;
    d.pick(&h.app.session, Sel::Edge { body: world_body, index, point: Vec3::new(250., 0., 0.) });
    let mut commands = apply_commands(&h.app, &d).unwrap();
    let (command, params) = &mut commands[0];
    assert_eq!(params["axis"]["author_path"], json!([occurrence]));
    params["body_name"] = json!("Component Coil");
    h.app.run(command, params.clone()).unwrap();
    let state = h.app.session.model.state();
    let coil = state.body("Component Coil").unwrap();
    assert_eq!(coil.component, component);
    assert!(coil.body.exact_bounds().unwrap().min.x.abs() < 80.);
}

#[test]
fn coil_uses_the_world_line_of_a_straight_3d_wire() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let wire = h.app.run("sketch.line3d", json!({"points":[[5,7,3],[5,7,13]]})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.active = 1;
    d.pick(&h.app.session, Sel::SketchCurve { id: wire, sketch: Some(sketch) });
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1["axis"], json!({"origin":[5.0,7.0,3.0],"dir":[0.0,0.0,1.0]}));
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
}

#[test]
fn coil_requires_an_explicit_profile_when_the_sketch_has_several_regions() {
    let (mut h, sketch, _) = repeated_profile_fixture();
    h.app.session.selection = vec![Sel::Feature { id: sketch }];
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    assert!(!d.pick_sketch(&h.app.session, sketch));
    d.take_sketch_profile(&h.app.session, sketch);
    assert!(d.inputs[0].items.is_empty());

    d.pick(&h.app.session, Sel::Profile { sketch, index: 1 });
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1["sketch"], sketch);
    assert_eq!(commands[0].1["profiles"], json!([1]));
}

#[test]
fn coil_edits_keep_whole_sketch_profiles_until_the_user_picks_them_explicitly() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[9,-0.5],"p1":[10,0.5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let feature =
        h.app.run("solid.coil", json!({"sketch":sketch,"profiles":"all","axis":"Y","pitch":8,"revolutions":2})).unwrap()["feature"].as_u64().unwrap();
    let s = &h.app.session;
    let profile = Sel::Profile { sketch, index: 0 };
    let edit_profiles = |d: &Dialog| apply_commands(&h.app, d).unwrap()[0].1["params"]["profiles"].clone();
    let mut d = for_feature(&h.app, feature, None).unwrap();
    assert_eq!(edit_profiles(&d), json!("all"));

    d.active = 0;
    d.pick(s, profile.clone());
    assert_eq!(edit_profiles(&d), json!([0]));

    let mut d = for_feature(&h.app, feature, None).unwrap();
    d.active = 0;
    d.take_box(s, vec![profile.clone()], false);
    assert_eq!(edit_profiles(&d), json!([0]));

    let mut d = for_feature(&h.app, feature, None).unwrap();
    d.remove_listed(s, 0, 0, &profile);
    assert!(d.profile_selection_changed);
}

#[test]
fn coil_edits_keep_the_expressions_of_an_axis_origin() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"axis_offset","expression":"20 mm"})).unwrap();
    let axis = json!({"origin":["axis_offset", 0, 0], "dir":[0, 0, 1]});
    let feature =
        h.app.run("solid.coil", json!({"axis":axis,"diameter":10,"pitch":8,"revolutions":2,"section_size":2})).unwrap()["feature"].as_u64().unwrap();
    let d = for_feature(&h.app, feature, None).unwrap();
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1["params"]["axis"]["origin"][0], json!("axis_offset"), "{}", commands[0].1);
    for (cmd, params) in commands {
        h.app.run(&cmd, params).unwrap();
    }
    h.app.run("parameters.change", json!({"name":"axis_offset","expression":"30 mm"})).unwrap();
    let f = h.app.session.doc.feature(feature).unwrap();
    let FeatureKind::Coil { axis_ref: Some(AxisRef::Line { origin, .. }), .. } = &f.kind else { panic!("a Coil about a line: {:?}", f.kind) };
    assert_eq!(h.app.session.doc.eval_point(origin).unwrap(), Vec3::new(30.0, 0.0, 0.0));
}

/// Edit Coil never shows a saved axis as JSON (#29824). A line saved as a point and a direction
/// (typed as a command, or a straight 3D sketch line picked in the window) and an edge whose body
/// was deleted have no pick: the Axis row holds them and its tooltip says what they are, there is
/// no Direction field for them, and OK on the untouched window keeps the coil's axis and body.
#[test]
fn coil_edit_describes_a_saved_line_or_a_lost_edge_in_words() {
    fn shows_json(h: &Harness) -> Vec<String> {
        let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
        nodes.iter().flat_map(|(_, n)| [n.label(), n.value()]).flatten().filter(|t| t.contains("{\"")).map(str::to_owned).collect()
    }
    fn measured(h: &mut Harness) -> Value {
        h.app.session.execute("inspect.measure", &json!({})).unwrap()["total"].clone()
    }
    /// Opens Edit Coil on `feature`, checks what the window shows and returns the Axis tooltip.
    fn edit(h: &mut Harness, feature: u64, case: &str) -> String {
        h.app.edit_feature(feature);
        h.frames(4);
        assert_eq!(shows_json(h), Vec::<String>::new(), "{case}: no JSON in the window");
        assert!(scenario::handle_at("dialog:ui.direction").is_none(), "{case}: the Axis row holds the axis, no Direction field");
        assert!(h.widget("Custom Axis").is_some(), "{case}: the Axis row names a custom axis");
        let d = h.app.dialog.as_ref().unwrap();
        let unresolved = unresolved_coil_axis(d, &h.app.session);
        pick_text(d, &h.app.session, h.app.preferences.origin_plane_names, 1, &d.inputs[1], None, unresolved).help
    }
    /// The coil as saved and the design's measures, taken before the window opens.
    fn saved(h: &mut Harness, feature: u64) -> (Value, Value) {
        (serde_json::to_value(&h.app.session.doc.feature(feature).unwrap().kind).unwrap(), measured(h))
    }
    /// OK on the untouched window keeps the saved axis and the body.
    fn ok_keeps(h: &mut Harness, feature: u64, case: &str, before: (Value, Value)) {
        h.settle();
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{case}: OK closes the window");
        let after = saved(h, feature);
        assert_eq!(after.0, before.0, "{case}: the coil is saved as it was");
        assert_eq!(after.1, before.1, "{case}: the same body");
    }

    let mut h = Harness::new();
    h.app.home.open = false;
    // The issue's model: a profile cut as a thread about a line through (0, 60, 0).
    h.app.run("solid.cylinder", json!({"base":[0,60,0],"radius":10,"height":30,"body_name":"Shaft","name":"Shaft"})).unwrap();
    h.app.run("sketch.create", json!({"plane":{"origin":[0,60,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"Section"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[9,4],"p1":[10.5,5.5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let line = json!({"origin":[0,60,0],"dir":[0,0,1]});
    let thread = h
        .app
        .run(
            "solid.coil",
            json!({"sketch":"Section","axis":line,"revolutions":3,"pitch":6,"operation":"cut","targets":["Shaft"],"body_name":"Spring","name":"Thread"}),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let before = saved(&mut h, thread);
    let help = edit(&mut h, thread, "profile about a line");
    assert_eq!(help, "Custom axis\nOrigin: (0 mm, 60 mm, 0 mm)\nDirection: (0, 0, 1)\nClick to select a replacement axis");
    ok_keeps(&mut h, thread, "profile about a line", before);

    // A coil of its own section about a line.
    let primitive = h
        .app
        .run(
            "solid.coil",
            json!({"axis":{"origin":[100,0,0],"dir":[0,0,1]},"diameter":10,"pitch":8,"revolutions":2,"section_size":2,"body_name":"P2"}),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let before = saved(&mut h, primitive);
    let help = edit(&mut h, primitive, "primitive about a line");
    assert_eq!(help, "Custom axis\nOrigin: (100 mm, 0 mm, 0 mm)\nDirection: (0, 0, 1)\nClick to select a replacement axis");
    ok_keeps(&mut h, primitive, "primitive about a line", before);

    // A straight 3D sketch line picked in the Coil window is saved as a line.
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let wire = h.app.run("sketch.line3d", json!({"points":[[405,7,3],[405,7,13]]})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.active = 1;
    d.pick(&h.app.session, Sel::SketchCurve { id: wire, sketch: Some(sketch) });
    let commands = apply_commands(&h.app, &d).unwrap();
    assert!(commands[0].1["axis"]["origin"].is_array(), "{}", commands[0].1);
    let wound = h.app.run(&commands[0].0, commands[0].1.clone()).unwrap()["feature"].as_u64().unwrap();
    let before = saved(&mut h, wound);
    let help = edit(&mut h, wound, "3D sketch line");
    assert!(help.starts_with("Custom axis\nOrigin: (405 mm, 7 mm, ") && help.contains("\nDirection: (0, 0, 1)\n"), "{help}");
    ok_keeps(&mut h, wound, "3D sketch line", before);

    // An edge of a box, then the box deleted: the edge is no longer found.
    h.app.run("solid.box", json!({"base":[600,0,0],"length":10,"width":10,"height":10,"body_name":"Box","name":"BoxF"})).unwrap();
    let state = h.app.session.model.state();
    let body = state.body("Box").unwrap();
    let names = solidcraft_engine::doc::naming::edge_names(body);
    let (index, ends) = body
        .mesh()
        .edges
        .iter()
        .enumerate()
        .find(|(i, p)| p.len() == 2 && (p[0].x - p[1].x).abs() < 1e-9 && (p[0].y - p[1].y).abs() < 1e-9 && !names[*i].is_empty())
        .map(|(i, p)| (i, [p[0], p[1]]))
        .unwrap();
    let mid = (ends[0] + ends[1]) * 0.5;
    let edge = json!({"type":"edge","at":[mid.x,mid.y,mid.z],"name":names[index]});
    let about_edge = h.app.run("solid.coil", json!({"axis":edge,"diameter":40,"section_size":2,"pitch":8,"revolutions":2,"body_name":"P7"})).unwrap()
        ["feature"]
        .as_u64()
        .unwrap();
    h.app.run("timeline.delete", json!({"feature":"BoxF"})).unwrap();
    let help = edit(&mut h, about_edge, "edge of a deleted body");
    let at = [mid.x, mid.y, mid.z].map(|v| crate::length_input::shown(&h.app.session.doc, v)).join(", ");
    assert_eq!(help, format!("Custom axis\nThe edge or face at ({at})\nClick to select a replacement axis"));
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(apply_commands(&h.app, d).unwrap()[0].1["params"]["axis"], edge, "OK keeps the saved edge for a new pick to replace");
}

#[test]
fn coil_keeps_face_placement_until_the_user_picks_an_axis() {
    use solidcraft_engine::doc::naming;
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Pin"})).unwrap();
    let point = Vec3::new(5.0, 0.0, 4.0);
    let world = crate::open_meshing::session_world(&h.app.session);
    let body = world.body("Pin").unwrap();
    let name = naming::face_name_at_body(body, point).unwrap();
    let (index, _) = naming::face_on_body(body, &name, point).unwrap();
    let pick = Sel::Face { body: "Pin".into(), index, point };
    let (origin, _) = axis_of(&h.app, &pick).unwrap();
    assert_ne!(origin, point);
    h.app.session.selection = vec![pick.clone()];
    let d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    assert!(d.inputs[1].items.is_empty());
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["base"], pt(point));

    let mut d = d;
    d.active = 1;
    d.pick(&h.app.session, pick.clone());
    assert_eq!(d.inputs[1].items, vec![pick]);
    assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["base"], pt(origin));
}

/// Coil from an end face: with the Axis field active, a click on a shaft's flat top takes the face
/// itself (not a placement on it), fills Diameter with its round edge's, and the coil cut from
/// there grooves the shaft's wall with the triangle section.
#[test]
fn coil_starts_from_a_picked_end_face_and_takes_its_diameter() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Shaft"})).unwrap();
    h.app.start("solid.coil");
    h.call("ui.dialogInput", json!({"index":1}));
    h.frames(4);
    h.step(&json!({"click":{"world":[5, 5, 40]}})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Face { body, .. }] if body == "Shaft"), "{:?}", d.inputs[1].items);
    let Kind::Primitive { fields, .. } = &d.kind else { panic!("a coil dialog") };
    assert_eq!(fields.iter().find(|(k, _)| *k == "diameter").map(|(_, v)| v.as_str()), Some("40 mm"));
    d.extra.insert("section".into(), json!("triangle"));
    d.extra.insert("reversed".into(), json!(true));
    if let Kind::Primitive { operation, .. } = &mut d.kind {
        *operation = OPS.iter().position(|o| *o == "cut").unwrap();
    }
    let d = h.app.dialog.as_ref().unwrap();
    let commands = apply_commands(&h.app, d).unwrap();
    let axis = &commands[0].1["axis"];
    assert!(axis.get("face").is_some() || axis["type"] == "face", "the face is the reference: {axis}");
    let before = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
    let after = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!(after < before, "the triangle groove cuts the shaft: {before} -> {after}");
}

#[test]
fn coil_picks_origin_axes_and_reverses_without_changing_clockwise() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.start("solid.coil");
    h.app.set_origin_shown(true);
    h.call("ui.dialogInput", json!({"index":1}));
    h.frames(4);
    assert!(h.app.origin_visible());
    h.step(&json!({"click":{"axis":"X"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, vec![Sel::Axis { name: "X".into(), feature: None }]);
    h.step(&json!({"click":{"handle":"dialog:Reverse Direction"}})).unwrap();
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["axis"], json!({"type":"world","axis":"X"}));
    assert_eq!(commands[0].1["reversed"], true);
    assert_ne!(commands[0].1.get("clockwise"), Some(&json!(true)));
}

#[test]
fn coil_and_revolve_share_axis_pick_filters_and_origin_visibility() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for command in ["solid.revolve", "solid.coil"] {
        h.app.dialog = Some(Dialog::for_command(&h.app, command).unwrap());
        h.app.dialog.as_mut().unwrap().active = 1;
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].accept, selection::AXIS_PICKS);
        h.app.set_origin_shown(false);
        // A hidden Origin's axes come back while the axis is picked, its planes stay hidden (#28555).
        assert!(h.app.origin_visible(), "{command} offers the origin axes while its axis is picked");
        assert_eq!(crate::viewport::origin_axes(&h.app).len(), 3, "{command}: every origin axis");
        assert!(crate::viewport::origin_planes(&h.app).is_empty(), "{command} keeps hidden origin planes hidden");
        h.app.set_origin_shown(true);
        assert!(h.app.origin_visible(), "{command} respects a shown origin");
    }
}

#[test]
fn coil_and_revolve_keep_the_owner_of_a_picked_sketch_line() {
    let h = fixture();
    let state = h.app.session.world_state().unwrap();
    let profile = state.sketches[0].feature;
    let owner = state.sketches.last().unwrap();
    let line = owner.sketch.curves[0].id.clone();
    for command in ["solid.revolve", "solid.coil"] {
        let mut d = Dialog::for_command(&h.app, command).unwrap();
        d.inputs[0].items = vec![Sel::Profile { sketch: profile, index: 0 }];
        d.inputs[1].items = vec![Sel::SketchCurve { sketch: Some(owner.feature), id: line.clone() }];
        let commands = apply_commands(&h.app, &d).unwrap();
        let params = &commands[0].1;
        assert_eq!(params["axis"], json!({"sketch":owner.feature,"curve":line}), "{command}");
    }
}

#[test]
fn coil_and_revolve_keep_the_owner_of_a_collinear_axis() {
    let mut h = Harness::new();
    let owner = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,10],[0,0]],"construction":true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let profile = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,10]],"construction":true})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[2,2],"p1":[4,4]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    for command in ["solid.coil", "solid.revolve"] {
        let mut d = Dialog::for_command(&h.app, command).unwrap();
        d.inputs[0].items = vec![Sel::Profile { sketch: profile, index: 0 }];
        for (sketch, expected) in [(owner, json!({"sketch":owner,"curve":"l1"})), (profile, json!("l1"))] {
            d.inputs[1].items = vec![Sel::SketchCurve { sketch: Some(sketch), id: "l1".into() }];
            let commands = apply_commands(&h.app, &d).unwrap();
            assert_eq!(commands[0].1["axis"], expected, "{command}");
        }
    }
}

/// Two cylinders touch along a line. A round face picked on that line is the face that was
/// clicked: the point alone names the first body's face there (#20586).
#[test]
fn a_round_face_picked_as_an_axis_where_two_faces_touch_is_the_clicked_face() {
    use solidcraft_engine::doc::naming;
    let mut h = Harness::new();
    for (name, x) in [("First", 0), ("Second", 10)] {
        h.app.run("solid.cylinder", json!({"base":[x,0,0],"radius":5,"height":10,"operation":"new","body_name":name})).unwrap();
    }
    // Far from both cylinders, so the revolve makes a body of its own about either axis.
    let profile = h.app.run("sketch.create", json!({"plane":"XZ"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[40,1],"p1":[42,3]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let touch = Vec3::new(5.0, 0.0, 5.0);
    let state = crate::open_meshing::session_world(&h.app.session);
    let second = state.body("Second").unwrap();
    let index = second.body.face_at_point(touch).unwrap().unwrap();
    let name = naming::face_names(second)[index].clone();
    assert!(state.body("First").unwrap().body.face_at_point(touch).unwrap().is_some(), "both side faces hold the pick");
    let mut d = Dialog::for_command(&h.app, "solid.revolve").unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: profile, index: 0 }];
    d.inputs[1].items = vec![Sel::Face { body: "Second".into(), index, point: touch }];
    let commands = apply_commands(&h.app, &d).unwrap();
    let axis = commands[0].1["axis"].clone();
    let bodies = h.app.session.model.state().bodies.len();
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    let state = h.app.session.model.state();
    assert_eq!(state.bodies.len(), bodies + 1, "the revolve is a body of its own");
    let ring = state.bodies.iter().find(|b| !["First", "Second"].contains(&b.name.as_str())).unwrap();
    let bounds = ring.body.exact_bounds().unwrap();
    let centre = (bounds.min + bounds.max) * 0.5;
    assert!((centre.x - 10.0).abs() < 1e-6 && centre.y.abs() < 1e-6, "turned about the second cylinder's axis: {centre:?}");
    assert_eq!(axis["name"], json!(name), "the axis names the clicked face: {axis}");
}

/// #35622: a 90 x 68 x 6 plate with its long side drawn as two lines that meet at x = 10, 3.8e-8 mm off straight, and
/// a Rib and a Coil along that side's bottom edge, picked at x = 40. Once the right corner moves up by 3, each is
/// where it is in a plate drawn so from the start: along the sloped piece, not along the straight one.
#[test]
fn a_rib_and_a_coil_along_an_edge_of_a_merged_side_stay_on_the_piece_picked() {
    let made = |corner: f64, command: &str| {
        let mut h = Harness::new();
        let joint = -44.000000038;
        let outline = json!([[45, corner], [10, joint], [-45, -44], [-45, 24], [10, 24], [45, 24]]);
        h.app.run("sketch.create", json!({"plane":"XY","name":"S"})).unwrap();
        h.app.run("sketch.line", json!({"points":outline,"closed":true})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,joint],[10,24]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"sketch":"S","profiles":"all","distance":6,"operation":"new","body_name":"Plate"})).unwrap();
        let across = json!({"origin":[30,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]});
        let sketch = h.app.run("sketch.create", json!({"plane":across,"name":"R"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points":[[50,0],[60,0]],"ids":["r1"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let point = Vec3::new(40.0, -44.0 + (corner + 44.0) * 30.0 / 35.0, 0.0);
        let state = crate::open_meshing::session_world(&h.app.session);
        let (index, _) = state.body("Plate").unwrap().body.nearest_edge(point, 1e-3).unwrap().unwrap();
        let mut d = Dialog::for_command(&h.app, command).unwrap();
        if let Kind::Rib { direction, depth, new_body, .. } = &mut d.kind {
            (*direction, *depth, *new_body) = (2, "5 mm".into(), true);
            d.inputs[0].items = vec![Sel::SketchCurve { id: "r1".into(), sketch: Some(sketch) }];
            // The form adds this row once the direction is an axis or edge.
            d.inputs.push(SelInput::new("Direction", AXES | EDGES, false));
        }
        d.inputs[1].items = vec![Sel::Edge { body: "Plate".into(), index, point }];
        let (command, mut params) = apply_commands(&h.app, &d).unwrap().remove(0);
        if command == "solid.coil" {
            for (key, value) in [("diameter", 40), ("section_size", 2), ("pitch", 8), ("revolutions", 2)] {
                params[key] = json!(value);
            }
        }
        params["body_name"] = json!("New");
        h.app.run(&command, params).unwrap();
        h
    };
    let bounds = |h: &Harness| {
        let bounds = h.app.session.model.state().body("New").unwrap().body.exact_bounds().unwrap();
        (bounds.min, bounds.max)
    };
    let apart = |a: (Vec3, Vec3), b: (Vec3, Vec3)| (a.0 - b.0).len().max((a.1 - b.1).len());
    for command in ["solid.rib", "solid.coil"] {
        let mut h = made(-44.0, command);
        let before = bounds(&h);
        h.app.run("sketch.move_point", json!({"sketch":"S","point":"l1.start","to":[45,-41]})).unwrap();
        let (now, want) = (bounds(&h), bounds(&made(-41.0, command)));
        assert!(apart(now, want) < 1e-3, "{command}: {now:?} against {want:?}");
        assert!(apart(now, before) > 0.1, "{command}: it follows the piece that turned");
    }
}

#[test]
fn coil_from_a_profile_hides_the_primitive_section() {
    let mut h = fixture();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    let sketch = crate::open_meshing::session_world(&h.app.session).sketches[0].feature;
    let primitive_options = [("section", json!("square")), ("section_position", json!("outside")), ("start_angle", json!("30 deg"))];
    for (key, value) in &primitive_options {
        d.extra.insert((*key).into(), value.clone());
    }
    d.extra.insert("clockwise".into(), json!(true));
    d.extra.insert("reversed".into(), json!(true));
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    let commands = apply_commands(&h.app, &d).unwrap();
    let (id, p) = &commands[0];
    assert_eq!(id, "solid.coil");
    assert_eq!(p["sketch"], json!(sketch));
    assert_eq!(p["profiles"], json!([0]));
    for key in ["diameter", "section_size", "section", "section_position", "start_angle"] {
        assert!(p.get(key).is_none(), "{key}: {p}");
    }
    assert!(p.get("revolutions").is_some() && p.get("pitch").is_some(), "{p}");
    assert!(p.get("operation").is_some(), "{p}");
    assert_eq!((p["clockwise"].as_bool(), p["reversed"].as_bool()), (Some(true), Some(true)));
    // The rows that would change nothing are not shown; the axis and both directions are.
    let section_rows = ["Section", "Section position", "Start angle"];
    h.app.dialog = Some(d);
    h.frames(2);
    for row in section_rows {
        assert!(scenario::rect_of(&format!("dialog:row:{row}")).is_none(), "{row} is hidden with a profile");
    }
    assert!(scenario::rect_of("dialog:row:ui.direction").is_some());
    for option in ["Clockwise", "Reverse Direction"] {
        assert!(scenario::handle_at(&format!("dialog:{option}")).is_some(), "{option} stays with a profile");
    }

    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    h.frames(2);
    for row in section_rows {
        assert!(scenario::rect_of(&format!("dialog:row:{row}")).is_some(), "{row} is back without a profile");
    }
    let d = h.app.dialog.as_ref().unwrap();
    let commands = apply_commands(&h.app, d).unwrap();
    let p = &commands[0].1;
    assert!(p.get("sketch").is_none(), "{p}");
    assert!(p.get("diameter").is_some() && p.get("section_size").is_some(), "{p}");
    for (key, value) in primitive_options {
        assert_eq!(p[key], value);
    }
}

/// A coil from a sketch profile takes its section from the sketch, so the dialog shows neither the
/// Section rows nor Start angle and never sends them, even remembered from an earlier coil
/// (#17870): `solid.coil` refuses them with `sketch`.
#[test]
fn coil_from_a_profile_hides_and_never_sends_the_section_options() {
    let mut h = fixture();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.extra.insert("section".into(), json!("square"));
    d.extra.insert("section_position".into(), json!("outside"));
    d.extra.insert("start_angle".into(), json!("30 deg"));
    // The profile's sketch is on XY, so the axis lies in its plane (the default axis is across it).
    d.extra.insert("axis".into(), json!([0.0, 1.0, 0.0]));
    h.app.dialog = Some(d.clone());
    h.frames(2);
    for label in ["Section position", "Start angle"] {
        h.step(&json!({"expect":{"shown": label}})).unwrap_or_else(|e| panic!("without a profile: {e}"));
    }
    let sketch = crate::open_meshing::session_world(&h.app.session).sketches[0].feature;
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.app.dialog = Some(d.clone());
    h.frames(2);
    for label in ["Section position", "Start angle"] {
        h.step(&json!({"expect":{"not_shown": label}})).unwrap_or_else(|e| panic!("with a profile: {e}"));
    }
    h.step(&json!({"expect":{"shown": "Clockwise"}})).unwrap();
    let commands = apply_commands(&h.app, &d).unwrap();
    let (id, p) = &commands[0];
    assert_eq!(id, "solid.coil");
    for key in ["section", "section_position", "start_angle"] {
        assert!(p.get(key).is_none(), "{key} sent with a sketch profile: {p}");
    }
    h.app.run(id, p.clone()).unwrap_or_else(|e| panic!("{e}: {p}"));
}

/// Reverse Direction winds the coil the other way along its axis (#17870), down from a sketch
/// profile too. The axis is sent as written with `reversed`, so a picked axis stays linked.
#[test]
fn coil_reverse_direction_winds_the_coil_down_its_axis() {
    use solidcraft_engine::doc::FeatureKind;
    let mut h = fixture();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.extra.insert("reversed".into(), json!(true));
    d.extra.insert("axis".into(), json!([0.0, 1.0, 0.0]));
    let (_, p) = apply_commands(&h.app, &d).unwrap().remove(0);
    assert_eq!((&p["axis"], &p["reversed"]), (&json!([0.0, 1.0, 0.0]), &json!(true)), "{p}");
    // The profile's sketch is on XY, so the axis [0, 1, 0] lies in its plane, clear of the profile; it stays set.
    let sketch = crate::open_meshing::session_world(&h.app.session).sketches[0].feature;
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.app.dialog = Some(d.clone());
    h.frames(2);
    h.step(&json!({"expect":{"shown": "Reverse direction"}})).unwrap();
    let (id, p) = apply_commands(&h.app, &d).unwrap().remove(0);
    h.app.run(&id, p.clone()).unwrap_or_else(|e| panic!("{e}: {p}"));
    let reversed = h.app.session.doc.features.iter().rev().find_map(|f| match &f.kind {
        FeatureKind::Coil { reversed, .. } => Some(*reversed),
        _ => None,
    });
    assert_eq!(reversed, Some(true), "the coil winds down");
}

/// Reverse Direction keeps an axis of expressions (#21932): the axis is sent as written with
/// `reversed`, so the reversed coil still follows its parameter.
#[test]
fn coil_reverse_direction_keeps_an_axis_of_expressions() {
    use solidcraft_engine::doc::FeatureKind;
    let mut h = fixture();
    h.app.run("parameters.add", json!({"name": "t", "expression": "45 deg"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.extra.insert("reversed".into(), json!(true));
    d.extra.insert("axis".into(), json!([0.0, "-sin(t)", "-cos(t)"]));
    let (id, p) = apply_commands(&h.app, &d).unwrap().remove(0);
    assert_eq!((&p["axis"], &p["reversed"]), (&json!([0.0, "-sin(t)", "-cos(t)"]), &json!(true)), "{p}");
    h.app.run(&id, p.clone()).unwrap_or_else(|e| panic!("{e}: {p}"));
    let axis = h.app.session.doc.features.iter().rev().find_map(|f| match &f.kind {
        FeatureKind::Coil { axis, .. } => Some(axis.clone()),
        _ => None,
    });
    assert!(axis.as_ref().is_some_and(|a| solidcraft_engine::doc::literal_dir(a).is_none()), "still expressions: {axis:?}");
}

/// Picking a plane supplies the base and normal before Reverse Direction grows against it. A
/// remembered axis must not replace the picked normal or lose the offset plane's origin.
#[test]
fn coil_reverse_direction_keeps_the_picked_plane_normal_and_origin() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("construct.plane.offset", json!({"base":"XY", "offset":50, "name":"Plane1"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.extra.insert("axis".into(), json!([1.0, 0.0, 0.0]));
    d.pick(&h.app.session, Sel::Plane { name: "Plane1".into(), feature: None });
    assert!(d.extra.get("axis").is_none(), "the new plane replaces the saved direction");
    d.extra.insert("reversed".into(), json!(true));
    for commands in [crate::dialogs::preview_commands(&h.app, &d).unwrap(), apply_commands(&h.app, &d).unwrap()] {
        let (_, p) = commands.iter().find(|(id, _)| id == "solid.coil").expect("the Coil command");
        assert_eq!(coil_plane_coordinates(&h, p.get("base").unwrap()), [0.0, 0.0, 50.0], "{p}");
        assert_eq!(coil_plane_coordinates(&h, p.get("axis").unwrap()), [0.0, 0.0, 1.0], "{p}");
        assert_eq!(p["reversed"], json!(true), "{p}");
        assert!(p.get("sketch").is_none() && p.get("flip").is_none(), "{p}");
    }
    h.app.dialog = Some(d);
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK applies the reversed Coil");
    let measured = h.app.run("inspect.measure", json!({})).unwrap();
    assert_eq!(measured["body_count"], json!(1));
    let body = &measured["bodies"][0];
    assert_eq!(body["closed"], json!(true));
    // Four turns at pitch 8 extend down 32 from z=50; a centred diameter-3 section
    // adds 1.5 at each end, giving z=16.5..51.5 independently of the dialog code.
    for (side, expected) in [("min", 16.5), ("max", 51.5)] {
        let actual = body["bbox"][side][2].as_f64().unwrap();
        assert!((actual - expected).abs() < 1e-6, "{measured}");
    }
}

/// A square-ended coil edited onto a sketch profile is accepted: the profile's plane is the
/// section, so the end cut it kept from the coil is not sent (#20737).
#[test]
fn a_square_ended_coil_edited_onto_a_profile_is_accepted() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "YZ", "name": "Section"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = crate::open_meshing::session_world(&h.app.session).sketches[0].feature;
    let made = h.app.run("solid.coil", json!({"diameter": 40, "revolutions": 3, "pitch": 8, "section_size": 2, "end_cut": "square"})).unwrap();
    let feature = made["feature"].as_u64().unwrap();
    let mut d = for_feature(&h.app, feature, None).unwrap();
    assert_eq!(d.extra.get("end_cut"), Some(&json!("square")), "the edit keeps the end cut");
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    }
    let kind = &h.app.session.doc.feature(feature).unwrap().kind;
    assert!(matches!(kind, FeatureKind::Coil { sketch: Some(_), .. }), "{kind:?}");
}

/// #31021: a coil made by Height reopens in the editor with the Size by mode, the height as typed
/// and its measure, and OK rebuilds the coil the same way. A coil made by revolutions and pitch
/// reopens as it always did.
#[test]
fn editing_a_height_sized_coil_reopens_as_it_was_made() {
    let mut h = Harness::new();
    let made = h.app.run("solid.coil", json!({"diameter": 20, "height": "50", "pitch": 5, "section_size": 2, "height_measure": "overall"})).unwrap();
    let feature = made["feature"].as_u64().unwrap();
    let d = for_feature(&h.app, feature, None).unwrap();
    assert_eq!(d.extra.get("size_by"), Some(&json!("height_pitch")), "the edit reopens as Height and pitch");
    assert_eq!(d.extra.get("coil_height"), Some(&json!("50")), "the height as typed, not the worked-out turns");
    assert_eq!(d.extra.get("height_measure"), Some(&json!("overall")));
    // OK rebuilds the coil the way it was made. The edited feature is the last one, whether the
    // edit keeps its id or replaces it.
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    }
    let kind = &h.app.session.doc.features.last().unwrap().kind;
    let FeatureKind::Coil { sizing, .. } = kind else { panic!("{kind:?}") };
    let sizing = sizing.as_ref().unwrap();
    assert_eq!(sizing.size_by.as_deref(), Some("height_pitch"));
    assert_eq!(sizing.height.as_ref().map(ToString::to_string).as_deref(), Some("50"));
    assert_eq!(sizing.height_measure.as_deref(), Some("overall"));
    // A coil made by revolutions and pitch: it reopens as it always did, with no sizing kept.
    let made = h.app.run("solid.coil", json!({"diameter": 20, "revolutions": 3, "pitch": 5, "section_size": 2})).unwrap();
    let feature = made["feature"].as_u64().unwrap();
    let d = for_feature(&h.app, feature, None).unwrap();
    assert!(d.extra.get("size_by").is_none() && d.extra.get("coil_height").is_none(), "{:?}", d.extra);
    let kind = &h.app.session.doc.feature(feature).unwrap().kind;
    let FeatureKind::Coil { sizing, .. } = kind else { panic!("{kind:?}") };
    assert!(sizing.is_none());
}

/// #31143: a height-sized coil whose other given input is changed through the timeline, then
/// opened in Edit and OK'd unchanged, keeps the turns and pitch it had before OK, in each Size by
/// mode and for an overall height whose section size changed.
#[test]
fn ok_on_an_unchanged_coil_edit_after_a_timeline_edit_keeps_the_coil() {
    use solidcraft_engine::doc::expr::Kind as ExprKind;
    let numbers = |h: &Harness, kind: &FeatureKind| {
        let doc = &h.app.session.doc;
        let FeatureKind::Coil { turns, pitch, .. } = kind else { panic!("not a coil: {kind:?}") };
        (doc.eval(turns, ExprKind::Unitless).unwrap(), doc.eval(pitch, ExprKind::Length).unwrap())
    };
    for (made, set) in [
        (json!({"diameter": 20, "height": 30, "pitch": 5, "section_size": 2}), json!({"pitch": 6})),
        (json!({"diameter": 20, "height": 30, "revolutions": 6, "section_size": 2}), json!({"turns": 8})),
        (json!({"diameter": 20, "height": 50, "pitch": 5, "section_size": 2, "height_measure": "overall"}), json!({"section_size": 3})),
    ] {
        let mut h = Harness::new();
        let feature = h.app.run("solid.coil", made.clone()).unwrap()["feature"].as_u64().unwrap();
        h.app.run("timeline.edit", json!({"feature": feature, "set": set})).unwrap();
        let (turns, pitch) = numbers(&h, &h.app.session.doc.feature(feature).unwrap().kind);
        let d = for_feature(&h.app, feature, None).unwrap();
        for (command, params) in apply_commands(&h.app, &d).unwrap() {
            h.app.run(&command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
        }
        // The edited feature is the last one, whether the edit keeps its id or replaces it.
        let (after_turns, after_pitch) = numbers(&h, &h.app.session.doc.features.last().unwrap().kind);
        assert!(
            (after_turns - turns).abs() < 1e-9 && (after_pitch - pitch).abs() < 1e-9,
            "{made} then {set}: {turns} turns at {pitch} before OK, {after_turns} at {after_pitch} after"
        );
    }
}

/// #31143: a coil sized by height and pitch whose own turns parameter is changed in the parameter
/// table no longer is that height: Edit opens on its turns and pitch, and OK keeps them.
#[test]
fn ok_on_an_unchanged_coil_edit_after_its_turns_parameter_changed_keeps_the_turns() {
    use solidcraft_engine::doc::expr::Kind as ExprKind;
    let mut h = Harness::new();
    let made = h.app.run("solid.coil", json!({"diameter": 20, "height": 40, "pitch": 4, "section_size": 2})).unwrap();
    let feature = made["feature"].as_u64().unwrap();
    let turns_of = |h: &Harness, id: u64| {
        let doc = &h.app.session.doc;
        let kind = &doc.feature(id).unwrap().kind;
        let FeatureKind::Coil { turns, .. } = kind else { panic!("not a coil: {kind:?}") };
        doc.eval(turns, ExprKind::Unitless).unwrap()
    };
    assert!((turns_of(&h, feature) - 10.0).abs() < 1e-9);
    assert_eq!(for_feature(&h.app, feature, None).unwrap().extra.get("size_by"), Some(&json!("height_pitch")));
    let name = {
        let f = h.app.session.doc.feature(feature).unwrap();
        let inputs = f.kind.inputs();
        let at = inputs.iter().position(|(_, e, _)| e.to_string().contains('/')).unwrap_or_else(|| panic!("{inputs:?}"));
        f.param_names[at].clone()
    };
    h.app.run("parameters.change", json!({"name": name, "expression": "12"})).unwrap();
    assert!((turns_of(&h, feature) - 12.0).abs() < 1e-9);
    let d = for_feature(&h.app, feature, None).unwrap();
    assert!(d.extra.get("size_by").is_none() && d.extra.get("coil_height").is_none(), "{:?}", d.extra);
    for (command, params) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    }
    let last = h.app.session.doc.features.last().unwrap().id;
    assert!((turns_of(&h, last) - 12.0).abs() < 1e-9, "OK kept the 12 turns: {}", turns_of(&h, last));
}

/// The Revolutions field steps by whole turns like the other counts (#7481).
#[test]
fn coil_revolutions_arrows_step_whole_turns() {
    // An empty design. With bodies shown, the window works out its operation by building each
    // coil it is given beside the design (up to 1500 turns, about 100 s), which the arrows don't
    // need.
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"turns","expression":"3","unit":""})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
    d.preview_enabled = false; // Count arrows exercise command parameters, not preview geometry.
    h.app.dialog = Some(d);
    h.settle();
    let sent = |h: &Harness| {
        let cmds = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        cmds.iter().find(|(id, _)| id == "solid.coil").map(|(_, p)| p["revolutions"].clone()).unwrap_or_else(|| panic!("{cmds:?}"))
    };
    let set = |h: &mut Harness, text: &str| {
        if let Some(Kind::Primitive { fields, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind)
            && let Some((_, value)) = fields.iter_mut().find(|(k, _)| *k == "revolutions")
        {
            *value = text.into();
        }
        h.frames(2);
    };
    // Before each click: the preview has finished and the arrows have stopped moving. A preview
    // the kernel refuses (1500 turns at this size: "too many turns for the tolerance") shows its
    // error and scrolls the panel to it, moving the arrows up by about a field: a click aimed
    // before that scroll ended on the down arrow, stepping to 1499 (#23506).
    let still = |h: &mut Harness| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let (mut last, mut same) = (None, 0);
        while same < 3 {
            assert!(std::time::Instant::now() < deadline, "the Coil preview did not settle");
            if h.app.preview.busy {
                h.app.preview.wait_for_worker();
            }
            h.frames(1);
            let at = solidcraft_ui_registry::handle_at("dialog:ui.revolutions up");
            same = if !h.app.preview.busy && at.is_some() && at == last { same + 1 } else { 0 };
            last = at;
        }
    };
    let click = |h: &mut Harness, arrow: &str| {
        still(h);
        h.step(&json!({"click":{"handle":format!("dialog:ui.revolutions {arrow}")}})).unwrap();
    };
    assert_eq!(sent(&h), json!("4"));
    click(&mut h, "up");
    assert_eq!(sent(&h), json!("5"));
    click(&mut h, "down");
    click(&mut h, "down");
    assert_eq!(sent(&h), json!("3"));
    // A fraction steps to the next whole turn either way.
    set(&mut h, "2.5");
    click(&mut h, "up");
    assert_eq!(sent(&h), json!("3"));
    set(&mut h, "2.5");
    click(&mut h, "down");
    assert_eq!(sent(&h), json!("2"));
    // From 1 to the helix's 1500 turns (the kernel's span bound; #22577: no longer 200).
    set(&mut h, "1");
    click(&mut h, "down");
    assert_eq!(sent(&h), json!("1"));
    set(&mut h, "202");
    click(&mut h, "down");
    assert_eq!(sent(&h), json!("201"));
    set(&mut h, "1500");
    click(&mut h, "up");
    assert_eq!(sent(&h), json!("1500"));
    set(&mut h, "turns");
    click(&mut h, "up");
    assert_eq!(sent(&h), json!("turns + 1"));
}

fn chamfer_paste_fixture() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.nav = "blender".into();
    h.call("ui.view", json!({"view":"front"}));
    h.step(&json!({"start":"solid.chamfer"})).unwrap();
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:Distance"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"12 mm"})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    assert!(h.ctx.text_edit_focused(), "the distance editor has keyboard focus");
    assert_eq!(chamfer_distance(&h), "12 mm");
    h
}

fn chamfer_distance(h: &Harness) -> &str {
    let Kind::Fillet { radius, chamfer: true, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("Chamfer dialog") };
    radius
}

fn middle_at(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: egui::Modifiers::NONE }
}

fn chamfer_viewport_point(h: &Harness) -> egui::Pos2 {
    let at = h.app.viewport.layout.as_ref().unwrap().drawable.center() - egui::vec2(80.0, 80.0);
    assert!(!crate::shell::covered(&h.app, at));
    at
}

/// #20299: a browser Paste targets the focused field; native PRIMARY paste carries its position.
/// Both belong to navigation when the middle press starts in the viewport, even if it ends on a field.
#[test]
fn viewport_middle_orbit_does_not_paste_into_chamfer_distance() {
    for native in [false, true] {
        for release_on_field in [false, true] {
            let mut h = chamfer_paste_fixture();
            let at = chamfer_viewport_point(&h);
            let paste = |pos| {
                if native { egui::Event::MiddleClickPaste { pos, text: "731 mm".into() } } else { egui::Event::Paste("731 mm".into()) }
            };
            let before = h.app.cam;
            h.frame_with(vec![egui::Event::PointerMoved(at), middle_at(at, true), paste(at)]);
            assert_eq!(chamfer_distance(&h), "12 mm", "press must not paste");
            let moved = at + egui::vec2(40.0, 20.0);
            let mut events = vec![egui::Event::PointerMoved(moved)];
            if native {
                events.push(paste(moved));
            }
            h.frame_with(events);
            assert_eq!(chamfer_distance(&h), "12 mm", "drag must not paste");
            let mut expected = before;
            expected.orbit(40.0, 20.0);
            assert!((h.app.cam.yaw - expected.yaw).abs() < 1e-6, "the middle drag orbits");
            assert!((h.app.cam.pitch - expected.pitch).abs() < 1e-6, "the middle drag orbits");
            let end = if release_on_field { scenario::handle_at("dialog:Distance").unwrap() } else { moved };
            h.frame_with(vec![egui::Event::PointerMoved(end), middle_at(end, false), paste(end)]);
            assert_eq!(chamfer_distance(&h), "12 mm", "release must not paste, including over the field");
            // Once navigation ends, ordinary keyboard paste still replaces selected text.
            h.step(&json!({"click":{"handle":"dialog:Distance"}})).unwrap();
            h.step(&json!({"key":"A","cmd":true})).unwrap();
            h.frame_with(vec![egui::Event::Paste("27 mm".into())]);
            assert_eq!(chamfer_distance(&h), "27 mm");
        }
    }
}

#[test]
fn viewport_middle_click_does_not_paste_into_chamfer_distance() {
    for single_frame in [false, true] {
        let mut h = chamfer_paste_fixture();
        let at = chamfer_viewport_point(&h);
        let mut events = vec![egui::Event::PointerMoved(at), middle_at(at, true)];
        if !single_frame {
            h.frame_with(std::mem::take(&mut events));
        }
        events.extend([middle_at(at, false), egui::Event::Paste("731 mm".into())]);
        // A modifier pressed after PRIMARY paste must not reclassify that earlier paste.
        events.push(egui::Event::ModifiersChanged(egui::Modifiers::CTRL | egui::Modifiers::COMMAND));
        h.frame_with(events);
        assert_eq!(chamfer_distance(&h), "12 mm", "a stationary click also belongs to navigation");
    }
}

#[test]
fn middle_click_on_chamfer_distance_keeps_primary_selection_paste() {
    let mut h = chamfer_paste_fixture();
    let editor = h.ctx.memory(|m| m.focused()).unwrap();
    // Click beyond the short value's text so PRIMARY insertion has a known cursor position.
    let at = h.ctx.read_response(editor).unwrap().rect.right_center() - egui::vec2(4.0, 0.0);
    let viewport = chamfer_viewport_point(&h);
    let before = h.app.cam;
    // Two clicks can arrive in one slow frame. Only the viewport click's paste is consumed.
    h.frame_with(vec![
        egui::Event::PointerMoved(viewport),
        middle_at(viewport, true),
        middle_at(viewport, false),
        egui::Event::Paste("999".into()),
        egui::Event::PointerMoved(at),
        middle_at(at, true),
        egui::Event::MiddleClickPaste { pos: at, text: "731".into() },
    ]);
    h.frame_with(vec![middle_at(at, false)]);
    assert_eq!(chamfer_distance(&h), "12 mm731", "only PRIMARY text is inserted at the end of the field");
    assert_eq!(h.app.cam.yaw, before.yaw);
    assert_eq!(h.app.cam.pitch, before.pitch);
    assert_eq!(h.app.cam.target, before.target);
}

#[test]
fn keyboard_paste_into_chamfer_distance_works_during_middle_orbit() {
    for modifiers in [egui::Modifiers::CTRL | egui::Modifiers::COMMAND, egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND] {
        for browser in [false, true] {
            for release in [false, true] {
                let mut h = chamfer_paste_fixture();
                let at = chamfer_viewport_point(&h);
                let before = h.app.cam;
                h.frame_with(vec![egui::Event::PointerMoved(at), middle_at(at, true)]);
                h.frame_with(vec![egui::Event::PointerMoved(at + egui::vec2(40.0, 20.0))]);
                assert!(h.ctx.input(|i| i.pointer.button_down(egui::PointerButton::Middle)));
                assert!(h.ctx.text_edit_focused());
                let before_paste = h.app.cam;
                if !browser {
                    // Ctrl/Cmd can have been held since an earlier frame. Native sends no V key.
                    h.frame_with(vec![egui::Event::ModifiersChanged(modifiers)]);
                }
                let next = at + egui::vec2(50.0, 20.0);
                let mut events = vec![egui::Event::PointerMoved(next)];
                if release {
                    events.push(middle_at(next, false));
                }
                if browser {
                    // Browser keydown precedes the DOM paste event, possibly with keyup between.
                    events.push(egui::Event::ModifiersChanged(modifiers));
                    events.push(egui::Event::Key { key: egui::Key::V, physical_key: None, pressed: true, repeat: false, modifiers });
                    events.push(egui::Event::Key { key: egui::Key::V, physical_key: None, pressed: false, repeat: false, modifiers });
                    events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
                }
                // Native Ctrl/Cmd+V delivers only Paste, with no V key event.
                events.push(egui::Event::Paste("27 mm".into()));
                events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
                h.frame_with(events);
                assert_eq!(chamfer_distance(&h), "27 mm", "keyboard paste works (browser: {browser}, release: {release})");
                assert_ne!(h.app.cam.yaw, before.yaw, "the middle drag still orbits");
                assert_ne!(h.app.cam.pitch, before.pitch, "the middle drag still orbits");
                if !release {
                    assert!(h.ctx.input(|i| i.pointer.button_down(egui::PointerButton::Middle)));
                    assert_ne!(h.app.cam.yaw, before_paste.yaw, "the orbit continues in the keyboard-paste frame");
                    h.frame_with(vec![middle_at(next, false)]);
                }
            }
        }
    }
}

fn extrude_focus_fixture() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[50,30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.frames(8);
    h
}

fn extrude_control_focused(h: &Harness, target: &str) -> bool {
    let focused = h.ctx.memory(|m| m.focused()).and_then(|id| h.ctx.read_response(id));
    focused.zip(scenario::handle_at(target)).is_some_and(|(response, at)| response.interact_rect.contains(at))
}

/// Move focus through the real dialog controls, as a keyboard user does.
fn tab_to_extrude_control(h: &mut Harness, target: &str, shift: bool) {
    for _ in 0..32 {
        h.step(&json!({"key": "Tab", "shift": shift})).unwrap();
        if extrude_control_focused(h, target) {
            return;
        }
    }
    panic!("{}Tab did not reach {target}; focus is {:?}", if shift { "Shift+" } else { "" }, h.ctx.memory(|m| m.focused()));
}

fn extrude_dialog_with_typed_distance() -> Harness {
    let mut h = extrude_focus_fixture();
    assert_eq!(h.call("ui.prefs", json!({"value_boxes_in_view": false}))["ok"], true);
    if h.app.dialog.as_ref().unwrap().items().is_empty() {
        h.step(&json!({"click": {"world": [15, 10, 0]}})).unwrap();
    }
    assert_eq!(h.app.dialog.as_ref().unwrap().items().len(), 1);
    crate::test_support::click(&mut h, "dialog:Distance");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "30 mm"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, direction: 0, .. } if distance == "30 mm"));
    h
}

#[test]
fn extrude_dialog_keyboard_selects_symmetric_and_applies() {
    let mut h = extrude_dialog_with_typed_distance();
    let direction = "dialog:Direction";
    let options = ["dialog:Direction:One Side", "dialog:Direction:Two Sides", "dialog:Direction:Symmetric"];
    tab_to_extrude_control(&mut h, direction, true);
    h.step(&json!({"key": "Space"})).unwrap();
    assert!(scenario::handle_at(options[0]).is_some(), "Space on Direction opens its choices");

    h.step(&json!({"key": "ArrowDown"})).unwrap();
    assert!(extrude_control_focused(&h, options[0]), "Arrow Down enters the open menu");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_some(), "Enter on a menu choice must leave Extrude open");
    assert!(scenario::handle_at(options[0]).is_none(), "Reselecting the current choice closes the popup");
    assert!(extrude_control_focused(&h, direction), "Direction regains focus after Enter");

    h.step(&json!({"key": "Space"})).unwrap();
    for option in options {
        h.step(&json!({"key": "ArrowDown"})).unwrap();
        assert!(extrude_control_focused(&h, option), "Arrow Down should focus {option}");
    }
    h.step(&json!({"key": "Space"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, direction: 2, .. } if distance == "30 mm"));
    assert!(scenario::handle_at(options[2]).is_none(), "Selecting Symmetric closes the popup");
    assert!(extrude_control_focused(&h, direction), "Direction regains focus after Space");

    tab_to_extrude_control(&mut h, "dialog:Distance", false);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter from Distance applies Extrude");
    let bounds = solidcraft_engine::view::bounds(&h.app.session).unwrap();
    assert!((bounds.min.z + 15.0).abs() < 1e-7 && (bounds.max.z - 15.0).abs() < 1e-7, "{bounds:?}");
}

#[test]
fn extrude_dialog_keyboard_reverses_and_applies() {
    let mut h = extrude_dialog_with_typed_distance();
    tab_to_extrude_control(&mut h, "dialog:Reverse Direction", false);
    h.step(&json!({"key": "Space"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, direction: 1, .. } if distance == "30 mm"));

    tab_to_extrude_control(&mut h, "dialog:Distance", true);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter from Distance applies Extrude");
    let bounds = solidcraft_engine::view::bounds(&h.app.session).unwrap();
    assert!((bounds.min.z + 30.0).abs() < 1e-7 && bounds.max.z.abs() < 1e-7, "{bounds:?}");
}

#[test]
fn viewport_profile_click_returns_extrude_value_focus() {
    let mut h = extrude_focus_fixture();
    h.step(&json!({"click":{"world":[15,10,0]}})).unwrap();
    h.step(&json!({"text":"30"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, .. } if distance == "30"));
    // Clicking an already selected profile removes it; pick it again before building.
    h.step(&json!({"click":{"world":[15,10,0]}})).unwrap();
    h.step(&json!({"text":"30"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let bounds = crate::open_meshing::session_world(&h.app.session).bodies.first().unwrap().mesh().bounds();
    assert!((bounds.max.z - bounds.min.z - 30.0).abs() < 1e-7);
}

/// Typing `depth = 30` in the extrude dialog's distance defines the user parameter `depth` and
/// the extrude uses it, in the dialog's one undo step; the preview made nothing (#4071).
#[test]
fn a_dialog_field_typed_as_a_definition_defines_the_parameter() {
    let mut h = extrude_focus_fixture();
    let undo = h.app.session.undo.len();
    // As above: the first click returns focus to the distance, the second picks the profile.
    h.step(&json!({"click":{"world":[15,10,0]}})).unwrap();
    h.step(&json!({"text":"30"})).unwrap();
    h.step(&json!({"click":{"world":[15,10,0]}})).unwrap();
    h.step(&json!({"text":"depth = 30"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, .. } if distance == "depth = 30"));
    h.settle();
    assert!(h.app.session.doc.param("depth").is_none(), "the preview defined nothing");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.status, h.app.dialog.as_ref().map(|d| (d.error.clone(), format!("{:?}", d.kind))));
    let doc = &h.app.session.doc;
    let depth = doc.param("depth").expect("the user parameter was added");
    assert!(!depth.model && depth.expr == "30" && depth.unit == "mm", "{depth:?}");
    let extrude = doc.features.iter().rev().find(|f| f.name.starts_with("Extrude")).unwrap();
    assert!(extrude.kind.inputs().iter().any(|(label, e, _)| *label == "Distance" && e == "depth"), "{:?}", extrude.kind.inputs());
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    let bounds = crate::open_meshing::session_world(&h.app.session).bodies.first().unwrap().mesh().bounds();
    assert!((bounds.max.z - bounds.min.z - 30.0).abs() < 1e-7);
}

#[test]
fn viewport_empty_click_falls_back_to_first_numeric_dialog_field() {
    let mut h = extrude_focus_fixture();
    if let Some(id) = h.ctx.memory(|m| m.focused()) {
        h.ctx.memory_mut(|m| m.surrender_focus(id));
    }
    h.frames(2);
    let viewport = h.app.viewport.rect.unwrap();
    h.step(&json!({"click":[viewport.left()+80.0, viewport.bottom()-80.0]})).unwrap();
    h.step(&json!({"text":"30"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, .. } if distance == "30"));
}

#[test]
fn viewport_click_preserves_active_secondary_dialog_value() {
    let mut h = extrude_focus_fixture();
    if let Kind::Extrude { direction, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *direction = crate::dialogs::TWO_SIDES;
    }
    h.frames(3);
    crate::test_support::click(&mut h, "dialog:Distance 2");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"7"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance2, .. } if distance2 == "7"));
    h.step(&json!({"click":{"world":[15,10,0]}})).unwrap();
    h.step(&json!({"text":"30"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, distance2, .. } if distance == "10 mm" && distance2 == "30"));
}

#[test]
fn extrude_two_sides_tab_moves_directly_from_distance_to_distance_2() {
    let mut h = extrude_dialog_with_typed_distance();
    // Switch to Two Sides + Cut so Target Bodies is present in the dialog above Distance.
    if let Kind::Extrude { direction, operation, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *direction = crate::dialogs::TWO_SIDES;
        *operation = 2; // Cut
    }
    h.frames(3);
    crate::test_support::click(&mut h, "dialog:Distance");
    assert!(extrude_control_focused(&h, "dialog:Distance"));

    // Tab moves directly through Extent Type 2 to Distance 2 (never landing on an invisible scrub
    // label that drops editor focus and highlights Target Bodies).
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:ui.extrude_extent_type_2"), "Tab from Distance should focus Extent Type 2 directly");
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Distance 2"), "Tab from Extent Type 2 should focus Distance 2 directly");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "25"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, distance2, .. } if distance == "30 mm" && distance2 == "25"));

    // Shift+Tab must move directly back through Extent Type 2, Distance, Extent Type, and Direction.
    h.step(&json!({"key": "Tab", "shift": true})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:ui.extrude_extent_type_2"), "Shift+Tab from Distance 2 should focus Extent Type 2 directly");
    h.step(&json!({"key": "Tab", "shift": true})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Distance"), "Shift+Tab from Extent Type 2 should focus Distance directly");
    h.step(&json!({"key": "Tab", "shift": true})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Extent Type"), "Shift+Tab from Distance should focus Extent Type directly");
    h.step(&json!({"key": "Tab", "shift": true})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Direction"), "Shift+Tab from Extent Type should focus Direction directly");

    // Forward Tab from Direction must visit Extent Type -> Distance -> Extent Type 2 -> Distance 2 -> Operation in order.
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Extent Type"), "Tab from Direction should focus Extent Type directly");
    h.frames(1);
    assert_eq!(
        crate::scenario::count_of("dialog:selection:Profiles:active"),
        Some(0.0),
        "Profiles must not stay highlighted while Extent Type holds focus"
    );
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Distance"), "Tab from Extent Type should focus Distance directly");
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:ui.extrude_extent_type_2"), "Tab from Distance should focus Extent Type 2 directly");
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Distance 2"), "Tab from Extent Type 2 should focus Distance 2 directly");
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Operation"), "Tab from Distance 2 should focus Operation directly");

    // Clicking the Profiles pick field activates it; pressing Tab from there must enter the first
    // control after the pick inputs (Name, then Direction) instead of jumping to the app bar, and
    // drop the active highlight from Profiles.
    let profiles = crate::scenario::rect_of("dialog:field:Profiles").expect("Profiles field rect").center();
    h.step(&json!({"click": [profiles.x, profiles.y]})).unwrap();
    h.frames(2);
    assert_eq!(crate::scenario::count_of("dialog:selection:Profiles:active"), Some(1.0));
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Name"), "Tab from Profiles should focus Name directly");
    h.frames(1);
    assert_eq!(crate::scenario::count_of("dialog:selection:Profiles:active"), Some(0.0), "Profiles must not stay highlighted while Name holds focus");
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(extrude_control_focused(&h, "dialog:Direction"), "Tab from Name should focus Direction directly");
    h.frames(1);
    assert_eq!(
        crate::scenario::count_of("dialog:selection:Profiles:active"),
        Some(0.0),
        "Profiles must not stay highlighted while Direction holds focus"
    );
}

#[test]
fn extrude_two_sides_canvas_tab_moves_directly_from_distance_to_distance_2() {
    let mut h = extrude_focus_fixture();
    if let Kind::Extrude { direction, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *direction = crate::dialogs::TWO_SIDES;
    }
    h.frames(3);
    let first = egui::Id::unique("sc_canvas_value");
    let second = egui::Id::unique("sc_canvas_value2");
    h.ctx.memory_mut(|m| m.request_focus(first));
    h.frames(1);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(first));

    h.step(&json!({"key": "Tab"})).unwrap();
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(second), "Tab from canvas Distance should focus canvas Distance 2");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "25"})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance2, .. } if distance2 == "25"));
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "Enter from canvas Distance 2 applies Extrude");
}

/// A circle drawn partly past the top face its sketch is on is cut by the face's projected outline
/// into a lens on the face and a crescent past it. Clicking one of them in Extrude builds that
/// region alone, the one highlighted and counted, not the whole circle (#6724).
#[test]
fn extrude_builds_the_one_region_clicked_where_the_face_outline_cuts_a_profile() {
    for x in [7.0, 14.0] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 10, "body_name": "Base"})).unwrap();
        let sketch = h.app.run("sketch.create", json!({"plane": {"face": [0, 0, 10]}})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.circle.center", json!({"center": [10, 0], "radius": 6})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let ss = state.sketch(sketch).unwrap();
        assert_eq!(ss.profiles.len(), 3, "the lens, the crescent past the face and the rest of the face");
        let index = ss.profiles.iter().position(|p| p.region.contains(cad_values::Vec2::new(x, 0.0))).unwrap();
        let area = ss.profiles[index].area;
        let mut d = Dialog::for_command(&h.app, "solid.extrude").unwrap();
        if let Kind::Extrude { distance, .. } = &mut d.kind {
            *distance = "5".into();
        }
        d.pick(&h.app.session, Sel::Profile { sketch, index });
        assert_eq!(d.items(), vec![Sel::Profile { sketch, index }], "one region picked at x = {x}");
        let commands = apply_commands(&h.app, &d).unwrap();
        assert_eq!(commands.len(), 1, "{commands:?}");
        let (id, p) = &commands[0];
        assert_eq!(p["exact_regions"], json!(true), "{p}");
        let before = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        let made = h.app.run(id, p.clone()).unwrap()["feature"].as_u64().unwrap();
        let Some(FeatureKind::Extrude { profiles, .. }) = h.app.session.doc.feature(made).map(|f| f.kind.clone()) else { panic!("an extrude") };
        let after = h.app.session.world_state().unwrap();
        let used = solidcraft_engine::doc::profile_selection_indices(after.sketch(sketch).unwrap(), &profiles).unwrap();
        assert_eq!(used, vec![index], "the region clicked at x = {x}, and only it");
        let volume = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        assert!(((volume - before) - area * 5.0).abs() < 5e-3 * area * 5.0, "x = {x}: {volume} - {before} vs {}", area * 5.0);
    }
}

/// Every selection field of every command's dialog is labelled with a message the catalogs carry,
/// so it reads in the user's language ("First edge", "Second point" read English everywhere when
/// they were missing).
#[test]
fn every_selection_field_label_is_translated() {
    let h = fixture();
    let _japanese = solidcraft_ui_text::scope("ja");
    let mut missing = std::collections::BTreeSet::new();
    for spec in solidcraft_engine::command_specs() {
        let Some(d) = Dialog::for_command(&h.app, spec.id) else { continue };
        for input in &d.inputs {
            let label = input.label.trim();
            if label.chars().any(|c| c.is_ascii_alphabetic()) && solidcraft_ui_text::tr_label(label) == label {
                missing.insert(format!("{}: {label}", spec.id));
            }
        }
    }
    assert!(missing.is_empty(), "selection fields without a message: {missing:#?}");
}

/// A pick field with a purpose takes exactly that purpose's kinds, in every command's dialog, and
/// a field that takes those kinds, or is named for the purpose, is built with its constructor:
/// without it the field loses the filter, the hint, the axis drawn in the view and the name on its
/// chip (#39314).
#[test]
fn fields_of_one_purpose_take_the_same_picks() {
    use crate::selection::Purpose;
    /// The fields that differ, as `command: label`. This list only gets shorter: build a new field
    /// with its purpose's constructor (`SelInput::axis`, `SelInput::direction`, `SelInput::plane`,
    /// `SelInput::point`, `SelInput::frame`) instead of adding it here.
    ///
    /// Why they differ, and what has to come first:
    /// - A line whose place counts as well is no direction: Axis Through Edge's Edge, Perpendicular
    ///   Plane's Line, the two edges of Plane Through Two Edges, and the axis of Plane Through Axis
    ///   and Point, which takes any sketch curve.
    /// - The Line of Plane Square to Line and Rotate Member's Parallel To take any sketch curve too.
    /// - Axis Perpendicular to Face takes a curved face, at the point picked beside it.
    /// - Align Scan finds a direction or a plane through several points as well.
    /// - A sketch pattern's directions are lines of the sketch being edited.
    /// - Living Hinge's Anchor takes fewer kinds until its command keeps the point picked.
    /// - Split Body's planes are several origin and construction planes, and no face.
    /// - Section Analysis takes axes, edges and points as well, and works its plane out of them.
    /// - Align's sides take no component for bodies, which follow a frame on their own component
    ///   only, and no sketch point for components.
    const EXCEPTIONS: [&str; 19] = [
        "construct.axis.edge: Edge",
        "construct.axis.normal_to_face: Face or plane",
        "construct.plane.axis_point: Axis",
        "construct.plane.perpendicular: Line",
        "construct.plane.square_to_line: Line",
        "construct.plane.two_edges: First edge",
        "construct.plane.two_edges: Second edge",
        "frame.rotate_member: ui.rotate_member.parallel_to",
        "inspect.section: Plane",
        "occurrence.align, frames: From",
        "occurrence.align, frames: To",
        "scan.align: Direction",
        "scan.align: Primary plane",
        "sketch.pattern.rectangular: Direction",
        "sketch.pattern.rectangular: Direction 2",
        "solid.align, frames: From",
        "solid.align, frames: To",
        "solid.living_hinge: Anchor",
        "solid.split_body, keep one side: planes",
    ];
    let kinds = |purpose| match purpose {
        Purpose::Other => None,
        Purpose::Axis | Purpose::AxisOrFace => Some(selection::AXIS_PICKS),
        Purpose::Direction => Some(selection::DIRECTION_PICKS),
        Purpose::Plane => Some(selection::PLANE_PICKS),
        Purpose::Point => Some(selection::POINT_PICKS),
        Purpose::Frame => Some(selection::FRAME_PICKS),
        Purpose::PlaneOrCylinder => Some(selection::PLANES | selection::FACES),
    };
    let h = fixture();
    let mut fields: Vec<(String, SelInput)> = Vec::new();
    for spec in solidcraft_engine::command_specs() {
        let Some(d) = Dialog::for_command(&h.app, spec.id) else { continue };
        fields.extend(d.inputs.into_iter().map(|input| (format!("{}: {}", spec.id, input.label), input)));
    }
    let mut axes: Vec<&str> = fields.iter().filter(|(_, input)| input.is_axis()).map(|(field, _)| field.as_str()).collect();
    axes.sort_unstable();
    assert_eq!(
        axes,
        ["construct.plane.at_angle: Axis", "solid.coil: Axis", "solid.pattern.circular: Axis", "solid.revolve: Axis", "surface.revolve: Axis"],
        "the axis fields a command's window opens with"
    );
    // Fields a window shows for one of its types only.
    for (mode, name) in crate::dialogs_move::TYPES.iter().enumerate() {
        fields.extend(crate::dialogs_move::inputs(mode).into_iter().map(|input| (format!("solid.move, {name}: {}", input.label), input)));
    }
    let mut pattern = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    switch_pattern_type(&mut pattern, &h.app.session, 0, 1);
    fields.extend(pattern.inputs.into_iter().map(|input| (format!("solid.pattern.rectangular, Circular: {}", input.label), input)));
    let mut angle = Dialog::for_command(&h.app, "construct.plane.at_angle").unwrap();
    show_angle_pivot(&mut angle, true);
    fields.extend(angle.inputs.into_iter().map(|input| (format!("construct.plane.at_angle, axis direction only: {}", input.label), input)));
    fields.push(("solid.split_body, keep one side: planes".to_string(), split_trim::plane_input(true)));
    let of = |purpose| {
        let mut of: Vec<&str> = fields.iter().filter(|(_, input)| input.purpose == purpose).map(|(field, _)| field.as_str()).collect();
        of.sort_unstable();
        of
    };
    assert_eq!(
        of(Purpose::Direction),
        [
            "construct.plane.square_to_line: Line",
            "frame.rotate_member: ui.rotate_member.parallel_to",
            "scan.align: Direction",
            "sketch.pattern.rectangular: Direction",
            "sketch.pattern.rectangular: Direction 2",
            "solid.pattern.rectangular: Direction",
            "solid.pattern.rectangular: Direction 2",
            "solid.split_face: Direction",
            "solid.sweep: Direction",
            "surface.ruled: Direction",
            "surface.sweep: Direction",
            "weld.part.library: ui.weld_part.direction",
            "weld.part.place: ui.weld_part.direction",
        ],
        "the fields for a direction"
    );
    assert_eq!(
        of(Purpose::Plane),
        [
            "annotation.plane.add: ui.model_gdt.plane_on",
            "construct.axis.two_planes: First plane",
            "construct.axis.two_planes: Second plane",
            "construct.plane.at_angle, axis direction only: Plane",
            "construct.plane.at_angle: Plane",
            "construct.plane.midplane: First plane",
            "construct.plane.midplane: Second plane",
            "construct.plane.offset: Plane",
            "construct.plane.perpendicular: Plane",
            "construct.point.edge_plane: Plane",
            "construct.point.three_planes: First plane",
            "construct.point.three_planes: Second plane",
            "construct.point.three_planes: Third plane",
            "mesh.section_stack: Plane",
            "scan.align: Primary plane",
            "sketch.create: Plane",
            "solid.draft: Neutral plane",
            "solid.mirror: Mirror Plane",
            "solid.parting_draft: Parting plane",
            "solid.replace_face: Target",
            "surface.tspline: Plane",
        ],
        "the fields for a plane"
    );
    assert_eq!(
        of(Purpose::Point),
        [
            "construct.plane.at_angle, axis direction only: Pivot",
            "construct.plane.offset: Through point",
            "solid.cell_grid: Anchor",
            "solid.living_hinge: Anchor"
        ],
        "the fields for one point of the model"
    );

    for command in ["solid.align", "occurrence.align"] {
        let mut align = Dialog::for_command(&h.app, command).unwrap();
        crate::dialogs_align::frames::configure(&mut align, true);
        fields.extend(align.inputs.into_iter().map(|input| (format!("{command}, frames: {}", input.label), input)));
    }
    let mut frames: Vec<&str> = fields.iter().filter(|(_, input)| input.is_frame()).map(|(field, _)| field.as_str()).collect();
    frames.sort_unstable();
    assert_eq!(
        frames,
        ["occurrence.align, frames: From", "occurrence.align, frames: To", "solid.align, frames: From", "solid.align, frames: To"],
        "the fields for a position and a direction"
    );

    let named = |label: &str| label == "Axis" || label.starts_with("Direction") || label.to_lowercase().contains("plane");
    let differs = |input: &SelInput| match kinds(input.purpose) {
        Some(accept) => input.accept != accept,
        None => {
            named(input.label)
                || [Purpose::Axis, Purpose::Direction, Purpose::Plane, Purpose::Point, Purpose::Frame]
                    .into_iter()
                    .any(|p| kinds(p) == Some(input.accept))
        }
    };
    let found: std::collections::BTreeSet<&str> = fields.iter().filter(|(_, input)| differs(input)).map(|(field, _)| field.as_str()).collect();
    assert_eq!(found.into_iter().collect::<Vec<_>>(), EXCEPTIONS, "fields that differ from their purpose, or are built without its constructor");
}

#[test]
fn align_components_picks_the_placement_under_the_active_component_and_warns_when_shared() {
    let mut h = Harness::new();
    let made = h.app.run("component.create", json!({"name": "Frame", "grounded": false})).unwrap();
    let (frame, a) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let bracket = h.app.run("component.create", json!({"name": "Bracket", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 4, "body_name": "Plate"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let plate = crate::open_meshing::session_world(&h.app.session).bodies.first().map(|b| b.name.clone()).unwrap();

    // With the design active, a click on the part inside Frame picks the Frame placement.
    assert_eq!(occurrence_path_of_body(&h.app.session, &plate), Some(vec![a]));
    // With that Frame placement active, the same click picks the part inside it.
    h.app.run("component.activate", json!({"component": frame, "occurrence": a, "path": [a]})).unwrap();
    assert_eq!(occurrence_path_of_body(&h.app.session, &plate), Some(vec![a, bracket]));
    assert!(!align_moves_shared(&h.app.session, &[Sel::Occurrence { path: vec![a, bracket] }]), "Frame is placed once");

    // Once Frame is placed twice, the part's placement inside it is shared: the dialog says so.
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.copy", json!({"component": frame, "translate": [0, 50, 0]})).unwrap();
    assert!(align_moves_shared(&h.app.session, &[Sel::Occurrence { path: vec![a, bracket] }]));
    assert!(!align_moves_shared(&h.app.session, &[Sel::Occurrence { path: vec![a] }]), "a top-level placement is its own");

    h.app.session.selection = vec![Sel::Occurrence { path: vec![a] }];
    h.app.start("solid.align");
    h.frames(4);
    assert!(h.widget(ALIGN_SHARED_WARNING).is_none(), "no warning for a top-level pick");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Occurrence { path: vec![a, bracket] }];
    h.frames(4);
    assert!(h.widget(ALIGN_SHARED_WARNING).is_some(), "the shared pick is called out");
}

/// OK on the editor of a pattern behind the history marker leaves it rolled back, so the view
/// does not change: the status line says why, where the edit used to look as if it had silently
/// failed (#8100).
#[test]
fn ok_on_a_rolled_back_pattern_editor_says_it_is_not_built() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (id, params) in [
        ("solid.box", json!({"length":40,"width":30,"height":10,"corner":[0,0,0],"body_name":"Plate"})),
        ("solid.cylinder", json!({"radius":2,"height":20,"base":[10,15,-5],"operation":"cut","targets":["Plate"],"name":"Cut"})),
        ("solid.pattern.circular", json!({"features":["Cut"],"axis":{"origin":[20,15,0],"dir":[0,0,1]},"count":2,"name":"Pattern"})),
        ("timeline.roll_to", json!({"position":2})),
    ] {
        h.app.run(id, params).unwrap();
    }
    let pattern = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(pattern);
    h.settle();
    assert!(h.app.dialog.is_some(), "the pattern's editor opens");
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    for _ in 0..500 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.dialog.is_none(), "the edit is applied");
    assert_eq!(h.app.session.doc.marker, Some(2), "the pattern stays behind the marker");
    let (text, _, error) = h.app.status.clone().unwrap();
    assert!(!error, "{text}");
    assert!(text.starts_with("Pattern changed, but it is after the history marker"), "{text}");
}

/// #10852: the editor of a circular pattern whose axis origin is length expressions sends them
/// back as they are, so applying it unchanged keeps the pattern following its parameters.
#[test]
fn editing_a_circular_pattern_keeps_its_origin_expressions() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (id, params) in [
        ("parameters.add", json!({"name":"cx","expression":"20 mm"})),
        ("solid.box", json!({"length":40,"width":30,"height":10,"corner":[0,0,0],"body_name":"Plate"})),
        ("solid.cylinder", json!({"radius":2,"height":20,"base":["cx - 10 mm",15,-5],"operation":"cut","targets":["Plate"],"name":"Cut"})),
        ("solid.pattern.circular", json!({"features":["Cut"],"axis":{"origin":["cx",15,0],"dir":[0,0,1]},"count":2,"name":"Pattern"})),
    ] {
        h.app.run(id, params).unwrap();
    }
    let pattern = h.app.session.doc.features.last().unwrap().id;
    let origin = |h: &Harness| serde_json::to_value(&h.app.session.doc.feature(pattern).unwrap().kind).unwrap()["pattern"]["origin"].clone();
    assert_eq!(origin(&h), json!(["cx", 15.0, 0.0]));
    let d = crate::dialogs::for_feature(&h.app, pattern, None).unwrap();
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    assert_eq!(origin(&h), json!(["cx", 15.0, 0.0]), "the expression is kept, not its value now");
}

/// #33822: picking a sketch line as Circular Pattern's axis sends a sketch-curve reference
/// instead of fixed numbers, follows parameter changes, and reopens Edit Circular Pattern naming
/// the sketch line rather than falling back to "Custom Axis".
#[test]
fn circular_pattern_dialog_keeps_a_sketch_line_reference_and_names_it_on_edit() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "axis_x", "expression": "10 mm"})).unwrap();
    let guide = h.app.run("sketch.create", json!({"plane": "XZ", "name": "Guide"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points": [[10, 0], [10, -20]], "ids": ["l5"], "infer": false})).unwrap();
    for end in ["l5.start", "l5.end"] {
        h.app.run("sketch.dimension", json!({"entities": ["origin", end], "type": "horizontal", "value": "axis_x"})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.box", json!({"corner": [38, -2, 0], "length": 4, "width": 4, "height": 4, "body_name": "Lug"})).unwrap();

    // Pick Lug as Objects and the sketch line `l5` as Axis in the Circular Pattern dialog.
    let mut d = Dialog::for_command(&h.app, "solid.pattern.circular").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Lug".into() }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "l5".into(), sketch: Some(guide) }];
    let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].0, "solid.pattern.circular");
    assert_eq!(commands[0].1["axis"], json!({"sketch": guide, "curve": "l5"}), "sends sketch reference: {}", commands[0].1);
    let mut params = commands[0].1.clone();
    params["count"] = json!(4);
    params["name"] = json!("Ring");
    let pattern_id = h.app.run(&commands[0].0, params).unwrap()["feature"].as_u64().unwrap();

    // Change the parameter so the sketch line moves, then open Edit Circular Pattern.
    h.app.run("parameters.change", json!({"name": "axis_x", "expression": "25 mm"})).unwrap();
    h.app.edit_feature(pattern_id);
    h.frames(4);
    let edit = h.app.dialog.as_ref().expect("Edit Circular Pattern dialog opens");
    assert!(
        matches!(&edit.inputs[1].items[..], [Sel::SketchCurve { id, sketch: Some(sk) }] if id == "l5" && *sk == guide),
        "Axis input refills the sketch line: {:?}",
        edit.inputs[1].items
    );
    assert!(h.widget("Custom Axis").is_none(), "Axis row must not fall back to Custom Axis");
    assert!(h.widget("l5").is_some(), "Axis row names the picked sketch line");

    // Confirming OK without touching the Axis row keeps the sketch line reference.
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closes the dialog");
    let axis_ref = match &h.app.session.doc.feature(pattern_id).unwrap().kind {
        solidcraft_engine::doc::FeatureKind::Pattern { pattern: solidcraft_engine::doc::PatternKind::Circular { axis_ref, .. }, .. } => {
            axis_ref.clone()
        }
        other => panic!("expected circular pattern, got {other:?}"),
    };
    assert_eq!(
        axis_ref,
        Some(solidcraft_engine::doc::construct::GeoRef::SketchCurve { sketch: guide, curve: "l5".into() }),
        "OK preserves the sketch curve reference"
    );
}

/// #33822: editing a Circular Pattern whose axis is a revolve face or circular edge refills the
/// face or edge pick after a parameter changes instead of falling back to "Custom Axis".
#[test]
fn circular_pattern_edit_refills_revolve_face_and_edge_axis_after_parameter_change() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "Teeth_0", "expression": "8", "unit": "none"})).unwrap();
    h.app.run("parameters.add", json!({"name": "r_hub", "expression": "15 mm"})).unwrap();
    // Revolve a hub around Z; its outer wall is a cylinder face and its top rim is a circular edge.
    let sk = h.app.run("sketch.create", json!({"plane": "XZ", "name": "HubProfile"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [15, -10]})).unwrap();
    h.app.run("sketch.dimension", json!({"entities": ["origin", "l2.end"], "type": "horizontal", "value": "r_hub"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.revolve", json!({"sketch": sk, "axis": "Z", "angle": "360 deg", "body_name": "Hub"})).unwrap();
    h.app.run("solid.box", json!({"corner": [22, -1, 0], "length": 4, "width": 2, "height": 4, "body_name": "Tooth", "operation": "new"})).unwrap();

    // Pattern 1: axis on the revolved cylinder face.
    let pat_face = h
        .app
        .run("solid.pattern.circular", json!({"bodies": ["Tooth"], "axis": {"face": [15, 0, 5]}, "count": "Teeth_0", "name": "FaceRing"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    // Pattern 2: axis on the revolved circular edge.
    let pat_edge = h
        .app
        .run("solid.pattern.circular", json!({"bodies": ["Tooth"], "axis": {"edge": [15, 0, 10]}, "count": "Teeth_0", "name": "EdgeRing"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();

    // Change Teeth_0 and hub radius so the revolve geometry rebuilds at a new radius.
    h.app.run("parameters.change", json!({"name": "Teeth_0", "expression": "16"})).unwrap();
    h.app.run("parameters.change", json!({"name": "r_hub", "expression": "20 mm"})).unwrap();

    for (pat, label) in [(pat_face, "revolve face"), (pat_edge, "revolve edge")] {
        h.app.edit_feature(pat);
        h.frames(4);
        let edit = h.app.dialog.as_ref().expect("Edit Circular Pattern dialog opens");
        assert!(!edit.inputs[1].items.is_empty(), "{label}: Axis input must refill its pick");
        assert!(h.widget("Custom Axis").is_none(), "{label}: Axis row must not show Custom Axis");
        crate::dialogs::cancel(&mut h.app);
    }
}

/// The Circular Pattern dialog must show only one field active at a time (#10066): the pick
/// field's accent ring yields while a text field holds the keyboard, and clicking a pick field
/// takes the keyboard back.
#[test]
fn circular_pattern_dialog_shows_one_active_field_at_a_time() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.pattern.circular").unwrap();
    d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    h.app.dialog = Some(d);
    h.settle();
    let active = |label: &str| crate::scenario::count_of(&format!("dialog:selection:{label}:active")) == Some(1.0);
    let keyboard = |h: &Harness| h.ctx.memory(|m| m.focused()).is_some();
    let click_field = |h: &mut Harness, rect: &str| {
        let at = crate::scenario::rect_of(rect).unwrap_or_else(|| panic!("{rect} is not drawn")).center();
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(2);
    };
    // A fresh dialog: the Objects pick field is the one active field, no text field has the keyboard.
    assert!(!keyboard(&h), "nothing holds the keyboard when the dialog opens");
    assert_eq!((active("Objects"), active("Axis")), (true, false), "only Objects looks active");
    // Clicking Quantity: the text field takes the keyboard and no pick field keeps its ring.
    h.step(&json!({"click": {"handle": "dialog:Quantity"}})).unwrap();
    h.frames(2);
    assert!(keyboard(&h), "Quantity holds the keyboard");
    assert_eq!((active("Objects"), active("Axis")), (false, false), "only the typed field looks active");
    // Clicking the Axis pick field: it becomes the one active field and takes the keyboard back.
    click_field(&mut h, "dialog:field:Axis");
    assert!(!keyboard(&h), "the pick field takes the keyboard from Quantity");
    assert_eq!((active("Objects"), active("Axis")), (false, true), "only Axis looks active");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1, "picks still go to Axis");
}

/// #10057: a sketch clicked for a pattern's objects is not taken in silence. In the view, the
/// Browser and the History, with either Object Type, the dialog says a sketch is neither a body
/// nor a feature and what to do instead, as a hint rather than an error; nothing is picked and
/// the selection stays as it was.
#[test]
fn pattern_says_why_a_clicked_sketch_is_not_taken() {
    for (dock, ty) in [("bottom", "Bodies"), ("left", "Features"), ("under_browser", "Bodies")] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("view.history_layout", json!({"dock": dock})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [20, 0], "radius": 5})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.app.start("solid.pattern.circular");
        h.frames(4);
        mirror_object_type(&mut h, ty);
        for click in [json!({"browser": "Sketch1"}), json!({"handle": "timeline:Sketch1"}), json!({"world": [25, 0, 0]})] {
            h.app.dialog.as_mut().unwrap().error = None;
            // Out of double-click time: a double click opens the sketch to edit.
            h.frames(30);
            h.step(&json!({ "click": click })).unwrap();
            h.frames(2);
            let d = h.app.dialog.as_ref().expect("the pattern stays open");
            assert!(matches!(d.kind, Kind::PatternCirc { .. }), "{dock} {ty} {click}");
            assert_eq!(d.error.as_deref(), Some(crate::dialogs::SKETCH_NOT_OBJECT), "{dock} {ty} {click}");
            assert!(d.inputs[0].items.is_empty(), "{dock} {ty} {click}: the sketch is not picked");
            assert!(h.app.session.selection.is_empty(), "{dock} {ty} {click}: the selection stays as it was");
        }
    }
    assert!(crate::dialogs::missing_pick(crate::dialogs::SKETCH_NOT_OBJECT), "shown as what to pick, with no Create Issue");
    let _japanese = solidcraft_ui_text::scope("ja");
    assert!(!solidcraft_ui_text::tr_label(crate::dialogs::SKETCH_NOT_OBJECT).is_ascii(), "the hint reads in the user's language");
    assert!(!solidcraft_ui_text::tr_by_id("ui.pattern_object_type_tip").is_ascii(), "so does the Object Type tooltip");
}

/// Features stored with bare numbers edit with their units written out, as the Plastic ones do
/// (#1936): Fillet, Chamfer, Shell, Draft, Offset Face, Stock, Offset Plane and Revolve among them.
/// OK in the editor keeps the feature in place.
#[test]
fn stored_bare_numbers_edit_with_their_units() {
    use serde_json::{Value, json};
    let profile = [
        ("sketch.create", json!({"plane": "XZ", "name": "Profile"})),
        ("sketch.rectangle.two_point", json!({"p0": [50, 0], "p1": [60, 10]})),
        ("sketch.finish", json!({})),
    ];
    let one = |command: &'static str, params: Value| vec![(command, params)];
    let cases: Vec<(Vec<(&str, Value)>, &[&str])> = vec![
        (one("solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 2})), &["2 mm"]),
        (one("solid.chamfer", json!({"edges": [[20, 0, 20]], "distance": 1, "distance2": 1.5})), &["1 mm", "1.5 mm"]),
        (one("solid.chamfer", json!({"edges": [[20, 0, 20]], "distance": 1, "angle": 30})), &["1 mm", "30 deg"]),
        (one("solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 2})), &["2 mm"]),
        (one("solid.draft", json!({"faces": [[0, 15, 10]], "angle": 3, "neutral": "XY"})), &["3 deg"]),
        (one("solid.offset_face", json!({"faces": [[20, 15, 20]], "distance": 2})), &["2 mm"]),
        (one("solid.bounding_solid", json!({"margin": 2})), &["2 mm"]),
        (one("construct.plane.offset", json!({"base": "XY", "offset": 5})), &["5 mm"]),
        (profile.iter().cloned().chain([("solid.revolve", json!({"sketch": "Profile", "axis": "Z", "angle": 90}))]).collect(), &["90 deg"]),
    ];
    for (cmds, expected) in cases {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let command = cmds.last().map(|(c, _)| *c).unwrap_or_default();
        for (c, p) in cmds {
            h.app.run(c, p).unwrap();
        }
        h.frames(2);
        let id = h.app.session.doc.features.last().unwrap().id;
        let count = h.app.session.doc.features.len();
        h.app.edit_feature(id);
        h.frames(4);
        let shown = match &h.app.dialog.as_ref().unwrap().kind {
            Kind::Fillet { radius, ctype: 0, .. } => vec![radius.clone()],
            Kind::Fillet { radius, distance2, ctype: 1, .. } => vec![radius.clone(), distance2.clone()],
            Kind::Fillet { radius, angle, ctype: 2, .. } => vec![radius.clone(), angle.clone()],
            Kind::Shell { thickness } => vec![thickness.clone()],
            Kind::Draft { angle, .. } => vec![angle.clone()],
            Kind::OffsetFaces { distance } => vec![distance.clone()],
            Kind::Stock { margin } => vec![margin.clone()],
            Kind::OffsetPlane { offset } => vec![offset.clone()],
            Kind::Revolve { angle, .. } => vec![angle.clone()],
            other => panic!("{command}: {other:?}"),
        };
        assert_eq!(shown, expected, "{command}");
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(4);
        assert!(h.app.dialog.is_none(), "{command}: OK applies the unchanged editor");
        assert_eq!(h.app.session.doc.features.len(), count, "{command}: the feature is redefined in place");
    }
}

#[test]
fn dialog_profile_labels_name_the_sketch_in_coil_and_mirror() {
    for command in ["solid.coil", "sketch.mirror"] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Panel"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
        let sketch = h.app.session.active_sketch.unwrap();
        if command == "solid.coil" {
            h.app.run("sketch.finish", json!({})).unwrap();
        }
        h.call("ui.view", json!({"view": "top"}));
        h.call("ui.camera", json!({"target": [20, 15, 0], "distance": 100}));
        h.step(&json!({"click": {"world": [20, 15, 0]}})).unwrap();
        assert_eq!(h.app.session.selection, vec![Sel::Profile { sketch, index: 0 }]);
        h.app.start(command);
        h.app.dialog.as_mut().unwrap().preview_enabled = false;
        h.frames(3);
        // A field that takes several picks lists them, labels and all, behind its arrow (#3683).
        let (multi, label) = h.app.dialog.as_ref().map(|d| (d.inputs[0].multi, d.inputs[0].label)).unwrap();
        if multi {
            h.step(&json!({"click": {"handle": format!("dialog:list_toggle:{label}")}})).unwrap();
            h.frames(2);
        }
        let d = h.app.dialog.as_ref().unwrap();
        let input = &d.inputs[0];
        assert_eq!(input.items, vec![Sel::Profile { sketch, index: 0 }]);
        assert_eq!(selection_label(&h.app.session, h.app.preferences.origin_plane_names, d, input, &input.items[0]), "Panel · profile 1");
        let mut painted = false;
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape {
                    painted |= text.galley.text() == "Panel · profile 1";
                }
            });
        }
        assert!(painted, "{command}: the painted selection label");
    }
}

#[test]
fn dialog_sketch_selection_labels_translate_and_keep_identifiers() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "Panel"})).unwrap()["sketch"].as_u64().unwrap();
    let d = Dialog::for_command(&h.app, "sketch.mirror").unwrap();
    for (sel, english, german) in [
        (Sel::Profile { sketch, index: 1 }, "Panel · profile 2", "Panel · Profil 2"),
        (Sel::SketchMidpoint { id: "l7".into() }, "Midpoint · l7", "Mittelpunkt · l7"),
        (Sel::ExternalSketchCurve { sketch, id: "l7".into() }, "Panel · curve l7", "Panel · Kurve l7"),
        (Sel::SketchConstraint { id: "k3".into() }, "Constraint k3", "Abhängigkeit k3"),
    ] {
        for (language, expected) in [("en", english), ("de", german)] {
            let _language = solidcraft_ui_text::scope(language);
            assert_eq!(selection_label(&h.app.session, h.app.preferences.origin_plane_names, &d, &d.inputs[0], &sel), expected);
        }
    }
    let missing = Sel::Profile { sketch: 999, index: 0 };
    assert_eq!(selection_label(&h.app.session, h.app.preferences.origin_plane_names, &d, &d.inputs[0], &missing), "Sketch999 · profile 1");
}

/// A pattern of every body of a component placed twice: the dialog sees that the bodies make up
/// both placements whole, and offers them as Components. Switched, the pattern places each again
/// (`occurrences`) instead of copying every body. A selection missing one body of a placement
/// gets no offer.
#[test]
fn editing_circular_and_path_patterns_keeps_whole_instance_exclusions() {
    for command in ["solid.pattern.circular", "solid.pattern.path"] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Seed"})).unwrap();
        let mut params = json!({"bodies":["Seed"],"count":3,"skip":[2],"name":"Copies"});
        if command == "solid.pattern.circular" {
            params["axis"] = json!({"origin":[50,0,0],"dir":[0,0,1]});
        } else {
            h.app.run("sketch.create", json!({"plane":"XY","name":"Path"})).unwrap();
            h.app.run("sketch.line", json!({"points":[[0,0],[100,0]],"ids":["route"]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            params["path_sketch"] = json!("Path");
            params["path"] = json!(["route"]);
            params["spacing"] = json!(20);
        }
        let feature = h.app.run(command, params).unwrap()["feature"].as_u64().unwrap();
        let dialog = for_feature(&h.app, feature, None).unwrap();
        assert!(dialog.has_pattern_skips(), "{command}");
        let commands = apply_commands(&h.app, &dialog).unwrap();
        assert_eq!(commands[0].0, "timeline.redefine");
        assert_eq!(commands[0].1["command"], command);
        // The second instance is always the first translated or rotated placement.
        assert_eq!(commands[0].1["params"]["skip"], json!([[[0, 1, 0]]]), "{command}");
    }
}

#[test]
fn a_pattern_of_whole_components_bodies_offers_and_places_the_components() {
    use solidcraft_engine::doc::{FeatureId, PatternAddress};

    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 4, "body_name": "Base"})).unwrap();
    h.app.run("solid.box", json!({"length": 4, "width": 20, "height": 20, "body_name": "Upright"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let first = h.app.session.doc.occurrence_of(comp).unwrap().id;
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [50, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let world: Vec<String> = crate::open_meshing::session_world(&h.app.session).bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(world.len(), 4, "{world:?}");
    let bodies: Vec<Sel> = world.iter().map(|name| Sel::Body { name: name.clone() }).collect();

    let whole = crate::pattern_components::whole_placements(&h.app.session, &bodies);
    assert_eq!(whole, vec![vec![first], vec![second]]);
    assert!(crate::pattern_components::whole_placements(&h.app.session, &bodies[1..]).is_empty(), "a placement missing a body is not whole");

    h.app.session.selection = bodies.clone();
    h.app.start("solid.pattern.rectangular");
    h.frames(4);
    let offered = |h: &Harness| h.app.dialog.as_ref().unwrap().whole_components.as_ref().map(|c| (c.revision, c.placements.clone()));
    assert_eq!(offered(&h), Some((h.app.session.revision, whole.clone())));
    // Activating a component changes what a pick takes (the design is the same), so the offer is
    // worked out again for it.
    for active in [json!({"component": comp, "occurrence": first}), json!({"component": "root"})] {
        let doc = h.app.session.doc.clone();
        h.app.run("component.activate", active).unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        h.frames(2);
        let now = crate::pattern_components::whole_placements(&h.app.session, &bodies);
        assert_eq!(offered(&h), Some((h.app.session.revision, now)));
    }
    // Each Object Type keeps its own objects: Bodies by way of Features to Components gives the
    // bodies' placements, not the bodies, and Features picked are kept past Bodies and Components.
    let placements = vec![Sel::Occurrence { path: vec![first] }, Sel::Occurrence { path: vec![second] }];
    let feature = vec![Sel::Feature { id: 1 }];
    mirror_object_type(&mut h, "Features");
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    mirror_object_type(&mut h, "Components");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, placements);
    mirror_object_type(&mut h, "Features");
    h.app.dialog.as_mut().unwrap().inputs[0].items.clone_from(&feature);
    mirror_object_type(&mut h, "Bodies");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, bodies);
    mirror_object_type(&mut h, "Components");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, placements);
    mirror_object_type(&mut h, "Features");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, feature);
    // Components picked by hand outlast a trip to Bodies that leaves the bodies as they came
    // back, or empties them; bodies picked anew there become their placements.
    let items = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    let narrowed = vec![Sel::Occurrence { path: vec![first] }];
    mirror_object_type(&mut h, "Components");
    h.app.dialog.as_mut().unwrap().inputs[0].items.clone_from(&narrowed);
    mirror_object_type(&mut h, "Bodies");
    assert_eq!(items(&h), bodies);
    mirror_object_type(&mut h, "Components");
    assert_eq!(items(&h), narrowed, "Bodies left as they came back");
    mirror_object_type(&mut h, "Bodies");
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    mirror_object_type(&mut h, "Components");
    assert_eq!(items(&h), narrowed, "Bodies emptied");
    mirror_object_type(&mut h, "Bodies");
    assert!(items(&h).is_empty());
    let picked = vec![bodies[3].clone()];
    h.app.dialog.as_mut().unwrap().inputs[0].items.clone_from(&picked);
    mirror_object_type(&mut h, "Components");
    let placed = crate::pattern_components::as_placements(&h.app.session, &picked);
    assert_eq!(placed.len(), 1);
    assert_ne!(placed, narrowed, "the body picked is in the other placement");
    assert_eq!(items(&h), placed, "Bodies picked anew");
    h.app.dialog.as_mut().unwrap().inputs[0].items.clone_from(&placements);
    mirror_object_type(&mut h, "Features");
    assert_eq!(items(&h), feature);
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.set_pattern_skipped(
            vec![PatternAddress::Steps(vec![solidcraft_engine::doc::PatternStep(FeatureId::DANGLING, 1, 0)])],
            vec![PatternMember(
                PatternAddress::Steps(vec![solidcraft_engine::doc::PatternStep(FeatureId::DANGLING, 1, 0)]),
                FeatureId(1),
                solidcraft_engine::doc::PatternMemberKey::Stable(solidcraft_engine::doc::PatternMemberIdentity::Single),
            )],
        );
        d.pattern_skip_selecting = true;
        d.awaiting_pick = false;
        assert!(d.pattern_skip_active());
    }
    mirror_object_type(&mut h, "Components");
    {
        let d = h.app.dialog.as_mut().unwrap();
        assert_eq!(d.inputs[0].label, "Components");
        assert_eq!(d.inputs[0].items, vec![Sel::Occurrence { path: vec![first] }, Sel::Occurrence { path: vec![second] }]);
        assert!(!d.pattern_skip_active());
        d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].0, "solid.pattern.rectangular");
    assert_eq!(commands[0].1["occurrences"], json!([[first], [second]]));
    assert!(commands[0].1.get("spacing1").is_some());
    for key in ["skip", "skip_members"] {
        assert!(commands[0].1.get(key).is_none(), "{key}");
    }
    mirror_object_type(&mut h, "Features");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.pattern_skipped().0, [PatternAddress::Steps(vec![solidcraft_engine::doc::PatternStep(FeatureId::DANGLING, 1, 0)])]);
    let occurrences = h.app.session.doc.occurrences.len();
    h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    // Two more placements of each (a quantity of 3), and no new bodies.
    assert_eq!(h.app.session.doc.occurrences.len(), occurrences + 4);
    assert_eq!(h.app.session.model.state().bodies.len(), 2);
}

/// #27872: a pattern started with a component selected in the Browser opens with Object Type
/// Components and that component, not with its bodies. Bodies still holds the bodies, a selection
/// that also holds a body opens as Bodies, and Mirror takes the component too (#8400).
#[test]
fn a_pattern_opened_on_a_selected_component_patterns_the_component() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 4, "body_name": "Base"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let first = h.app.session.doc.occurrence_of(comp).unwrap().id;
    let world: Vec<String> = crate::open_meshing::session_world(&h.app.session).bodies.iter().map(|b| b.name.clone()).collect();
    let bodies: Vec<Sel> = world.iter().map(|name| Sel::Body { name: name.clone() }).collect();
    assert_eq!(bodies.len(), 1);
    let component = vec![Sel::Occurrence { path: vec![first] }];

    for command in ["solid.pattern.rectangular", "solid.pattern.circular", "solid.pattern.path"] {
        h.app.session.selection = component.clone();
        h.app.start(command);
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].accept, crate::selection::OCCURRENCES, "{command}");
        assert_eq!(d.inputs[0].label, "Components", "{command}");
        assert_eq!(d.inputs[0].items, component, "{command}");
        mirror_object_type(&mut h, "Bodies");
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, bodies, "{command}");
        mirror_object_type(&mut h, "Components");
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, component, "{command}");
        h.app.dialog = None;
    }
    h.app.session.selection = component.clone();
    h.app.start("solid.pattern.rectangular");
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["components"], json!(["Bracket"]));
    assert!(commands[0].1.get("bodies").is_none());
    h.app.dialog = None;

    h.app.session.selection = vec![component[0].clone(), bodies[0].clone()];
    h.app.start("solid.pattern.rectangular");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES);
    assert_eq!(d.inputs[0].items, bodies);
    h.app.dialog = None;

    h.app.session.selection = component.clone();
    h.app.start("solid.mirror");
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[0].accept, crate::selection::OCCURRENCES);
    assert_eq!(d.inputs[0].items, component);
    assert_eq!(d.inputs[1].accept, crate::selection::PLANES | crate::selection::PLANAR_FACES);
    d.inputs[1].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    // What Join was set to for bodies is not sent with components.
    d.extra.insert("combine".into(), json!(true));
    d.extra.insert("name".into(), json!("Twin"));
    d.extra.insert("feature_edit_name".into(), json!("Twin"));
    d.extra.insert("as".into(), json!("opposite_hand"));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1, json!({"plane": "YZ", "components": [first.to_string()], "as": "opposite_hand"}));
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
    assert_eq!(h.app.session.doc.occurrences.len(), 2);

    mirror_object_type(&mut h, "Bodies");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, bodies);
    let commands = apply_commands(&h.app, d).unwrap();
    assert!(commands[0].1.get("as").is_none() && commands[0].1.get("components").is_none());
}

/// #34438: Mirror on the bodies of whole components says so and offers to mirror the components,
/// as Pattern does. The button switches Object Type, and OK then places each component again. Part
/// of a component, or a Mirror being edited, gets no offer, and Object Type still starts on Bodies.
#[test]
fn a_mirror_of_whole_components_bodies_offers_and_mirrors_the_components() {
    let offer = "dialog:action:use_components";
    let mut h = Harness::new();
    let mut placed = Vec::new();
    for (name, x) in [("Stud", 20), ("Pin", 50)] {
        let comp = h.app.run("component.create", json!({"name": name})).unwrap()["component"].as_u64().unwrap();
        for (part, z) in [("Base", 0), ("Top", 10)] {
            let at = json!({"corner": [x, 0, z], "length": 10, "width": 10, "height": 10, "body_name": format!("{name}{part}")});
            h.app.run("solid.box", at).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        placed.push(Sel::Occurrence { path: vec![h.app.session.doc.occurrence_of(comp).unwrap().id] });
    }
    let bodies: Vec<Sel> = crate::open_meshing::session_world(&h.app.session).bodies.iter().map(|b| Sel::Body { name: b.name.clone() }).collect();
    assert_eq!(bodies.len(), 4);
    let open = |h: &mut Harness, picked: &[Sel]| {
        h.app.dialog = None;
        h.app.session.selection = picked.to_vec();
        h.app.start("solid.mirror");
        h.frames(3);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!((d.inputs[0].accept, d.inputs[0].items.as_slice()), (crate::selection::BODIES, picked), "it starts on Bodies");
    };

    open(&mut h, &bodies[..1]);
    assert!(h.step(&json!({"click": {"handle": offer}})).is_err(), "one of a component's two bodies is not the whole component");

    for (picked, components) in [(&bodies[..2], &placed[..1]), (&bodies[..], &placed[..])] {
        open(&mut h, picked);
        h.step(&json!({"click": {"handle": offer}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!((d.inputs[0].accept, d.inputs[0].label), (crate::selection::OCCURRENCES, "Components"));
        assert_eq!(d.inputs[0].items, components);
        assert!(h.step(&json!({"click": {"handle": offer}})).is_err(), "nothing left to offer");
        mirror_object_type(&mut h, "Bodies");
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked, "Bodies gives the bodies back");
        h.step(&json!({"click": {"handle": offer}})).unwrap();
        h.frames(2);
    }
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    let (features, occurrences) = (h.app.session.doc.features.len(), h.app.session.doc.occurrences.len());
    for (command, params) in apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    assert_eq!(h.app.session.doc.occurrences.len(), occurrences + 2, "each component is placed once more");
    assert_eq!(h.app.session.doc.features.len(), features, "and no body is copied");

    // An existing Mirror of bodies can't become one of components.
    let mirror = h.app.run("solid.mirror", json!({"bodies": ["StudBase", "StudTop"], "plane": "YZ"})).unwrap()["feature"].as_u64().unwrap();
    h.app.dialog = for_feature(&h.app, mirror, None);
    h.frames(3);
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some()));
    assert!(h.step(&json!({"click": {"handle": offer}})).is_err(), "no offer while editing");
}

/// #22513: Delete offers Bodies and Faces side by side. Modify ▸ Delete with nothing selected opens
/// it in its Bodies mode (Remove); Faces turns it into Delete Face, which heals the gap, its pick
/// taking faces; Bodies turns it back. Repeat repeats the mode the dialog is in.
#[test]
fn delete_switches_between_bodies_and_faces() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("timeline.delete");
    h.frames(3);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Remove)), "Bodies first");
    h.step(&json!({"click": {"handle": "dialog:ui.delete_mode:Faces"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().expect("still open");
    assert!(matches!(d.kind, Kind::DeleteFaces { .. }), "Faces is Delete Face");
    assert!(d.inputs.first().is_some_and(|i| i.accept & crate::selection::FACES != 0), "it picks faces");
    let repeats = |h: &Harness| h.app.last_command.as_ref().map(|(id, _)| id.clone());
    assert_eq!(repeats(&h).as_deref(), Some("face.delete"), "Repeat repeats Delete Face");
    h.step(&json!({"click": {"handle": "dialog:ui.delete_mode:Bodies"}})).unwrap();
    h.frames(3);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Remove)), "and back to Bodies");
    assert_eq!(repeats(&h).as_deref(), Some("solid.remove"), "and Repeat repeats Remove");
}

/// Editing a pattern of components keeps it a pattern of components: the window lists the
/// placements, and OK sends `components` so the timeline feature stays. Without this it sent
/// `occurrences`, and the engine refused the edit: a pattern of picked placements is not kept
/// in the timeline (#21044).
#[test]
fn editing_a_pattern_of_components_sends_components_not_occurrences() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Pin"})).unwrap();
    h.app.run("solid.box", json!({"length": 8, "width": 8, "height": 4, "body_name": "PinBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Track"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [60, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app
        .run("solid.pattern.path", json!({"components": ["Pin"], "path_sketch": "Track", "path": ["l1"], "count": 3, "spacing": 20, "name": "Pins"}))
        .unwrap();
    let id = h.app.session.doc.features.iter().find(|f| f.name == "Pins").map(|f| f.id).unwrap();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(d.editing.is_some_and(|(edited, _)| edited == id));
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].0, "timeline.redefine");
    let params = &commands[0].1["params"];
    assert_eq!(params["components"], json!(["Pin"]), "{params}");
    assert!(params.get("occurrences").is_none(), "an edit must not send picked placements: {params}");
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
}

/// A new pattern of a component's first placement sends `components`, so it is a timeline
/// feature that can be reopened; a pattern of a later placement is placed once
/// (`occurrences`), as the engine keeps no feature for that (#22942).
#[test]
fn a_new_pattern_of_a_components_first_placement_is_a_timeline_feature() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let comp = h.app.run("component.create", json!({"name": "Peg"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "PegBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let first = h.app.session.doc.occurrence_of(comp).unwrap().id;
    let params_for = |h: &Harness, path: Vec<u64>| {
        let mut p = json!({});
        crate::dialogs::pattern_objects(&h.app.session, &[Sel::Occurrence { path }], None, &mut p);
        p
    };
    let p = params_for(&h, vec![first]);
    assert_eq!(p["components"], json!(["Peg"]), "{p}");
    assert!(p.get("occurrences").is_none(), "{p}");
    h.app.run("solid.pattern.rectangular", json!({"components": ["Peg"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Row"})).unwrap();
    assert!(h.app.session.doc.features.iter().any(|f| f.name == "Row"), "the pattern is in the timeline");
    // A name that two components share does not say which one: the id is sent.
    let other = h.app.run("component.create", json!({"name": "Other"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    std::sync::Arc::make_mut(&mut h.app.session.doc).components.iter_mut().find(|c| c.id == other).unwrap().name = "Peg".into();
    let p = params_for(&h, vec![first]);
    assert_eq!(p["components"], json!([comp.to_string()]), "{p}");
    // A second placement of the same component is placed once, as before.
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [0, 50, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let p = params_for(&h, vec![second]);
    assert_eq!(p["occurrences"], json!([[second]]), "{p}");
    assert!(p.get("components").is_none(), "{p}");
}

/// #34451: the Pattern window says two placements of one part are placed once only when the
/// engine places them once: not at the root, where they are one pattern, but with a component
/// placed moved active, where the engine keeps no pattern of picked placements. A part's first
/// placement alone is sent by its name, so it is a pattern either way.
#[test]
fn the_placed_once_note_follows_the_active_components_frame() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let comp = h.app.run("component.create", json!({"name": "Peg"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "PegBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let first = h.app.session.doc.occurrence_of(comp).unwrap().id;
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [0, 50, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let both = [Sel::Occurrence { path: vec![first] }, Sel::Occurrence { path: vec![second] }];
    assert!(!crate::dialogs::placements_are_placed_once(&h.app.session, &both), "at the root they are one pattern");
    h.app.run("component.create", json!({"name": "Holder", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "HolderBody"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Holder:1", "translate": [50, 0, 0], "capture": true})).unwrap();
    assert!(!solidcraft_engine::doc::is_identity(&h.app.session.active_component_frame()), "Holder is active, placed moved");
    assert!(crate::dialogs::placements_are_placed_once(&h.app.session, &both), "with a moved component active they are placed once");
    let first_only = [Sel::Occurrence { path: vec![first] }];
    assert!(!crate::dialogs::placements_are_placed_once(&h.app.session, &first_only), "a part's first placement is sent by name");
}

/// #34928: editing a pattern of two placements of one part, with the second placement taken out
/// of its window, sends the placement left (`occurrences`), so the pattern then copies only it.
/// Before, OK sent the part's name (`components: ["Peg"]`), the same as with both placements in,
/// and the engine kept copying both. A pattern of a part's first placement, copied from no
/// placement it names, is still sent by the part's name.
#[test]
fn editing_a_pattern_of_two_placements_sends_the_placements_left() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let comp = h.app.run("component.create", json!({"name": "Peg"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "PegBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let first = h.app.session.doc.occurrence_of(comp).unwrap().id;
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [0, 50, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let made = h
        .app
        .run("solid.pattern.rectangular", json!({"occurrences": [[first], [second]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Row"}))
        .unwrap();
    let id = made["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {made}"));
    let copies = |h: &Harness| match h.app.session.doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Pattern { occurrences, .. }) => occurrences.clone(),
        _ => Vec::new(),
    };
    let before = copies(&h);
    assert_eq!(before.len(), 4, "{made}");
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Occurrence { path: vec![first] }, Sel::Occurrence { path: vec![second] }]);
    d.inputs[0].items.truncate(1);
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].0, "timeline.redefine");
    let params = &commands[0].1["params"];
    assert_eq!(params["occurrences"], json!([[first]]), "{params}");
    assert!(params.get("components").is_none(), "{params}");
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
    assert_eq!(copies(&h), before[..2], "only the first placement's copies are left");
    assert!(h.app.session.doc.occurrences.iter().any(|o| o.id == second), "the second placement itself stays");

    // A pattern of the first placement alone, by the part's name, is still edited by name.
    h.app.run("solid.pattern.rectangular", json!({"components": ["Peg"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 30, "name": "Up"})).unwrap();
    let up = h.app.session.doc.features.iter().find(|f| f.name == "Up").map(|f| f.id).unwrap();
    let d = crate::dialogs::for_feature(&h.app, up, None).unwrap();
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1["params"]["components"], json!(["Peg"]), "{}", commands[0].1);
}

/// #35218: the Pattern window does not say a placement inside a subassembly's first placement is
/// placed once, as the engine now keeps a pattern of it; in the subassembly's second placement it
/// still is.
#[test]
fn the_placed_once_note_is_not_shown_for_a_placement_in_a_subassembly() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let outer = h.app.run("component.create", json!({"name": "Outer"})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name": "Inner"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "InnerBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let nested = [Sel::Occurrence { path: vec![outer, inner] }];
    assert!(!crate::dialogs::placements_are_placed_once(&h.app.session, &nested), "a pattern of it is kept");
    let again = h.app.run("occurrence.copy", json!({"component": "Outer", "translate": [0, 50, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let in_second = [Sel::Occurrence { path: vec![again, inner] }];
    assert!(crate::dialogs::placements_are_placed_once(&h.app.session, &in_second), "in the second placement it is placed once");
}

/// #35218: a pattern of a placement inside a subassembly, opened for editing, shows that placement
/// by its whole path, so a Quantity change sends that placement (#34928) and keeps its component.
/// Before, the window showed it by its own id alone, which names no placement from the root: OK
/// sent `components: []`.
#[test]
fn editing_the_quantity_of_a_pattern_of_a_placement_in_a_subassembly_keeps_its_component() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let outer = h.app.run("component.create", json!({"name": "Outer", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name": "Inner", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "InnerBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let made = h
        .app
        .run("solid.pattern.rectangular", json!({"occurrences": [[outer, inner]], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "name": "Row"}))
        .unwrap();
    let id = made["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {made}"));
    let listed = |h: &Harness| match h.app.session.doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Pattern { components, occurrences, .. }) => (components.clone(), occurrences.len()),
        _ => (Vec::new(), 0),
    };
    let (components, copies) = listed(&h);
    assert_eq!((components.len(), copies), (1, 2), "{made}");
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Occurrence { path: vec![outer, inner] }]);
    let Kind::PatternRect { count, .. } = &mut d.kind else { panic!("a rectangular pattern") };
    *count = "4".into();
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].0, "timeline.redefine");
    let params = &commands[0].1["params"];
    assert_ne!(params.get("components"), Some(&json!([])), "{params}");
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
    assert_eq!(listed(&h), (components, 3), "the pattern keeps its component and places one more copy");
}

/// Editing a body pattern can switch it to a component: OK redefines the same feature, without
/// the body copies' options (#22942).
#[test]
fn editing_a_body_pattern_into_a_pattern_of_components_keeps_the_feature() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let comp = h.app.run("component.create", json!({"name": "Peg"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "PegBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "body_name": "Block"})).unwrap();
    h.app
        .run("solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "join": true, "name": "Row"}))
        .unwrap();
    let id = h.app.session.doc.features.iter().find(|f| f.name == "Row").map(|f| f.id).unwrap();
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let first = h.app.session.doc.occurrence_of(comp).unwrap().id;
    d.inputs[0].accept = crate::selection::OCCURRENCES;
    d.inputs[0].items = vec![Sel::Occurrence { path: vec![first] }];
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].0, "timeline.redefine");
    let params = &commands[0].1["params"];
    assert_eq!(params["components"], json!(["Peg"]), "{params}");
    assert!(params.get("join").is_none(), "{params}");
    h.app.run(&commands[0].0, commands[0].1.clone()).unwrap();
    assert!(h.app.session.doc.is_component_pattern(id));
}

/// A body pattern spaced up to a reference, switched to Components, drops the reference pick: a
/// pattern of components is spaced by distance, so the picker would change nothing (#22942).
#[test]
fn switching_an_edited_pattern_to_components_drops_its_reference_pick() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Peg"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "PegBody"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "body_name": "Block"})).unwrap();
    h.app.run("solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Row"})).unwrap();
    let id = h.app.session.doc.features.iter().find(|f| f.name == "Row").map(|f| f.id).unwrap();
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    set_pattern_reference(&mut d, 0, true);
    let has_reference = |d: &Dialog| d.inputs.iter().any(|i| i.label == PATTERN_REFERENCE_LABELS[0]);
    assert!(has_reference(&d), "the reference pick is there to start with");
    d.set_pattern_object_type(&h.app.session, 2);
    assert!(!has_reference(&d), "a pattern of components has no reference pick");
    d.set_pattern_object_type(&h.app.session, 0);
    assert!(!has_reference(&d), "and switching back does not bring it back half made");
}

#[test]
fn pattern_labels_show_one_placement_number_for_each_opening_in_a_copy() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":100,"width":50,"height":8,"body_name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Profiles"})).unwrap();
    for y in [10, 30] {
        h.app.run("sketch.circle.center", json!({"center":[10,y],"radius":4})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"operation":"cut","distance":8,"name":"Pair"})).unwrap();
    let made = h.app.run("solid.pattern.rectangular", json!({"features":["Pair"],"dir1":[1,0,0],"count1":3,"spacing1":30})).unwrap();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.app.dialog.as_mut().unwrap().pattern_skip_selecting = true;
    h.call("ui.view", json!({"view":"top"}));
    h.frames(2);
    h.settle();
    // Leave room for the Restore row below the additional distance controls.
    h.step(&json!({"click":{"handle":"dialog:section:Direction 2"}})).unwrap();
    let labels: std::collections::BTreeSet<_> =
        (2..6).map(|handle| crate::pattern_skip::marker_label(&h.app, h.app.dialog.as_ref().unwrap(), handle)).collect();
    assert_eq!(labels, ["2 · Pair [0]", "2 · Pair [1]", "3 · Pair [0]", "3 · Pair [1]"].map(str::to_string).into_iter().collect());
    let first = "2 · Pair [0]";
    h.step(&json!({"click":{"handle":format!("pattern:instance:{first}")}})).unwrap();
    let dialog = h.app.dialog.as_ref().unwrap();
    let skipped = crate::pattern_skip::skipped_handles(&h.app, dialog);
    assert_eq!(skipped.len(), 1);
    assert_eq!(crate::pattern_skip::marker_label(&h.app, dialog, skipped[0]), first);
    h.step(&json!({"click":{"handle":format!("pattern:restore:{first}")}})).unwrap();
    assert!(crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap()).is_empty());
}

/// Legacy construction names keep selecting that exact plane rather than an origin alias.
#[test]
fn coil_plane_pick_keeps_a_construction_plane_named_like_an_origin_alias() {
    for (alias, base, point, normal) in [
        ("Top", "YZ", [50.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ("Front", "XY", [0.0, 0.0, 50.0], [0.0, 0.0, 1.0]),
        ("Right", "XY", [0.0, 0.0, 50.0], [0.0, 0.0, 1.0]),
    ] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("construct.plane.offset", json!({"base":base,"offset":50,"name":"Old plane"})).unwrap();
        // The command disallows these reserved names today; older designs can contain them.
        let id = h.app.session.doc.features.iter().find(|f| f.name == "Old plane").unwrap().id;
        h.app.session.doc_mut().feature_mut(id).unwrap().name = alias.into();
        assert!(h.app.session.model.rename_feature(&h.app.session.doc, id));
        let authored = h.app.session.doc.to_json();
        let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
        d.preview_enabled = false;
        d.pick(&h.app.session, Sel::Plane { name: alias.into(), feature: None });
        h.app.dialog = Some(d);
        h.frames(3);
        let d = h.app.dialog.as_ref().unwrap();
        for commands in [crate::dialogs::preview_commands(&h.app, d).unwrap(), apply_commands(&h.app, d).unwrap()] {
            let (_, p) = commands.iter().find(|(id, _)| id == "solid.coil").unwrap();
            assert_eq!(coil_plane_coordinates(&h, &p["base"]), point, "{alias}: {p}");
            assert_eq!(coil_plane_coordinates(&h, &p["axis"]), normal, "{alias}: {p}");
        }
        h.step(&json!({"expect":{"shown":json!(normal).to_string()}})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), authored);
    }
}

/// Once a plane places Coil, its chip is the placement source. Clearing it must not revive an
/// earlier point or leave a misleading Position row that offers to clear a different source.
#[test]
fn coil_plane_pick_replaces_the_previous_point_placement_and_clears_to_origin() {
    for selection in 0..3 {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":50,"name":"Plane1"})).unwrap();
        let vertex = Sel::Vertex { body: String::new(), point: Vec3::new(7.0, 8.0, 9.0) };
        h.app.session.selection = vec![vertex.clone()];
        let mut d = Dialog::for_command(&h.app, "solid.coil").unwrap();
        assert!(matches!(&d.kind, Kind::Primitive { at: Some((point, _)), .. } if *point == Vec3::new(7.0, 8.0, 9.0)));
        let plane = Sel::Plane { name: "Plane1".into(), feature: None };
        match selection {
            0 => d.pick(&h.app.session, plane),
            1 => d.take_box(&h.app.session, vec![plane], false),
            _ => {
                h.app.session.selection = vec![vertex, plane];
                d = Dialog::for_command(&h.app, "solid.coil").unwrap();
            }
        }
        assert!(matches!(&d.kind, Kind::Primitive { at: None, .. }), "the plane replaces the old point, entry={selection}");
        d.preview_enabled = false;
        d.extra.insert("axis".into(), json!("Y"));
        h.app.dialog = Some(d);
        let authored = h.app.session.doc.to_json();
        h.frames(3);
        h.step(&json!({"expect":{"not_shown":"7.00, 8.00, 9.00"}})).unwrap();
        let params = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
        assert_eq!(coil_plane_coordinates(&h, &params["base"]), [0.0, 0.0, 50.0]);
        assert_eq!(params["axis"], json!("Y"), "later typed Direction remains authoritative");
        h.step(&json!({"click":{"handle":"dialog:clear:Profile"}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.inputs[0].items.is_empty());
        assert!(matches!(&d.kind, Kind::Primitive { at: None, .. }));
        for commands in [crate::dialogs::preview_commands(&h.app, d).unwrap(), apply_commands(&h.app, d).unwrap()] {
            let p = &commands.iter().find(|(id, _)| id == "solid.coil").unwrap().1;
            assert!(p.get("base").is_none(), "clearing the sole placement source restores the default origin: {p}");
            assert_eq!(p["axis"], json!("Y"), "clearing a placement does not erase typed Direction");
        }
        assert_eq!(h.app.session.doc.to_json(), authored);
    }
}

/// Replacing a saved Coil placement must not leave an invisible base to restore on Clear.
#[test]
fn editing_a_coil_plane_then_clearing_profile_uses_the_origin() {
    for boxed in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":50,"name":"Plane1"})).unwrap();
        h.app
            .run("solid.coil", json!({"name":"Coil","base":[7,8,9],"axis":[0,0,1],"diameter":40,"revolutions":2,"pitch":8,"section_size":3}))
            .unwrap();
        let feature = h.app.session.doc.find_feature("Coil").unwrap().id;
        let authored = h.app.session.doc.to_json();
        let mut d = for_feature(&h.app, feature, None).unwrap();
        d.preview_enabled = false;
        assert_eq!(coil_plane_coordinates(&h, &d.extra["base"]), [7.0, 8.0, 9.0]);
        assert_eq!(coil_plane_coordinates(&h, &d.extra["axis"]), [0.0, 0.0, 1.0]);
        for commands in [preview_commands(&h.app, &d).unwrap(), apply_commands(&h.app, &d).unwrap()] {
            assert_eq!(commands[0].0, "timeline.redefine");
            let p = &commands[0].1["params"];
            assert_eq!(coil_plane_coordinates(&h, &p["base"]), [7.0, 8.0, 9.0], "an unchanged edit retains saved placement");
            assert_eq!(coil_plane_coordinates(&h, &p["axis"]), [0.0, 0.0, 1.0]);
        }
        d.active = 0;
        let plane = Sel::Plane { name: "Plane1".into(), feature: None };
        if boxed {
            d.take_box(&h.app.session, vec![plane], false);
        } else {
            d.pick(&h.app.session, plane);
        }
        d.extra.insert("axis".into(), json!("Y"));
        for commands in [preview_commands(&h.app, &d).unwrap(), apply_commands(&h.app, &d).unwrap()] {
            let p = &commands[0].1["params"];
            assert_eq!(coil_plane_coordinates(&h, &p["base"]), [0.0, 0.0, 50.0]);
            assert_eq!(p["axis"], json!("Y"));
        }
        h.app.dialog = Some(d);
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:clear:Profile"}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.inputs[0].items.is_empty());
        for commands in [preview_commands(&h.app, d).unwrap(), apply_commands(&h.app, d).unwrap()] {
            assert_eq!(commands[0].0, "timeline.redefine");
            let p = &commands[0].1["params"];
            assert!(p.get("base").is_none(), "clearing the replacement plane must not resurrect the saved base, boxed={boxed}: {p}");
            assert_eq!(p["axis"], json!("Y"), "typed Direction survives placement clearing");
        }
        assert_eq!(h.app.session.doc.to_json(), authored, "building preview and OK commands does not author a change");
    }
}

/// An explicit Axis continues to supply its own origin after the edited Profile is cleared.
#[test]
fn editing_a_coil_plane_then_clearing_profile_keeps_the_explicit_axis() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":50,"name":"Plane1"})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a":{"point":[20,10,-20]},"b":{"point":[40,10,-20]},"name":"CoilAxis"})).unwrap();
    h.app.run("solid.coil", json!({"name":"Coil","base":[7,8,9],"axis":[0,0,1],"diameter":40,"revolutions":2,"pitch":8,"section_size":3})).unwrap();
    let feature = h.app.session.doc.find_feature("Coil").unwrap().id;
    let authored = h.app.session.doc.to_json();
    let mut d = for_feature(&h.app, feature, None).unwrap();
    d.preview_enabled = false;
    assert_eq!(coil_plane_coordinates(&h, &d.extra["base"]), [7.0, 8.0, 9.0]);
    assert_eq!(coil_plane_coordinates(&h, &d.extra["axis"]), [0.0, 0.0, 1.0]);
    d.active = 0;
    d.pick(&h.app.session, Sel::Plane { name: "Plane1".into(), feature: None });
    d.active = 1;
    d.pick(&h.app.session, Sel::Axis { name: "CoilAxis".into(), feature: None });
    h.app.dialog = Some(d);
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:clear:Profile"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs[0].items.is_empty());
    assert_eq!(d.inputs[1].items, vec![Sel::Axis { name: "CoilAxis".into(), feature: None }]);
    for commands in [preview_commands(&h.app, d).unwrap(), apply_commands(&h.app, d).unwrap()] {
        assert_eq!(commands[0].0, "timeline.redefine");
        let p = &commands[0].1["params"];
        assert_eq!(p["axis"], json!("CoilAxis"), "the explicit Axis remains linked");
        assert_eq!(coil_plane_coordinates(&h, &p["base"]), [20.0, 10.0, -20.0]);
    }
    assert_eq!(h.app.session.doc.to_json(), authored);
}

#[test]
fn editing_parameter_tapped_holes_keeps_automatic_and_explicit_drills() {
    for explicit in [false, true] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name":"size_name","expression":"M5","unit":"text"})).unwrap();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10})).unwrap();
        let mut p = json!({"position":[10,10,10],"thread":"size_name","depth":8});
        if explicit {
            p["diameter"] = json!("4.2 mm");
        }
        h.app.run("solid.hole", p).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        h.app.run("parameters.change", json!({"name":"size_name","expression":"M6"})).unwrap();
        let mut d = for_feature(&h.app, id, None).unwrap();
        if let Kind::Hole { depth, opts, .. } = &mut d.kind {
            assert_eq!(opts.drill.is_some(), explicit);
            *depth = "7 mm".into();
        } else {
            panic!("expected Hole dialog");
        }
        for commands in [preview_commands(&h.app, &d).unwrap(), apply_commands(&h.app, &d).unwrap()] {
            assert_eq!(commands[0].0, "timeline.redefine");
            let p = &commands[0].1["params"];
            assert_eq!(p["thread"], "size_name");
            assert_eq!(p.get("diameter").is_some(), explicit);
            if explicit {
                assert_eq!(p["diameter"], "4.2 mm");
            }
        }
    }
}

/// A tapped hole whose thread is a text parameter sends its Class row, read for the size the
/// parameter comes to: the class chosen, or an empty one when the row is None, so the edit takes
/// the class off.
#[test]
fn a_parameter_tapped_hole_sends_its_class_row() {
    for (row, sent) in [(None, ""), (Some("6H"), "6H")] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name":"size_name","expression":"M5","unit":"text"})).unwrap();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10})).unwrap();
        h.app.run("solid.hole", json!({"position":[10,10,10],"thread":"size_name","thread_class":"6H","depth":8})).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        let mut d = for_feature(&h.app, id, None).unwrap();
        let Kind::Hole { opts, .. } = &mut d.kind else { panic!("expected Hole dialog") };
        opts.thread_class = row.map(str::to_string);
        for commands in [preview_commands(&h.app, &d).unwrap(), apply_commands(&h.app, &d).unwrap()] {
            assert_eq!(commands[0].0, "timeline.redefine");
            let p = &commands[0].1["params"];
            assert_eq!(p["thread"], "size_name");
            assert_eq!(p["thread_class"], sent, "the Class row {row:?}");
        }
    }
}

/// #17948: Edit Hole reopens a clearance hole as one, with its bolt size, fit and screw head, and
/// its counterbore as saved (a depth typed over the head's stays); a new size fills the counterbore
/// from the head again, and OK sizes the hole for the new bolt. ISO 273 normal fit M5: 5.5 mm;
/// ISO 4762 M5 (dk 8.5, k 5) with the 0.5 mm gap: Ø9.5 × 5.5. A counterbore made from its numbers
/// reopens with no head and keeps them.
#[test]
fn editing_a_clearance_hole_sizes_its_counterbore_for_a_new_bolt() {
    use solidcraft_engine::doc::{FeatureKind, HoleKind};
    crate::i18n::install();
    let ctx = crate::fonts::test_context();
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":40,"height":10})).unwrap();
    h.app.run("solid.hole", json!({"position":[10,20,10],"clearance":"M3","fit":"loose","head":"ISO 4762","cb_depth":"4 mm"})).unwrap();
    let bolt = h.app.session.doc.features.last().unwrap().id;
    h.app.run("solid.hole", json!({"position":[30,20,10],"diameter":"3.4 mm","type":"counterbore","cb_diameter":"7 mm","cb_depth":"3 mm"})).unwrap();
    let plain = h.app.session.doc.features.last().unwrap().id;
    // The Head row as the window draws it.
    let draw = |d: &mut Dialog| {
        let Kind::Hole { kind, opts, cb_diameter, cb_depth, .. } = &mut d.kind else { panic!("expected Hole") };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| crate::dialogs_hole::head_row(ui, opts, *kind, cb_diameter, cb_depth));
        output.textures_delta.clear();
        (opts.clearance, opts.clearance_size.clone(), opts.clearance_fit, opts.head, cb_diameter.clone(), cb_depth.clone())
    };
    let mut d = for_feature(&h.app, plain, None).unwrap();
    assert_eq!(draw(&mut d), (false, "M4".to_string(), crate::dialogs_hole::NORMAL_FIT, 0, "7 mm".to_string(), "3 mm".to_string()));
    let mut d = for_feature(&h.app, bolt, None).unwrap();
    assert_eq!(draw(&mut d), (true, "M3".to_string(), 2, 1, "6.5 mm".to_string(), "4 mm".to_string()), "as saved");
    let Kind::Hole { opts, .. } = &mut d.kind else { panic!("expected Hole") };
    assert_eq!(opts.clearance_diameter, None, "the table's diameter for M3, loose fit");
    opts.clearance_size = "M5".into();
    opts.clearance_fit = crate::dialogs_hole::NORMAL_FIT;
    assert_eq!(draw(&mut d), (true, "M5".to_string(), 1, 1, "9.5 mm".to_string(), "5.5 mm".to_string()), "filled for M5");
    for (cmd, p) in apply_commands(&h.app, &d).unwrap() {
        assert_eq!(cmd, "timeline.redefine");
        assert_eq!((&p["params"]["clearance"], &p["params"]["head"]), (&json!("M5"), &json!("ISO 4762")));
        h.app.run(&cmd, p).unwrap();
    }
    let length = |e: &solidcraft_engine::doc::Expr| h.app.session.doc.eval(e, ValueKind::Length).unwrap();
    match &h.app.session.doc.feature(bolt).unwrap().kind {
        FeatureKind::Hole { diameter, hole: HoleKind::Counterbore { cb_diameter, cb_depth, .. }, clearance: Some(c), .. } => {
            assert_eq!((length(diameter), length(cb_diameter), length(cb_depth)), (5.5, 9.5, 5.5));
            assert_eq!((c.size.as_str(), c.fit.as_str(), c.head.as_deref()), ("M5", "normal", Some("ISO 4762")));
        }
        other => panic!("not a clearance counterbore: {other:?}"),
    }
    // A diameter that names a parameter is the hole's own, even at the table's value (M4 normal
    // fit: 4.5 mm), and stays one through the edit.
    h.app.run("parameters.add", json!({"name":"bolt_d","expression":"4.5 mm"})).unwrap();
    h.app.run("solid.hole", json!({"position":[10,6,10],"clearance":"M4","diameter":"bolt_d"})).unwrap();
    let d = for_feature(&h.app, h.app.session.doc.features.last().unwrap().id, None).unwrap();
    let Kind::Hole { opts, .. } = &d.kind else { panic!("expected Hole") };
    assert_eq!((opts.clearance, opts.clearance_diameter.as_deref()), (true, Some("bolt_d")));
    // A countersink sized to a countersunk head reopens with that head (ISO 10642 M6: theoretical
    // dk 13.44, so Ø14.44 with the gap each side, 90°).
    h.app.run("solid.hole", json!({"position":[27,31,10],"clearance":"M6","head":"ISO 10642"})).unwrap();
    let mut d = for_feature(&h.app, h.app.session.doc.features.last().unwrap().id, None).unwrap();
    let Kind::Hole { kind, opts, cs_diameter, cs_angle, .. } = &mut d.kind else { panic!("expected Hole") };
    let countersunk = crate::dialogs_hole::SCREW_HEADS.iter().position(|h| h.1 == Some("ISO 10642")).unwrap();
    assert_eq!((*kind, opts.clearance, opts.head), (2, true, countersunk));
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| crate::dialogs_hole::head_row(ui, opts, 2, cs_diameter, cs_angle));
    output.textures_delta.clear();
    assert_eq!((cs_diameter.as_str(), cs_angle.as_str()), ("14.44 mm", "90 deg"));
}

#[test]
fn an_applied_parameter_hole_edit_keeps_following_the_automatic_drill() {
    for source in ["size_name", "size_name + ''"] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name":"size_name","expression":"M5","unit":"text"})).unwrap();
        // The blind hole ends at z=2. Reopening on the drilled body can pick that
        // floor, so repick the original top face when applying the depth edit.
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10})).unwrap();
        let top = face_sel(&h.app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        h.app.run("solid.hole", json!({"position":[10,10,10],"thread":source,"depth":8})).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        let mut d = for_feature(&h.app, id, None).unwrap();
        d.inputs[0].items = vec![top];
        let Kind::Hole { depth, .. } = &mut d.kind else { panic!("expected Hole") };
        *depth = "7 mm".into();
        for (cmd, p) in apply_commands(&h.app, &d).unwrap() {
            assert_eq!(p["params"]["thread"], source);
            assert!(p["params"].get("diameter").is_none());
            h.app.run(&cmd, p).unwrap();
        }
        h.app.run("parameters.change", json!({"name":"size_name","expression":"M6"})).unwrap();
        let saved = &h.app.session.doc.feature(id).unwrap().kind;
        assert!(matches!(saved, solidcraft_engine::doc::FeatureKind::Hole { auto_thread_diameter: true, thread: Some(t), .. } if t == source));
        let state = crate::open_meshing::session_world(&h.app.session);
        // The thread service's drill for M6 (ISO 2306).
        let drill = solidcraft_engine::doc::read_thread("M6").unwrap().tap_drill().unwrap();
        let wall = solidcraft_engine::kernel::cylinder_face_at(&state.bodies[0].body, cad_values::Vec3::new(10.0 + drill / 2.0, 10.0, 6.0)).unwrap();
        assert!(wall.internal && (2.0 * wall.radius - drill).abs() < 1e-8);
        // The diagram derives the same drill, while the command retains the expression.
        let d = for_feature(&h.app, id, None).unwrap();
        let Kind::Hole { diameter, opts, .. } = &d.kind else { panic!("expected Hole") };
        assert_eq!(crate::dialogs_hole::bore_diameter(&h.app.session.doc, diameter, opts, &|_, _| None), Some(drill));
        h.app.session.doc_mut().set_text_param("size_name", "unknown_size", None).unwrap();
        let error = preview_commands(&h.app, &d).unwrap_err();
        // The thread service's refusal of the size the parameter comes to.
        assert!(error.contains("unknown thread `unknown_size`"), "{error}");
    }
}

#[test]
fn rectangular_pattern_reference_keeps_its_pick_and_offset_on_edit() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("parameters.add", json!({"name": "margin", "expression": "10 mm"})),
        ("solid.box", json!({"length": 200, "width": 30, "height": 10, "body_name": "Plate"})),
        ("solid.hole", json!({"position": [10, 15, 10], "diameter": 4, "name": "Seed hole"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    let seed = h.app.session.doc.find_feature("Seed hole").unwrap().id;
    let edge = edge_sel_on(&h.app.session, Some("Plate"), Vec3::new(200.0, 15.0, 10.0)).unwrap();
    h.app.start("solid.pattern.rectangular");
    h.frames(4);
    mirror_object_type(&mut h, "Features");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items.push(Sel::Feature { id: seed });
        d.inputs[1].items.push(Sel::Axis { name: "X".into(), feature: None });
        if let Kind::PatternRect { count, .. } = &mut d.kind {
            *count = "7".into();
        }
        d.extra.insert("reversed".into(), json!(true));
    }
    h.step(&json!({"click": {"handle": "dialog:ui.pattern_distance_type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:ui.pattern_distance_type:ui.pattern_up_to_reference"}})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        assert_eq!(Some(d.active), d.pattern_reference_input(0));
        assert!(d.pattern_reference_input(1).is_none());
        assert!(d.primary().is_none());
        d.pick(&h.app.session, edge);
    }
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ui.pattern_offset_from"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "margin"})).unwrap();
    let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let params = &command[0].1;
    assert_eq!(params["count1"], json!("7"));
    assert_eq!(params["reference1"]["edge"], json!([200.0, 15.0, 10.0]));
    assert_eq!(params["offset1"], json!("margin"));
    assert!(params.get("spacing1").is_none());
    assert!(params.get("reversed").is_none());
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.as_ref()));
    let f = h.app.session.doc.features.last().unwrap();
    let saved = serde_json::to_value(&f.kind).unwrap();
    let d = for_feature(&h.app, f.id, None).unwrap();
    let input = d.pattern_reference_input(0).unwrap();
    assert!(matches!(d.inputs[input].items.as_slice(), [Sel::Edge { .. }]));
    let command = apply_commands(&h.app, &d).unwrap();
    let params = &command[0].1["params"];
    assert_eq!(params["reference1"], saved["pattern"]["reference1"]["target"]);
    assert_eq!(params["offset1"], json!("margin"));
    assert!(params.get("spacing1").is_none());
}

/// Reverse Normal and Thicken show each picked surface's normal as an arrow (#24925): the exact
/// normal, the way Reverse Normal will turn it, the way Thicken grows (both ways when symmetric).
#[test]
fn reverse_normal_and_thicken_show_the_surface_normal_as_an_arrow() {
    use crate::dialogs_surface::Surf;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.patch", json!({"sketch": "S", "body_name": "Sheet"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Sheet".into() }];
    let dirs = |h: &Harness, d: &Dialog| crate::canvas::normal_arrows(&h.app, d).iter().map(|(_, n)| n.z.round() as i32).collect::<Vec<_>>();
    let mut thicken = Dialog::for_command(&h.app, "surface.thicken").unwrap();
    if let Kind::Surface(Surf::Thicken { thickness, .. }) = &mut thicken.kind {
        *thickness = "2".into();
    }
    assert_eq!(dirs(&h, &thicken), [1]);
    if let Kind::Surface(Surf::Thicken { thickness, .. }) = &mut thicken.kind {
        *thickness = "-2".into();
    }
    assert_eq!(dirs(&h, &thicken), [-1]);
    if let Kind::Surface(Surf::Thicken { symmetric, .. }) = &mut thicken.kind {
        *symmetric = true;
    }
    assert_eq!(dirs(&h, &thicken), [1, -1]);
    let reverse = Dialog::for_command(&h.app, "surface.reverse_normal").unwrap();
    assert_eq!(dirs(&h, &reverse), [-1], "the arrow shows the way the face will point");
    h.app.run("surface.reverse_normal", json!({"body": "Sheet"})).unwrap();
    assert_eq!(dirs(&h, &Dialog::for_command(&h.app, "surface.reverse_normal").unwrap()), [1]);
}

/// #32410: Reverse Normal and Thicken show normal arrows on curved face picks too, even when the
/// picked point lies on the display mesh slightly off the exact curved surface.
#[test]
fn reverse_normal_shows_the_surface_normal_on_a_curved_face_pick() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "name": "Cyl", "body_name": "Cyl"})).unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let cyl = st.body("Cyl").unwrap();
    let side = (0..cyl.body.face_count())
        .find(|&i| cyl.body.face_normal_at(i, Vec3::new(10.0, 0.0, 10.0)).ok().flatten().is_some_and(|n| n.x > 0.9))
        .expect("cylindrical side face");
    // A point slightly off the exact radius (simulating a display-mesh triangle chord hit on a curved face).
    let mesh_hit = Vec3::new(9.95, 0.0, 10.0);
    assert!(cyl.body.face_normal_at(side, mesh_hit).unwrap().is_none(), "raw display-mesh hit sits outside kernel tolerance");
    let mut reverse = Dialog::for_command(&h.app, "surface.reverse_normal").unwrap();
    reverse.inputs[0].items = vec![Sel::Face { body: "Cyl".into(), index: side, point: mesh_hit }];
    let arrows = crate::canvas::normal_arrows(&h.app, &reverse);
    assert_eq!(arrows.len(), 1, "expected one reversed normal arrow on the curved face, got {arrows:?}");
    let (origin, dir) = arrows[0];
    assert!((origin.x - 10.0).abs() < 1e-4 && (origin.z - 10.0).abs() < 1e-4, "projected onto exact surface: {origin:?}");
    assert!(dir.x < -0.99 && dir.y.abs() < 1e-4 && dir.z.abs() < 1e-4, "reversed radial normal: {dir:?}");
}

/// A Box's Target Bodies: empty, it is All; the bodies picked there are the ones its Cut cuts,
/// stored as its participants, and the edit shows them again (#17895).
#[test]
fn a_box_cut_cuts_the_bodies_in_its_target_bodies() {
    let mut h = Harness::new();
    // Two overlapping blocks round the origin, where the 20 mm box goes.
    for name in ["A", "B"] {
        h.app.run("solid.box", json!({"length":40,"width":40,"height":40,"corner":[-20,-20,-20],"body_name":name})).unwrap();
    }
    h.app.start("solid.box");
    h.frames(4);
    if let Some(Kind::Primitive { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *operation = 2;
    }
    h.app.dialog.as_mut().unwrap().op_auto.manual = true;
    h.frames(2);
    let shown = |h: &Harness| h.app.dialog.as_ref().and_then(crate::dialogs::targets::bodies);
    assert_eq!(shown(&h), Some(vec![]), "a box has no body of its own to start with: All");
    crate::dialogs::targets::pick(h.app.dialog.as_mut().unwrap(), &h.app.session, &["A"]);
    h.frames(2);
    assert_eq!(shown(&h), Some(vec!["A".to_string()]));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "error={:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let f = h.app.session.doc.features.last().unwrap().clone();
    assert_eq!(f.participants, ["A"]);
    let st = crate::open_meshing::session_world(&h.app.session);
    let volume = |name: &str| solidcraft_engine::doc::kernel::measure(&st.body(name).unwrap().body).unwrap().volume;
    assert!((volume("A") - 56_000.0).abs() < 1e-6 && (volume("B") - 64_000.0).abs() < 1e-6, "{} {}", volume("A"), volume("B"));
    h.step(&json!({"call":"ui.editFeature","params":{"feature":f.name}})).unwrap();
    h.frames(8);
    assert_eq!(shown(&h), Some(vec!["A".to_string()]), "the edit shows the stored body");
}

#[test]
fn dome_body_drives_a_command_without_desktop_widgets() {
    use super::tool_body::{Picks, ToolBody, describe};
    use solidcraft_ui_intent::form::{Element, Field, Quantity, validate};

    struct Host {
        face: Option<Sel>,
        reverse: bool,
    }
    impl ToolBody for Host {
        fn picks(&mut self, mut picks: Picks<'_>) {
            let [face] = picks.inputs() else { panic!("a single pick role") };
            assert_eq!(face.label, "Face");
            assert!(!face.multi);
            if let Some(face) = self.face.take() {
                assert!(picks.choose(0, face));
            }
        }

        fn fields(&mut self, mut fields: Vec<Field<'_>>) {
            validate(&fields).unwrap();
            let [height, shape, options] = fields.as_mut_slice() else { panic!("a complete Dome body") };
            assert_eq!([height.id, shape.id, options.id], ["height", "shape", "feature_options"]);
            let Element::Expression { value, quantity: Some(Quantity::Length), .. } = &mut height.element else { panic!("a length") };
            **value = "3 mm".into();
            let Element::Binary { value, .. } = &mut shape.element else { panic!("a shape choice") };
            **value = true;
            let Element::Section { children, .. } = &mut options.element else { panic!("the Options section") };
            let [reverse] = children.as_mut_slice() else { panic!("the reverse option") };
            assert_eq!(reverse.id, "reverse");
            let Element::Toggle(_, value) = &mut reverse.element else { panic!("a toggle") };
            **value = self.reverse;
        }
    }

    let mut app = SolveApp::new(Session::default(), Default::default());
    app.run("solid.cylinder", json!({"radius":6,"height":12,"body_name":"Cylinder"})).unwrap();
    let point = Vec3::new(0.0, 0.0, 12.0);
    let world = crate::open_meshing::session_world(&app.session);
    let index = world.body("Cylinder").unwrap().body.face_at_point(point).unwrap().unwrap();
    let mut dialog = Dialog::for_command(&app, "solid.dome").unwrap();
    let mut host = Host { face: Some(Sel::Face { body: "Cylinder".into(), index, point }), reverse: true };
    describe(&mut app, &mut dialog, &mut host);
    let [(command, parameters)]: [(String, Value); 1] = apply_commands(&app, &dialog).unwrap().try_into().unwrap();
    assert_eq!(command, "solid.dome");
    assert_eq!(parameters["height"], "3 mm");
    assert_eq!(parameters["shape"], "spherical");
    assert_eq!(parameters["reverse"], true);
    assert!(app.run(&command, parameters).is_err(), "the engine rejects an inward dome");
    host.reverse = false;
    describe(&mut app, &mut dialog, &mut host);
    let [(command, parameters)]: [(String, Value); 1] = apply_commands(&app, &dialog).unwrap().try_into().unwrap();
    assert_eq!(parameters["reverse"], false);
    app.run(&command, parameters).unwrap();
    assert!(matches!(app.session.doc.features.last().map(|f| &f.kind), Some(FeatureKind::Dome { shape: DomeShape::Spherical, reverse: false, .. })));
}

#[test]
fn dome_desktop_panel_exposes_its_height_editor() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.start("solid.dome");
    h.frames(6);
    assert!(scenario::handle_at("dialog:Height").is_some(), "Height is reachable in the form");
    if let Ok(path) = std::env::var("SOLIDCRAFT_DOME_DIALOG_EVIDENCE") {
        let ctx = crate::fonts::test_context();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let mut textures = Default::default();
        for frame in 0..6 {
            let output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            });
            crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
            if frame == 5 {
                crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures).save(&path).unwrap();
            }
        }
    }
}

#[test]
fn escape_cancels_blend_dialogs_while_typing_without_applying() {
    for (command, field) in [("solid.fillet", "Radius"), ("solid.chamfer", "Distance")] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.start(command);
        h.frames(3);
        let at = scenario::handle_at(&format!("dialog:{field}")).unwrap();
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        assert!(h.ctx.memory(|memory| memory.focused().is_some()), "{command}");
        h.call("ui.click", json!({"x":at.x,"y":at.y,"button":"right"}));
        assert!(egui::Popup::is_any_open(&h.ctx) || crate::ui_kit::Menu::any_open(&h.ctx));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.dialog.is_some(), "the text menu owns the first Escape for {command}");
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        assert!(h.ctx.memory(|memory| memory.focused().is_some()), "{command}");
        h.step(&json!({"text":"7"})).unwrap();
        let authored = h.app.session.doc.to_json();
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.dialog.is_none(), "one Escape cancels {command}");
        assert_eq!(h.app.session.doc.to_json(), authored, "{command} must not apply");
    }
}

#[test]
fn fillet_dialog_accepts_a_curved_display_triangle_hit() {
    use solidcraft_engine::doc::naming;
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Cylinder"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let body = state.body("Cylinder").unwrap();
    let index = body.body.face_at_point(Vec3::new(10.0, 0.0, 10.0)).unwrap().unwrap();
    let name = naming::face_names(body)[index].clone();
    let mesh = body.mesh();
    let triangle = mesh.triangles.iter().zip(&mesh.tri_face).find_map(|(t, f)| if *f as usize == index { mesh.tri(t) } else { None }).unwrap();
    let point = Vec3::from(annular_samples::triangle_centroid(triangle.map(|p| [p.x, p.y, p.z])));
    assert_eq!(body.body.face_at_point(point).unwrap(), None, "the display hit is beyond modelling tolerance");
    h.app.session.selection = vec![Sel::Face { body: "Cylinder".into(), index, point }];
    let d = Dialog::for_command(&h.app, "solid.fillet").unwrap();

    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(preview_commands(&h.app, &d).unwrap(), commands);
    let (command, params) = &commands[0];
    assert_eq!(params["faces"], json!([name]));
    assert_eq!(params["body"], "Cylinder");
    h.app.run(command, params.clone()).unwrap();
}

/// Draft's Faces keep what was picked when a click moves the pointer a few pixels (#27315): the
/// view reads that as a box, which takes no whole face and must not clear the faces picked.
#[test]
fn a_box_that_takes_nothing_keeps_drafts_faces() {
    let faces = |h: &Harness| h.app.dialog.as_ref().map_or(0, |d| d.inputs[0].items.len());
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
    h.app.session.selection.clear();
    h.app.fit_view();
    h.frames(2);
    h.step(&json!({"start": "solid.draft"})).unwrap();
    h.frames(2);
    for face in [[10, 0, 10], [20, 10, 10]] {
        h.step(&json!({"click": {"world": face}})).unwrap();
        h.frames(2);
    }
    assert_eq!(faces(&h), 2, "two clicks pick two faces");
    h.step(&json!({"drag": [{"world": [10, 10, 20]}, {"world": [10, 10.6, 20]}], "steps": 2})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_some());
    assert_eq!(faces(&h), 2, "a box over part of a face leaves the picked faces");
    h.step(&json!({"click": {"world": [10, 10, 20]}, "shift": true})).unwrap();
    h.frames(2);
    assert_eq!(faces(&h), 3, "Shift+click adds one more face");
}

/// One face alone has no neighbour, so the window hides the tolerance: OK keeps the stored one.
#[test]
fn editing_a_surface_offset_keeps_its_tolerance() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    app.run("solid.box", serde_json::json!({"length": 20, "width": 20, "height": 10})).unwrap();
    let id = app
        .run("surface.offset", serde_json::json!({"faces": [[0, 0, 10]], "body": "Body1", "distance": "2 mm", "tolerance": "0.5 mm"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let before = app.session.doc.feature(id).unwrap().kind.clone();
    let d = for_feature(&app, id, None).unwrap();
    let c = apply_commands(&app, &d).unwrap();
    crate::test_support::run_all(&mut app, c);
    assert_eq!(app.session.doc.feature(id).unwrap().kind, before);
}

/// Offset Surface shows Corners and the tolerance once faces can share an edge: two picked, or a
/// chain from one. Corners stands under Tangent chain, which stays where it was, and a click on
/// it changes the corners only.
#[test]
fn offset_corners_show_for_several_faces_or_a_chain() {
    use crate::dialogs_surface::Surf;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let faces = [Vec3::new(20.0, 15.0, 20.0), Vec3::new(40.0, 15.0, 10.0)].map(|p| face_sel(&h.app.session, p).unwrap());
    h.app.session.selection = vec![faces[0].clone()];
    h.app.start("surface.offset");
    h.frames(4);
    let shown = || (scenario::rect_of("dialog:row:Corners").is_some(), scenario::rect_of("dialog:section:Advanced").is_some());
    assert_eq!(shown(), (false, false), "one face");
    let chain = |on: bool, h: &mut Harness| {
        if let Kind::Surface(Surf::Offset { chain, .. }) = &mut h.app.dialog.as_mut().unwrap().kind {
            *chain = on;
        }
        h.frames(4);
    };
    chain(true, &mut h);
    assert_eq!(shown(), (true, true), "a chain from one face");
    chain(false, &mut h);
    assert_eq!(shown(), (false, false), "one face again");
    h.app.dialog.as_mut().unwrap().inputs[0].items = faces.to_vec();
    h.frames(4);
    assert_eq!(shown(), (true, true), "two faces");
    let (row, corners) = (scenario::rect_of("dialog:row:Tangent chain").unwrap(), scenario::rect_of("dialog:row:Corners").unwrap());
    assert!(corners.top() >= row.bottom(), "Corners {corners:?} under Tangent chain {row:?}");
    let before = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1;
    h.step(&json!({"click": {"handle": "dialog:Corners:ui.offset_apart"}})).unwrap();
    h.frames(2);
    let mut expected = before.clone();
    expected["corners"] = json!("apart");
    assert_ne!(before, expected);
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1, expected);
}

/// The window remembers Advanced as it was left, folded by a plain offset too: one saved with a
/// tolerance opens it once, leaves it folded after that if the user folds it, and opens it again
/// the next time it is edited. A tolerance remembered for a new offset opens it as well.
#[test]
fn offset_opens_advanced_for_a_saved_tolerance_after_a_plain_one_left_it_folded() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let points = [Vec3::new(20.0, 15.0, 20.0), Vec3::new(40.0, 15.0, 10.0)];
    let id = h
        .app
        .run(
            "surface.offset",
            json!({"faces": [[20, 15, 20], [40, 15, 10]], "body": "Block", "distance": "6 mm", "tolerance": "0.02 mm", "body_name": "Shifted"}),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let saved = h.app.session.doc.feature(id).unwrap().kind.clone();
    let start = |h: &mut Harness| {
        h.app.session.selection = points.map(|p| crate::dialogs::face_sel_on(&h.app.session, Some("Block"), p).unwrap()).to_vec();
        h.app.start("surface.offset");
        h.frames(4);
        assert!(scenario::rect_of("dialog:section:Advanced").is_some(), "two faces have the section");
    };
    let in_view = || scenario::rect_of("dialog:row:Tolerance").is_some();
    let press = |h: &mut Harness, step: Value| {
        h.step(&step).unwrap();
        h.frames(4);
    };
    start(&mut h);
    assert!(!in_view(), "a plain offset leaves Advanced folded");
    press(&mut h, json!({"widget": "Cancel"}));
    assert!(h.app.dialog.is_none());

    for _ in 0..2 {
        h.app.edit_feature(id);
        h.frames(4);
        assert!(in_view(), "the saved tolerance is in view");
        press(&mut h, json!({"click": {"handle": "dialog:section:Advanced"}}));
        assert!(!in_view(), "folded by the user, it stays folded");
        press(&mut h, json!({"widget": "OK"}));
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        assert_eq!(h.app.session.doc.feature(id).unwrap().kind, saved);
    }

    h.app.preferences.remember_dialog_values = true;
    h.app.edit_feature(id);
    h.frames(4);
    let edited = h.app.dialog.clone().unwrap();
    press(&mut h, json!({"click": {"handle": "dialog:section:Advanced"}}));
    press(&mut h, json!({"widget": "Cancel"}));
    crate::dialogs::remember(&mut h.app, &edited);
    start(&mut h);
    assert!(in_view(), "the remembered tolerance is in view");
}

/// Restore outer boundary is a checkbox, as it was. Full turn comes with it, under every other row,
/// on a face that turns round an axis only. Each changes its own value alone: Full turn waits
/// unsent while the boundary is left as it is, and stays shown, once on, whatever is picked then.
#[test]
fn untrim_offers_the_full_turn_on_round_faces_only() {
    use crate::dialogs_surface::Surf;
    const OUTER: &str = "dialog:checkbox:Restore outer boundary";
    const FULL: &str = "dialog:checkbox:ui.untrim_outer_full";
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"base": [0, 0, 0], "radius": 10, "height": 20, "body_name": "Post"})).unwrap();
    let (flat, round) = (Vec3::new(0.0, 0.0, 20.0), Vec3::new(0.0, 10.0, 10.0));
    let open = |h: &mut Harness, at: Vec3| {
        h.app.dialog = None;
        h.app.session.selection = vec![crate::dialogs::face_sel(&h.app.session, at).unwrap()];
        h.app.start("surface.untrim");
        h.frames(4);
    };
    let click = |h: &mut Harness, handle: &str| {
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.frames(2);
    };
    let sent = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1;
    let full_shown = || scenario::handle_at(FULL).is_some();
    open(&mut h, flat);
    assert!(sent(&h).get("outer").is_none(), "a new Untrim leaves the outer boundary");
    click(&mut h, OUTER);
    assert_eq!(sent(&h)["outer"], json!(true));
    assert!(!full_shown(), "no full turn on a flat face");

    open(&mut h, round);
    let before = sent(&h);
    assert!(!full_shown(), "nor while the outer boundary is left as it is");
    let in_place = scenario::rect_of("dialog:row:In place (surfaces)").unwrap();
    click(&mut h, OUTER);
    let mut expected = before.clone();
    expected["outer"] = json!(true);
    assert_eq!(sent(&h), expected);
    assert_eq!(scenario::rect_of("dialog:row:In place (surfaces)").unwrap().top(), in_place.top(), "no row moves");
    click(&mut h, FULL);
    expected["outer"] = json!("full");
    assert_eq!(sent(&h), expected);
    click(&mut h, OUTER);
    assert_eq!(sent(&h), before, "off, the full turn waits unsent");
    assert!(!full_shown());
    click(&mut h, OUTER);
    assert_eq!(sent(&h), expected, "and is there again with it");

    // The flat face picked instead: the choice stands, and shows.
    let top = crate::dialogs::face_sel(&h.app.session, flat).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![top];
    h.frames(4);
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Surface(Surf::Untrim { outer: true, full: true, .. })));
    assert!(full_shown());
    click(&mut h, FULL);
    assert_eq!(sent(&h)["outer"], json!(true));
}

/// A Stitch whose preview stays open says so under its rows, with what to try: two flat sheets
/// 0.2 mm apart. With the open edges intended there is nothing to say, and the rows stay put.
#[test]
fn a_stitch_that_stays_open_says_what_to_try() {
    let mut h = Harness::new();
    for (name, x0, x1) in [("Left", 0.0, 30.0), ("Right", 30.2, 60.0)] {
        h.app.run("sketch.create", json!({"plane": "XY", "name": name})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [x0, 0], "p1": [x1, 30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("surface.patch", json!({"sketch": name, "body_name": name})).unwrap();
    }
    h.app.session.selection = vec![Sel::Body { name: "Left".into() }, Sel::Body { name: "Right".into() }];
    h.app.start("surface.stitch");
    h.frames(2);
    h.frames_after_preview(6);
    let hint = || scenario::rect_of("dialog:stitch_open_hint");
    let row = || scenario::rect_of("dialog:row:ui.stitch_allow_open").unwrap();
    assert!(h.app.preview.warning.as_deref().is_some_and(|w| w.contains("remains open")), "{:?}", h.app.preview.warning);
    let (said, before) = (hint().expect("what to try"), row());
    assert!(said.top() >= before.bottom(), "{said:?} under {before:?}");
    h.step(&json!({"click": {"handle": "dialog:checkbox:ui.stitch_allow_open"}})).unwrap();
    h.frames(2);
    h.frames_after_preview(6);
    assert_eq!(h.app.preview.warning, None);
    assert!(hint().is_none(), "the open edges are intended");
    assert_eq!(row().top(), before.top(), "no row moves");
}

/// Unstitch says why it can't take a face and an edge together while OK is disabled.
#[test]
fn unstitch_says_why_a_face_and_an_edge_do_not_go_together() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch": "S", "distance": 20, "body_name": "Tube"})).unwrap();
    let edge = edge_sel(&h.app.session, Vec3::new(0.0, 0.0, 10.0)).unwrap();
    let face = face_sel(&h.app.session, Vec3::new(10.0, 0.0, 10.0)).unwrap();
    h.app.session.selection = vec![edge.clone()];
    h.app.start("surface.unstitch");
    h.frames(4);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![edge.clone()], "the selected edge goes into the box");
    assert!(scenario::rect_of("dialog:unstitch_refusal").is_none(), "an edge alone");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![edge, face];
    h.frames(4);
    assert!(scenario::rect_of("dialog:unstitch_refusal").is_some(), "both: the reason shows");
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0));
}

/// A refusal's head line is the short sentence of the agreed design, not the kernel's words:
/// "Can't draft one face at 20°.", the count for more than one, the angle without trailing zeros.
#[test]
fn a_refused_draft_s_head_line_says_how_many_faces_at_what_angle() {
    use solidcraft_engine::doc::RefusedHead;
    crate::i18n::install();
    assert_eq!(crate::dialogs::refused_head(&RefusedHead::Draft { degrees: 20.0 }, 1), "Can't draft one face at 20°.");
    assert_eq!(crate::dialogs::refused_head(&RefusedHead::Draft { degrees: 2.5 }, 3), "Can't draft 3 faces at 2.5°.");
    assert_eq!(crate::dialogs::refused_head(&RefusedHead::Enlarge { degrees: 3.0 }, 1), "Can't draft the walls at 3° with Enlarge.");
}

/// Faces picked in Keep undrafted that can't stay as drawn are headed as faces that can't be kept
/// undrafted, not as faces to draft: "Can't keep one face undrafted.", and the count for more.
#[test]
fn kept_faces_that_cannot_stay_as_drawn_head_the_list_as_kept_undrafted() {
    use solidcraft_engine::doc::RefusedHead;
    crate::i18n::install();
    assert_eq!(crate::dialogs::refused_head(&RefusedHead::Keep, 1), "Can't keep one face undrafted.");
    assert_eq!(crate::dialogs::refused_head(&RefusedHead::Keep, 2), "Can't keep 2 faces undrafted.");
}

/// A freeform face's advice names the feature to build draft into, where one feature made every
/// face listed, and says "the features that made them" where several did, or one is unknown.
#[test]
fn freeform_advice_names_the_feature_to_build_draft_into() {
    use solidcraft_engine::doc::{RefusedFace, RefusedGroup, RefusedHead, RefusedKind, RefusedWhy};
    crate::i18n::install();
    let face = |face: usize, feature: Option<&str>| RefusedFace {
        face,
        feature: feature.map(str::to_string),
        kind: RefusedKind::Face,
        name: format!("F{face}"),
    };
    let advice = |faces: Vec<RefusedFace>| {
        let group = RefusedGroup { why: RefusedWhy::FreeformLess, faces, move_before: Vec::new(), draw_square: Vec::new(), cannot_follow: None };
        crate::dialogs::refused_advice(&group, &RefusedHead::Draft { degrees: 3.0 })
    };
    let one = "These are freeform faces, which Parting Draft can't tilt. Keep undrafted if it draws from the mold; otherwise build draft into Sweep.";
    assert_eq!(advice(vec![face(3, Some("Sweep")), face(4, Some("Sweep"))]), one);
    let many = "These are freeform faces, which Parting Draft can't tilt. Keep undrafted if it draws from the mold; otherwise build draft into the features \
         that made them.";
    assert_eq!(advice(vec![face(3, Some("Sweep")), face(5, Some("Loft2"))]), many);
    assert_eq!(advice(vec![face(3, Some("Sweep")), face(6, None)]), many);
}

/// A refused group's rows name each face by its feature and kind, numbering a feature's kind only
/// where the group holds more than one, in the group's order, interleaved with other features and
/// kinds; faces of an unknown feature are numbered together. A group of thousands is named too.
#[test]
fn refused_rows_number_a_feature_s_repeated_kind_in_the_group_s_order() {
    use solidcraft_engine::doc::{RefusedFace, RefusedKind};
    crate::i18n::install();
    let face = |face: usize, feature: Option<&str>, kind| RefusedFace { face, feature: feature.map(str::to_string), kind, name: format!("F{face}") };
    let faces = [
        face(1, Some("Housing"), RefusedKind::Round),
        face(2, Some("Bore"), RefusedKind::HoleWall),
        face(3, Some("Housing"), RefusedKind::Round),
        face(4, Some("Housing"), RefusedKind::Wall),
        face(5, None, RefusedKind::Round),
        face(6, None, RefusedKind::Round),
        face(7, Some("Housing"), RefusedKind::Round),
    ];
    assert_eq!(
        crate::dialogs::refused_row_names(&faces),
        [
            "Housing · round 1",
            "Bore · hole wall",
            "Housing · round 2",
            "Housing · wall",
            "an earlier feature · round 1",
            "an earlier feature · round 2",
            "Housing · round 3",
        ]
    );
    // under its feature's open row, a face's row shows its kind alone, numbered the same way
    assert_eq!(crate::dialogs::refused_row_kinds(&faces), ["round 1", "hole wall", "round 2", "wall", "round 1", "round 2", "round 3"]);
    let many: Vec<RefusedFace> = (0..5000).map(|i| face(i, Some("Knurl"), RefusedKind::Face)).collect();
    let names = crate::dialogs::refused_row_names(&many);
    assert_eq!((names[0].as_str(), names[4999].as_str()), ("Knurl · face 1", "Knurl · face 5000"));
}

/// A refused group folds each feature's faces into one row, at the feature's first face: closed it
/// stands for them all, open they follow it. A feature's only face, and faces of an unknown feature,
/// keep their own rows.
#[test]
fn a_refused_group_folds_a_feature_s_faces_into_one_row_that_opens() {
    use crate::dialogs::{RefusedEntry, refused_entries};
    use solidcraft_engine::doc::{RefusedFace, RefusedKind};
    crate::i18n::install();
    let face = |face: usize, feature: Option<&str>| RefusedFace {
        face,
        feature: feature.map(str::to_string),
        kind: RefusedKind::Round,
        name: format!("F{face}"),
    };
    let faces = [face(1, Some("Coil1")), face(2, Some("Bore")), face(3, Some("Coil1")), face(4, None), face(5, None), face(6, Some("Coil1"))];
    let coil = |open| RefusedEntry::Feature { feature: "Coil1".into(), faces: vec![0, 2, 5], open };
    let one = RefusedEntry::Face;
    assert_eq!(refused_entries(&faces, |_| false), [coil(false), one(1), one(3), one(4)]);
    assert_eq!(refused_entries(&faces, |f| f == "Coil1"), [coil(true), one(0), one(2), one(5), one(1), one(3), one(4)]);
    assert_eq!(refused_entries(&[face(7, Some("Fillet3"))], |_| false), [one(0)], "one face keeps its row");
    assert_eq!(tr!("refused_faces.feature_faces", feature = "Coil1", count = "28").to_string(), "Coil1 · 28 faces");
}

/// A Parting Draft through a bore's axis builds, and its dialog says the bore may need a core:
/// new, and edited (bherbruck's review of #32671, 12-23). Off the axis, the preview is refused
/// and the note isn't shown.
#[test]
fn a_parting_draft_through_a_bore_s_axis_says_it_may_need_a_core() {
    crate::i18n::install();
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner": [-30, -20, -15], "length": 60, "width": 40, "height": 30, "body_name": "Block"})).unwrap();
    h.app
        .run(
            "solid.cylinder",
            json!({"base": [-40, 0, 0], "axis": [1, 0, 0], "radius": 8, "height": 80, "operation": "cut", "targets": ["Block"], "name": "Bore"}),
        )
        .unwrap();
    let want = "Bore may need a core: holes and inside rounds the parting plane cuts through their axis are left as drawn.";
    let mut d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    let built = crate::preview::compute(&h.app.session, &preview_commands(&h.app, &d).unwrap(), colors).unwrap();
    assert_eq!(built.report.as_ref().map(|r| r["may_need_core"].clone()), Some(json!(["Bore"])));
    h.app.preview.report = built.report;
    assert_eq!(crate::dialogs::parting_draft_core_note(&h.app, &d).as_deref(), Some(want));
    // a preview refused says nothing of a core
    h.app.preview.error = Some("refused".into());
    assert_eq!(crate::dialogs::parting_draft_core_note(&h.app, &d), None);
    h.app.preview.error = None;

    // edited: the redefine's preview says it too
    let (command, params) = apply_commands(&h.app, &d).unwrap().remove(0);
    h.app.run(&command, params).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    let d = for_feature(&h.app, id, None).unwrap();
    let built = crate::preview::compute(&h.app.session, &preview_commands(&h.app, &d).unwrap(), colors).unwrap();
    h.app.preview.report = built.report;
    assert_eq!(crate::dialogs::parting_draft_core_note(&h.app, &d).as_deref(), Some(want));
}

/// Parting Draft's advice names the features to move it before, as the agreed design shows it
/// ("move Parting Draft before Fillet1 and Fillet2 in the History"), or to draw square, says a
/// full round can't follow yet, gives the hole group's and the undercuts' plain advice, and tells
/// a face tilted too little the angle it needs.
#[test]
fn parting_draft_s_advice_names_the_features_to_move_it_before() {
    use solidcraft_engine::doc::{RefusedGroup, RefusedHead, RefusedWhy};
    crate::i18n::install();
    let head = RefusedHead::Draft { degrees: 3.0 };
    let names = |n: &[&str]| n.iter().map(|f| f.to_string()).collect::<Vec<_>>();
    let rounds = |before: &[&str], square: &[&str], full: Option<&[&str]>| RefusedGroup {
        why: RefusedWhy::TooLittle,
        faces: Vec::new(),
        move_before: names(before),
        draw_square: names(square),
        cannot_follow: full.map(names),
    };
    let plain = |why| RefusedGroup { why, faces: Vec::new(), move_before: Vec::new(), draw_square: Vec::new(), cannot_follow: None };
    let advice = |g: RefusedGroup| crate::dialogs::refused_advice(&g, &head);
    // The 12-22 wording review (#32671) reworded these two; they read "Keep them undrafted." and "Keep them
    // undrafted if the mold won't lock the pattern, or check the parting plane." (C55, #35612: before that,
    // "Keep them undrafted, or check the parting plane.")
    let sides = RefusedHead::Parting { positive_groups: 1, positive: 3.0, negative: 7.0 };
    let text = |why, index| crate::dialogs::refused_group_text(&plain(why), sides, index);
    assert_eq!(text(RefusedWhy::DraftedLess, 0).1, advice(plain(RefusedWhy::DraftedLess)));
    assert!(text(RefusedWhy::DraftedLess, 1).1.contains("at least 7°"));
    let (reason, help) = text(RefusedWhy::KeptTangent, 1);
    assert!(!reason.contains('°'));
    assert!(help.contains("Remove the listed faces from Keep undrafted"), "{help}");
    // short headings: what they leave out, the advice says
    for (why, heading) in [
        (RefusedWhy::HoleAcross, "Holes that may need a core"),
        (RefusedWhy::TooLittle, "Rounds that can't follow"),
        (RefusedWhy::KeptTangent, "Can't be kept undrafted"),
        (RefusedWhy::NearlySquare, "Walls almost along the pull"),
        (RefusedWhy::FreeformLess, "Freeform, too little draft"),
    ] {
        assert_eq!(solidcraft_ui_text::tr_by_id(crate::dialogs::refused_why_ids(why).0), heading);
    }
    assert_eq!(advice(plain(RefusedWhy::HoleAcross)), "Inside rounds may need a core too. Keep undrafted.");
    assert!(help.starts_with("These faces are tangent to a drafted wall. "), "{help}");
    let nearly = advice(plain(RefusedWhy::NearlySquare));
    assert!(nearly.starts_with("They're almost, but not exactly, along the pull. "), "{nearly}");
    assert_eq!(
        advice(plain(RefusedWhy::Undercut)),
        "Keep undrafted if cored, or if the mold won't lock the pattern. Otherwise check the parting plane."
    );
    assert_eq!(advice(plain(RefusedWhy::DraftedLess)), "Give them at least 3° where they're made: their sketch or an earlier draft.");
    assert_eq!(
        advice(rounds(&["Fillet1"], &[], None)),
        "These can't follow the drafted walls yet. Move Parting Draft before Fillet1 in the History, so the rounds come after it."
    );
    assert_eq!(
        advice(rounds(&["Fillet1", "Fillet2", "Fillet3"], &[], None)),
        "These can't follow the drafted walls yet. Move Parting Draft before Fillet1, Fillet2 and Fillet3 in the History, so the rounds come \
         after it."
    );
    assert_eq!(
        advice(rounds(&[], &["Base"], None)),
        "These can't follow the drafted walls yet. Draw these corners square in Base, then round them after the draft."
    );
    assert_eq!(advice(rounds(&[], &[], Some(&["Housing"]))), "These can't follow the drafted walls yet.");
    assert_eq!(
        advice(rounds(&["Fillet1"], &[], Some(&["Housing"]))),
        "Move Parting Draft before Fillet1 in the History, so the rounds come after it. Those from Housing can't follow the drafted walls yet."
    );
    assert_eq!(
        advice(rounds(&[], &["Base"], Some(&[]))),
        "Draw these corners square in Base, then round them after the draft. The others can't follow the drafted walls yet."
    );
    assert_eq!(
        advice(rounds(&["Fillet1"], &["Base"], Some(&["Housing"]))),
        "Move Parting Draft before Fillet1 in the History, so the rounds come after it. Draw these corners square in Base, then round them after \
         the draft. Those from Housing can't follow the drafted walls yet."
    );
    let mut unproved = plain(RefusedWhy::Unproved);
    assert_eq!(advice(unproved.clone()), "Draft these faces by hand.");
    unproved.move_before = names(&["Fillet1"]);
    assert_eq!(advice(unproved), "Move Parting Draft before Fillet1 in the History, so the rounds come after it.");
}

/// Enlarge's walls running into each other read the same reason with or without a face listed,
/// and advice that points at the listed face only where there is one: the floor's, another
/// face's, or, with none listed, what to try.
#[test]
fn walls_that_run_into_each_other_read_their_reason_and_advice() {
    use solidcraft_engine::doc::{RefusedGroup, RefusedHead, RefusedWhy};
    crate::i18n::install();
    let head = RefusedHead::Enlarge { degrees: 3.0 };
    let group = |why| RefusedGroup { why, faces: Vec::new(), move_before: Vec::new(), draw_square: Vec::new(), cannot_follow: None };
    let advice = |why| crate::dialogs::refused_advice(&group(why), &head);
    for why in [RefusedWhy::GrowsInto, RefusedWhy::GrowsIntoOnFloor, RefusedWhy::GrowsIntoUnlisted] {
        assert_eq!(solidcraft_ui_text::tr_by_id(crate::dialogs::refused_why_ids(why).0), "Enlarged walls would collide");
    }
    assert_eq!(
        advice(RefusedWhy::GrowsInto),
        "At least one feature would grow into another where the listed face is. Add clearance between the features that meet, lower the \
         angle, or use Shrink."
    );
    assert_eq!(
        advice(RefusedWhy::GrowsIntoOnFloor),
        "Features standing on the listed face would grow into each other. Add clearance between those features, lower the angle, or use \
         Shrink."
    );
    assert_eq!(advice(RefusedWhy::GrowsIntoUnlisted), "Add clearance between the features, lower the angle, or use Shrink.");
    assert_eq!(crate::dialogs::refused_head(&head, 0), "Can't draft the walls at 3° with Enlarge.");
}

/// A group of one face is advised in the singular, in every advice whose words count the faces; two
/// faces keep the plural.
#[test]
fn a_group_of_one_face_is_advised_in_the_singular() {
    use solidcraft_engine::doc::{RefusedFace, RefusedGroup, RefusedHead, RefusedKind, RefusedWhy as W};
    crate::i18n::install();
    let face = |k: usize| RefusedFace { face: k, name: format!("F{k}:side"), feature: Some("Pad".into()), kind: RefusedKind::Face };
    let group = |why, n: usize| RefusedGroup {
        why,
        faces: (0..n).map(face).collect(),
        move_before: Vec::new(),
        draw_square: Vec::new(),
        cannot_follow: None,
    };
    let advice = |g: &RefusedGroup| crate::dialogs::refused_advice(g, &RefusedHead::Draft { degrees: 3.0 });
    for (why, one, many) in [
        (W::FreeformLess, "This is a freeform face", "These are freeform faces"),
        (W::KeptTangent, "This face is tangent", "These faces are tangent"),
        (W::NearlySquare, "It's almost", "They're almost"),
        (W::DraftedLess, "Give it at least", "Give them at least"),
        (W::Unproved, "Draft this face by hand.", "Draft these faces by hand."),
        (W::TooLittle, "This can't follow", "These can't follow"),
        (W::Closes, "leave it out", "leave them out"),
        (W::LoopGap, "draft it on its own", "draft them on their own"),
    ] {
        let (single, plural) = (advice(&group(why, 1)), advice(&group(why, 2)));
        assert!(single.contains(one), "{why:?}, one face: {single}");
        assert!(plural.contains(many), "{why:?}, two faces: {plural}");
    }
    let square = |n| RefusedGroup { draw_square: vec!["Base".into()], ..group(W::TooLittle, n) };
    assert_eq!(advice(&square(1)), "This can't follow the drafted walls yet. Draw this corner square in Base, then round it after the draft.");
    assert_eq!(advice(&square(2)), "These can't follow the drafted walls yet. Draw these corners square in Base, then round them after the draft.");
    let before = advice(&RefusedGroup { move_before: vec!["Fillet1".into()], ..group(W::TooLittle, 1) });
    assert!(before.ends_with("so the round comes after it."), "{before}");
}

/// A refused face is ringed where the model has it now: found again by its name after a later
/// feature renumbered the body's faces (a pocket cut into the post), and not at all once no
/// face has the name.
#[test]
fn a_refused_face_is_found_again_by_its_name() {
    use solidcraft_engine::doc::naming;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 50, "body_name": "Post"})).unwrap();
    let index_of = |h: &Harness, name: &str| {
        let st = h.app.session.model.state();
        naming::face_names(st.body("Post").unwrap()).iter().position(|n| n == name)
    };
    let before = index_of(&h, "F1:-x").unwrap();
    assert_eq!(crate::dialogs::refused_face_now(&h.app, "Post", before, "F1:-x"), Some(before));
    h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [3, 3, 40], "operation": "cut", "targets": ["Post"]})).unwrap();
    let now = index_of(&h, "F1:-x");
    assert!(now.is_some());
    assert_eq!(crate::dialogs::refused_face_now(&h.app, "Post", before, "F1:-x"), now);
    assert_eq!(crate::dialogs::refused_face_now(&h.app, "Post", before, "F9:none"), None);
    assert_eq!(crate::dialogs::refused_face_now(&h.app, "Nothing", before, "F1:-x"), None);
}

#[test]
fn loft_cylinder_top_and_offset_circle_keep_sections_not_hidden_origin() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius":10,"height":10,"body_name":"Cylinder"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","offset":30})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.loft").unwrap();
    let origin = Hit::SketchPoint { sketch, id: "origin".into(), at: cad_values::Vec2::ZERO };
    assert!(d.candidate(&h.app.session, &origin).is_none());
    let world = h.app.session.world_state().unwrap();
    let face = world.body("Cylinder").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.999)).unwrap();
    let point = Vec3::new(0.0, 0.0, 10.0);
    let face_hit = Hit::Face { body: "Cylinder".into(), index: face.index, point };
    // The invisible origin is hit first; the face behind it must win the same
    // candidate search used by the viewport.
    let picked = [origin, face_hit].iter().find_map(|hit| d.candidate(&h.app.session, hit)).unwrap();
    assert_eq!(picked, Sel::Face { body: "Cylinder".into(), index: face.index, point });
    d.pick(&h.app.session, picked);
    d.pick(&h.app.session, Sel::Profile { sketch, index: 0 });
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1["sections"], json!([{"face":[0.0,0.0,10.0],"body":"Cylinder"},{"sketch":sketch,"profiles":[0]}]));
    // Visible explicit points remain candidates, even at the hidden origin's position.
    let explicit = Hit::SketchPoint { sketch, id: "p1".into(), at: cad_values::Vec2::ZERO };
    assert_eq!(d.candidate(&h.app.session, &explicit), Some(Sel::SketchPoint { id: format!("{sketch}:p1") }));
    // A deliberately selected point still serialises as an apex.
    let mut apex = Dialog::for_command(&h.app, "solid.loft").unwrap();
    apex.pick(&h.app.session, Sel::SketchPoint { id: format!("{sketch}:origin") });
    apex.pick(&h.app.session, Sel::Profile { sketch, index: 0 });
    assert_eq!(apply_commands(&h.app, &apex).unwrap()[0].1["sections"][0], json!({"sketch":sketch,"point":"origin"}));
}

/// #32840: Edit Feature on a Plane at Angle about a construction axis shows that axis.
#[test]
fn edit_feature_shows_a_plane_at_angles_construction_axis() {
    let mut h = Harness::new();
    h.app.run("construct.axis.two_planes", json!({"a": "XZ", "b": "YZ"})).unwrap();
    h.app.run("construct.plane.at_angle", json!({"base": "XY", "axis": "Axis1", "angle": "30 deg"})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    let d = crate::dialogs::for_feature(&h.app, id, None).expect("the plane opens for editing");
    assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Axis { .. }]), "{:?}", d.inputs[1].items);
}

#[test]
fn rectangular_pattern_total_length_fields_have_distinct_ids() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.pattern.rectangular").unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
    d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    d.inputs[2].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    d.extra.insert("distance1".into(), json!("count_total"));
    d.extra.insert("distance2".into(), json!("count_total"));
    h.app.dialog = Some(d);
    h.settle();
    let first = scenario::rect_of("dialog:extent1").unwrap();
    let second = scenario::rect_of("dialog:extent2").unwrap();
    assert_ne!(first, second);
}

/// #9083: Revolve and Coil cut off the choices themselves ("One …", "Two …", "Symm…"). Choices
/// that don't fit side by side are a dropdown now, and the card widens for a dropdown's longest
/// choice, so nothing the card shows is cut.
#[test]
fn revolve_coil_pattern_and_thread_cards_cut_off_no_choice() {
    fn each(shape: &egui::Shape, f: &mut impl FnMut(&egui::epaint::TextShape)) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| each(shape, f)),
            egui::Shape::Text(text) => f(text),
            _ => {}
        }
    }
    let mut h = fixture();
    for command in ["solid.revolve", "solid.coil", "solid.pattern.rectangular", "solid.thread"] {
        h.call("ui.start", json!({"command": command}));
        h.frames_after_sketch_refresh(8);
        let card = crate::scenario::rect_of("dialog:card").unwrap_or_else(|| panic!("{command}: its card is open"));
        let mut cut = Vec::new();
        for clipped in &h.shapes {
            each(&clipped.shape, &mut |text| {
                if card.contains(text.pos) && text.galley.rows.iter().any(|row| row.glyphs.iter().any(|glyph| glyph.chr == '…')) {
                    cut.push(text.galley.text().to_string());
                }
            });
        }
        assert!(cut.is_empty(), "{command}: cut off: {cut:?}");
        h.call("ui.key", json!({"key": "Escape"}));
        h.call("ui.key", json!({"key": "Escape"}));
        h.frames(4);
    }
}

/// Audit what a command can open, even when the current selection cannot
/// seed its dialog. Keep the exceptional routes beside the audit, since
/// changing SolveApp::interactive would also change runtime dispatch.
fn can_start_tool(app: &crate::SolveApp, id: &str) -> bool {
    use crate::brush_3d;

    // Dialog::for_command needs an existing stroke, text, gear or standard part.
    matches!(id, brush_3d::EDIT | brush_3d::SCALE | "sketch.edit_text" | "sketch.move" | "gear.edit" | "parts.resize")
        // SolveApp::start_with_variant_memory can delegate to another command
        // or enter a tool directly, before the ordinary constructors run.
        || matches!(
            id,
            "solid.press_pull" | "timeline.delete" | "edit.repeat" | "sketch.create3d" | brush_3d::ERASE
                | "occurrence.move" | "drawing.sheet_sketch" | "drawing.sketch.create"
                | "appearance.paint" | "appearance.pick_up"
                | "sketch.insert_airfoil" | "sketch.insert_dxf" | "sketch.insert_svg" | "sheet.export_dxf"
        )
        || crate::drawing_workspace::can_open_options(id)
        // The always-visible Sketch tab can first ask for a sketch plane.
        || solidcraft_engine::find_command(id)
            .and_then(crate::workspace::destination)
            .is_some_and(|(tab, panel)| tab == "SKETCH" && matches!(panel, "CREATE" | "REFERENCE"))
        || app.interactive(id)
}

#[test]
fn command_registry_rejects_conditional_dialogs_and_delegated_tool_starts() {
    use solidcraft_ui_intent::form::registration::{self, Registration};

    let h = Harness::new();
    let invalid: &[(&str, registration::Definition)] = &[
        ("sketch.edit_ink", || Ok(Registration::NonInteractive { command: "sketch.edit_ink", reason: "no stroke selected" })),
        ("sketch.scale_ink", || Ok(Registration::NonInteractive { command: "sketch.scale_ink", reason: "no stroke selected" })),
        ("solid.press_pull", || Ok(Registration::NonInteractive { command: "solid.press_pull", reason: "delegates to another tool" })),
    ];
    for &(command, definition) in invalid {
        let error = registration::audit([command], "", &[definition], |_| None, |id| can_start_tool(&h.app, id)).unwrap_err();
        assert_eq!(error, format!("{command}: invalid non-interactive classification"));
    }
    for id in ["gear.edit", "parts.resize", "sketch.edit_text", "sketch.create3d", "occurrence.move", "solid.extrude", "sketch.line"] {
        assert!(can_start_tool(&h.app, id), "{id}");
    }
    assert!(!can_start_tool(&h.app, "view.fit"));
}

#[test]
fn command_registry_requires_classified_tool_modes_and_inputs() {
    use solidcraft_ui_intent::form::registration;

    let h = Harness::new();
    let commands = solidcraft_engine_app::command_specs();
    // Tools that were in review before definitions were required: exempt once they land. The list
    // only shrinks (`cargo xtask ui-modules`), so every later tool gets the full check.
    // An entry whose command isn't here, or has its definition by now, is passed over.
    let defined: Vec<&str> = (crate::tools::REGISTRATIONS.iter().filter_map(|definition| definition().ok()))
        .map(|entry| match entry {
            registration::Registration::Interactive { command, .. } | registration::Registration::NonInteractive { command, .. } => command,
        })
        .collect();
    let landed = |id: &&str| commands.iter().any(|spec| spec.id == *id) && !defined.contains(id);
    let in_review = include_str!("../../../xtask/viewport-tools-in-review.txt").lines().filter(landed);
    // So are the commands that were in review then and open no tool: one that does needs its definition.
    let no_tool: Vec<&str> = include_str!("../../../xtask/viewport-commands-in-review.txt").lines().filter(landed).collect();
    for id in &no_tool {
        assert!(!can_start_tool(&h.app, id), "{id} can open a tool: remove it from xtask/viewport-commands-in-review.txt and add its definition");
    }
    let exempt = include_str!("../../../xtask/viewport-legacy.txt").lines().chain(in_review).chain(no_tool).collect::<Vec<_>>().join("\n");
    let report = registration::audit(
        commands.iter().map(|spec| spec.id),
        &exempt,
        crate::tools::REGISTRATIONS,
        |id| solidcraft_engine_app::find_command(id)?.contract.map(|contract| contract.input_schema().as_value().clone()),
        |id| can_start_tool(&h.app, id),
    )
    .unwrap_or_else(|missing| panic!("{missing}"));
    for note in report {
        eprintln!("Viewport registration: {note}");
    }
}

/// Twelve bores across the pull in a 40 × 30 × 20 block, one feature each, and a Parting Draft at 1°
/// that refuses them as holes that may need a core, kept as a failed feature. Returns the draft's id.
fn twelve_bores_refused(h: &mut Harness) -> u64 {
    block_with_bores(h, 12);
    failed_parting_draft(h)
}

/// The block of [`twelve_bores_refused`] with the first `count` of its bores.
fn block_with_bores(h: &mut Harness, count: usize) {
    let s = &mut h.app.session;
    s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "corner": [-20, -15, -10], "body_name": "Part"})).unwrap();
    for i in 0..count {
        let bore = json!({
            "radius": 0.6, "height": 50, "base": [-25.0, -11.0 + 2.0 * i as f64, 5.0], "axis": "X",
            "operation": "cut", "targets": ["Part"], "name": format!("Bore{}", i + 1),
        });
        s.execute("solid.cylinder", &bore).unwrap_or_else(|e| panic!("bore {i}: {e}"));
    }
}

/// A Parting Draft at 1° on XY that the design refuses, kept as a failed feature. Returns its id.
fn failed_parting_draft(h: &mut Harness) -> u64 {
    let s = &mut h.app.session;
    s.set_keep_failed_features(true);
    let _ = s.execute("solid.parting_draft", &json!({"plane": "XY", "angle": 1}));
    s.set_keep_failed_features(false);
    let draft = s.doc.features.last().expect("the draft");
    assert_eq!(draft.kind.kind_key(), "parting_draft", "the setup: the failed draft is kept");
    draft.id
}

/// Runs `frames` frames of a dialog that shows a refused draft. Returns on how many of them the
/// dialog body's view held the place of the list's first heading, and which of those didn't show the
/// heading whole: it was painted under a clip that cut it.
fn first_heading_shown(h: &mut Harness, frames: usize) -> (usize, Vec<String>) {
    fn find(shape: &egui::Shape, text: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(t) if t.galley.job.text.eq_ignore_ascii_case(text) => Some(egui::Rect::from_min_size(t.pos, t.galley.size())),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
            _ => None,
        }
    }
    let (mut in_view, mut cut) = (0, Vec::new());
    for frame in 0..frames {
        h.app.preview.wait_for_worker();
        h.frame();
        let Some(heading) = h.app.preview.refused.as_ref().and_then(|r| r.groups.first().map(|g| crate::dialogs::refused_group_text(g, r.head, 0).0))
        else {
            continue;
        };
        let painted = h.shapes.iter().find_map(|c| find(&c.shape, &heading).map(|at| (at, c.clip_rect)));
        if let Some((at, clip)) = painted
            && scenario::rect_of("dialog:body:viewport").is_some_and(|view| view.contains_rect(at))
        {
            in_view += 1;
            if !clip.contains_rect(at) {
                cut.push(format!("frame {frame}: the heading at {at:?} under the clip {clip:?}"));
            }
        }
    }
    (in_view, cut)
}

/// A refused draft opened for editing shows its list's first heading from the first frame that has the
/// list. The refusal arrives with the preview, on a frame's last pass, and the dialog grows for it then:
/// the list must not be cut to the dialog's shorter size of the pass before.
#[test]
fn a_refused_draft_shows_its_first_heading_from_the_first_frame() {
    crate::i18n::install();
    // In a window under about 750 high the list starts below the part of the dialog in view.
    for height in [800.0, 900.0, 1030.0] {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 1708.0, "height": height}));
        let draft = twelve_bores_refused(&mut h);
        h.app.edit_feature(draft);
        let (in_view, cut) = first_heading_shown(&mut h, 12);
        assert!(in_view > 0, "the setup: the heading comes into view in a window {height} high");
        assert!(cut.is_empty(), "in a window {height} high: {cut:#?}");
    }
}

/// The block and bores of [`twelve_bores_refused`] with its two top edges along Y rounded by one
/// Fillet, whose rounds the draft refuses too: their feature has two faces in its group, so its row
/// opens (a bore's row, one face, has nothing to open). Returns the draft's id.
fn bores_and_two_rounds_refused(h: &mut Harness) -> u64 {
    block_with_bores(h, 12);
    h.app
        .session
        .execute("solid.fillet", &json!({"edges": [[20, 0, 10], [-20, 0, 10]], "radius": 2, "name": "TopRound"}))
        .unwrap_or_else(|e| panic!("the rounds: {e}"));
    failed_parting_draft(h)
}

/// Opens the refused draft `id` in a large window and scrolls its list to the end. Returns the
/// list's rectangle and how far it scrolled.
fn open_and_scroll_the_refused_list(h: &mut Harness, id: u64) -> (egui::Rect, f64) {
    h.app.edit_feature(id);
    scroll_the_refused_list(h)
}

/// [`open_and_scroll_the_refused_list`] in the dialog already open.
fn scroll_the_refused_list(h: &mut Harness) -> (egui::Rect, f64) {
    first_heading_shown(h, 6);
    let list = scenario::rect_of("scroll:refused_faces").expect("the refused list");
    h.call("ui.scroll", json!({"x": list.center().x, "y": list.center().y, "delta": -1000}));
    // the wheel's scroll is animated: a second of frames for it to come to rest
    for _ in 0..60 {
        h.frame();
    }
    let offset = scenario::count_of("scroll:refused_faces:offset").unwrap_or_default();
    assert!(offset > 10.0, "the setup: the list scrolls down (offset {offset})");
    (list, offset)
}

/// A refused draft's list starts at its top each time its dialog opens, though egui keeps a scroll
/// area's offset by id, between dialogs and in the saved state.
#[test]
fn a_refused_list_opens_at_its_top_after_one_was_scrolled() {
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let draft = twelve_bores_refused(&mut h);
    open_and_scroll_the_refused_list(&mut h, draft);
    h.app.dialog = None;
    h.frame();
    h.app.edit_feature(draft);
    let (in_view, cut) = first_heading_shown(&mut h, 12);
    assert!(in_view > 0 && cut.is_empty(), "opened again, the list starts at its top: {cut:#?}");
    assert_eq!(scenario::count_of("scroll:refused_faces:offset"), Some(0.0));
}

/// Only a dialog just opened and a new refusal put the list at its top: scrolled down, it keeps its
/// place when one of its features' rows opens.
#[test]
fn a_scrolled_refused_list_keeps_its_place_when_a_row_opens() {
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let draft = bores_and_two_rounds_refused(&mut h);
    let (list, scrolled) = open_and_scroll_the_refused_list(&mut h, draft);
    let height = || scenario::count_of("scroll:refused_faces:content_height").unwrap_or_default();
    let closed = height();
    let row = scenario::handles("dialog:list:").into_iter().find(|(_, at)| list.shrink(4.0).contains(*at)).expect("a feature's row in view");
    h.call("ui.click", json!({"x": row.1.x, "y": row.1.y}));
    for _ in 0..12 {
        h.app.preview.wait_for_worker();
        h.frame();
    }
    assert!(height() > closed + 1.0, "{} opened: {closed} against {}", row.0, height());
    let after = scenario::count_of("scroll:refused_faces:offset").unwrap_or_default();
    assert!(after >= scrolled - 0.5, "opening {} moved the list from {scrolled} to {after}", row.0);
}

/// A refused list with more rows below its view shows its scroll handle while the pointer is
/// elsewhere, so it doesn't look complete.
#[test]
fn a_refused_list_with_more_below_shows_its_scroll_handle_without_a_hover() {
    fn handles_in(shape: &egui::Shape, strip: egui::Rect) -> usize {
        match shape {
            // the handle: a thin filled bar, taller than a row
            egui::Shape::Rect(r) => usize::from(strip.contains_rect(r.rect) && r.fill.a() > 0 && r.rect.width() <= 6.0 && r.rect.height() >= 12.0),
            egui::Shape::Vec(shapes) => shapes.iter().map(|s| handles_in(s, strip)).sum(),
            _ => 0,
        }
    }
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let draft = twelve_bores_refused(&mut h);
    h.app.edit_feature(draft);
    first_heading_shown(&mut h, 6);
    let list = scenario::rect_of("scroll:refused_faces").expect("the refused list");
    let content = scenario::count_of("scroll:refused_faces:content_height").unwrap_or_default();
    assert!(content > f64::from(list.height()) + 1.0, "the setup: the list has more below ({content} against {})", list.height());
    h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(10.0, 10.0))]);
    for _ in 0..30 {
        h.frame();
    }
    // beside the rows, where it covers none of their buttons
    let strip = egui::Rect::from_min_max(egui::pos2(list.right(), list.top()), egui::pos2(list.right() + 12.0, list.bottom()));
    let painted: usize = h.shapes.iter().map(|c| handles_in(&c.shape, strip)).sum();
    assert!(painted > 0, "a scroll handle beside the list's rows while the pointer is away");
}

/// The faces in a Parting Draft dialog's Keep undrafted, in pick order.
fn kept_undrafted(h: &Harness) -> Vec<Sel> {
    h.app.dialog.as_ref().and_then(|d| d.inputs.get(2)).map(|i| i.items.clone()).unwrap_or_default()
}

/// A click on a face in a refused Parting Draft's list puts that face into Keep undrafted, as a click
/// on it in the view would: a bore's wall of the body being drafted, at a point on it. Undo takes the
/// click back, and leaves the design as it was.
#[test]
fn a_click_on_a_refused_face_puts_it_into_keep_undrafted_and_undo_takes_it_back() {
    use cad_geom::det::DetMath;
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let draft = twelve_bores_refused(&mut h);
    h.app.edit_feature(draft);
    first_heading_shown(&mut h, 6);
    assert!(kept_undrafted(&h).is_empty(), "the setup: nothing kept");
    let refused: Vec<String> = h.app.preview.refused.as_ref().map(|r| r.groups[0].faces.iter().map(|f| f.name.clone()).collect()).unwrap_or_default();
    assert_eq!(refused.len(), 12, "the setup: the twelve bores under one reason");
    let depth = h.app.session.undo.len();
    let list = scenario::rect_of("scroll:refused_faces").expect("the refused list");
    let (row, at) = scenario::handles("dialog:pick:0:").into_iter().find(|(_, at)| list.shrink(4.0).contains(*at)).expect("a face's row in view");
    let k: usize = row.rsplit(':').next().and_then(|i| i.parse().ok()).expect("the row's place");
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
    h.frames(2);
    let kept = kept_undrafted(&h);
    let [Sel::Face { body, index, point }] = kept.as_slice() else { panic!("{row}: one face kept, not {kept:?}") };
    assert_eq!(body, "Part");
    let names = solidcraft_engine::doc::naming::face_names(h.app.session.model.state().body("Part").expect("the part"));
    assert_eq!(names.get(*index), refused.get(k), "{row} keeps the face it lists");
    // on one bore's wall: 0.6 from its axis, which runs along X at z = 5 and y = -11, -9, … 11
    let off = (0..12).map(|i| (point.y + 11.0 - 2.0 * f64::from(i)).det_hypot(point.z - 5.0)).fold(f64::INFINITY, f64::min);
    assert!((off - 0.6).abs() < 1e-6, "{row}'s point {point:?} is {off} from the nearest bore's axis");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(4);
    assert!(kept_undrafted(&h).is_empty(), "Undo takes the click back");
    assert_eq!(h.app.session.undo.len(), depth, "and leaves the design as it was");
}

/// A reason whose faces can be kept undrafted has a + on its heading that puts them all into Keep
/// undrafted at once, which one Undo takes back.
#[test]
fn a_reason_s_plus_puts_all_its_faces_into_keep_undrafted_in_one_undo_step() {
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let draft = twelve_bores_refused(&mut h);
    h.app.edit_feature(draft);
    first_heading_shown(&mut h, 6);
    let depth = h.app.session.undo.len();
    let plus = scenario::rect_of("dialog:refused_add:0").expect("the holes' heading has its +");
    // at the button's outer edge, which the list's scroll handle must leave free
    h.call("ui.click", json!({"x": plus.right() - 2.0, "y": plus.center().y}));
    h.frames(2);
    let kept = kept_undrafted(&h);
    assert_eq!(kept.len(), 12, "every bore's wall: {kept:?}");
    assert!(kept.iter().all(|k| matches!(k, Sel::Face { body, .. } if body == "Part")), "{kept:?}");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_some() && kept_undrafted(&h).is_empty(), "one Undo takes all twelve back");
    assert_eq!(h.app.session.undo.len(), depth, "and leaves the design as it was");
}

/// Rounds that can't follow the drafted walls take neither a click nor a +: kept undrafted, a round
/// tangent to a drafted wall is refused next. Their Fillet's row still opens, and keeps nothing. The
/// holes beside them have their +.
#[test]
fn rounds_that_can_t_follow_have_no_plus_and_their_row_still_opens() {
    use solidcraft_engine::doc::RefusedWhy;
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let draft = bores_and_two_rounds_refused(&mut h);
    let (list, _) = open_and_scroll_the_refused_list(&mut h, draft);
    let whys: Vec<RefusedWhy> = h.app.preview.refused.as_ref().map(|r| r.groups.iter().map(|g| g.why).collect()).unwrap_or_default();
    let place = |why| whys.iter().position(|w| *w == why).unwrap_or_else(|| panic!("the setup: {why:?} in {whys:?}"));
    let (rounds, holes) = (place(RefusedWhy::TooLittle), place(RefusedWhy::HoleAcross));
    assert!(scenario::rect_of(&format!("dialog:refused_add:{rounds}")).is_none(), "no + for the rounds");
    assert!(scenario::rect_of(&format!("dialog:refused_add:{holes}")).is_some(), "the holes have theirs");
    let fold = scenario::handle_at(&format!("dialog:list:{rounds}:0")).expect("the rounds' Fillet's row");
    assert!(list.contains(fold), "the setup: the row is in the list's view ({fold:?} in {list:?})");
    h.call("ui.click", json!({"x": fold.x, "y": fold.y}));
    h.frames(2);
    assert!(kept_undrafted(&h).is_empty(), "opening the Fillet's row keeps nothing");
    assert!(scenario::rect_of(&format!("dialog:report:{rounds}:1")).is_some(), "its faces show");
    assert!(scenario::handle_at(&format!("dialog:pick:{rounds}:1")).is_none(), "and take no click");
    h.app.dialog = None;
    h.frame();
    open_and_scroll_the_refused_list(&mut h, draft);
    assert!(scenario::rect_of(&format!("dialog:report:{rounds}:1")).is_none(), "the dialog opened again, the row is closed");
}

/// Opening a feature's row in the list changes nothing, so Undo after it still takes back the face put
/// into Keep undrafted before it.
#[test]
fn undo_takes_back_a_listed_face_after_a_feature_s_row_is_opened() {
    use solidcraft_engine::doc::RefusedWhy;
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let draft = bores_and_two_rounds_refused(&mut h);
    h.app.edit_feature(draft);
    first_heading_shown(&mut h, 6);
    let depth = h.app.session.undo.len();
    let holes = h.app.preview.refused.as_ref().and_then(|r| r.groups.iter().position(|g| g.why == RefusedWhy::HoleAcross)).expect("the holes");
    let list = scenario::rect_of("scroll:refused_faces").expect("the refused list");
    let bore = scenario::handles(&format!("dialog:pick:{holes}:")).into_iter().find(|(_, at)| list.shrink(4.0).contains(*at));
    let (_, bore) = bore.expect("a bore's row in view");
    h.call("ui.click", json!({"x": bore.x, "y": bore.y}));
    h.frames(2);
    assert_eq!(kept_undrafted(&h).len(), 1, "the setup: the bore's wall is kept undrafted");
    // the draft is refused again, for the other bores and the rounds
    let (list, _) = scroll_the_refused_list(&mut h);
    let height = || scenario::count_of("scroll:refused_faces:content_height").unwrap_or_default();
    let closed = height();
    let (_, row) = scenario::handles("dialog:list:").into_iter().find(|(_, at)| list.shrink(4.0).contains(*at)).expect("the Fillet's row in view");
    h.call("ui.click", json!({"x": row.x, "y": row.y}));
    h.frames(4);
    assert!(height() > closed + 1.0, "the setup: the row opens");
    assert_eq!(kept_undrafted(&h).len(), 1, "opening it leaves the bore's wall in");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_some() && kept_undrafted(&h).is_empty(), "Undo takes the bore's wall back");
    assert_eq!(h.app.session.undo.len(), depth, "and leaves the design as it was");
}

/// Dragging the list's scroll handle, double-clicking in the list and using a row with the Space key
/// change nothing else, so Undo after them still takes back the face put into Keep undrafted before, and
/// not the design's last step.
#[test]
fn undo_takes_back_a_listed_face_after_the_list_is_scrolled_double_clicked_or_used_by_key() {
    use solidcraft_engine::doc::RefusedWhy;
    crate::i18n::install();
    for gesture in ["the scroll handle", "a face's row", "a feature's row", "Space on a feature's row"] {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
        let draft = bores_and_two_rounds_refused(&mut h);
        h.app.edit_feature(draft);
        first_heading_shown(&mut h, 6);
        let depth = h.app.session.undo.len();
        let holes = h.app.preview.refused.as_ref().and_then(|r| r.groups.iter().position(|g| g.why == RefusedWhy::HoleAcross)).expect("the holes");
        let list = scenario::rect_of("scroll:refused_faces").expect("the refused list");
        let bore = scenario::handles(&format!("dialog:pick:{holes}:")).into_iter().find(|(_, at)| list.shrink(4.0).contains(*at));
        let (_, bore) = bore.expect("a bore's row in view");
        h.call("ui.click", json!({"x": bore.x, "y": bore.y, "double": gesture == "a face's row"}));
        h.frames(2);
        assert_eq!(kept_undrafted(&h).len(), 1, "{gesture}: the setup: the bore's wall is kept undrafted");
        // the draft is refused again, for the other bores and the rounds
        first_heading_shown(&mut h, 6);
        if gesture == "the scroll handle" {
            let list = scenario::rect_of("scroll:refused_faces").expect("the refused list");
            let (x, y) = (list.right() + 5.0, list.top() + 20.0);
            h.call("ui.drag", json!({"x0": x, "y0": y, "x1": x, "y1": y + 40.0, "steps": 4}));
            h.frames(4);
            let offset = scenario::count_of("scroll:refused_faces:offset").unwrap_or_default();
            assert!(offset > 10.0, "the setup: the handle scrolls the list (offset {offset})");
        } else if gesture != "a face's row" {
            let (list, _) = scroll_the_refused_list(&mut h);
            let height = || scenario::count_of("scroll:refused_faces:content_height").unwrap_or_default();
            let closed = height();
            let row = scenario::handles("dialog:list:").into_iter().find(|(_, at)| list.shrink(4.0).contains(*at));
            let (_, row) = row.expect("the Fillet's row in view");
            if gesture == "a feature's row" {
                h.call("ui.click", json!({"x": row.x, "y": row.y, "double": true}));
                h.frames(4);
            } else {
                let id = h.ctx.viewport(|v| {
                    let mut widgets = v.prev_pass.widgets.layers().flat_map(|(_, widgets)| widgets.iter());
                    widgets.find(|w| w.sense.senses_click() && w.rect.center().distance(row) < 0.5).map(|w| w.id)
                });
                let id = id.expect("the row takes the keyboard");
                h.ctx.memory_mut(|m| m.request_focus(id));
                h.frames(2);
                // a keyboard sends the key and its text
                let modifiers = egui::Modifiers::NONE;
                let space = |pressed| egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers };
                h.frame_with(vec![space(true), egui::Event::Text(" ".to_owned())]);
                h.frame_with(vec![space(false)]);
                h.frames(4);
                h.ctx.memory_mut(|m| m.surrender_focus(id));
                h.frame();
            }
            assert!(height() > closed + 1.0, "{gesture}: the setup: the row opens, and doesn't close again");
        }
        assert_eq!(kept_undrafted(&h).len(), 1, "{gesture} leaves the bore's wall in");
        h.step(&json!({"key": "Z", "cmd": true})).unwrap();
        h.frames(4);
        assert!(h.app.dialog.is_some() && kept_undrafted(&h).is_empty(), "{gesture}: Undo takes the bore's wall back");
        assert_eq!(h.app.session.undo.len(), depth, "{gesture}: and leaves the design as it was");
    }
}

/// A click in four frames or so. (`ui.click` would wait for the preview, longer than a double-click lasts.)
fn click_without_waiting(h: &mut Harness, at: egui::Pos2) {
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    for pressed in [true, false] {
        let button = egui::PointerButton::Primary;
        h.frame_with(vec![egui::Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE }]);
    }
    h.frames(3);
}

/// Without its list the dialog is shorter, and its OK comes up under the first +. The second click of a
/// double-click on that + does not press it: the dialog stays open, with the faces in.
#[test]
fn a_double_click_on_the_first_plus_does_not_press_ok() {
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    block_with_bores(&mut h, 2);
    let draft = failed_parting_draft(&mut h);
    h.app.edit_feature(draft);
    first_heading_shown(&mut h, 6);
    let depth = h.app.session.undo.len();
    let plus = scenario::rect_of("dialog:refused_add:0").expect("the holes' heading has its +");
    let at = egui::pos2(plus.center().x, plus.top() + 2.0);
    click_without_waiting(&mut h, at);
    assert_eq!(kept_undrafted(&h).len(), 2, "the setup: every bore's wall is kept undrafted");
    let ok = scenario::handle_at("dialog:ok").expect("the dialog's OK");
    assert!((ok.y - at.y).abs() < 14.0 && (ok.x - at.x).abs() < 35.0, "the setup: OK ({ok:?}) is under the pointer ({at:?})");
    click_without_waiting(&mut h, at);
    // (a pressed OK closes the dialog or starts applying at once: the preview need not finish)
    assert!(h.app.dialog.is_some() && h.app.applying.is_none(), "the second click doesn't press OK");
    assert_eq!(kept_undrafted(&h).len(), 2, "and the faces are in");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_some() && kept_undrafted(&h).is_empty(), "one Undo takes them back");
    assert_eq!(h.app.session.undo.len(), depth, "and leaves the design as it was");
}

/// A refused Parting Draft of a block with two bores, open in a window of this size.
fn two_bores_refused(width: f64, height: f64) -> Harness {
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": width, "height": height}));
    block_with_bores(&mut h, 2);
    let draft = failed_parting_draft(&mut h);
    h.app.edit_feature(draft);
    first_heading_shown(&mut h, 6);
    h
}

/// A small window shows the dialog scrolled down to its first +. Without its list it isn't scrolled, so a
/// field, Method, comes up under the pointer. The second click of a double-click on that + leaves the fields
/// alone, in a large window too, and one Undo takes the faces back. Straight after a double-click, a click
/// on a field is one of its own.
#[test]
fn a_double_click_on_the_first_plus_leaves_the_fields_alone() {
    for (width, height, under) in [(1708.0, 1030.0, None), (1280.0, 720.0, Some("dialog:control:Method"))] {
        let mut h = two_bores_refused(width, height);
        double_click_the_first_plus(&mut h, under);
        h.step(&json!({"key": "Z", "cmd": true})).unwrap();
        h.frames(4);
        assert!(h.app.dialog.is_some() && kept_undrafted(&h).is_empty(), "{width}: one Undo takes the faces back");

        double_click_the_first_plus(&mut h, under);
        let method = scenario::rect_of("dialog:control:Method").expect("the Method field");
        click_without_waiting(&mut h, method.left_center() + egui::vec2(20.0, 0.0));
        assert!(egui::Popup::is_any_open(&h.ctx), "{width}: a click on Method opens its list at once");
    }
}

/// Double-clicks the first + of [`two_bores_refused`]. Between the two clicks the field `under` comes up
/// under the pointer. The bores are in Keep undrafted after the first, and the second changes nothing.
fn double_click_the_first_plus(h: &mut Harness, under: Option<&str>) {
    let fields = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::PartingDraft { angle, angle2, enlarge, split, .. }) => (angle.clone(), angle2.clone(), *enlarge, *split),
        other => panic!("the dialog is open, not {other:?}"),
    };
    let before = fields(h);
    let at = at_the_first_plus(h);
    click_without_waiting(h, at);
    assert_eq!(kept_undrafted(h).len(), 2, "the setup: every bore's wall is kept undrafted");
    if let Some(under) = under {
        let field = scenario::rect_of(under);
        assert!(field.is_some_and(|field| field.contains(at)), "the setup: {under} ({field:?}) is under the pointer ({at:?})");
    }
    click_without_waiting(h, at);
    assert!(!egui::Popup::is_any_open(&h.ctx) && h.app.applying.is_none(), "{under:?}: the second click opens and applies nothing");
    assert_eq!(fields(h), before, "{under:?}: and changes no field");
    assert_eq!(kept_undrafted(h).len(), 2, "{under:?}: the faces are in");
}

/// A point on the first + of the refused draft shown, near its lower edge, with the dialog scrolled down to
/// it where the window is too small for all of it. No click before this is part of a double-click there.
fn at_the_first_plus(h: &mut Harness) -> egui::Pos2 {
    h.frames(40);
    first_heading_shown(h, 6);
    let body = scenario::rect_of("dialog:body:viewport").expect("the dialog's body");
    if scenario::count_of("dialog:body:content_height").is_some_and(|all| all > f64::from(body.height()) + 0.5) {
        h.call("ui.scroll", json!({"x": body.center().x, "y": body.center().y, "delta": -1000}));
        // the wheel's scroll is animated: a second of frames for it to come to rest
        h.frames(60);
    }
    let plus = scenario::rect_of("dialog:refused_add:0").expect("the holes' heading has its +");
    plus.center() + egui::vec2(0.0, 8.0)
}

/// A second click is part of a double-click on the list for as long as egui counts it as one, and after
/// that a click of its own: on Method, here, whose list it opens.
#[test]
fn a_second_click_later_than_a_double_click_on_the_list_is_its_own() {
    for (frames, opens) in [(29, false), (31, true)] {
        let mut h = two_bores_refused(1280.0, 720.0);
        let at = at_the_first_plus(&mut h);
        h.frame_seconds = h.ctx.options(|o| o.input_options.max_double_click_delay) / 30.0;
        click_without_waiting(&mut h, at);
        // (the first click ended three frames ago, and the second ends in the third of its own)
        h.frames(frames - 6);
        let method = scenario::rect_of("dialog:control:Method");
        assert!(method.is_some_and(|method| method.contains(at)), "the setup: Method ({method:?}) is under the pointer ({at:?})");
        click_without_waiting(&mut h, at);
        assert_eq!(egui::Popup::is_any_open(&h.ctx), opens, "a click {frames} thirtieths of a double-click's time after the first");
        assert_eq!(kept_undrafted(&h).len(), 2, "{frames}: the faces are in");
    }
}

/// In a window that is slow to draw, one frame can have the end of the second click and the start of a
/// third. Of three fast clicks on the first +, where OK comes up after the first, only that one counts.
#[test]
fn a_second_click_and_a_third_press_in_one_frame_use_nothing_under_the_first_plus() {
    let mut h = two_bores_refused(1708.0, 1030.0);
    let depth = h.app.session.undo.len();
    let plus = scenario::rect_of("dialog:refused_add:0").expect("the holes' heading has its +");
    let at = egui::pos2(plus.center().x, plus.top() + 2.0);
    click_without_waiting(&mut h, at);
    let ok = scenario::handle_at("dialog:ok").expect("the dialog's OK");
    assert!((ok.y - at.y).abs() < 14.0 && (ok.x - at.x).abs() < 35.0, "the setup: OK ({ok:?}) is under the pointer ({at:?})");
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    for events in [vec![button(true)], vec![button(false), button(true)], vec![button(false)]] {
        h.frame_with(events);
    }
    h.frames(3);
    assert!(h.app.dialog.is_some() && h.app.applying.is_none(), "neither the second click nor the third presses OK");
    assert_eq!(kept_undrafted(&h).len(), 2, "and the faces are in");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_some() && kept_undrafted(&h).is_empty(), "one Undo takes them back");
    assert_eq!(h.app.session.undo.len(), depth, "and leaves the design as it was");
}

/// A double-click on a value, a while after a click in the list, is the value's own, also where its second
/// click is pressed and let go in one frame, as a quick tap is: the value keeps the keyboard.
#[test]
fn a_double_click_on_a_value_after_a_click_in_the_list_is_the_value_s_own() {
    let mut h = two_bores_refused(1708.0, 1030.0);
    let row = scenario::handle_at("dialog:pick:0:0").expect("the first bore's row");
    click_without_waiting(&mut h, row);
    assert_eq!(kept_undrafted(&h).len(), 1, "the setup: the bore's wall is kept undrafted");
    h.frames(40);
    let at = scenario::rect_of("dialog:control:Angle").expect("the Angle field").center();
    click_without_waiting(&mut h, at);
    let angle = h.ctx.memory(|m| m.focused());
    assert!(angle.is_some() && angle == h.app.dialog.as_ref().and_then(Dialog::value_focus), "the setup: a click on Angle gives it the keyboard");
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![button(true), button(false)]);
    h.frames(3);
    assert_eq!(h.ctx.memory(|m| m.focused()), angle, "Angle keeps the keyboard");
}

/// The list goes away while the preview runs for a face clicked in it, and for good where the draft then
/// builds. The second click of a double-click lands on what was behind it: the part, here, whose top face
/// it must not pick, in one view or two side by side. One Undo takes the double-click back.
#[test]
fn a_double_click_on_a_refused_face_picks_nothing_behind_the_list() {
    crate::i18n::install();
    for side_by_side in [false, true] {
        double_click_over_the_part(side_by_side);
    }
}

fn double_click_over_the_part(side_by_side: bool) {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let s = &mut h.app.session;
    s.execute("solid.box", &json!({"length": 400, "width": 300, "height": 20, "corner": [-200, -150, -10], "body_name": "Part"})).unwrap();
    let bore = json!({"radius": 0.6, "height": 500, "base": [-250, 0, 5], "axis": "X", "operation": "cut", "targets": ["Part"], "name": "Bore"});
    s.execute("solid.cylinder", &bore).unwrap();
    let draft = failed_parting_draft(&mut h);
    h.call("ui.view", json!({"view": "top"}));
    h.frames(60);
    h.call("ui.camera", json!({"target": [20, 20, 10], "distance": 60}));
    if side_by_side {
        // (the second view is a copy of the first)
        assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
        h.frames(4);
    }
    h.app.edit_feature(draft);
    h.app.dialog.as_mut().expect("the dialog").active = 2;
    first_heading_shown(&mut h, 6);
    let depth = h.app.session.undo.len();
    let click = click_without_waiting;
    let row = scenario::handle_at("dialog:pick:0:0").expect("the bore's row");
    click(&mut h, row);
    assert_eq!(kept_undrafted(&h).len(), 1, "the setup: the bore's wall is kept undrafted");
    assert!(scenario::handle_at("dialog:pick:0:0").is_none(), "the setup: the list is gone before the second click");
    click(&mut h, row);
    assert_eq!(kept_undrafted(&h).len(), 1, "the second click of the double-click picks nothing");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    first_heading_shown(&mut h, 6);
    assert!(h.app.dialog.is_some() && kept_undrafted(&h).is_empty(), "one Undo takes the double-click back");
    assert_eq!(h.app.session.undo.len(), depth, "and leaves the design as it was");
    // A second click that comes later is a click of its own, on the part.
    h.frames(40);
    let row = scenario::handle_at("dialog:pick:0:0").expect("the bore's row again");
    click(&mut h, row);
    h.frames(40);
    click(&mut h, row);
    assert_eq!(kept_undrafted(&h).len(), 2, "the setup: the part is behind the list");
}

/// A refused draft of a body in a moved component lists its faces too. They ring, and go into Keep
/// undrafted, where the view shows them, on the placement the dialog drafts, so the draft finds them
/// there: with both bores kept undrafted it builds.
#[test]
fn a_placed_body_s_listed_faces_are_kept_where_the_view_shows_them() {
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    h.app.run("component.create", json!({"name": "Housing", "grounded": false})).unwrap();
    block_with_bores(&mut h, 2);
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Housing:1", "translate": [100, 0, 0]})).unwrap();
    h.app.run("component.capture_position", json!({})).unwrap();
    h.app.run("occurrence.copy", json!({"component": "Housing", "translate": [0, 60, 0]})).unwrap();
    for (placement, offset) in [("Part", Vec3::new(100.0, 0.0, 0.0)), ("Part (Housing:2)", Vec3::new(100.0, 60.0, 0.0))] {
        let mut d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
        d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
        d.inputs[1].items = vec![Sel::Body { name: placement.into() }];
        h.app.dialog = Some(d);
        first_heading_shown(&mut h, 12);
        let refused = h.app.preview.refused.as_ref().unwrap_or_else(|| panic!("{placement}: refused, not {:?}", h.app.preview.error));
        let (body, faces) = (refused.body.clone(), refused.groups[0].faces.iter().map(|f| (f.face, f.name.clone())).collect::<Vec<_>>());
        let picks = crate::dialogs::listed_face_picks(&h.app, &body, Some(placement), &faces);
        assert_eq!(picks.len(), 2, "{placement}: {picks:?}");
        for pick in &picks {
            let Sel::Face { body, point, .. } = pick else { panic!("{pick:?}") };
            assert_eq!(body, placement);
            let own = *point - offset;
            assert!(own.x.abs() <= 20.0 && own.y.abs() <= 15.0 && own.z.abs() <= 10.0, "{placement}: {point:?} is on the placed block");
        }
        let row = scenario::handle_at("dialog:pick:0:0").expect("the first bore's row");
        h.frame_with(vec![egui::Event::PointerMoved(row)]);
        h.frames(3);
        assert_eq!(h.app.viewport.refused_ring, [(placement.to_string(), faces[0].0, true)], "its row rings it on the placement drafted");
        let plus = scenario::rect_of("dialog:refused_add:0").expect("the holes' heading has its +");
        h.call("ui.click", json!({"x": plus.center().x, "y": plus.center().y}));
        h.frames(2);
        assert_eq!(kept_undrafted(&h), picks, "{placement}: the + keeps them");
        for _ in 0..12 {
            h.app.preview.wait_for_worker();
            h.frame();
        }
        assert!(h.app.preview.refused.is_none() && h.app.preview.error.is_none(), "{placement}: the draft finds them: {:?}", h.app.preview.error);
        h.app.dialog = None;
        h.frame();
    }
    // The Body says which placement it is, also where the parting plane is a face of the other one.
    let mut d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    d.inputs[0].items = vec![Sel::Face { body: "Part".into(), index: 0, point: Vec3::new(100.0, 0.0, 10.0) }];
    d.inputs[1].items = vec![Sel::Body { name: "Part (Housing:2)".into() }];
    assert_eq!(crate::dialogs::picked_placement(&h.app, &d, "Part"), "Part (Housing:2)");
    // Without one, Parting Draft drafts the first placement, whichever one its plane is a face of.
    let on_second = Sel::Face { body: "Part (Housing:2)".into(), index: 0, point: Vec3::new(100.0, 60.0, 10.0) };
    d.inputs[0].items = vec![on_second.clone()];
    d.inputs[1].items.clear();
    assert_eq!(crate::dialogs::picked_placement(&h.app, &d, "Part"), "Part");
    // Draft has no Body: the faces picked say which placement it is.
    let mut d = Dialog::for_command(&h.app, "solid.draft").unwrap();
    d.inputs[0].items = vec![on_second];
    assert_eq!(crate::dialogs::picked_placement(&h.app, &d, "Part"), "Part (Housing:2)");
}

/// A part in a subassembly that is placed twice, in a dialog with no Body: a click on a face's row and a +
/// keep the faces on the placement the row rings, the one drafted, so the draft builds. One Undo takes each
/// back.
#[test]
fn listed_faces_are_kept_on_the_placement_their_row_rings() {
    crate::i18n::install();
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1708.0, "height": 1030.0}));
    let frame = h.app.run("component.create", json!({"name": "Frame", "grounded": false})).unwrap()["component"].clone();
    h.app.run("component.create", json!({"name": "Housing", "grounded": false})).unwrap();
    block_with_bores(&mut h, 2);
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.copy", json!({"component": frame, "translate": [0, 60, 0]})).unwrap();
    let placed = h.app.session.placed_document().body_frames_with_source(&h.app.session.model.state());
    let names: Vec<&str> = placed.iter().map(|(name, ..)| name.as_str()).collect();
    assert_eq!(names, ["Part (Frame:2/Housing:1)", "Part"], "the setup: the placement drafted isn't the first listed");

    let mut d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    d.inputs[1].items.clear();
    h.app.dialog = Some(d);
    first_heading_shown(&mut h, 12);
    let depth = h.app.session.undo.len();
    let row = scenario::handle_at("dialog:pick:0:0").expect("the first bore's row");
    h.frame_with(vec![egui::Event::PointerMoved(row)]);
    h.frames(3);
    let rung: Vec<String> = h.app.viewport.refused_ring.iter().map(|(body, ..)| body.clone()).collect();
    assert_eq!(rung, ["Part"], "the row rings its face on the placement drafted");

    for (what, count) in [("dialog:pick:0:0", 1), ("dialog:refused_add:0", 2)] {
        let at = scenario::handle_at(what).unwrap_or_else(|| panic!("{what} is shown"));
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
        let kept = kept_undrafted(&h);
        assert_eq!(kept.len(), count, "{what}: {kept:?}");
        assert!(kept.iter().all(|k| matches!(k, Sel::Face { body, .. } if *body == rung[0])), "{what} keeps what the row rings: {kept:?}");
        for _ in 0..12 {
            h.app.preview.wait_for_worker();
            h.frame();
        }
        let (refused, error) = (h.app.preview.refused.is_some(), h.app.preview.error.clone());
        assert_eq!(refused, count == 1, "{what}: the draft finds them, and refuses only a bore not kept: {error:?}");
        assert_eq!(error.is_some(), refused, "{what}: {error:?}");
        h.step(&json!({"key": "Z", "cmd": true})).unwrap();
        first_heading_shown(&mut h, 12);
        assert!(h.app.dialog.is_some() && kept_undrafted(&h).is_empty(), "{what}: one Undo takes them back");
        assert_eq!(h.app.session.undo.len(), depth, "{what}: and leaves the design as it was");
    }
}

/// A listed face the kernel gives no point inside is picked at the point `model.faces` lists for it,
/// and the others keep their own: for one such face, and for all of them where the kernel's answer
/// failed as a whole. So a click or a + always has a face to keep undrafted.
#[test]
fn a_listed_face_without_a_point_inside_is_kept_at_the_point_model_faces_lists() {
    let mut h = Harness::new();
    block_with_bores(&mut h, 12);
    let reply = h.app.run("model.faces", json!({"body": "Part"})).unwrap();
    let listed: Vec<Vec3> = reply["faces"].as_array().unwrap().iter().map(|f| serde_json::from_value(f["point"].clone()).unwrap()).collect();
    let state = h.app.session.model.state();
    let part = state.body("Part").unwrap();
    let faces: Vec<usize> = (0..listed.len()).rev().collect();
    assert_eq!(faces.len(), 18, "six sides and twelve bores");
    let inside = part.body.points_inside_faces(&faces).unwrap();
    assert!(inside.iter().all(Option::is_some));

    let points = |inside: &[Option<(Vec3, Vec3)>]| crate::dialogs::points_on_faces(part, &faces, inside);
    let found: Vec<Option<Vec3>> = inside.iter().map(|at| at.map(|(point, _)| point)).collect();
    assert_eq!(points(&inside), found, "the kernel's points where it gives them");
    for (gone, &face) in faces.iter().enumerate() {
        let mut without = inside.clone();
        without[gone] = None;
        let mut expected = found.clone();
        expected[gone] = Some(listed[face]);
        assert_eq!(points(&without), expected, "face {face}");
    }
    let all_listed: Vec<Option<Vec3>> = faces.iter().map(|&face| Some(listed[face])).collect();
    assert_eq!(points(&[]), all_listed, "no answer at all");
    for (face, point) in listed.iter().enumerate() {
        assert_eq!(part.body.face_at(*point, 1e-6), Some(face), "{point:?} picks its own face");
    }

    // the list itself, with the kernel stopped at its first check, so that it answers for no face
    let named: Vec<(usize, String)> = solidcraft_engine::doc::naming::face_names(part).iter().cloned().enumerate().collect();
    let (picks, stopped) = solidcraft_kernel::within_polls(1, || crate::dialogs::listed_face_picks(&h.app, "Part", None, &named));
    assert!(stopped, "the setup: the kernel was stopped");
    let picked: Vec<usize> = picks.iter().filter_map(|pick| if let Sel::Face { index, .. } = pick { Some(*index) } else { None }).collect();
    assert_eq!(picked, (0..18).collect::<Vec<_>>(), "every face is picked all the same");
}

/// What the list does to Keep undrafted: a click puts its face in, or takes it out where it is in; a +
/// puts in the faces that aren't there yet, and takes none out. Only a Parting Draft's dialog takes
/// them, and only for the reasons that keeping a face undrafted answers.
#[test]
fn the_refused_list_s_clicks_toggle_a_face_and_its_plus_only_adds() {
    use crate::dialogs::{keep_picks, refused_adds_all, refused_takes_click};
    use solidcraft_engine::doc::RefusedWhy as W;
    let h = Harness::new();
    let mut d = Dialog::for_command(&h.app, "solid.parting_draft").unwrap();
    assert_eq!(d.inputs[2].label, "Keep undrafted");
    let face = |index: usize| Sel::Face { body: "Part".into(), index, point: Vec3::new(index as f64, 0.0, 0.0) };
    assert!(keep_picks(&mut d, vec![face(1)], vec![]));
    assert_eq!(d.inputs[2].items, [face(1)]);
    assert!(keep_picks(&mut d, vec![], vec![face(1), face(2)]), "the + adds the one not kept");
    assert_eq!(d.inputs[2].items, [face(1), face(2)], "and leaves the kept one in");
    assert!(!keep_picks(&mut d, vec![], vec![face(1), face(2)]), "all kept: the + changes nothing");
    assert!(keep_picks(&mut d, vec![face(1)], vec![]), "a click on a kept face");
    assert_eq!(d.inputs[2].items, [face(2)], "takes it out");
    // a face whose surface has another piece, 4: a click picks both, the face clicked first
    assert!(keep_picks(&mut d, vec![face(3), face(4)], vec![]));
    assert_eq!(d.inputs[2].items, [face(2), face(3), face(4)]);
    assert!(keep_picks(&mut d, vec![face(4), face(3)], vec![]));
    assert_eq!(d.inputs[2].items, [face(2)], "both go out together");
    assert!(keep_picks(&mut d, vec![], vec![face(3)]), "a + put only one in");
    assert!(keep_picks(&mut d, vec![face(3), face(4)], vec![]));
    assert_eq!(d.inputs[2].items, [face(2)], "a click on the one that is in takes it out, and doesn't put the other in");
    let mut other = Dialog::for_command(&h.app, "solid.shell").unwrap();
    assert!(!keep_picks(&mut other, vec![face(1)], vec![]), "another tool's dialog");
    for why in [W::Undercut, W::HoleAcross, W::DraftedLess, W::NearlySquare, W::FreeformLess, W::Unproved] {
        assert!(refused_takes_click(why) && refused_adds_all(why), "{why:?}");
    }
    assert!(refused_takes_click(W::KeptTangent) && !refused_adds_all(W::KeptTangent), "a click takes a kept face out");
    for why in [W::TooLittle, W::GrowsInto, W::GrowsIntoOnFloor, W::GrowsIntoUnlisted, W::Closes, W::FailsCheck, W::Other] {
        assert!(!refused_takes_click(why) && !refused_adds_all(why), "{why:?}");
    }
}

/// A parameter change moves the open face off its saved point, and its nearest point is on the
/// edge it shares with the side face: Edit Feature sent that point, and OK with nothing changed
/// opened the side face instead.
#[test]
fn edit_ok_keeps_a_shells_open_face_after_it_moved() {
    let mut h = Harness::new();
    for (name, value) in [("L", "100 mm"), ("Y0", "5 mm")] {
        h.app.run("parameters.add", json!({"name":name,"expression":value})).unwrap();
    }
    h.app.run("sketch.create", json!({"plane":"XY","name":"S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,5],"p1":[100,25]})).unwrap();
    h.app.run("sketch.constraint.horizontal_vertical", json!({"points":["origin","l1.start"],"mode":"vertical"})).unwrap();
    for (entities, kind, value) in
        [(json!(["origin", "l1.start"]), "vertical", "Y0"), (json!(["l1"]), "length", "L"), (json!(["l4"]), "length", "20 mm")]
    {
        h.app.run("sketch.dimension", json!({"entities":entities,"type":kind,"value":value})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"S","distance":"20 mm","operation":"new","body_name":"Bar"})).unwrap();
    let shell = h.app.run("solid.shell", json!({"faces":[[100,15,10]],"thickness":"2 mm","body":"Bar"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("parameters.change", json!({"name":"L","expression":"150 mm"})).unwrap();
    h.app.run("parameters.change", json!({"name":"Y0","expression":"15 mm"})).unwrap();
    let volume = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    // Open at the end: 150 x 20 x 20 less a cavity of 148 x 16 x 16.
    let open_end = 150.0 * 20.0 * 20.0 - 148.0 * 16.0 * 16.0;
    assert!((volume(&mut h) - open_end).abs() < 1e-3, "{}", volume(&mut h));
    h.app.edit_feature(shell);
    h.frames(6);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(6);
    assert!(h.app.dialog.is_none(), "OK closes the window");
    assert!((volume(&mut h) - open_end).abs() < 1e-3, "the same face stays open: {}", volume(&mut h));
}

/// A moved component whose position is not captured: the edit window placed the saved picks by
/// the design's saved positions, so it showed no face or could not be confirmed (OK did nothing).
#[test]
fn edit_ok_works_in_a_component_with_an_uncaptured_move() {
    for active in [false, true] {
        let mut h = Harness::new();
        let made = |h: &mut Harness, command: &str, params: serde_json::Value| h.app.run(command, params).unwrap()["feature"].as_u64().unwrap();
        h.app.run("component.create", json!({"name":"C", "activate":true})).unwrap();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"corner":[0,0,0],"body_name":"B"})).unwrap();
        let features = [
            // A face.
            made(&mut h, "construct.plane.offset", json!({"base":{"face":[10,10,20]},"offset":5})),
            made(&mut h, "surface.offset", json!({"body":"B","faces":[[10,10,20]],"distance":3,"body_name":"O"})),
            // An edge.
            made(&mut h, "solid.fillet", json!({"edges":[[20,0,20]],"radius":2})),
            made(&mut h, "solid.shell", json!({"body":"B","faces":[[40,15,10]],"thickness":1})),
        ];
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let occurrence = h.app.session.doc.occurrences[0].id;
        h.app.run("occurrence.ground", json!({"occurrence":occurrence,"grounded":false})).unwrap();
        let moved = json!({"occurrence":occurrence,"translate":[100,60,30],"angle":90,"axis":[0,0,1],"capture":false});
        h.app.run("occurrence.move", moved).unwrap();
        if active {
            h.app.run("component.activate", json!({"component":"C"})).unwrap();
        }
        let measured = |h: &mut Harness| {
            let v = h.app.run("inspect.measure", json!({})).unwrap();
            v["bodies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| (b["name"].to_string(), b["area_mm2"].as_f64().unwrap().round() as i64))
                .collect::<Vec<_>>()
        };
        let before = measured(&mut h);
        for id in features {
            let case = format!("component active {active}, {}", h.app.session.doc.feature(id).unwrap().name);
            h.app.edit_feature(id);
            h.frames(6);
            h.step(&json!({"widget":"OK"})).unwrap();
            h.frames(6);
            assert!(h.app.dialog.is_none(), "{case}: OK closes the window");
            assert_eq!(measured(&mut h), before, "{case}: nothing was changed");
        }
    }
}
