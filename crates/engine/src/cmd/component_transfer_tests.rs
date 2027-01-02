use super::*;
use cad_geom::det::DetMath;
use solidcraft_derive::json;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap()
}

fn transferred_profile(revolve: bool) -> (Session, u64, u64, solidcraft_kernel::Body) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":if revolve { "XZ" } else { "XY" },"name":"Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[20,0],"p1":[30,5]}));
    run(&mut s, "sketch.finish", json!({}));
    if revolve {
        run(&mut s, "solid.revolve", json!({"axis":"y","angle":"360 deg","body_name":"Part"}));
    } else {
        run(&mut s, "solid.extrude", json!({"distance":10,"body_name":"Part"}));
    }
    let original = s.world_state().unwrap().body("Part").unwrap().body.clone();
    let created = run(&mut s, "component.from_bodies", json!({"bodies":["Part"]}));
    let component = created["components"][0]["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrences.iter().find(|o| o.component == component).unwrap().id;
    run(&mut s, "component.move_sketches", json!({"sketches":["Profile"],"component":component}));
    run(&mut s, "occurrence.ground", json!({"occurrence":occurrence,"grounded":false}));
    (s, component, occurrence, original)
}

fn check_captured_profile_transfer(revolve: bool) {
    let (mut s, _, occurrence, original) = transferred_profile(revolve);
    let before = s.doc.to_json();
    let matrix = solidcraft_doc::rigid(Vec3::new(40.0, 0.0, 0.0), Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_4);
    let expected = solidcraft_kernel::transform_matrix(&original, matrix).unwrap();
    let expected_bounds = expected.exact_bounds().unwrap();
    let assert_pose = |s: &Session| {
        let state = s.world_state().unwrap();
        let body = &state.body("Part").unwrap().body;
        let bounds = body.exact_bounds().unwrap();
        assert!(bounds.min.dist(expected_bounds.min) < 0.002, "minimum: {bounds:?}, expected {expected_bounds:?}");
        assert!(bounds.max.dist(expected_bounds.max) < 0.002, "maximum: {bounds:?}, expected {expected_bounds:?}");
        let measured = solidcraft_kernel::measure(body).unwrap();
        let expected_measure = solidcraft_kernel::measure(&expected).unwrap();
        assert!((measured.volume - expected_measure.volume).abs() < 1e-5);
        assert!(measured.centroid.dist(expected_measure.centroid) < 1e-5);
    };
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[40,0,0],"axis":[1,0,0],"angle":"45 deg","capture":false}));
    assert_pose(&s);
    let undo = s.undo.len();
    run(&mut s, "component.capture_position", json!({}));
    assert_eq!(s.undo.len(), undo + 1);
    assert!(s.pending_moves.is_empty());
    assert_pose(&s);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert_pose(&reopened);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_pose(&s);
}

#[test]
fn capture_transferred_extrusion_with_its_source_sketch_moves_once() {
    check_captured_profile_transfer(false);
}

#[test]
fn capture_transferred_revolve_with_its_source_sketch_moves_once() {
    check_captured_profile_transfer(true);
}

#[test]
fn transferred_profile_frame_follows_transfer_edits_suppression_and_rollback() {
    let (mut s, component, occurrence, _) = transferred_profile(false);
    let creator = s.model.state().body("Part").unwrap().feature;
    let transfer = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::BodyTransfer { .. })).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[40,0,0]}));
    let assert_x = |s: &Session, local: f64, owner: u64| {
        let source = s.model.result(creator).unwrap().state.body("Part").unwrap().body.exact_bounds().unwrap();
        assert!((source.min.x - local).abs() < 1e-6, "source frame: {source:?}");
        let state = s.world_state().unwrap();
        let body = state.body("Part").unwrap();
        assert_eq!(body.component, owner);
        assert!((body.body.exact_bounds().unwrap().min.x - 60.0).abs() < 1e-6);
    };
    assert_x(&s, 20.0, component);
    s.doc_mut().feature_mut(transfer).unwrap().suppressed = true;
    s.refresh();
    assert_x(&s, 60.0, 0);
    s.doc_mut().feature_mut(transfer).unwrap().suppressed = false;
    s.refresh();
    assert_x(&s, 20.0, component);
    let boundary = s.doc.feature_index(transfer);
    s.doc_mut().marker = boundary;
    s.refresh();
    assert_x(&s, 60.0, 0);
    s.doc_mut().marker = None;
    s.refresh();
    assert_x(&s, 20.0, component);
    if let FeatureKind::BodyTransfer { transform, .. } = &mut s.doc_mut().feature_mut(transfer).unwrap().kind {
        *transform = solidcraft_doc::rigid(Vec3::new(-7.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    }
    s.refresh();
    assert_x(&s, 27.0, component);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert_x(&reopened, 27.0, component);
}

#[test]
fn capturing_one_transferred_profile_instance_keeps_its_peer_in_place() {
    let (mut s, _, occurrence, _) = transferred_profile(false);
    run(&mut s, "occurrence.copy", json!({"occurrence":occurrence,"translate":[100,0,0]}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[40,0,0],"capture":false}));
    run(&mut s, "component.capture_position", json!({}));
    let state = s.world_state().unwrap();
    let mut xs: Vec<f64> = state.bodies.iter().map(|body| body.body.exact_bounds().unwrap().min.x).collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs.len(), 2);
    assert!((xs[0] - 60.0).abs() < 1e-6 && (xs[1] - 120.0).abs() < 1e-6, "{xs:?}");
}

#[test]
fn a_profile_without_a_body_transfer_keeps_its_live_component_frame() {
    let mut s = Session::default();
    let created = run(&mut s, "component.create", json!({"name":"Source","grounded":false}));
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.extrude", json!({"sketch":"Profile","distance":5,"body_name":"Part"}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[40,0,0]}));
    let state = s.world_state().unwrap();
    let body = state.body("Part").unwrap();
    assert_eq!(body.component, 0);
    assert!((body.body.exact_bounds().unwrap().min.x - 40.0).abs() < 1e-6);
}

#[test]
fn recorded_assignment_preserves_sample_joined_material_and_timeline() {
    let mut s = Session::default();
    s.run_script(&crate::sample::script()).unwrap();
    let before = s.model.state();
    assert_eq!(before.bodies.len(), 1);
    let volume = solidcraft_kernel::measure(&before.body("Plate").unwrap().body).unwrap().volume;
    let created = run(&mut s, "component.from_bodies", json!({"bodies":["Plate"]}));
    let to = created["components"][0]["component"].as_u64().unwrap();
    let feature = created["components"][0]["feature"].as_u64().unwrap();
    let after = s.model.state();
    assert_eq!(after.bodies.len(), 1);
    let body = after.body("Plate").unwrap();
    assert_eq!(body.component, to);
    assert!(body.transferred);
    assert!((solidcraft_kernel::measure(&body.body).unwrap().volume - volume).abs() < 1e-6);
    assert!(body.mesh().contains(Vec3::new(40.0, 35.0, 12.0)));
    let index = s.doc.feature_index(feature).unwrap();
    s.doc_mut().marker = Some(index);
    s.refresh();
    assert_eq!(s.world_state().unwrap().body("Plate").unwrap().component, 0);
    s.doc_mut().marker = None;
    s.refresh();
    assert_eq!(s.world_state().unwrap().body("Plate").unwrap().component, to);
}

#[test]
fn transformed_pending_destination_repeated_transfer_preserves_world_pose() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    let created = run(&mut s, "component.create", json!({"name":"Destination","grounded":false}));
    let to = created["component"].as_u64().unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,20,0],"angle":90,"axis":[0,0,1],"capture":false}));
    run(&mut s, "component.move_bodies", json!({"component":to,"bodies":["Block"]}));
    let state = s.world_state().unwrap();
    let bounds = state.body("Block").unwrap().mesh().bounds();
    assert!(bounds.min.dist(Vec3::ZERO) < 1e-6);
    assert!(bounds.max.dist(Vec3::new(10.0, 10.0, 10.0)) < 1e-6);
    assert!(!s.pending_moves.contains_key(&occurrence));
    let mut destination_reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    destination_reopened.refresh();
    assert!(destination_reopened.world_state().unwrap().body("Block").unwrap().mesh().bounds().min.dist(Vec3::ZERO) < 1e-6);
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":["Block"]}));
    assert!(s.world_state().unwrap().body("Block").unwrap().mesh().bounds().min.dist(Vec3::ZERO) < 1e-6);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!(reopened.world_state().unwrap().body("Block").unwrap().mesh().bounds().min.dist(Vec3::ZERO) < 1e-6);
}

#[test]
fn shared_destination_refuses_without_mutating_document_or_session() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    let c = run(&mut s, "component.create", json!({"name":"Shared"}))["component"].as_u64().unwrap();
    run(&mut s, "occurrence.copy", json!({"component":c,"translate":[20,0,0]}));
    // No placement of the shared target is named or active to place the body by.
    run(&mut s, "component.activate", json!({"component":0}));
    let document = s.doc.to_json();
    let active = s.active_component;
    assert!(s.execute("component.move_bodies", &json!({"component":c,"bodies":["Block"]})).is_err());
    assert_eq!(s.doc.to_json(), document);
    assert_eq!(s.active_component, active);
}

/// #34651: the browser lists a body of a component placed twice under its second placement by
/// that placement's name (`Block (Part:2)`), and Create Components from Bodies is given that
/// name. The model knows the body by its own name alone, so the command refused it ("no body").
/// It is that body, moved into its new component where the second placement shows it.
#[test]
fn from_bodies_takes_a_body_named_as_a_further_placement_shows_it() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    run(&mut s, "occurrence.copy", json!({"component":part,"translate":[100,0,0]}));
    run(&mut s, "component.activate", json!({"component":0}));
    let state = s.model.state();
    let shown: Vec<_> = s.doc.body_frames_with_source(&state).into_iter().map(|(world, own, _, path, _)| (world, own, path)).collect();
    drop(state);
    assert_eq!(shown.len(), 2, "{shown:?}");
    let first = s.doc.first_path(part);
    let (copy, own, _) = shown.iter().find(|(_, _, path)| *path != first).unwrap().clone();
    assert_eq!(own, "Block");
    assert_ne!(copy, "Block", "the second placement shows the body under a name of its own");
    // Both names of one body are refused together, naming both, and change nothing.
    let document = s.doc.to_json();
    let both = s.execute("component.from_bodies", &json!({"bodies":["Block", copy.clone()]})).unwrap_err().to_string();
    assert!(both.contains(&copy) && both.contains("list it once"), "{both}");
    assert_eq!(s.doc.to_json(), document);
    // In either order, each name as it was given.
    let reversed = s.execute("component.from_bodies", &json!({"bodies":[copy.clone(), "Block"]})).unwrap_err().to_string();
    assert!(reversed.contains(&format!("`{copy}` and `Block`")), "{reversed}");
    assert_eq!(s.doc.to_json(), document);
    let made = run(&mut s, "component.from_bodies", json!({"bodies":[copy]}));
    let component = made["components"][0]["component"].as_u64().unwrap();
    assert_eq!(made["components"][0]["body"], json!("Block"));
    // The body leaves Part (both of its placements) and stays where the second placement showed it.
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 1, "{:?}", world.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let body = world.body("Block").unwrap();
    assert_eq!(body.component, component);
    let bounds = body.body.exact_bounds().unwrap();
    assert!(bounds.min.dist(Vec3::new(100.0, 0.0, 0.0)) < 1e-6 && bounds.max.dist(Vec3::new(110.0, 10.0, 10.0)) < 1e-6, "{bounds:?}");
}

/// #34651 as reported: the body's component is placed twice inside an assembly occurrence, so
/// the browser lists the body under the second placement by a nested path, `Block (Asm:1/Part:2)`.
/// The assembly occurrence is itself turned and moved, so only the whole path places it right.
/// Returns the session, the shown name and where that placement shows the body.
fn nested_placement_design() -> (Session, String, (Vec3, Vec3)) {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name":"Asm"}));
    let (asm, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let part = run(&mut s, "component.create", json!({"name":"Part","parent":asm}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    // Part:2 sits 100 along X from Part:1 in Asm.
    run(&mut s, "occurrence.copy", json!({"component":part,"translate":[100,0,0]}));
    run(&mut s, "component.activate", json!({"component":0}));
    // Asm:1 is turned 90 degrees about Z and moved 50 along Y.
    run(&mut s, "occurrence.ground", json!({"occurrence":at,"grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":at,"translate":[0,50,0],"axis":[0,0,1],"angle":"90 deg","capture":true}));
    let state = s.model.state();
    let shown: Vec<_> = s.doc.body_frames_with_source(&state).into_iter().map(|(world, own, _, path, _)| (world, own, path)).collect();
    drop(state);
    assert_eq!(shown.len(), 2, "{shown:?}");
    // The name the browser lists the body by under Asm:1/Part:2, read from the same listing.
    let first = s.doc.first_path(part);
    let (copy, own, path) = shown.iter().find(|(_, _, path)| *path != first).unwrap().clone();
    assert_eq!(own, "Block");
    assert_eq!(path.len(), 2, "a placement inside the assembly occurrence: {path:?}");
    assert_eq!(copy, "Block (Asm:1/Part:2)", "{shown:?}");
    // Block is (0,0,0)-(10,10,10) in Part; Part:2 moves it to (100,0,0)-(110,10,10) in Asm;
    // turning 90 degrees about Z takes (x, y) to (-y, x): (-10,100,0)-(0,110,10); 50 along Y
    // then gives (-10,150,0)-(0,160,10), where the world shows that copy.
    let expected = (Vec3::new(-10.0, 150.0, 0.0), Vec3::new(0.0, 160.0, 10.0));
    let world = s.world_state().unwrap();
    let before = world.body(&copy).unwrap().body.exact_bounds().unwrap();
    assert!(before.min.dist(expected.0) < 1e-6 && before.max.dist(expected.1) < 1e-6, "{before:?}");
    drop(world);
    (s, copy, expected)
}

#[test]
fn from_bodies_takes_a_body_named_as_a_nested_placement_shows_it() {
    let (mut s, copy, expected) = nested_placement_design();
    let made = run(&mut s, "component.from_bodies", json!({"bodies":[copy]}));
    let component = made["components"][0]["component"].as_u64().unwrap();
    assert_eq!(made["components"][0]["body"], json!("Block"));
    // The body leaves Part (both placements) and stays where Asm:1/Part:2 showed it.
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 1, "{:?}", world.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let body = world.body("Block").unwrap();
    assert_eq!(body.component, component);
    let bounds = body.body.exact_bounds().unwrap();
    assert!(bounds.min.dist(expected.0) < 1e-6 && bounds.max.dist(expected.1) < 1e-6, "{bounds:?}");
}

#[test]
fn move_bodies_takes_a_body_named_as_a_nested_placement_shows_it() {
    let (mut s, copy, expected) = nested_placement_design();
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":[copy]}));
    let world = s.world_state().unwrap();
    let body = world.body("Block").unwrap();
    assert_eq!(body.component, 0);
    let bounds = body.body.exact_bounds().unwrap();
    assert!(bounds.min.dist(expected.0) < 1e-6 && bounds.max.dist(expected.1) < 1e-6, "{bounds:?}");
}

#[test]
fn move_bodies_from_path_wins_over_the_placement_a_body_name_shows() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    run(&mut s, "occurrence.copy", json!({"component":part,"translate":[100,0,0]}));
    run(&mut s, "component.activate", json!({"component":0}));
    let state = s.model.state();
    let shown: Vec<_> = s.doc.body_frames_with_source(&state).into_iter().map(|(world, _, _, path, _)| (world, path)).collect();
    drop(state);
    let first = s.doc.first_path(part);
    let (copy, _) = shown.iter().find(|(_, path)| *path != first).unwrap().clone();
    // Named as the second placement shows it, but `from_path` names the first: it moves from there.
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":[copy],"from_path":first}));
    let world = s.world_state().unwrap();
    let body = world.body("Block").unwrap();
    assert_eq!(body.component, 0);
    let bounds = body.body.exact_bounds().unwrap();
    assert!(bounds.min.dist(Vec3::new(0.0, 0.0, 0.0)) < 1e-6 && bounds.max.dist(Vec3::new(10.0, 10.0, 10.0)) < 1e-6, "{bounds:?}");
}

#[test]
fn historical_join_cut_and_new_destination_modeling_keep_material() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.box", json!({"corner":[8,0,0],"length":10,"width":10,"height":10,"operation":"join"}));
    run(&mut s, "solid.box", json!({"corner":[2,2,0],"length":2,"width":2,"height":10,"operation":"cut"}));
    let original = s.model.state();
    assert_eq!(original.bodies.len(), 1);
    let v = solidcraft_kernel::measure(&original.body("Block").unwrap().body).unwrap().volume;
    assert!((v - 1760.0).abs() < 1e-6);
    run(&mut s, "material.assign", json!({"bodies":["Block"],"material":"Brass"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Block"],"color":"#bc8537"}));
    let created = run(&mut s, "component.from_bodies", json!({"bodies":["Block"]}));
    let c = created["components"][0]["component"].as_u64().unwrap();
    assert_eq!(s.doc.materials["Block"], "Brass");
    assert_eq!(s.doc.appearances.bodies["Block"].color, [188, 133, 55]);
    run(&mut s, "component.activate", json!({"component":c}));
    run(&mut s, "solid.box", json!({"corner":[18,0,0],"length":2,"width":10,"height":10,"operation":"join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert_eq!(s.model.state().body("Block").unwrap().component, c);
    let final_volume = solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap().volume;
    assert!((final_volume - 1960.0).abs() < 1e-6);
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":["Block"]}));
    assert_eq!(s.model.state().body("Block").unwrap().component, 0);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.state().body("Block").unwrap().component, c);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!((solidcraft_kernel::measure(&reopened.model.state().body("Block").unwrap().body).unwrap().volume - final_volume).abs() < 1e-6);
}

#[test]
fn ownership_only_boundary_invalidates_old_boolean_cache() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.box", json!({"corner":[8,0,0],"length":10,"width":10,"height":10,"operation":"join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    let c = s.doc_mut().add_component(Some("Destination"), 0).unwrap();
    let id = s
        .doc_mut()
        .add_feature(
            FeatureKind::BodyTransfer { bodies: vec!["Block".into()], from: 0, to: c, transform: solidcraft_doc::IDENTITY, pieces_left: None },
            None,
        )
        .unwrap();
    let index = s.doc.feature_index(id).unwrap();
    let transfer = s.doc_mut().features.remove(index);
    s.doc_mut().features.insert(1, transfer);
    s.refresh();
    assert_eq!(s.model.state().bodies.len(), 2);
    assert_eq!(s.model.state().body("Block").unwrap().component, c);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert_eq!(reopened.model.state().bodies.len(), 2);
    assert_eq!(reopened.model.state().body("Block").unwrap().component, c);
}

#[test]
fn failed_transfer_cannot_change_evaluated_world_owner() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    let c = s.doc_mut().add_component(Some("Destination"), 0).unwrap();
    let id = s
        .doc_mut()
        .add_feature(
            FeatureKind::BodyTransfer { bodies: vec!["Block".into()], from: c, to: c, transform: solidcraft_doc::IDENTITY, pieces_left: None },
            None,
        )
        .unwrap();
    s.refresh();
    assert!(s.model.result(id).unwrap().error.is_some());
    assert_eq!(s.world_state().unwrap().body("Block").unwrap().component, 0);
}

#[test]
fn transferred_thread_follows_body_frame_without_changing_world_axis() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":20,"body_name":"Shaft"}));
    run(&mut s, "solid.thread", json!({"face":[4,0,10],"designation":"M8"}));
    let before = s.world_state().unwrap().threads[0].clone();
    let c = run(&mut s, "component.create", json!({"name":"Threaded","grounded":false}));
    let to = c["component"].as_u64().unwrap();
    let occurrence = c["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,20,10],"axis":[1,0,0],"angle":90,"capture":true}));
    run(&mut s, "component.move_bodies", json!({"component":to,"bodies":["Shaft"]}));
    let after = s.world_state().unwrap().threads[0].clone();
    assert!(after.axis_point.dist(before.axis_point) < 1e-6);
    assert!(after.axis.dist(*before.axis) < 1e-6);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!(reopened.world_state().unwrap().threads[0].axis.dist(*before.axis) < 1e-6);
}

fn transferred_bored_plate(axis: Option<[i32; 3]>) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 6, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [9, 8, 6], "direction": [0, 0, -1], "diameter": 4, "name": "Bore"}));
    let part = run(&mut s, "component.create", json!({"name": "Destination", "grounded": false}));
    let component = part["component"].as_u64().unwrap();
    if let Some(axis) = axis {
        run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": axis, "angle": "90 deg"}));
    }
    run(&mut s, "component.move_bodies", json!({"component": component, "bodies": ["Plate"]}));
    assert_transferred_bores(&s, component, &[8.0]);
    (s, component)
}

fn assert_transferred_bores(s: &Session, component: u64, centers_y: &[f64]) {
    use solidcraft_kernel::{FaceSurface, face_surface};

    let state = s.world_state().unwrap();
    assert_eq!(state.bodies.len(), 1);
    let plate = state.body("Plate").unwrap();
    assert_eq!(plate.component, component);
    let mut found = vec![false; centers_y.len()];
    for face in 0..plate.body.face_count() {
        let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(&plate.body, face) else { continue };
        assert!((radius - 2.0).abs() < 1e-6, "bore radius {radius}");
        assert!((axis.z.abs() - 1.0).abs() < 1e-9, "bore axis {axis:?}");
        let at = centers_y.iter().position(|y| (origin.x - 9.0).det_hypot(origin.y - y) < 1e-6);
        found[at.unwrap_or_else(|| panic!("unexpected world bore axis at {origin:?}, expected y = {centers_y:?}"))] = true;
    }
    assert!(found.iter().all(|&present| present), "missing a world bore axis at y = {centers_y:?}: {found:?}");
    // The 40 × 30 × 6 plate loses π·2²·6 mm³ per through bore.
    let expected = 40.0 * 30.0 * 6.0 - centers_y.len() as f64 * std::f64::consts::PI * 4.0 * 6.0;
    let actual = plate.measure().unwrap().volume;
    assert!((actual - expected).abs() < 1e-6, "plate volume {actual}, expected {expected}");
}

fn mirror_transferred_hole_case(axis: Option<[i32; 3]>, active_destination: bool) -> (Session, u64) {
    let (mut s, component) = transferred_bored_plate(axis);
    run(&mut s, "component.activate", json!({"component": if active_destination { component } else { 0 }}));
    // Transfers preserve world pose. In the world plane y = 15, (9, 8, z) reflects to (9, 22, z).
    run(&mut s, "solid.mirror", json!({"features": ["Bore"], "plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}}));
    assert_transferred_bores(&s, component, &[8.0, 22.0]);
    (s, component)
}

// Guard: also passes without the fix (destination active, plain single body).
#[test]
fn mirror_transferred_hole_into_unrotated_component() {
    mirror_transferred_hole_case(None, true);
}

// Guard: also passes without the fix (destination active, plain single body).
#[test]
fn mirror_transferred_hole_into_x_rotated_component_survives_history_and_open() {
    let (mut s, component) = mirror_transferred_hole_case(Some([1, 0, 0]), true);
    run(&mut s, "edit.undo", json!({}));
    assert_transferred_bores(&s, component, &[8.0]);
    run(&mut s, "edit.redo", json!({}));
    assert_transferred_bores(&s, component, &[8.0, 22.0]);

    let path = std::env::temp_dir().join(format!("solidcraft-transferred-bore-{}.sc", std::process::id()));
    run(&mut s, "file.save_as", json!({"path": path, "cache": false}));
    let mut reopened = Session::default();
    let opened = reopened.execute("doc.open", &json!({"path": path}));
    std::fs::remove_file(path).unwrap();
    opened.unwrap();
    assert_transferred_bores(&reopened, component, &[8.0, 22.0]);
}

// Guard: also passes without the fix (destination active, plain single body).
#[test]
fn mirror_transferred_hole_into_y_rotated_component() {
    mirror_transferred_hole_case(Some([0, 1, 0]), true);
}

// Guard: also passes without the fix (destination active, plain single body).
#[test]
fn mirror_transferred_hole_into_z_rotated_component() {
    mirror_transferred_hole_case(Some([0, 0, 1]), true);
}

// Fail-first: fails on upstream/main without the fix.
#[test]
fn mirror_transferred_hole_with_root_active() {
    mirror_transferred_hole_case(Some([1, 0, 0]), false);
}

#[test]
fn mirror_transferred_hole_into_rotated_component_with_another_body_left_in_root() {
    // Fail-first: a body left in root beyond the plate must not decide the copy's frame.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [200, 200, 200], "length": 8, "width": 8, "height": 4, "body_name": "Far"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 6, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [9, 8, 6], "direction": [0, 0, -1], "diameter": 4, "name": "Bore"}));
    let part = run(&mut s, "component.create", json!({"name": "Destination", "grounded": false}));
    let component = part["component"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": [1, 0, 0], "angle": "90 deg"}));
    run(&mut s, "component.move_bodies", json!({"component": component, "bodies": ["Plate"]}));
    // World pose is kept: the bore at (9, 8) reflects in y = 15 to (9, 22), inside the 40 x 30 plate,
    // so the plate is 7200 - 2 * pi * 2^2 * 6 = 7049.2036.
    run(&mut s, "solid.mirror", json!({"features": ["Bore"], "plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}}));
    let state = s.world_state().unwrap();
    let plate = state.body("Plate").unwrap();
    let expected = 40.0 * 30.0 * 6.0 - 2.0 * std::f64::consts::PI * 4.0 * 6.0;
    let actual = plate.measure().unwrap().volume;
    assert!((actual - expected).abs() < 1e-6, "plate volume {actual}, expected {expected}");
}

#[test]
fn mirror_transferred_hole_after_two_transfers() {
    // Guard, not fail-first proof: root -> A -> B. The hole is carried through two body transfers before
    // the mirror. It passes on current upstream/main too; it holds the chain working with the fix.
    let (mut s, a) = transferred_bored_plate(Some([1, 0, 0]));
    let b = run(&mut s, "component.create", json!({"name": "Second", "grounded": false}));
    let second = b["component"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": b["occurrence"], "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "component.move_bodies", json!({"component": second, "bodies": ["Plate"]}));
    assert_ne!(a, second);
    run(&mut s, "component.activate", json!({"component": second}));
    // World pose is kept by each transfer: the bore stays at (9, 8) and mirrors in y = 15 to (9, 22).
    run(&mut s, "solid.mirror", json!({"features": ["Bore"], "plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}}));
    assert_transferred_bores(&s, second, &[8.0, 22.0]);
}

// A mirror whose plane misses the plate warns, as every other mirror that cuts nothing does.
#[test]
fn mirror_transferred_hole_that_misses_the_body_warns() {
    let (mut s, component) = transferred_bored_plate(Some([1, 0, 0]));
    run(&mut s, "component.activate", json!({"component": component}));
    // The plane y = 50 is outside the plate and reflects the bore to y = 92.
    let reply = run(&mut s, "solid.mirror", json!({"features": ["Bore"], "plane": {"origin": [0, 50, 0], "normal": [0, 1, 0]}}));
    assert_eq!(reply["warning"], "1 of 1 cut copies remove no material", "{reply}");
    assert_transferred_bores(&s, component, &[8.0]);
}

// The same mirror with no transfer: both paths give the same warning and keep the one bore.
#[test]
fn mirror_hole_that_misses_the_body_warns_without_a_transfer() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 6, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [9, 8, 6], "direction": [0, 0, -1], "diameter": 4, "name": "Bore"}));
    let reply = run(&mut s, "solid.mirror", json!({"features": ["Bore"], "plane": {"origin": [0, 50, 0], "normal": [0, 1, 0]}}));
    assert_eq!(reply["warning"], "1 of 1 cut copies remove no material", "{reply}");
    let state = s.world_state().unwrap();
    let plate = state.body("Plate").unwrap();
    let bores = (0..plate.body.face_count())
        .filter(|f| matches!(solidcraft_kernel::face_surface(&plate.body, *f), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })))
        .count();
    assert_eq!(bores, 1);
}

#[test]
fn inherited_component_appearance_and_legacy_assignment_survive_transfer() {
    let mut s = Session::default();
    let source = run(&mut s, "component.create", json!({"name":"Source"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    s.doc_mut().appearances.components.insert(
        source,
        solidcraft_doc::appearance::Look { name: "Green".into(), color: [0, 150, 0], opacity: 0.7, pbr: None, emissive: None, origin: None },
    );
    s.refresh();
    let look = s.doc.model_body_look(s.model.state().body("Block").unwrap()).unwrap();
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":["Block"]}));
    assert_eq!(s.doc.model_body_look(s.model.state().body("Block").unwrap()), Some(look));
    // An unrecorded legacy assignment retains its established replay policy.
    let mut legacy = Session::default();
    run(&mut legacy, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Old"}));
    let c = legacy.doc_mut().add_component(Some("Legacy"), 0).unwrap();
    legacy.doc_mut().body_components.insert("Old".into(), c);
    legacy.doc_mut().body_offsets.insert("Old".into(), solidcraft_doc::rigid(Vec3::new(7.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    legacy.refresh();
    assert!(!legacy.model.state().body("Old").unwrap().transferred);
    run(&mut legacy, "component.move_bodies", json!({"component":0,"bodies":["Old"]}));
    assert!((legacy.world_state().unwrap().body("Old").unwrap().mesh().bounds().min.x - 7.0).abs() < 1e-6);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&legacy.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!((reopened.world_state().unwrap().body("Old").unwrap().mesh().bounds().min.x - 7.0).abs() < 1e-6);
}

#[test]
fn deleting_external_transfer_source_refuses_without_dangling_archive() {
    let mut s = Session::default();
    let a = run(&mut s, "component.create", json!({"name":"Source"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let b = run(&mut s, "component.create", json!({"name":"Destination"}))["component"].as_u64().unwrap();
    run(&mut s, "component.move_bodies", json!({"component":b,"bodies":["Block"]}));
    let document = s.doc.to_json();
    assert!(s.execute("component.delete", &json!({"component":a})).is_err());
    assert_eq!(s.doc.to_json(), document);
    assert!(solidcraft_doc::Document::from_json(&document).is_ok());
}

#[test]
fn earlier_selected_cylinder_emboss_keeps_source_frame_after_transfer_and_edit() {
    let mut s = Session::default();
    let source = run(&mut s, "component.create", json!({"name":"Source","grounded":false}));
    let occurrence = source["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,0,0],"capture":true}));
    run(&mut s, "sketch.create", json!({"name":"Badge","plane":{"origin":[30,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
    run(&mut s, "sketch.finish", json!({}));
    let emboss = run(&mut s, "solid.emboss", json!({"sketch":"Badge","face":[30,10,7.5],"depth":1}))["feature"].as_u64().unwrap();
    let before = solidcraft_kernel::measure(&s.world_state().unwrap().body("Sleeve").unwrap().body).unwrap().volume;
    run(&mut s, "component.activate", json!({"component":0}));
    let destination = run(&mut s, "component.create", json!({"name":"Destination"}));
    let to = destination["component"].as_u64().unwrap();
    let destination_occurrence = destination["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":destination_occurrence,"translate":[0,40,0],"axis":[1,0,0],"angle":90,"capture":true}));
    run(&mut s, "component.move_bodies", json!({"component":to,"bodies":["Sleeve"]}));
    assert!(s.doc.features.iter().all(|feature| s.model.result(feature.id).is_some_and(|result| result.error.is_none())));
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!(reopened.doc.features.iter().all(|feature| reopened.model.result(feature.id).is_some_and(|result| result.error.is_none())));
    assert!((solidcraft_kernel::measure(&reopened.world_state().unwrap().body("Sleeve").unwrap().body).unwrap().volume - before).abs() < 1e-5);
    let depth = reopened.doc.feature(emboss).unwrap().param_names[0].clone();
    run(&mut reopened, "parameters.change", json!({"name":depth,"expression":"2 mm"}));
    assert!(solidcraft_kernel::measure(&reopened.world_state().unwrap().body("Sleeve").unwrap().body).unwrap().volume > before);
}

#[test]
fn transfer_undo_redo_restores_original_pending_source_world_pose() {
    let mut s = Session::default();
    let created = run(&mut s, "component.create", json!({"name":"Source","grounded":false}));
    let source = created["component"].as_u64().unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Block"}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[10,0,0],"capture":false}));
    let pending = s.pending_moves.clone();
    let before = s.world_state().unwrap().body("Block").unwrap().mesh().bounds();
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":["Block"]}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.pending_moves, pending);
    assert_eq!(s.world_state().unwrap().body("Block").unwrap().component, source);
    assert!(s.world_state().unwrap().body("Block").unwrap().mesh().bounds().min.dist(before.min) < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.pending_moves.is_empty());
    assert_eq!(s.world_state().unwrap().body("Block").unwrap().component, 0);
    assert!(s.world_state().unwrap().body("Block").unwrap().mesh().bounds().min.dist(before.min) < 1e-6);
}

#[test]
fn transfer_checkpoint_restores_pending_world_pose_and_history() {
    let mut s = Session::default();
    let created = run(&mut s, "component.create", json!({"name":"Source","grounded":false}));
    let source = created["component"].as_u64().unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Block"}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[10,0,0],"capture":false}));
    let pending = s.pending_moves.clone();
    let before = s.world_state().unwrap().body("Block").unwrap().mesh().bounds();
    let undo_count = s.undo.len();
    let checkpoint = s.checkpoint();
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":["Block"]}));
    s.restore_checkpoint(checkpoint).unwrap();
    assert_eq!(s.pending_moves, pending);
    assert_eq!(s.undo.len(), undo_count);
    assert_eq!(s.world_state().unwrap().body("Block").unwrap().component, source);
    assert!(s.world_state().unwrap().body("Block").unwrap().mesh().bounds().min.dist(before.min) < 1e-6);
}

#[test]
fn edited_transfer_destination_updates_history_owner_copy_and_reopen() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Block"}));
    let a = run(&mut s, "component.create", json!({"name":"A","parent":0}))["component"].as_u64().unwrap();
    let b = run(&mut s, "component.create", json!({"name":"B","parent":0}))["component"].as_u64().unwrap();
    let transferred = run(&mut s, "component.move_bodies", json!({"component":a,"bodies":["Block"]}));
    let feature = transferred["features"][0].as_u64().unwrap();
    run(&mut s, "timeline.edit", json!({"feature":feature,"set":{"to":b,"component":a}}));
    assert_eq!(s.doc.feature(feature).unwrap().component, b);
    assert_eq!(s.model.state().body("Block").unwrap().component, b);
    let saved = s.doc.to_json();
    let pending = s.pending_moves.clone();
    assert!(s.execute("timeline.edit", &json!({"feature":feature,"set":{"to":u64::MAX}})).is_err());
    assert_eq!(s.doc.to_json(), saved);
    assert_eq!(s.pending_moves, pending);
    let copied = run(&mut s, "component.paste_new", json!({"component":b}))["component"].as_u64().unwrap();
    assert_eq!(s.model.state().body("Block (2)").unwrap().component, copied);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert_eq!(reopened.model.state().body("Block").unwrap().component, b);
    assert_eq!(reopened.model.state().body("Block (2)").unwrap().component, copied);
}

/// A 10 × 10 × 5 block (sketch `S`, extrude `Extrude1`, body `Block`) in the design with a sketch
/// `Top` on its top face, and a component `Part` placed 100 mm along X. The design is active.
fn block_and_part() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 5]}, "name": "Top"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [4, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    let first = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [100, 0, 0], "capture": true, "move_grounded": true}));
    run(&mut s, "component.activate", json!({"component": 0}));
    (s, part)
}

/// The lowest corner of every body in the world, rounded.
fn world_corners(s: &Session) -> Vec<Vec<f64>> {
    s.world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let min = b.mesh().bounds().min;
            vec![min.x.round(), min.y.round(), min.z.round()]
        })
        .collect()
}

#[test]
fn move_features_keeps_the_world_and_the_attachment_in_the_active_component() {
    let (mut s, part) = block_and_part();
    let ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let names: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    let corners = world_corners(&s);
    // No `component`: the features go to the active one.
    run(&mut s, "component.activate", json!({"component": part}));
    let r = run(&mut s, "component.move_features", json!({"features": ["S", "Extrude1"]}));
    assert_eq!(r["moved"], json!(["S", "Extrude1"]), "{r}");
    // Nothing was added or renamed.
    assert_eq!(s.doc.features.iter().map(|f| f.id).collect::<Vec<_>>(), ids);
    assert_eq!(s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), names);
    for name in ["S", "Extrude1"] {
        assert_eq!(s.doc.find_feature(name).map(|f| f.component), Some(part));
    }
    assert_eq!(s.doc.find_feature("Top").map(|f| f.component), Some(0));
    assert_eq!(world_corners(&s), corners, "the block is where it was in the world");
    // The sketch left behind follows the body into its new component and still evaluates.
    let top = s.doc.find_feature("Top").unwrap();
    assert!(s.model.result(top.id).is_some_and(|r| r.error.is_none()));
    let anchor = match top.kind.clone() {
        FeatureKind::Sketch { mut plane, .. } => crate::cmd::sketch::face::anchor_mut(&mut plane).cloned(),
        _ => None,
    };
    assert_eq!(anchor.map(|a| (a.component, a.path)), Some((part, s.doc.first_path(part))));
}

#[test]
fn split_body_keeps_its_name_point_when_only_the_split_moves() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[4, -5], [4, 25]], "ids": ["cut"]}));
    run(&mut s, "sketch.finish", json!({}));
    let split = run(&mut s, "solid.split_body", json!({"body": "Block", "sketch": sketch, "line": "cut", "keep_name_at": [2, 2, 2]}))["feature"]
        .as_u64()
        .unwrap();
    let part = run(&mut s, "component.create", json!({"name": "Destination"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [100, 0, 0], "capture": true, "move_grounded": true}));
    run(&mut s, "component.move_features", json!({"features": [split], "component": part["component"]}));
    let named = s.world_state().unwrap().body("Block").unwrap().body.exact_bounds().unwrap();
    assert!(named.min.x.abs() < 1e-6 && (named.max.x - 4.0).abs() < 1e-6, "{named:?}");
}

#[test]
fn split_body_plane_trim_keeps_the_same_piece_when_only_the_trim_moves() {
    let mut s = Session::default();
    for (body, x) in [("Block", 0), ("Other", 50)] {
        run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": body}));
    }
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Other"], "operation": "join"}));
    let trim = run(
        &mut s,
        "solid.split_body",
        json!({
            "body": "Block",
            "trim_planes": [{"origin": [0, 0, 5], "normal": [0, 0, 1]}],
            "trim_piece": {"sides": [true], "at": [10, 10, 7.5]}
        }),
    )["feature"]
        .as_u64()
        .unwrap();
    let part = run(&mut s, "component.create", json!({"name": "Destination"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [-50, 0, 0], "capture": true, "move_grounded": true}));
    run(&mut s, "component.move_features", json!({"features": [trim], "component": part["component"]}));
    let kept = s.world_state().unwrap().body("Block").unwrap().body.exact_bounds().unwrap();
    assert!(kept.min.x.abs() < 1e-6 && (kept.max.x - 20.0).abs() < 1e-6, "{kept:?}");
}

/// A plane built square to a line carries two picks of the model. Moving its feature into a
/// placed component re-expresses both picks in the component's frame, so the plane keeps its
/// place in the world (#11134).
#[test]
fn move_features_re_expresses_a_square_to_line_planes_picks() {
    let (mut s, part) = block_and_part();
    // Square to the block's edge along Z at (10, 0), through a fixed point off that edge.
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"edge": [10, 0, 2]}, "point": {"point": [12, 5, 3]}, "name": "Ward"}));
    let before = crate::view::construction_planes(&s).into_iter().find(|(_, n, _)| n == "Ward").unwrap().2;
    run(&mut s, "component.move_features", json!({"features": ["Ward"], "component": part}));
    assert_eq!(s.doc.find_feature("Ward").map(|f| f.component), Some(part));
    let after = crate::view::construction_planes(&s).into_iter().find(|(_, n, _)| n == "Ward").unwrap().2;
    assert!(after.origin.dist(before.origin) < 1e-9, "the plane moved: {before:?} -> {after:?}");
    assert!(after.normal().dist(before.normal()) < 1e-9, "the plane turned: {before:?} -> {after:?}");
}

/// `B`, a 10 x 20 x 30 box at the origin, scaled by `scale` in the root, and a component turned
/// by `angle` degrees about `axis` and moved 100 mm along X. Gives the component.
fn scaled_box_beside_a_turned_part(axis: [i32; 3], angle: i32, mut scale: Value) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "B", "name": "Block"}));
    scale["bodies"] = json!(["B"]);
    scale["name"] = json!("Stretch");
    run(&mut s, "solid.scale", scale);
    let part = turned_part(&mut s, axis, angle);
    (s, part)
}

fn turned_part(s: &mut Session, axis: [i32; 3], angle: i32) -> u64 {
    let part = run(s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    run(
        s,
        "occurrence.move",
        json!({"occurrence": placed, "translate": [100, 0, 0], "axis": axis, "angle": format!("{angle} deg"), "capture": true, "move_grounded": true}),
    );
    part
}

/// The body `name` fills the box from `min` to `max` in the world, but for `missing` mm³ of it.
fn assert_fills(s: &Session, name: &str, min: [f64; 3], max: [f64; 3], missing: f64, what: &str) {
    let state = s.world_state().unwrap();
    let body = state.body(name).unwrap();
    let bounds = body.body.exact_bounds().unwrap();
    for (got, want) in [(bounds.min, min), (bounds.max, max)] {
        assert!(got.dist(Vec3::from(want)) < 1e-6, "{what}: {bounds:?}, expected {min:?} to {max:?}");
    }
    let expected = (max[0] - min[0]) * (max[1] - min[1]) * (max[2] - min[2]) - missing;
    let volume = body.measure().unwrap().volume;
    assert!((volume - expected).abs() < 1e-6 * expected, "{what}: volume {volume}, expected {expected}");
}

fn scale_has_turn(s: &Session) -> bool {
    s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Scale { turn: Some(_), .. }))
}

/// A scale by different factors keeps its directions when it moves into a turned component with
/// its body. The 10 x 20 x 30 box scaled 2, 3 and 1/2 about (5, 0, 0) runs from 5 - 2·5 = -5 to
/// 5 + 2·5 = 15 in X, to 3·20 = 60 in Y and to 30/2 = 15 in Z: three different sides, so any
/// factor along a wrong axis shows. Edited to 3, 1 and 1/2 it runs from 5 - 3·5 = -10 to 20 in X
/// and to 20 in Y. A half turn needs no saved directions: each axis lies along itself.
#[test]
fn move_features_keeps_a_stretched_body_in_a_turned_component() {
    for (axis, angle) in [[1, 0, 0], [0, 1, 0], [0, 0, 1]].into_iter().flat_map(|a| [90, 30, 180].map(|angle| (a, angle))) {
        let what = format!("{angle} degrees about {axis:?}");
        let (min, max) = ([-5.0, 0.0, 0.0], [15.0, 60.0, 15.0]);
        let (mut s, part) = scaled_box_beside_a_turned_part(axis, angle, json!({"factors": [2, 3, 0.5], "origin": [5, 0, 0]}));
        assert_fills(&s, "B", min, max, 0.0, &format!("{what}, before"));
        assert!(!s.doc.to_json().contains("\"turn\""), "{what}: a scale along the axes saves no turn");
        run(&mut s, "component.move_features", json!({"features": ["Block", "Stretch"], "component": part}));
        assert_fills(&s, "B", min, max, 0.0, &format!("{what}, moved"));
        assert_eq!(scale_has_turn(&s), angle != 180, "{what}");
        run(&mut s, "edit.undo", json!({}));
        assert_fills(&s, "B", min, max, 0.0, &format!("{what}, undone"));
        run(&mut s, "edit.redo", json!({}));
        assert_fills(&s, "B", min, max, 0.0, &format!("{what}, redone"));

        let mut s = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
        s.refresh();
        assert_fills(&s, "B", min, max, 0.0, &format!("{what}, reopened"));
        run(&mut s, "timeline.edit", json!({"feature": "Stretch", "set": {"factors": ["3", "1", "0.5"]}}));
        let (min, max) = ([-10.0, 0.0, 0.0], [20.0, 20.0, 15.0]);
        assert_fills(&s, "B", min, max, 0.0, &format!("{what}, edited"));
        run(&mut s, "component.move_features", json!({"features": ["Block", "Stretch"], "component": 0}));
        assert_fills(&s, "B", min, max, 0.0, &format!("{what}, moved back"));
        assert!(!scale_has_turn(&s), "{what}: back along the axes, nothing is saved");
    }
}

/// A uniform scale has no directions: moved into a turned component it saves none, given as one
/// factor or as three that are the same. Twice the box about (5, 0, 0) is -5 to 15, 40 and 60.
#[test]
fn moving_a_uniform_scale_saves_no_directions() {
    for scale in [json!({"factor": 2, "origin": [5, 0, 0]}), json!({"factors": [2, 2, 2], "origin": [5, 0, 0]})] {
        let (mut s, part) = scaled_box_beside_a_turned_part([1, 0, 0], 30, scale);
        run(&mut s, "component.move_features", json!({"features": ["Block", "Stretch"], "component": part}));
        assert_fills(&s, "B", [-5.0, 0.0, 0.0], [15.0, 40.0, 60.0], 0.0, "uniform");
        assert!(!scale_has_turn(&s));
    }
}

/// A scale's point and directions are its body's: they stay when only the scale moves, and turn
/// when only the body does.
#[test]
fn moving_only_the_scale_or_only_its_body_keeps_the_stretched_body() {
    for (alone, angle) in ["Stretch", "Block"].into_iter().flat_map(|f| [(f, 90), (f, 30)]) {
        let what = format!("{alone} alone, {angle} degrees");
        let (mut s, part) = scaled_box_beside_a_turned_part([0, 0, 1], angle, json!({"factors": [2, 3, 0.5], "origin": [5, 0, 0]}));
        run(&mut s, "component.move_features", json!({"features": [alone], "component": part}));
        assert_fills(&s, "B", [-5.0, 0.0, 0.0], [15.0, 60.0, 15.0], 0.0, &what);
        assert_eq!(scale_has_turn(&s), alone == "Block", "{what}");
    }
}

/// The 10 x 20 x 30 box, doubled about the origin by `Double` (20 x 40 x 60), then scaled 2, 3
/// and 1/2 by `Stretch`, which picks the box as what `Double` changed: 40 x 120 x 30. The
/// directions are the box's, so moving `Double` alone into a turned component changes nothing.
/// Pasted there without the box, the two copies scale the root's box again, about the same point:
/// 80 x 240 x 60, then 160 x 720 x 30.
#[test]
fn a_scale_picked_by_a_feature_that_changed_its_body_follows_the_bodys_frame() {
    for paste in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "B", "name": "Block"}));
        run(&mut s, "solid.scale", json!({"bodies": ["B"], "factor": 2, "name": "Double"}));
        run(&mut s, "solid.scale", json!({"body_features": ["Double"], "factors": [2, 3, 0.5], "name": "Stretch"}));
        let part = turned_part(&mut s, [0, 0, 1], 90);
        assert_fills(&s, "B", [0.0; 3], [40.0, 120.0, 30.0], 0.0, "before");
        if paste {
            run(&mut s, "timeline.copy", json!({"features": ["Double", "Stretch"]}));
            run(&mut s, "timeline.paste", json!({"component": part}));
            assert_fills(&s, "B", [0.0; 3], [160.0, 720.0, 30.0], 0.0, "pasted");
        } else {
            run(&mut s, "component.move_features", json!({"features": ["Double"], "component": part}));
            assert_fills(&s, "B", [0.0; 3], [40.0, 120.0, 30.0], 0.0, "moved");
        }
        assert!(!scale_has_turn(&s), "paste: {paste}");
    }
}

/// Pasted into a turned component, the stretched copy lies where the original is.
#[test]
fn paste_keeps_a_stretched_body_in_a_turned_component() {
    for angle in [90, 30] {
        let (mut s, part) = scaled_box_beside_a_turned_part([0, 1, 0], angle, json!({"factors": [2, 3, 0.5], "origin": [5, 0, 0]}));
        run(&mut s, "timeline.copy", json!({"features": ["Block", "Stretch"]}));
        run(&mut s, "timeline.paste", json!({"component": part}));
        for name in ["B", "B (2)"] {
            assert_fills(&s, name, [-5.0, 0.0, 0.0], [15.0, 60.0, 15.0], 0.0, &format!("{name}, {angle} degrees"));
        }
    }
}

/// Scaled about its centre, a body that is not symmetric keeps the centre of its box along the
/// scale's own directions. The L of 30 x 10 and 10 x 20, 10 high, has its box centre at x = 15
/// and leaves 20 x 10 of the box's 30 x 20 empty. Twice as long it runs from 15 - 2·15 = -15 to
/// 45, with 40·10·10 = 4000 mm³ empty; redefined to three times, from -30 to 60 with 6000.
#[test]
fn a_moved_scale_about_the_centre_keeps_its_centre_and_directions() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 10, "body_name": "L", "name": "Long"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 10, "operation": "join", "name": "Short"}));
    run(&mut s, "solid.scale", json!({"bodies": ["L"], "factors": [2, 1, 1], "about": "centre", "name": "Stretch"}));
    let part = turned_part(&mut s, [0, 0, 1], 30);
    assert_fills(&s, "L", [-15.0, 0.0, 0.0], [45.0, 20.0, 10.0], 4000.0, "before");
    run(&mut s, "component.move_features", json!({"features": ["Long", "Short", "Stretch"], "component": part}));
    assert_fills(&s, "L", [-15.0, 0.0, 0.0], [45.0, 20.0, 10.0], 4000.0, "moved");
    let refused =
        s.execute("timeline.edit", &json!({"feature": "Stretch", "set": {"turn": [[2, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]}}));
    assert!(format!("{refused:?}").contains("must be a rotation"), "{refused:?}");
    let redefine = |scale: Value| json!({"feature": "Stretch", "command": "solid.scale", "params": scale});
    run(&mut s, "timeline.redefine", redefine(json!({"bodies": ["L"], "factors": [3, 1, 1], "about": "centre"})));
    assert_fills(&s, "L", [-30.0, 0.0, 0.0], [60.0, 20.0, 10.0], 6000.0, "redefined");
    // Three equal factors and one factor are the same scale, about the centre of the L's box
    // along the component's axes u = (cos 30, sin 30) and v = (-sin 30, cos 30). Its corners
    // reach 0 to 15√3 + 5 along u and -15 to 10√3 along v, so the centre is (15 - 5√3/4, 35/4, 5)
    // in the world. Twice the size about it, the box runs from -centre to (60, 40, 20) - centre,
    // and the 200 x 10 mm³ the L leaves empty is 8 times as much.
    let centre = [15.0 - 5.0 * 3.0_f64.sqrt() / 4.0, 8.75, 5.0];
    let (min, max) = ([-centre[0], -centre[1], -centre[2]], [60.0 - centre[0], 40.0 - centre[1], 20.0 - centre[2]]);
    run(&mut s, "timeline.redefine", redefine(json!({"bodies": ["L"], "factors": [2, 2, 2], "about": "centre"})));
    assert_fills(&s, "L", min, max, 16000.0, "three equal factors");
    // A move of something else leaves the saved directions alone.
    assert!(scale_has_turn(&s));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 200, 0], "name": "Other"}));
    run(&mut s, "component.move_features", json!({"features": ["Other"], "component": part}));
    assert!(scale_has_turn(&s), "an unrelated move keeps them");
    assert_fills(&s, "L", min, max, 16000.0, "after an unrelated move");
    run(&mut s, "timeline.redefine", redefine(json!({"bodies": ["L"], "factor": 2, "about": "centre"})));
    assert_fills(&s, "L", min, max, 16000.0, "one factor");
    run(&mut s, "timeline.redefine", redefine(json!({"bodies": ["L"], "factor": 1, "about": "centre"})));
    assert!(!scale_has_turn(&s), "made uniform, it has no directions");
}

/// A Scale to a size measures along the directions it stretches (#41676). The 10 x 20 x 30 box,
/// asked to be 25 long in X, moves with its Scale into a part turned 30 degrees and is then asked
/// to be 40. Its middle stays at x = 5, so it runs from -7.5 to 17.5 and then from -15 to 25 along
/// the world's X, as before the move, not along the part's own.
/// Bodies of two parts turned apart have no X in common, so a size for both is refused.
#[test]
fn a_scale_to_a_size_keeps_its_directions_in_a_turned_component() {
    let (mut s, part) = scaled_box_beside_a_turned_part([0, 0, 1], 30, json!({"size": [25, null, null], "about": "centre"}));
    assert_fills(&s, "B", [-7.5, 0.0, 0.0], [17.5, 20.0, 30.0], 0.0, "made");
    run(&mut s, "component.move_features", json!({"features": ["Block", "Stretch"], "component": part}));
    assert_fills(&s, "B", [-7.5, 0.0, 0.0], [17.5, 20.0, 30.0], 0.0, "moved");
    let sized = json!({"feature": "Stretch", "command": "solid.scale", "params": {"bodies": ["B"], "size": [40, null, null], "about": "centre"}});
    run(&mut s, "timeline.redefine", sized);
    assert_fills(&s, "B", [-15.0, 0.0, 0.0], [25.0, 20.0, 30.0], 0.0, "redefined");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 200, 0], "body_name": "Other"}));
    let e = s.execute("solid.scale", &json!({"bodies": ["B", "Other"], "size": [40, null, null]})).unwrap_err().to_string();
    assert!(e.contains("placed apart"), "{e}");
}

/// `scale-moved-into-a-turned-part-0.69.0.sc`: 0.69.0 moved a 10 mm cube, scaled 2 along X, into a
/// component turned a quarter turn about Z, where the factor acts along the component's X, which
/// is the world's Y: it saved the body 10 x 20 x 10. The design has no saved directions, so it
/// opens and rebuilds as it was saved, with nothing said about it.
#[test]
fn a_scale_moved_by_0_69_0_opens_as_it_was_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/scale-moved-into-a-turned-part-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    s.refresh();
    assert!(!scale_has_turn(&s));
    assert_fills(&s, "B", [0.0; 3], [10.0, 20.0, 10.0], 0.0, "saved by 0.69.0");
}

/// A Move of bodies moved into a turned component keeps moving them the same way in the world:
/// its distance turns into the component's axes with it, as its pivot and axis do.
#[test]
fn move_features_turns_a_moves_distance_into_a_turned_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A", "name": "BoxA"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [10, 0, 0], "name": "Shift"}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    // Part turned a quarter turn about Z and moved 100 mm along X.
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": placed, "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true}),
    );
    // The 10 mm cube at the origin, moved 10 mm along X.
    assert_eq!(world_corners(&s), [[10.0, 0.0, 0.0]]);
    run(&mut s, "component.move_features", json!({"features": ["BoxA", "Shift"], "component": part}));
    assert_eq!(world_corners(&s), [[10.0, 0.0, 0.0]], "the cube is where it was in the world");
}

/// A revolve about Z moved into a turned component stays the ring it was: its axis was the first
/// component's Z, not the new one's. A coil's fixed Z is the design's either way.
#[test]
fn move_features_keeps_a_revolve_about_a_fixed_axis_where_it_was() {
    for (command, extra) in [
        ("solid.revolve", json!({})),
        ("surface.revolve", json!({})),
        ("solid.coil", json!({"pitch": 15, "revolutions": 2})),
        ("form.revolve", json!({"segments": 12})),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut params = extra;
        for (key, value) in [("sketch", json!("Profile")), ("axis", json!({"type": "world", "axis": "Z"}))] {
            params[key] = value;
        }
        let made = if command == "form.revolve" {
            params["sketch"] = json!(s.doc.find_feature("Profile").unwrap().id);
            run(&mut s, command, params);
            run(&mut s, "form.prototype.commit", json!({"name": "Turn", "tolerance": 0.01}))
        } else {
            params["name"] = json!("Turn");
            run(&mut s, command, params)
        };
        let turn = made["feature"].as_u64().unwrap();
        let bounds = |s: &Session| {
            let state = s.world_state().unwrap();
            let b = state.bodies.iter().find(|b| b.feature == turn).unwrap().body.exact_bounds().unwrap();
            [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
        };
        let before = bounds(&s);
        let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
        let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence": placed, "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true}),
        );
        run(&mut s, "component.move_features", json!({"features": ["Profile", "Turn"], "component": part}));
        let after = bounds(&s);
        assert!(before.iter().zip(after).all(|(a, b)| (a - b).abs() < 1e-4), "{command}: {before:?} -> {after:?}");
    }
}

/// A sketch on a face of a body moved with it does not stay where it was in the world, so the
/// move would shift the ring it makes: it is refused, and the ring stays as it is.
#[test]
fn move_features_refuses_to_shift_a_revolve_on_a_moved_face() {
    for axis in [json!("Y"), json!({"origin": [0, 0, 0], "dir": [0, 1, 0]})] {
        for angle in ["0 deg", "90 deg"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "name": "Base", "body_name": "Plate"}));
            run(&mut s, "sketch.create", json!({"plane": {"face": [15, 5, 0]}, "name": "Profile"}));
            run(&mut s, "sketch.circle.center", json!({"center": [15, 5], "radius": 1}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = json!({"sketch": "Profile", "operation": "new", "name": "Turn"});
            params["axis"] = axis.clone();
            let turn = run(&mut s, "solid.revolve", params)["feature"].as_u64().unwrap();
            let bounds = |s: &Session| {
                let state = s.world_state().unwrap();
                let b = state.bodies.iter().find(|b| b.feature == turn).unwrap().body.exact_bounds().unwrap();
                [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
            };
            let before = bounds(&s);
            let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
            let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
            let mut place = json!({"occurrence": placed, "translate": [100, 0, 0], "axis": [0, 0, 1], "capture": true, "move_grounded": true});
            place["angle"] = json!(angle);
            run(&mut s, "occurrence.move", place);
            let moves = json!({"features": ["Base", "Profile", "Turn"], "component": part});
            let error = s.execute("component.move_features", &moves).unwrap_err().to_string();
            assert!(error.contains("moving would shift the body"), "{axis} at {angle}: {error}");
            assert_eq!(before, bounds(&s), "{axis} at {angle}: the ring stays");
        }
    }
}

/// Every body in the world, by name: its component, volume and exact world bounds (rounded to µm).
fn world_bodies(s: &Session) -> std::collections::BTreeMap<String, (u64, i64, [i64; 6])> {
    let um = |v: f64| (v * 1000.0).round() as i64;
    s.world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let bb = b.body.exact_bounds().unwrap();
            let volume = b.measure().unwrap().volume;
            (b.name.clone(), (b.component, um(volume), [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z].map(um)))
        })
        .collect()
}

/// A body pattern made in another component copies `Bar` from the root placement. Moving the
/// box that makes `Bar` into `Dest` (alone or with the pattern) keeps the pattern copying it
/// where `Dest` shows it: the move goes through and every body stays where it was in the world,
/// the copies joining `Dest` with their source (#33878).
#[test]
fn move_features_carries_a_body_patterns_placement_of_a_moved_body() {
    let cases = [["Box1"].as_slice(), &["Box1", "RectangularPattern1"]].into_iter().flat_map(|moves| [(moves, false), (moves, true)]);
    for (moves, turned) in cases {
        let what = format!("moving {moves:?}, Dest turned {turned}");
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar"}));
        run(&mut s, "component.create", json!({"name": "Other", "activate": true}));
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Bar"], "count1": 2, "spacing1": 30, "dir1": [0, 0, 1]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let dest = run(&mut s, "component.create", json!({"name": "Dest", "activate": false}));
        if turned {
            let mut turn = json!({"translate": [7, -3, 11], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true});
            turn["occurrence"] = dest["occurrence"].clone();
            run(&mut s, "occurrence.move", turn);
        }
        let dest = dest["component"].as_u64().unwrap();
        let before = world_bodies(&s);
        assert_eq!(before.len(), 2, "{what}: {before:?}");
        let r = s.execute("browser.reparent", &json!({"features": moves, "component": dest}));
        assert!(r.is_ok(), "{what}: {r:?}");
        let after = world_bodies(&s);
        assert_eq!(after.len(), 2, "{what}: {after:?}");
        for (name, (component, volume, bounds)) in &after {
            let (_, v0, b0) = &before[name];
            assert_eq!((volume, bounds), (v0, b0), "{what}: {name} kept its volume and place in the world");
            assert_eq!(*component, dest, "{what}: {name} is in Dest");
        }
        assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())), "{what}");
        let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
        reopened.refresh();
        assert_eq!(world_bodies(&reopened), after, "{what}: reopened");
    }
}

/// A copy left out of a body pattern names its body by the placement it was picked at. Moving the
/// box that makes `Bar` into `Dest` carries that placement over, so the excluded copy stays out:
/// the same bodies, where they were, also after reopening (#33878).
#[test]
fn move_features_keeps_a_body_patterns_excluded_copy_of_a_moved_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar", "name": "Box1"}));
    run(&mut s, "component.create", json!({"name": "Other", "activate": true}));
    let params = json!({"bodies": ["Bar"], "count1": 3, "spacing1": 30, "dir1": [1, 0, 0], "skip_members": [[2, 0, 0]]});
    run(&mut s, "solid.pattern.rectangular", params);
    run(&mut s, "component.activate", json!({"component": 0}));
    let dest = run(&mut s, "component.create", json!({"name": "Dest", "activate": false}))["component"].as_u64().unwrap();
    let before = world_bodies(&s);
    let xs: Vec<i64> = before.values().map(|(_, _, b)| b[0]).collect();
    assert_eq!(xs.len(), 2, "Bar and its third copy: {before:?}");
    assert!(!xs.contains(&30_000), "the second copy is left out: {before:?}");
    run(&mut s, "component.move_features", json!({"features": ["Box1"], "component": dest}));
    let strip = |m: std::collections::BTreeMap<String, (u64, i64, [i64; 6])>| m.into_values().map(|(_, v, b)| (v, b)).collect::<Vec<_>>();
    let after = world_bodies(&s);
    assert_eq!(strip(after.clone()), strip(before.clone()), "the excluded copy stays out: {after:?}");
    assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())));
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert_eq!(world_bodies(&reopened), after, "reopened");
}

/// `Source` has one occurrence of its own, but sits in `Parent`, which is placed twice: the world
/// shows `Source` twice, so there is no single frame to keep its geometry in. A root pattern or
/// mirror that picked `Bar` through the second `Parent` would otherwise be repointed at the first
/// placement and its copy would jump; moving into a component shown twice would add a body. The
/// move is refused and nothing changes.
#[test]
fn move_features_refuses_a_component_shown_twice_through_its_parent() {
    for (copier, into_source) in [("pattern", false), ("mirror", false), ("none", true)] {
        let what = format!("{copier}, into Source {into_source}");
        let mut s = Session::default();
        let parent = run(&mut s, "component.create", json!({"name": "Parent", "parent": 0, "activate": false}));
        let (parent, parent_occ) = (parent["component"].as_u64().unwrap(), parent["occurrence"].as_u64().unwrap());
        let source = run(&mut s, "component.create", json!({"name": "Source", "parent": parent, "activate": true}));
        let (source, source_occ) = (source["component"].as_u64().unwrap(), source["occurrence"].as_u64().unwrap());
        if !into_source {
            run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar", "name": "Box1"}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": parent_occ, "translate": [100, 0, 0]}));
        let second = second["occurrence"].as_u64().or_else(|| second["occurrences"][0].as_u64()).unwrap();
        let picked = vec![second, source_occ];
        match copier {
            "pattern" => {
                let st = s.model.state();
                let name = s.doc.body_frames(&st).into_iter().find(|(_, _, path, _)| *path == picked).unwrap().0;
                run(&mut s, "solid.pattern.rectangular", json!({"bodies": [name], "count1": 2, "spacing1": 30, "dir1": [1, 0, 0]}));
            }
            "mirror" => {
                run(&mut s, "solid.mirror", json!({"bodies": ["Bar"], "placements": [picked], "plane": "YZ"}));
            }
            _ => {
                run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar", "name": "Box1"}));
            }
        }
        let before = world_bodies(&s);
        let (doc, steps) = (s.doc.to_json(), s.undo.len());
        let target = if into_source { source } else { 0 };
        let r = s.execute("component.move_features", &json!({"features": ["Box1"], "component": target}));
        let after = world_bodies(&s);
        let e = r.unwrap_err().to_string();
        assert!(e.contains("more than once"), "{what}: {e}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (doc, steps), "{what}: nothing changed");
        assert_eq!(after, before, "{what}");
    }
}

/// `Parent` holds `A`, with `Bar`, and `B`, and is placed twice. Inside `Parent` both parts are
/// placed once, so they share one frame: moving the box into `B` goes through, as in 0.69.0.
/// `copier` is a root pattern or mirror that picked `Bar` through the second `Parent` (or none):
/// it follows `Bar` to that `Parent`'s `B`. Every body keeps its volume and place in the world,
/// also after reopening (#33878).
#[test]
fn move_features_between_two_parts_of_a_subassembly_placed_twice() {
    for copier in ["none", "pattern", "mirror"] {
        let mut s = Session::default();
        let parent = run(&mut s, "component.create", json!({"name": "Parent", "parent": 0, "activate": false}));
        let (parent, parent_occ) = (parent["component"].as_u64().unwrap(), parent["occurrence"].as_u64().unwrap());
        let a_occ = run(&mut s, "component.create", json!({"name": "A", "parent": parent, "activate": true}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar", "name": "Box1"}));
        let b = run(&mut s, "component.create", json!({"name": "B", "parent": parent, "activate": false}));
        let (b, b_occ) = (b["component"].as_u64().unwrap(), b["occurrence"].as_u64().unwrap());
        run(&mut s, "component.activate", json!({"component": 0}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": parent_occ, "translate": [100, 0, 0]}));
        let second = second["occurrence"].as_u64().or_else(|| second["occurrences"][0].as_u64()).unwrap();
        match copier {
            "pattern" => {
                let st = s.model.state();
                let name = s.doc.body_frames(&st).into_iter().find(|(_, _, path, _)| *path == [second, a_occ]).unwrap().0;
                run(&mut s, "solid.pattern.rectangular", json!({"bodies": [name], "count1": 2, "spacing1": 30, "dir1": [0, 1, 0]}));
            }
            "mirror" => {
                run(&mut s, "solid.mirror", json!({"bodies": ["Bar"], "placements": [[second, a_occ]], "plane": "YZ"}));
            }
            _ => {}
        }
        let shape = |m: &std::collections::BTreeMap<String, (u64, i64, [i64; 6])>| {
            let mut v: Vec<(i64, [i64; 6])> = m.values().map(|(_, v, b)| (*v, *b)).collect();
            v.sort();
            v
        };
        let before = world_bodies(&s);
        let bars: Vec<(i64, [i64; 6])> = [0, 100_000].map(|x| (1_000_000, [x, 0, 0, x + 20_000, 10_000, 5_000])).into();
        assert!(bars.iter().all(|bar| shape(&before).contains(bar)), "{copier}: both Bars, 1000 mm³ each: {before:?}");
        assert_eq!(before.len(), if copier == "none" { 2 } else { 3 }, "{copier}: {before:?}");
        let r = s.execute("component.move_features", &json!({"features": ["Box1"], "component": b}));
        assert!(r.is_ok(), "{copier}: {r:?}");
        let after = world_bodies(&s);
        assert_eq!(shape(&after), shape(&before), "{copier}: every body kept its volume and place in the world: {after:?}");
        assert_eq!(after.get("Bar").map(|(c, _, _)| *c), Some(b), "{copier}: Bar belongs to B: {after:?}");
        assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())), "{copier}");
        let picked: Vec<Vec<u64>> = s
            .doc
            .features
            .iter()
            .filter_map(|f| match &f.kind {
                FeatureKind::Pattern { placements, .. } | FeatureKind::Mirror { placements, .. } => Some(placements.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        let expected: Vec<Vec<u64>> = if copier == "none" { vec![] } else { vec![vec![second, b_occ]] };
        assert_eq!(picked, expected, "{copier}: picked through the second Parent's B");
        let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
        reopened.refresh();
        assert_eq!(world_bodies(&reopened), after, "{copier}: reopened");
    }
}

/// Moved without its body, or with the body moved from under it, a feature would break: the move
/// is refused and nothing changes.
#[test]
fn move_features_refuses_a_move_that_would_break_a_feature() {
    for moves in [["S2", "Cut1"], ["S1", "Extrude1"]] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 10, "body_name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S2"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S2", "distance": 4, "operation": "cut", "name": "Cut1"}));
        let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        let e = s.execute("component.move_features", &json!({"features": moves, "component": part})).unwrap_err().to_string();
        assert!(e.contains("moving would"), "{moves:?}: {e}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (before, steps), "{moves:?}");
    }
}

#[test]
fn move_features_refusals_change_nothing() {
    let (mut s, part) = block_and_part();
    let refused = |s: &mut Session, params: Value, why: &str| {
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        let e = s.execute("component.move_features", &params).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (before, steps));
    };
    refused(&mut s, json!({"features": ["S"], "component": 0}), "already in that component");
    refused(&mut s, json!({"features": ["Nope"], "component": part}), "no feature");
    refused(&mut s, json!({"features": [], "component": part}), "1…1000");
    refused(&mut s, json!({"features": ["S"], "component": "Nowhere"}), "no component");
    // A component placed twice.
    run(&mut s, "occurrence.copy", json!({"component": part}));
    refused(&mut s, json!({"features": ["S", "Extrude1"], "component": part}), "more than once");
    // Rolled back.
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    refused(&mut s, json!({"features": ["S"], "component": part}), "rollback");
}

#[test]
fn move_features_refuses_a_boolean_whose_inputs_would_be_split() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A", "name": "BoxA"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 10, "corner": [10, 0, 0], "operation": "new_body", "body_name": "B", "name": "BoxB"}),
    );
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join", "name": "Joined"}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    let before = s.doc.to_json();
    let e = s.execute("component.move_features", &json!({"features": ["BoxA"], "component": part})).unwrap_err().to_string();
    assert!(e.contains("split between components"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A 20 x 10 x 5 mm box `Bar` made by Box1, copied by feature P (`command` with `params`), then the
/// empty component Dest turned a quarter turn about Z. P is made while the design has no placements,
/// so it saves none for the bodies it copies. Returns Dest.
fn copied_bar_and_turned_component(s: &mut Session, command: &str, params: &Value) -> u64 {
    run(s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar", "name": "Box1"}));
    s.execute(command, params).unwrap();
    let dest = run(s, "component.create", json!({"name": "Dest", "activate": false}));
    let turn = json!({"occurrence": dest["occurrence"], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true});
    run(s, "occurrence.move", turn);
    dest["component"].as_u64().unwrap()
}

/// Body `name` spans `min` to `max` in the world.
fn assert_spans(s: &Session, name: &str, min: [f64; 3], max: [f64; 3], what: &str) {
    let state = s.world_state().unwrap();
    let b = state.body(name).unwrap_or_else(|| panic!("{what}: no body {name}")).body.exact_bounds().unwrap();
    let [min, max] = [min, max].map(|[x, y, z]| Vec3::new(x, y, z));
    assert!(b.min.dist(min) < 1e-9 && b.max.dist(max) < 1e-9, "{what}: {name} is at {b:?}, expected {min:?} to {max:?}");
}

/// A mirror of a body keeps its copy in place when only the body's feature, or only the mirror,
/// moves into a turned component (#37336). The copy was mirrored from the body's coordinates in
/// its own component, and landed at x -10 to 0, y -20 to 0.
#[test]
fn move_features_keeps_a_mirrored_body_in_place_when_the_mirror_and_its_body_part() {
    for moves in [json!(["Box1"]), json!(["P"]), json!(["Box1", "P"])] {
        let mut s = Session::default();
        let copies = json!({"bodies": ["Bar"], "plane": "YZ", "name": "P"});
        let dest = copied_bar_and_turned_component(&mut s, "solid.mirror", &copies);
        let check = |s: &Session, what: &str| {
            assert_spans(s, "Bar", [0.0, 0.0, 0.0], [20.0, 10.0, 5.0], what);
            assert_spans(s, "Bar (2)", [-20.0, 0.0, 0.0], [0.0, 10.0, 5.0], what);
        };
        check(&s, "before the move");
        run(&mut s, "component.move_features", json!({"features": moves, "component": dest}));
        check(&s, &format!("{moves} moved"));
        run(&mut s, "edit.undo", json!({}));
        check(&s, &format!("{moves} undone"));
        run(&mut s, "edit.redo", json!({}));
        let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
        reopened.refresh();
        check(&reopened, &format!("{moves} reopened"));
    }
}

/// A mirror that joins its copy to the body keeps the joined body in place too (#37336): x -20 to 20.
#[test]
fn move_features_keeps_a_mirror_joined_to_its_body_in_place() {
    let mut s = Session::default();
    let copies = json!({"bodies": ["Bar"], "plane": "YZ", "combine": true, "name": "P"});
    let dest = copied_bar_and_turned_component(&mut s, "solid.mirror", &copies);
    assert_spans(&s, "Bar", [-20.0, 0.0, 0.0], [20.0, 10.0, 5.0], "before the move");
    run(&mut s, "component.move_features", json!({"features": ["Box1"], "component": dest}));
    assert_spans(&s, "Bar", [-20.0, 0.0, 0.0], [20.0, 10.0, 5.0], "after the move");
}

/// A mirror or pattern of a feature keeps its copies in place when only the feature, or only the
/// copier, moves into a turned component (#42997), and when both do. The copies used to be made as
/// if the feature's component stood unturned at the origin, and the move was refused (#37336).
#[test]
fn move_features_keeps_the_copies_of_a_moved_feature_in_place() {
    let mirror = json!({"features": ["Box1"], "plane": {"origin": [-5, 0, 0], "normal": [1, 0, 0]}, "name": "P"});
    let pattern = json!({"features": ["Box1"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30, "name": "P"});
    let cases = [
        ("solid.mirror", mirror, [-30.0, 0.0, 0.0], [-10.0, 10.0, 5.0]),
        ("solid.pattern.rectangular", pattern, [0.0, 30.0, 0.0], [20.0, 40.0, 5.0]),
    ];
    for (command, params, min, max) in cases {
        for moves in [json!(["Box1"]), json!(["P"]), json!(["Box1", "P"])] {
            let mut s = Session::default();
            let dest = copied_bar_and_turned_component(&mut s, command, &params);
            let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Bar").unwrap();
            let what = format!("{command}, {moves}");
            assert_spans(&s, &copy, min, max, &what);
            run(&mut s, "component.move_features", json!({"features": moves, "component": dest}));
            assert_spans(&s, "Bar", [0.0, 0.0, 0.0], [20.0, 10.0, 5.0], &what);
            assert_spans(&s, &copy, min, max, &what);
        }
    }
}

/// `Bar` of the part Arm, turned a quarter turn, and `Foot` of the design itself, copied together
/// as features (#42997): the copy of the bar is turned as the bar is, and follows the part.
#[test]
fn copies_of_features_of_two_parts_keep_each_parts_placement() {
    let pattern = json!({"features": ["Box1", "Box2"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60, "name": "P"});
    let swapped = json!({"features": ["Box2", "Box1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60, "name": "P"});
    let mirror = json!({"features": ["Box1", "Box2"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}, "name": "P"});
    // The copy's x span; after the part moves by 7 mm along X and 40 along Y; the foot's copy.
    let cases = [
        ("solid.pattern.rectangular", pattern, [50.0, 60.0], [57.0, 67.0], [60.0, 68.0]),
        ("solid.pattern.rectangular", swapped, [50.0, 60.0], [57.0, 67.0], [60.0, 68.0]),
        ("solid.mirror", mirror, [100.0, 110.0], [93.0, 103.0], [92.0, 100.0]),
    ];
    for (command, params, x, moved_x, foot) in cases {
        let mut s = Session::default();
        let arm = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 5, "body_name": "Bar"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Arm:1", "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
        run(&mut s, "solid.box", json!({"corner": [0, -20, 0], "length": 8, "width": 8, "height": 4, "body_name": "Foot"}));
        s.execute(command, &params).unwrap();
        let maker = s.doc.features.iter().find(|f| f.name == "P").unwrap().id;
        let copies = |s: &Session| {
            let mut spans: Vec<[f64; 5]> = Vec::new();
            for b in s.world_state().unwrap().bodies.iter().filter(|b| b.feature == maker) {
                let at = b.body.exact_bounds().unwrap();
                spans.push([at.min.x, at.max.x, at.min.y, at.max.y, at.max.z].map(|v| (v * 1e6).round() / 1e6));
            }
            spans.sort_by(|a, b| b[3].total_cmp(&a[3]));
            spans
        };
        let foot = [foot[0], foot[1], -20.0, -12.0, 4.0];
        assert_eq!(copies(&s), [[x[0], x[1], 0.0, 30.0, 5.0], foot], "{command}");
        run(&mut s, "occurrence.move", json!({"occurrence": arm["occurrence"], "translate": [7, 40, 0]}));
        let bar = [moved_x[0], moved_x[1], 40.0, 70.0, 5.0];
        assert_eq!(copies(&s), [bar, foot], "{command}: the part moved");
        let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
        reopened.refresh();
        assert_eq!(copies(&reopened), [bar, foot], "{command}: reopened");
    }
}

/// Volume and bounds of every body of the world, sorted.
fn places(s: &Session) -> Vec<(i64, [i64; 6])> {
    let mut v: Vec<_> = world_bodies(s).into_values().map(|(_, volume, bounds)| (volume, bounds)).collect();
    v.sort();
    v
}

/// `Parent` holds `A`, with `Bar` and its mirrored copy, and `B`, turned, and is placed twice, so the
/// world shows the copy twice. Parted from its body the mirror can make its copy for one placement
/// only: the move is refused rather than losing the other copy (#37336). Together they move. With
/// the first `Parent` suppressed the refusal is the same.
#[test]
fn move_features_refuses_to_lose_the_second_showing_of_a_mirrored_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar", "name": "Box1"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Bar"], "plane": "YZ", "name": "P"}));
    let parent = run(&mut s, "component.create", json!({"name": "Parent", "parent": 0, "activate": false}));
    let id = |v: &Value| v["component"].as_u64().unwrap();
    let a = id(&run(&mut s, "component.create", json!({"name": "A", "parent": id(&parent), "activate": false})));
    let b = run(&mut s, "component.create", json!({"name": "B", "parent": id(&parent), "activate": false}));
    let turn = json!({"occurrence": b["occurrence"], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true});
    run(&mut s, "occurrence.move", turn);
    let b = id(&b);
    run(&mut s, "component.move_features", json!({"features": ["Box1", "P"], "component": a}));
    run(&mut s, "occurrence.copy", json!({"occurrence": parent["occurrence"], "translate": [100, 0, 0]}));
    let before = places(&s);
    let bar = |x: i64| (1_000_000, [x, 0, 0, x + 20_000, 10_000, 5_000]);
    assert_eq!(before, [bar(-20_000), bar(0), bar(80_000), bar(100_000)], "each Bar and its copy");
    let refuses = |s: &mut Session, what: &str| {
        let doc = s.doc.to_json();
        for moved in ["Box1", "P"] {
            let e = s.execute("component.move_features", &json!({"features": [moved], "component": b})).unwrap_err().to_string();
            assert!(e.contains("moving would shift the body Bar (2), which P makes"), "{what}, {moved}: {e}");
            assert_eq!(s.doc.to_json(), doc, "{what}, {moved}: nothing changed");
        }
    };
    refuses(&mut s, "both shown");
    suppress_placement(&mut s, &parent["occurrence"]);
    assert_eq!(places(&s), [bar(80_000), bar(100_000)], "the second Parent alone");
    refuses(&mut s, "first suppressed");
    run(&mut s, "component.move_features", json!({"features": ["Box1", "P"], "component": b}));
    assert_eq!(places(&s), [bar(80_000), bar(100_000)], "moved together");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "config.activate", json!({"row": "Default"}));
    run(&mut s, "component.move_features", json!({"features": ["Box1", "P"], "component": b}));
    assert_eq!(places(&s), before, "moved together, both shown");
}

/// `Parent` holds `A`, with `Bar`, and `B`, turned, and is placed twice. A root mirror joins its copy
/// to the `Bar` of the second `Parent`: moving the box into `B` keeps the joined body in place in
/// both (#37336).
#[test]
fn move_features_keeps_a_mirror_joined_at_a_second_placement_in_place() {
    let mut s = Session::default();
    let parent = run(&mut s, "component.create", json!({"name": "Parent", "parent": 0, "activate": false}));
    let a = run(&mut s, "component.create", json!({"name": "A", "parent": parent["component"], "activate": true}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar", "name": "Box1"}));
    let b = run(&mut s, "component.create", json!({"name": "B", "parent": parent["component"], "activate": false}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let turn = json!({"occurrence": b["occurrence"], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true});
    run(&mut s, "occurrence.move", turn);
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": parent["occurrence"], "translate": [100, 0, 0]}));
    let second = second["occurrence"].as_u64().or_else(|| second["occurrences"][0].as_u64()).unwrap();
    let plane = json!({"origin": [100, 0, 0], "normal": [1, 0, 0]});
    let picked = json!([[second, a["occurrence"]]]);
    run(&mut s, "solid.mirror", json!({"bodies": ["Bar"], "placements": picked, "plane": plane, "combine": true, "name": "P"}));
    let joined = |x: i64| (2_000_000, [x - 20_000, 0, 0, x + 20_000, 10_000, 5_000]);
    assert_eq!(places(&s), [joined(0), joined(100_000)], "before the move");
    run(&mut s, "component.move_features", json!({"features": ["Box1"], "component": b["component"]}));
    assert_eq!(places(&s), [joined(0), joined(100_000)], "after the move");
}

/// Suppresses `occurrence` in a new configuration, and switches to it.
fn suppress_placement(s: &mut Session, occurrence: &Value) {
    let key = format!("suppress_occurrence:{occurrence}");
    run(s, "config.configure", json!({"occurrences": [occurrence]}));
    run(s, "config.row", json!({"name": "Without", "values": {key: true}}));
    run(s, "config.activate", json!({"row": "Without"}));
}

/// Moved into a component whose only placement is suppressed, `Bar` would leave the world: the move
/// is refused, says so, and changes nothing.
#[test]
fn move_features_refuses_a_component_that_is_not_shown() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Bar", "name": "Box1"}));
    let dest = run(&mut s, "component.create", json!({"name": "Dest", "activate": false}));
    suppress_placement(&mut s, &dest["occurrence"]);
    let (doc, before) = (s.doc.to_json(), places(&s));
    assert_eq!(before.len(), 1);
    let params = json!({"features": ["Box1"], "component": dest["component"]});
    let e = s.execute("component.move_features", &params).unwrap_err().to_string();
    assert!(e.contains("every placement of the target component is suppressed"), "{e}");
    assert_eq!((s.doc.to_json(), places(&s)), (doc, before), "nothing changed");
}

/// A rectangular pattern of a body keeps its copies in place when only the body's feature moves.
#[test]
fn move_features_keeps_a_patterned_body_in_place() {
    let mut s = Session::default();
    let copies = json!({"bodies": ["Bar"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30, "name": "P"});
    let dest = copied_bar_and_turned_component(&mut s, "solid.pattern.rectangular", &copies);
    run(&mut s, "component.move_features", json!({"features": ["Box1"], "component": dest}));
    assert_spans(&s, "Bar", [0.0, 0.0, 0.0], [20.0, 10.0, 5.0], "body");
    assert_spans(&s, "Bar (2)", [0.0, 30.0, 0.0], [20.0, 40.0, 5.0], "copy");
}

/// A split pasted at an offset without its body cuts the original body again, that far along. By
/// hand: the 20 x 20 x 10 block cut at X=7 keeps its name on the far side; the paste 5 further cuts
/// that piece at X=12. The three pieces hold 7, 5 and 8 x 20 x 10 = 1400, 1000 and 1600.
#[test]
fn a_split_pasted_at_an_offset_without_its_body_cuts_there() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(
        &mut s,
        "solid.split_body",
        json!({"body": "Block", "plane": {"origin": [7, 0, 0], "normal": [1, 0, 0]}, "keep_name_at": [14, 2, 2], "name": "Cut"}),
    );
    run(&mut s, "timeline.copy", json!({"features": ["Cut"]}));
    run(&mut s, "timeline.paste", json!({"translate": [5, 0, 0]}));
    let mut volumes: Vec<f64> = s.world_state().unwrap().bodies.iter().map(|b| b.measure().unwrap().volume).collect();
    volumes.sort_by(f64::total_cmp);
    assert_eq!(volumes.len(), 3, "{volumes:?}");
    assert!(volumes.iter().zip([1000.0, 1400.0, 1600.0]).all(|(v, want)| (v - want).abs() < 1e-6), "{volumes:?}");
}

/// Body edits keep their numbers in the body's frame; a pattern keeps its directions in its
/// own frame and converts them when copying the body. Separating either feature from its body
/// must preserve the world result, including when the two frames turn about different axes.
#[test]
fn move_features_keeps_body_edit_vectors_and_pattern_directions_in_their_frames() {
    let slope = 5.0_f64.to_radians().det_tan();
    let plain = ([0.0, 0.0, 0.0], [20.0, 20.0, 10.0], 4000.0);
    // The block is 20 × 20 × 10. Raising its top by 2 gives volume 4800. Rotating
    // the top about Y through (0, 0, 10) gives z = 10 - x tan(5°), so its volume is
    // 20 ∫[0,20] (10 - x tan(5°)) dx = 4000 - 4000 tan(5°).
    // Drafting the X side about Z=5 gives x = 20 ± (z-5)tan(5°): volume 4000,
    // with maximum X = 20 + 5tan(5°). Splitting at X=7 gives volumes 1400 and 2600.
    // A 2 × 2 pattern places the original block at X=0,30 and Y=0,40.
    let raised = ([0.0, 0.0, 0.0], [20.0, 20.0, 12.0], 4800.0);
    let cases = [
        ("Move Face", "solid.transform_face", json!({"body": "Block", "face": [10, 10, 10], "translate": [0, 0, 2]}), vec![raised]),
        (
            "Transform Face",
            "solid.transform_face",
            json!({"body": "Block", "face": [10, 10, 10], "axis": [0, 1, 0], "origin": [0, 0, 10], "angle": "5 deg"}),
            vec![(plain.0, plain.1, 4000.0 - 4000.0 * slope)],
        ),
        ("Offset Face", "solid.offset_face", json!({"body": "Block", "faces": [[10, 10, 10]], "distance": 2}), vec![raised]),
        ("Offset Face without a saved body", "solid.offset_face", json!({"faces": [[10, 10, 10]], "distance": 2}), vec![raised]),
        (
            "Draft",
            "solid.draft",
            json!({"body": "Block", "faces": [[20, 10, 5]], "neutral": {"origin": [0, 0, 5], "normal": [0, 0, 1]}, "pull": [0, 0, 1], "angle": "5 deg"}),
            vec![(plain.0, [20.0 + 5.0 * slope, 20.0, 10.0], plain.2)],
        ),
        (
            "Draft without a saved body",
            "solid.draft",
            json!({"faces": [[20, 10, 5]], "neutral": {"origin": [0, 0, 5], "normal": [0, 0, 1]}, "pull": [0, 0, 1], "angle": "5 deg"}),
            vec![(plain.0, [20.0 + 5.0 * slope, 20.0, 10.0], plain.2)],
        ),
        (
            "Split",
            "solid.split_body",
            json!({"body": "Block", "plane": {"origin": [7, 0, 0], "normal": [1, 0, 0]}, "keep_name_at": [2, 2, 2]}),
            vec![(plain.0, [7.0, 20.0, 10.0], 1400.0), ([7.0, 0.0, 0.0], plain.1, 2600.0)],
        ),
        (
            "Pattern",
            "solid.pattern.rectangular",
            json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30, "dir2": [0, 1, 0], "count2": 2, "spacing2": 40}),
            vec![
                plain,
                ([0.0, 40.0, 0.0], [20.0, 60.0, 10.0], 4000.0),
                ([30.0, 0.0, 0.0], [50.0, 20.0, 10.0], 4000.0),
                ([30.0, 40.0, 0.0], [50.0, 60.0, 10.0], 4000.0),
            ],
        ),
    ];
    for (label, command, params, expected) in cases {
        for (axis, angle) in [([0, 0, 1], 90), ([0, 0, 1], -90), ([1, 0, 0], 90)] {
            for moving in [vec!["Base"], vec!["Change"], vec!["Base", "Change"]] {
                let what = format!("{label}, moving {moving:?}, {angle} degrees about {axis:?}");
                let mut s = Session::default();
                run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block", "name": "Base"}));
                run(&mut s, "solid.box", json!({"corner": [100, 100, 100], "length": 3, "width": 4, "height": 5, "body_name": "Still"}));
                let mut edit = params.clone();
                edit["name"] = json!("Change");
                run(&mut s, command, edit);
                if label.contains("without a saved body") {
                    // The pick lies on one of two bodies, so the command saves which. Older designs don't.
                    let mut old = (*s.doc).clone();
                    let id = old.find_feature("Change").unwrap().id;
                    if let FeatureKind::Draft { body, .. } | FeatureKind::OffsetFace { body, .. } = &mut old.feature_mut(id).unwrap().kind {
                        *body = None;
                    }
                    s = Session::new(old);
                    s.refresh();
                }
                let check = |s: &Session| {
                    let state = s.world_state().unwrap();
                    let bodies: Vec<_> = state.bodies.iter().filter(|body| body.name != "Still").collect();
                    assert_eq!(bodies.len(), expected.len(), "{what}");
                    for &(min, max, volume) in &expected {
                        // Equal theoretical X coordinates can differ by rounding after a turn;
                        // match the analytic boxes instead of imposing an order on that noise.
                        let body = bodies
                            .iter()
                            .find(|body| {
                                let bounds = body.body.exact_bounds().unwrap();
                                bounds.min.dist(Vec3::from(min)) < 1e-6 && bounds.max.dist(Vec3::from(max)) < 1e-6
                            })
                            .unwrap_or_else(|| panic!("{what}: no body spans {min:?} to {max:?}"));
                        let measured = body.measure().unwrap().volume;
                        assert!((measured - volume).abs() < 1e-5, "{what}: volume {measured}, expected {volume}");
                    }
                    assert_fills(s, "Still", [100.0, 100.0, 100.0], [103.0, 104.0, 105.0], 0.0, &what);
                    if label.contains("without a saved body") {
                        let kind = &s.doc.find_feature("Change").unwrap().kind;
                        assert!(matches!(kind, FeatureKind::Draft { body: None, .. } | FeatureKind::OffsetFace { body: None, .. }), "{what}");
                    }
                    assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())), "{what}");
                };
                check(&s);
                let part = turned_part(&mut s, axis, angle);
                let moved = s.execute("component.move_features", &json!({"features": moving, "component": part}));
                assert!(moved.is_ok(), "{what}: {moved:?}");
                check(&s);
                let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                reopened.refresh();
                check(&reopened);
            }
        }
    }
}

/// Each kind moves by its own step, all or nothing, as one undo step: a block's features without
/// the cut that works on it break, so the first call changes nothing; with it, the second moves
/// the placement, the features and the body that is not made by them, and skips the block they carry.
#[test]
fn reparent_items_moves_each_kind_all_or_nothing() {
    let (mut s, part) = block_and_part();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S2"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S2", "distance": 4, "operation": "cut", "name": "Cut1"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "operation": "new_body", "body_name": "Plate", "name": "PlateBox"}),
    );
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "activate": false}));
    let sub_occurrence = sub["occurrence"].as_u64().unwrap();
    let (before, steps, corners) = (s.doc.to_json(), s.undo.len(), world_corners(&s));
    let moves = |features: Value| json!({"occurrences": [sub_occurrence], "features": features, "bodies": ["Block", "Plate"], "component": part});
    // Cut1 would be left without its body: nothing moves, the placement included.
    let e = s.execute("browser.reparent", &moves(json!(["S", "Extrude1"]))).unwrap_err().to_string();
    assert!(e.contains("moving would"), "{e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), (before, steps));
    let r = run(&mut s, "browser.reparent", moves(json!(["S", "Extrude1", "S2", "Cut1"])));
    assert_eq!(r["occurrences"], json!([sub_occurrence]), "{r}");
    assert_eq!(r["features"], json!(["S", "Extrude1", "S2", "Cut1"]), "{r}");
    assert_eq!(r["bodies"], json!(["Plate"]), "Block went with its features: {r}");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == sub_occurrence).map(|o| o.parent), Some(part));
    assert_eq!(world_corners(&s), corners, "everything is where it was in the world");
}

#[test]
fn reparent_items_leaves_the_contents_of_a_moved_component_alone() {
    let (mut s, part) = block_and_part();
    let dest = run(&mut s, "component.create", json!({"name": "Dest", "activate": false}))["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    // A feature inside Part is named as well as Part: it travels with Part, not on its own.
    run(&mut s, "component.activate", json!({"component": part}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Inner", "name": "InnerBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(&mut s, "browser.reparent", json!({"occurrences": [occurrence], "features": ["InnerBox"], "bodies": ["Inner"], "component": dest}));
    assert_eq!(r["features"], json!([]), "{r}");
    assert_eq!(r["bodies"], json!([]), "{r}");
    assert_eq!(s.doc.find_feature("InnerBox").map(|f| f.component), Some(part));
}

#[test]
fn reparent_items_refusals_change_nothing() {
    let (mut s, part) = block_and_part();
    let refused = |s: &mut Session, params: Value, why: &str| {
        let (before, steps) = (s.doc.to_json(), s.undo.len());
        let e = s.execute("browser.reparent", &params).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (before, steps));
    };
    refused(&mut s, json!({"component": part}), "give `occurrences`");
    refused(&mut s, json!({"features": ["S"], "component": 0}), "already in that component");
    refused(&mut s, json!({"bodies": ["Nope"], "component": part}), "no body");
    refused(&mut s, json!({"occurrences": [9999], "component": part}), "no occurrence");
    refused(&mut s, json!({"occurrences": ["x"], "component": part}), "occurrence ids");
    let many: Vec<u64> = (0..1001).collect();
    refused(&mut s, json!({"occurrences": many, "component": part}), "at most 1000");
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    refused(&mut s, json!({"features": ["S"], "component": part}), "rollback");
}

/// Placements hidden inside a moved component are still hidden under their new path.
#[test]
fn reparent_items_keeps_hidden_placements_hidden() {
    let (mut s, part) = block_and_part();
    let made = run(&mut s, "component.create", json!({"name": "Dest", "activate": false}));
    let (dest, dest_occurrence) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let outer = run(&mut s, "component.create", json!({"name": "Outer", "activate": false}));
    let (outer_component, outer_occurrence) = (outer["component"].as_u64().unwrap(), outer["occurrence"].as_u64().unwrap());
    let inner =
        run(&mut s, "component.create", json!({"name": "Inner", "parent": outer_component, "activate": false}))["occurrence"].as_u64().unwrap();
    s.visibility.hidden_occurrences.push(vec![outer_occurrence, inner]);
    run(&mut s, "browser.reparent", json!({"occurrences": [outer_occurrence], "component": dest}));
    assert_eq!(s.visibility.hidden_occurrences, vec![vec![dest_occurrence, outer_occurrence, inner]]);
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == outer_occurrence).map(|o| o.parent), Some(dest));
    let _ = part;
}

/// Three loose sketches and an empty part, the sketch with id 2 and another one named "2".
/// Returns the session, the part, the sketch named "2" and the sketch numbered 2.
fn sketch_named_like_an_id() -> (Session, u64, u64, u64) {
    let mut s = Session::default();
    for name in ["A", "B", "C"] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sketches: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    assert!(sketches.contains(&2), "a sketch has id 2: {sketches:?}");
    let named = *sketches.iter().find(|id| **id != 2).unwrap();
    run(&mut s, "timeline.rename", json!({"feature": named, "name": "2"}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    (s, part, named, 2)
}

/// A feature named "2" is the one `"2"` names, not the feature whose id is 2, as in the
/// timeline commands (#9748); the number 2 still names the feature with that id.
#[test]
fn component_commands_take_a_name_that_looks_like_an_id_as_the_name() {
    let moved_by = |command: &str, key: Value| {
        let (mut s, part, named, numbered) = sketch_named_like_an_id();
        run(&mut s, command, json!({"features": [key], "component": part}));
        let component = |id: u64| s.doc.feature(id).map(|f| f.component);
        (component(named) == Some(part), component(numbered) == Some(part))
    };
    for command in ["component.move_features", "browser.reparent"] {
        assert_eq!(moved_by(command, json!("2")), (true, false), "{command}: the name \"2\"");
        assert_eq!(moved_by(command, json!(2)), (false, true), "{command}: the id 2");
    }
}

/// `component.move_sketches.to_parts` with `"2"` looks at the sketch named "2": it is on no
/// face, so it stays, and the reply names it.
#[test]
fn sketches_to_parts_takes_a_name_that_looks_like_an_id_as_the_name() {
    let (mut s, _, named, _) = sketch_named_like_an_id();
    let r = run(&mut s, "component.move_sketches.to_parts", json!({"sketches": ["2"]}));
    assert_eq!(r["moved"], 0, "{r}");
    let kept: Vec<u64> = r["kept"].as_array().unwrap().iter().filter_map(|k| k["sketch"].as_u64()).collect();
    assert_eq!(kept, [named], "{r}");
}

/// `component.move_sketches` with `"2"` moves the sketch named "2", and with the number 2 the
/// sketch with that id, as the other component commands (#9748).
#[test]
fn move_sketches_takes_a_name_that_looks_like_an_id_as_the_name() {
    for (key, moves_named) in [(json!("2"), true), (json!(2), false)] {
        let (mut s, part, named, numbered) = sketch_named_like_an_id();
        run(&mut s, "component.move_sketches", json!({"sketches": [key], "component": part}));
        let component = |id: u64| s.doc.feature(id).map(|f| f.component);
        assert_eq!((component(named) == Some(part), component(numbered) == Some(part)), (moves_named, !moves_named), "{key}");
    }
}

/// A 40 × 30 × 6 plate (a sketched rectangle, extruded) with a 4 mm through-bore at (9, 8), all made in the design. When `turn`
/// is given, a component turned about X by that many degrees exists, and `component.move_features`
/// moves the sketch, plate and bore into it. A rigid move keeps the world, so the volume stays
/// 40·30·6 − π·2²·6 = 7200 − 24π ≈ 7124.602 for every turn, and the bore stays at (9, 8).
fn moved_bored_plate(turn: Option<f64>, boxed: bool) -> (Session, u64) {
    let mut s = Session::default();
    if boxed {
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 6, "body_name": "Plate"}));
    } else {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 6, "body_name": "Plate"}));
    }
    run(&mut s, "solid.hole", json!({"position": [9, 8, 6], "direction": [0, 0, -1], "diameter": 4, "name": "Bore"}));
    let part = run(&mut s, "component.create", json!({"name": "Destination", "grounded": false}));
    let component = part["component"].as_u64().unwrap();
    if let Some(angle) = turn {
        run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": [1, 0, 0], "angle": format!("{angle} deg")}));
    }
    let names: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    run(&mut s, "component.move_features", json!({"features": names, "component": component}));
    (s, component)
}

fn assert_moved_bore(s: &Session, component: u64, what: &str) {
    assert_bore_of(s, "Plate", component, what);
}

fn assert_bore_of(s: &Session, name: &str, component: u64, what: &str) {
    use solidcraft_kernel::PointClass::{Inside, Outside};

    let state = s.world_state().unwrap();
    let plate = state.body(name).unwrap();
    assert_eq!(plate.component, component, "{what}");
    let expected = 40.0 * 30.0 * 6.0 - std::f64::consts::PI * 2.0 * 2.0 * 6.0;
    let actual = plate.measure().unwrap().volume;
    assert!((actual - expected).abs() < 1e-6, "{what}: plate volume {actual}, expected {expected}");
    let probe = |x: f64, y: f64| plate.body.classify_point(Vec3::new(x, y, 3.0)).unwrap();
    assert_eq!(probe(9.0, 8.0), Outside, "{what}: the bore is at its place in the world");
    assert_eq!(probe(13.0, 8.0), Inside, "{what}: material beside the bore");
    assert_eq!(probe(9.0, 12.0), Inside, "{what}: material beside the bore");
}

/// Moving a body with its hole into a component turned about X keeps the bore where it was in
/// the world, as moving into an unturned one does, through undo, redo and reopening.
#[test]
fn move_features_keeps_a_bore_in_a_component_turned_about_x() {
    for (turn, boxed) in [None, Some(0.0), Some(30.0), Some(90.0)].into_iter().flat_map(|t| [(t, false), (t, true)]) {
        let what = format!("turn {turn:?}, primitive box {boxed}");
        let (mut s, component) = moved_bored_plate(turn, boxed);
        assert_moved_bore(&s, component, &what);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.redo", json!({}));
        assert_moved_bore(&s, component, &format!("{what} after undo and redo"));
        let reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
        let mut reopened = reopened;
        reopened.refresh();
        assert_moved_bore(&reopened, component, &format!("{what} reopened"));
    }
}

/// Pasting a body with its bore into a component turned about X puts the copy where the original
/// is in the world, the same as moving them does, through undo, redo and reopening.
#[test]
fn paste_keeps_a_bore_in_a_component_turned_about_x() {
    for (turn, boxed) in [None, Some(0.0), Some(30.0), Some(90.0)].into_iter().flat_map(|t| [(t, false), (t, true)]) {
        let what = format!("paste, turn {turn:?}, primitive box {boxed}");
        let mut s = Session::default();
        if boxed {
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 6, "body_name": "Plate"}));
        } else {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 6, "body_name": "Plate"}));
        }
        run(&mut s, "solid.hole", json!({"position": [9, 8, 6], "direction": [0, 0, -1], "diameter": 4, "name": "Bore"}));
        let part = run(&mut s, "component.create", json!({"name": "Destination", "grounded": false}));
        let component = part["component"].as_u64().unwrap();
        if let Some(angle) = turn {
            run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": [1, 0, 0], "angle": format!("{angle} deg")}));
        }
        let names: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
        run(&mut s, "timeline.copy", json!({"features": names}));
        run(&mut s, "timeline.paste", json!({"component": component}));
        assert_bore_of(&s, "Plate (2)", component, &what);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.redo", json!({}));
        assert_bore_of(&s, "Plate (2)", component, &format!("{what} after undo and redo"));
        let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
        reopened.refresh();
        assert_bore_of(&reopened, "Plate (2)", component, &format!("{what} reopened"));
    }
}

/// A box made while a component turned 30 degrees about X is active is square to that component,
/// as it was before boxes could carry a turn: it stores no turn, and in the world its edges run
/// along the component's axes (a 10 mm cube then spans 10 in X and 10 (cos 30 + sin 30) in Y and Z).
#[test]
fn a_new_box_in_a_turned_component_is_square_to_the_component() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Destination", "grounded": false}));
    let component = part["component"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": [1, 0, 0], "angle": "30 deg"}));
    run(&mut s, "component.activate", json!({"component": component}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    let feature = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap();
    assert!(matches!(feature.kind, solidcraft_doc::FeatureKind::Box { turn: None, .. }), "a new box carries no turn: {:?}", feature.kind);
    let bounds = s.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
    let span = 10.0 * (30f64.to_radians().det_cos() + 30f64.to_radians().det_sin());
    let (dx, dy, dz) = (bounds.max.x - bounds.min.x, bounds.max.y - bounds.min.y, bounds.max.z - bounds.min.z);
    assert!(
        (dx - 10.0).abs() < 1e-6 && (dy - span).abs() < 1e-6 && (dz - span).abs() < 1e-6,
        "world extent {dx} x {dy} x {dz}, expected 10 x {span} x {span}"
    );
}

/// A new primitive's point is a world point, but in a turned component the rest of it follows the
/// component: a box's sizes (not at a quarter turn, where they follow the world axes), a wedge's,
/// and the way a cylinder or cone stands with no `axis`. The reply says so, with the point in the
/// component's coordinates. A component that is only moved, a primitive with no point given and
/// one with a world `axis` say nothing.
#[test]
fn a_primitive_placed_by_a_world_point_in_a_turned_component_says_how_it_was_read() {
    let reply = |angle: &str, command: &str, point: &Value| {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Destination", "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": [0, 1, 0], "angle": angle, "translate": [100, 0, 30]}));
        run(&mut s, "component.activate", json!({"component": part["component"]}));
        let mut p = match command {
            "solid.box" => json!({"length": 10, "width": 10, "height": 10}),
            "solid.wedge" => {
                json!({"length": 10, "width": 10, "height": 10, "top_x_min": 0, "top_x_max": 10, "top_z_min": 0, "top_z_max": 5})
            }
            _ => json!({"radius": 5, "height": 10}),
        };
        p.as_object_mut().unwrap().extend(point.as_object().unwrap().clone());
        run(&mut s, command, p)
    };
    let at = json!([-20, 0, -5]);
    // World [-20, 0, -5] less the move is [-120, 0, -35], turned back 30 or 90 degrees about Y.
    for (angle, command, key, local) in [
        ("30 deg", "solid.box", "corner", "[-86.423, 0, -90.311]"),
        ("30 deg", "solid.box", "center", "[-86.423, 0, -90.311]"),
        ("30 deg", "solid.wedge", "corner", "[-86.423, 0, -90.311]"),
        ("90 deg", "solid.wedge", "corner", "[35, 0, -120]"),
        ("30 deg", "solid.cylinder", "base", "[-86.423, 0, -90.311]"),
        ("90 deg", "solid.cone", "base", "[35, 0, -120]"),
    ] {
        let reply = reply(angle, command, &json!({key: at}));
        let warning = reply["warning"].as_str().unwrap_or_default();
        let told = format!("`{key}` was read as the world point [-20, 0, -5], which is {local} in the component");
        assert!(warning.contains(&told), "{command} {angle}: {reply}");
    }
    for (angle, command, point) in [
        ("90 deg", "solid.box", json!({"corner": at})),
        ("30 deg", "solid.box", json!({})),
        ("30 deg", "solid.wedge", json!({})),
        ("30 deg", "solid.cylinder", json!({})),
        ("30 deg", "solid.cylinder", json!({"base": at, "axis": [0, 0, 1]})),
        ("0 deg", "solid.box", json!({"corner": at})),
        ("0 deg", "solid.wedge", json!({"corner": at})),
        ("0 deg", "solid.cylinder", json!({"base": at})),
    ] {
        let reply = reply(angle, command, &point);
        assert!(reply["warning"].is_null(), "{command} {angle} {point}: {reply}");
    }
}

/// Editing a box that was moved into a turned component keeps its turn: lengthening the plate
/// from 40 to 50 leaves the bore at (9, 8) in the world and the plate 50 x 30 x 6 less the bore.
#[test]
fn editing_a_moved_box_keeps_its_turn_and_its_bore() {
    use solidcraft_kernel::PointClass::{Inside, Outside};

    let (mut s, component) = moved_bored_plate(Some(30.0), true);
    let name = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().name.clone();
    let turn_of = |s: &Session| match &s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().kind {
        solidcraft_doc::FeatureKind::Box { turn, .. } => *turn,
        _ => None,
    };
    let before = turn_of(&s);
    assert!(before.is_some(), "the move turned the box");
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": name, "command": "solid.box", "params": {"corner": [0, 0, 0], "length": 50, "width": 30, "height": 6, "body_name": "Plate"}}),
    );
    assert_eq!(turn_of(&s), before, "the edit keeps the turn");
    let state = s.world_state().unwrap();
    let plate = state.body("Plate").unwrap();
    assert_eq!(plate.component, component);
    let expected = 50.0 * 30.0 * 6.0 - std::f64::consts::PI * 2.0 * 2.0 * 6.0;
    let actual = plate.measure().unwrap().volume;
    assert!((actual - expected).abs() < 1e-6, "plate volume {actual}, expected {expected}");
    let probe = |x: f64, y: f64| plate.body.classify_point(Vec3::new(x, y, 3.0)).unwrap();
    assert_eq!(probe(9.0, 8.0), Outside, "the bore stays at (9, 8) in the world");
    assert_eq!(probe(13.0, 8.0), Inside, "material beside the bore");
    assert_eq!(probe(45.0, 8.0), Inside, "the lengthened end is material");
}

/// Editing a wedge that was moved into a turned component keeps its turn instead of swinging it
/// back square to the component.
#[test]
fn editing_a_moved_wedge_keeps_its_turn() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.wedge",
        json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "top_x_min": 0, "top_x_max": 20, "top_z_min": 0, "top_z_max": 0, "body_name": "Ramp"}),
    );
    let part = run(&mut s, "component.create", json!({"name": "Destination", "grounded": false}));
    let component = part["component"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": [0, 0, 1], "angle": "30 deg"}));
    let wedge_id = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Wedge { .. })).unwrap().id;
    let wedge_name = s.doc.feature(wedge_id).unwrap().name.clone();
    run(&mut s, "component.move_features", json!({"features": [wedge_id], "to": component}));
    let turn_of = |s: &Session| match &s.doc.feature(wedge_id).unwrap().kind {
        solidcraft_doc::FeatureKind::Wedge { turn, .. } => *turn,
        _ => None,
    };
    let before = turn_of(&s);
    assert!(before.is_some(), "moving the wedge into a turned component records its turn");
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": wedge_name, "command": "solid.wedge", "params": {"corner": [0, 0, 0], "length": 30, "width": 20, "height": 20, "top_x_min": 0, "top_x_max": 30, "top_z_min": 0, "top_z_max": 0, "body_name": "Ramp"}}),
    );
    assert_eq!(turn_of(&s), before, "editing the wedge keeps its turn");
    let vol = s.world_state().unwrap().body("Ramp").unwrap().measure().unwrap().volume;
    assert!((vol - 6000.0).abs() < 1e-6, "lengthened wedge volume: {vol}");
}

/// The step that puts a new feature's world geometry into the active component's frame
/// (`to_active_frame_geometry`) leaves a box square to the component: its corner moves, its turn
/// stays as it was (none for a new box). Only a move or paste turns a box.
#[test]
fn putting_a_new_box_into_a_turned_active_component_adds_no_turn() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Destination", "grounded": false}));
    let component = part["component"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": [1, 0, 0], "angle": "30 deg"}));
    run(&mut s, "component.activate", json!({"component": component}));
    let e = |v: &str| solidcraft_doc::Expr::new(v.to_string());
    let mut kind = solidcraft_doc::FeatureKind::Box {
        corner: [e("0"), e("10"), e("0")],
        length: e("10"),
        width: e("10"),
        height: e("10"),
        operation: solidcraft_doc::Operation::NewBody,
        centred: false,
        turn: None,
    };
    crate::cmd::component::to_active_frame_geometry(&s, &mut kind);
    assert!(matches!(kind, solidcraft_doc::FeatureKind::Box { turn: None, .. }), "a new box carries no turn: {kind:?}");
}

/// A box's `turn` is a rotation. Whatever else is written there (a scale, a mirror, a shear,
/// NaN, a translation) is refused where it enters, by name, and the design is left as it was;
/// real rotations, with the float noise a saved design carries, are still taken.
#[test]
fn a_box_turn_must_be_a_rotation() {
    let turn_of = |s: &Session| match &s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().kind {
        solidcraft_doc::FeatureKind::Box { turn, .. } => *turn,
        _ => None,
    };
    let rot_x = |deg: f64| {
        let (sin, cos) = deg.to_radians().det_sin_cos();
        json!([[1, 0, 0, 0], [0, cos, sin, 0], [0, -sin, cos, 0], [0, 0, 0, 1]])
    };
    let (mut s, component) = moved_bored_plate(Some(30.0), true);
    let name = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().name.clone();
    let hostile = [
        ("scale 2x", json!([[2, 0, 0, 0], [0, 2, 0, 0], [0, 0, 2, 0], [0, 0, 0, 1]])),
        ("mirror", json!([[-1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]])),
        ("shear", json!([[1, 0.5, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]])),
        ("translation", json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [5, 0, 0, 1]])),
    ];
    let before = s.doc.to_json();
    for (what, turn) in &hostile {
        let e = s.execute("timeline.edit", &json!({"feature": name, "set": {"turn": turn}}));
        let message = format!("{:?}", e.as_ref().err());
        assert!(e.is_err() && message.contains("turn") && message.contains("rotation"), "{what}: {message}");
        assert_eq!(s.doc.to_json(), before, "{what}: the design is unchanged");
    }
    // JSON cannot carry NaN or infinity, but a feature built in code can: refused where it is added.
    for bad in [f64::NAN, f64::INFINITY] {
        let mut kind = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().kind.clone();
        if let solidcraft_doc::FeatureKind::Box { turn: Some(t), .. } = &mut kind {
            t[1][1] = bad;
        }
        let e = (*s.doc).clone().add_feature(kind, None);
        let message = format!("{:?}", e.as_ref().err());
        assert!(e.is_err() && message.contains("turn") && message.contains("rotation"), "{bad}: {message}");
    }
    // The same through a saved design: refused on open, naming the turn.
    let mut json_doc: Value = serde_json::from_str(&before).unwrap();
    for (what, turn) in &hostile[..] {
        let features = json_doc["features"].as_array_mut().unwrap();
        let feature = features.iter_mut().find(|f| f.to_string().contains("\"turn\"")).unwrap();
        let holder = if feature.get("turn").is_some() { feature } else { &mut feature["kind"] };
        holder["turn"] = turn.clone();
        let text = json_doc.to_string();
        let e = solidcraft_doc::Document::from_json(&text);
        let message = format!("{:?}", e.as_ref().err());
        assert!(e.is_err() && message.contains("turn") && message.contains("rotation"), "open with {what}: {message}");
    }
    // Real rotations are taken: 30 degrees about X, a quarter turn, and one with 1e-12 noise.
    let mut noisy = rot_x(30.0);
    noisy[1][1] = json!(noisy[1][1].as_f64().unwrap() + 1e-12);
    for (what, turn) in [("30 degrees", rot_x(30.0)), ("90 degrees", rot_x(90.0)), ("noisy", noisy)] {
        let e = s.execute("timeline.edit", &json!({"feature": name, "set": {"turn": turn}}));
        assert!(e.is_ok(), "{what} is a rotation: {:?}", e.err());
        assert!(turn_of(&s).is_some(), "{what}: stored");
        let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json());
        assert!(reopened.is_ok(), "{what}: reopens: {:?}", reopened.err());
    }
    let _ = component;
    // `solid.box` and a redefine take no `turn` (a stray one is not read): none is ever stored.
    let _ = s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "turn": hostile[0].1}));
    let _ = s.execute(
        "timeline.redefine",
        &json!({"feature": name, "command": "solid.box", "params": {"corner": [0, 0, 0], "length": 50, "width": 30, "height": 6, "turn": hostile[0].1}}),
    );
    for f in s.doc.features.iter() {
        if let solidcraft_doc::FeatureKind::Box { turn: Some(t), .. } = &f.kind {
            assert!(solidcraft_doc::is_turn(t), "`{}` holds a turn that is not a rotation: {t:?}", f.name);
        }
    }
}

fn rot_x_matrix(deg: f64) -> solidcraft_doc::Mat {
    let (sin, cos) = deg.to_radians().det_sin_cos();
    [[1.0, 0.0, 0.0, 0.0], [0.0, cos, sin, 0.0], [0.0, -sin, cos, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// A saved design text with the first box's `turn` replaced by `turn`.
fn with_saved_turn(text: &str, turn: &Value) -> String {
    let mut doc: Value = serde_json::from_str(text).unwrap();
    let features = doc["features"].as_array_mut().unwrap();
    let feature = features.iter_mut().find(|f| f.to_string().contains("\"turn\"")).unwrap();
    let holder = if feature.get("turn").is_some() { feature } else { &mut feature["kind"] };
    holder["turn"] = turn.clone();
    doc.to_string()
}

fn box_turn_of(s: &Session) -> solidcraft_doc::Mat {
    s.doc.features.iter().find_map(|f| if let solidcraft_doc::FeatureKind::Box { turn, .. } = &f.kind { *turn } else { None }).unwrap()
}

fn plate_volume(s: &Session) -> f64 {
    s.world_state().unwrap().body("Plate").unwrap().measure().unwrap().volume
}

/// One measure and one tolerance decide whether a matrix is a rotation, for a placement and for
/// a box's turn alike: a uniform scale of 1 + 5e-7 is both, and one of 1 + 1e-2 is neither.
#[test]
fn a_placement_and_a_box_turn_share_one_rotation_tolerance() {
    let scaled = |by: f64| {
        let mut m = rot_x_matrix(30.0);
        for row in m.iter_mut().take(3) {
            for v in row.iter_mut().take(3) {
                *v *= by;
            }
        }
        m
    };
    for by in [1.0, 1.0 + 5e-7, 1.0 - 5e-7, 1.0 + 1.6e-6] {
        let m = scaled(by);
        assert!(solidcraft_doc::is_placement(&m), "a placement scaled by {by}");
        assert!(solidcraft_doc::is_turn(&m), "a turn scaled by {by}");
    }
    let m = scaled(1.0 + 1e-2);
    assert!(!solidcraft_doc::is_placement(&m) && !solidcraft_doc::is_turn(&m), "scaled by 1.01 is neither");
}

/// A saved design whose turn drifted a little (1.6e-6 in a column length) reopens as the nearest
/// rotation: the same body, the same volume to 1e-9. One that drifted 1e-2 is refused, by name.
#[test]
fn a_drifted_saved_turn_reopens_as_the_nearest_rotation() {
    let (s, component) = moved_bored_plate(Some(30.0), true);
    let saved = s.doc.to_json();
    let expected = plate_volume(&s);
    let exact = box_turn_of(&s);
    let mut drifted = exact;
    for (row, by) in [(0, 1.0 + 1.6e-6), (1, 1.0 - 1.6e-6)] {
        for v in drifted[row].iter_mut().take(3) {
            *v *= by;
        }
    }
    drifted[2][0] += 1.0e-6;
    drifted[0][2] += 1.0e-6;
    assert!(solidcraft_doc::rotation_deviation(&drifted) > 1.5e-6);
    let text = with_saved_turn(&saved, &json!(drifted));
    let reopened_doc = solidcraft_doc::Document::from_json(&text);
    assert!(reopened_doc.is_ok(), "a drift of 1.6e-6 reopens: {:?}", reopened_doc.err());
    let mut reopened = Session { doc: reopened_doc.unwrap().into(), ..Session::default() };
    reopened.refresh();
    let volume = plate_volume(&reopened);
    assert!(((volume - expected) / expected).abs() < 1e-9, "same volume: {volume} vs {expected}");
    assert_bore_of(&reopened, "Plate", component, "drifted turn reopened");
    // What it saves again is an exact rotation.
    let again = solidcraft_doc::Document::from_json(&reopened.doc.to_json());
    assert!(again.is_ok(), "{:?}", again.err());

    // Far from a rotation: refused, in words naming `turn`.
    let mut far = exact;
    far[1][1] *= 1.0 + 1e-2;
    let e = solidcraft_doc::Document::from_json(&with_saved_turn(&saved, &json!(far)));
    let message = format!("{:?}", e.as_ref().err());
    assert!(e.is_err() && message.contains("turn"), "a drift of 1e-2 is refused: {message}");
}

/// Entered through `timeline.edit`, a turn within the tolerance is stored as the nearest rotation,
/// so what is saved is exact.
#[test]
fn a_turn_within_the_tolerance_is_stored_as_the_nearest_rotation() {
    let (mut s, _) = moved_bored_plate(Some(30.0), true);
    let name = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().name.clone();
    let expected = plate_volume(&s);
    let exact = box_turn_of(&s);
    let mut drifted = exact;
    for v in drifted[1].iter_mut().take(3) {
        *v *= 1.0 + 3e-6;
    }
    run(&mut s, "timeline.edit", json!({"feature": name, "set": {"turn": drifted}}));
    let stored = box_turn_of(&s);
    for (a, b) in stored.iter().flatten().zip(exact.iter().flatten()) {
        assert!((a - b).abs() < 1e-12, "stored {stored:?}");
    }
    s.refresh();
    assert!(((plate_volume(&s) - expected) / expected).abs() < 1e-9);
}

/// Moving a box composes its turn with the frame it moves by. A frame within the tolerance (each
/// axis scaled by 1 + 4e-7) must not let the stored turn drift out of it: 1000 such moves still
/// save and reopen, and so do two (each step stays a rotation).
#[test]
fn composing_noisy_frames_keeps_the_box_turn_a_rotation() {
    let e = |v: &str| solidcraft_doc::Expr::new(v.to_string());
    let mut kind = solidcraft_doc::FeatureKind::Box {
        corner: [e("0"), e("0"), e("0")],
        length: e("10"),
        width: e("10"),
        height: e("10"),
        operation: solidcraft_doc::Operation::NewBody,
        centred: false,
        turn: None,
    };
    let mut frame =
        solidcraft_doc::rigid(Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0) * (1.0 / 14.0_f64.sqrt()), 0.35_f64.to_radians());
    for row in frame.iter_mut().take(3) {
        for v in row.iter_mut().take(3) {
            *v *= 1.0 + 4e-7;
        }
    }
    assert!(solidcraft_doc::is_placement(&frame), "the frame is within the placement tolerance");
    for step in 1..=1000 {
        kind.transform_geometry(&frame);
        let solidcraft_doc::FeatureKind::Box { turn: Some(turn), .. } = &kind else {
            assert!(step == 0, "step {step}: the box has a turn");
            continue;
        };
        let turn = *turn;
        assert!(solidcraft_doc::is_turn(&turn), "step {step}: {turn:?}");
        if step <= 3 || step == 1000 {
            let mut doc = solidcraft_doc::Document::default();
            let added = doc.add_feature(kind.clone(), None);
            assert!(added.is_ok(), "step {step}: add: {:?}", added.err());
            let reopened = solidcraft_doc::Document::from_json(&doc.to_json());
            assert!(reopened.is_ok(), "step {step}: reopens: {:?}", reopened.err());
        }
    }
}

/// A turn written in the wrong shape (3 x 3, five elements, text) is refused in words that name
/// `turn`, through a command and through a saved design. `null` still means no turn.
#[test]
fn a_box_turn_of_the_wrong_shape_is_refused_naming_turn() {
    let (mut s, _) = moved_bored_plate(Some(30.0), true);
    let name = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().name.clone();
    let saved = s.doc.to_json();
    let shapes = [
        ("3 x 3", json!([[1, 0, 0], [0, 1, 0], [0, 0, 1]])),
        ("five elements", json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1], [0, 0, 0, 0]])),
        ("text", json!("identity")),
        ("number", json!(1)),
        ("NaN as text", json!([["NaN", 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]])),
    ];
    for (what, turn) in &shapes {
        let e = s.execute("timeline.edit", &json!({"feature": name, "set": {"turn": turn}}));
        let message = format!("{:?}", e.as_ref().err());
        assert!(e.is_err() && message.contains("turn"), "edit with {what}: {message}");
        let e = solidcraft_doc::Document::from_json(&with_saved_turn(&saved, turn));
        let message = format!("{:?}", e.as_ref().err());
        assert!(e.is_err() && message.contains("turn"), "open with {what}: {message}");
    }
    assert_eq!(s.doc.to_json(), saved, "the design is unchanged");
    // `null` is no turn, as older files wrote it.
    let e = solidcraft_doc::Document::from_json(&with_saved_turn(&saved, &Value::Null));
    assert!(e.is_ok(), "null is no turn: {:?}", e.err());
}

/// #29442: moving a part into another component updates placement paths held by a Mirror feature
/// (alone or moved together with the part), keeping the mirror working and in its world place.
#[test]
fn reparenting_a_part_updates_mirror_placements_and_preserves_world_position() {
    let mut s = Session::default();
    let _made = run(
        &mut s,
        "solid.box",
        json!({
            "length": 20, "width": 10, "height": 5, "corner": [10, 0, 0],
            "operation": "new_component", "component_name": "Part", "body_name": "PartBody"
        }),
    );
    let part_occ = s.doc.occurrences.iter().find(|o| o.name.starts_with("Part")).unwrap().id;
    let mirror = run(&mut s, "solid.mirror", json!({"bodies": ["PartBody"], "plane": "YZ", "placements": [[part_occ]]}))["feature"].as_u64().unwrap();
    let group = run(&mut s, "component.create", json!({"name": "Group", "parent": 0, "activate": false}));
    let (group_comp, group_occ) = (group["component"].as_u64().unwrap(), group["occurrence"].as_u64().unwrap());
    let corners = world_corners(&s);

    run(&mut s, "browser.reparent", json!({"occurrences": [[part_occ]], "component": "Group"}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == part_occ).map(|o| o.parent), Some(group_comp));
    assert!(s.model.result(mirror).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(mirror));
    let FeatureKind::Mirror { placements, .. } = &s.doc.feature(mirror).unwrap().kind else { panic!("expected mirror") };
    assert_eq!(placements, &vec![vec![group_occ, part_occ]]);
    assert_eq!(world_corners(&s), corners);
}

#[test]
fn reparenting_a_part_and_its_mirror_into_a_moved_group_keeps_mirror_in_place() {
    let mut s = Session::default();
    let _made = run(
        &mut s,
        "solid.box",
        json!({
            "length": 20, "width": 10, "height": 5, "corner": [10, 0, 0],
            "operation": "new_component", "component_name": "Part", "body_name": "PartBody"
        }),
    );
    let part_occ = s.doc.occurrences.iter().find(|o| o.name.starts_with("Part")).unwrap().id;
    let mirror = run(&mut s, "solid.mirror", json!({"bodies": ["PartBody"], "plane": "YZ", "placements": [[part_occ]]}))["feature"].as_u64().unwrap();
    let group = run(&mut s, "component.create", json!({"name": "Group", "parent": 0, "activate": false}));
    let (group_comp, group_occ) = (group["component"].as_u64().unwrap(), group["occurrence"].as_u64().unwrap());
    run(&mut s, "occurrence.move", json!({"occurrence": group_occ, "translate": [50, 20, 0]}));
    let corners = world_corners(&s);

    run(&mut s, "browser.reparent", json!({"occurrences": [[part_occ]], "features": ["Mirror1"], "component": "Group"}));
    assert_eq!(s.doc.feature(mirror).map(|f| f.component), Some(group_comp));
    let FeatureKind::Mirror { placements, .. } = &s.doc.feature(mirror).unwrap().kind else { panic!("expected mirror") };
    assert_eq!(placements, &vec![vec![group_occ, part_occ]]);
    assert_eq!(world_corners(&s), corners);
}

#[test]
fn reparenting_ancestor_and_pattern_placements_and_mirror_face_plane_rebase_cleanly() {
    let mut s = Session::default();
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "activate": true}));
    let (sub_comp, sub_occ) = (sub["component"].as_u64().unwrap(), sub["occurrence"].as_u64().unwrap());
    let _part = run(
        &mut s,
        "solid.box",
        json!({
            "length": 10, "width": 10, "height": 5, "corner": [10, 0, 0],
            "operation": "new_component", "component_name": "Part", "body_name": "SeedBody"
        }),
    );
    let part_occ = s.doc.occurrences.iter().find(|o| o.name.starts_with("Part")).unwrap().id;
    run(&mut s, "component.activate", json!({"component": 0}));

    // Body Mirror referencing [sub_occ, part_occ]
    let mirror =
        run(&mut s, "solid.mirror", json!({"bodies": ["SeedBody"], "plane": {"face": [10, 5, 2.5]}, "placements": [[sub_occ, part_occ]]}))["feature"]
            .as_u64()
            .unwrap();

    // Body Pattern referencing [sub_occ, part_occ] with a skipped member carrying the body path
    let mut pat_params = json!({
        "bodies": ["SeedBody"],
        "dir1": [0, 1, 0],
        "count1": 3,
        "spacing1": 20,
        "placements": [[sub_occ, part_occ]]
    });
    let markers = s.pattern_markers("solid.pattern.rectangular", &pat_params).unwrap();
    let skipped = markers
        .iter()
        .find(|m| matches!(m.member.2, solidcraft_doc::PatternMemberKey::Stable(solidcraft_doc::PatternMemberIdentity::Body { .. })))
        .expect("expected body pattern marker with path identity");
    pat_params["skip_members"] = json!([skipped.member]);
    let pat = run(&mut s, "solid.pattern.rectangular", pat_params)["feature"].as_u64().unwrap();

    let group = run(&mut s, "component.create", json!({"name": "Group", "parent": 0, "activate": false}));
    let (group_comp, group_occ) = (group["component"].as_u64().unwrap(), group["occurrence"].as_u64().unwrap());
    let corners = world_corners(&s);

    run(&mut s, "browser.reparent", json!({"occurrences": [[sub_occ]], "component": "Group"}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == sub_occ).map(|o| o.parent), Some(group_comp));
    let _ = sub_comp;
    assert!(s.model.result(mirror).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(mirror));
    assert!(s.model.result(pat).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(pat));
    let FeatureKind::Mirror { placements: m_placements, .. } = &s.doc.feature(mirror).unwrap().kind else { panic!("expected mirror") };
    assert_eq!(m_placements, &vec![vec![group_occ, sub_occ, part_occ]]);
    let FeatureKind::Pattern { placements: p_placements, pattern, .. } = &s.doc.feature(pat).unwrap().kind else { panic!("expected pattern") };
    assert_eq!(p_placements, &vec![vec![group_occ, sub_occ, part_occ]]);
    if let solidcraft_doc::PatternKind::Rectangular { skip_members, .. } = pattern {
        for member in skip_members {
            if let solidcraft_doc::PatternMemberKey::Stable(solidcraft_doc::PatternMemberIdentity::Body { path, .. }) = &member.2 {
                assert_eq!(path, &vec![group_occ, sub_occ, part_occ]);
            }
        }
    }
    assert_eq!(world_corners(&s), corners);
}

/// The component each named feature is in.
fn owners_of(s: &Session, names: &[&str]) -> Vec<u64> {
    names.iter().map(|name| s.doc.find_feature(name).unwrap().component).collect()
}

/// Where each body is in the world, by name.
fn placed(s: &Session) -> BTreeMap<String, String> {
    s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), format!("{:?}", b.body.exact_bounds().unwrap().min))).collect()
}

fn transfers(s: &Session) -> usize {
    s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::BodyTransfer { .. })).count()
}

/// Create Components from Bodies with `history` takes the sketches, planes and features that built
/// each body along, in one undo step (#37135); without it nothing but the bodies moves, as before.
#[test]
fn from_bodies_takes_the_history_of_each_body_along() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Level"}));
    run(&mut s, "sketch.create", json!({"plane": "Level", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 6, "body_name": "Plate", "name": "Raise"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 9, "corner": [40, 0, 0], "body_name": "Post", "name": "Upright"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "corner": [2, 2, 0], "body_name": "Tool", "name": "Drill"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Tool"], "operation": "cut", "name": "Window"}));
    let (corners, before, steps) = (placed(&s), s.doc.to_json(), s.undo.len());

    let alone = run(&mut s, "component.from_bodies", json!({"bodies": ["Plate", "Post"]}));
    assert!(alone["notices"].is_null() && alone["components"][0]["history"].is_null(), "{alone}");
    assert_eq!((owners_of(&s, &["Level", "Base", "Raise", "Upright", "Drill", "Window"]), transfers(&s)), (vec![0; 6], 2));
    run(&mut s, "edit.undo", json!({}));

    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Plate", "Post"], "history": true}));
    assert!(made["notices"].is_null(), "{made}");
    let of = |i: usize| made["components"][i]["component"].as_u64().unwrap();
    // The body the cut used up goes with the body it cut.
    assert_eq!(made["components"][0]["history"], json!(["Level", "Base", "Raise", "Drill", "Window"]), "{made}");
    assert_eq!(made["components"][1]["history"], json!(["Upright"]), "{made}");
    assert!(made["components"][0]["feature"].is_null(), "no transfer: {made}");
    assert_eq!(owners_of(&s, &["Level", "Base", "Raise", "Upright", "Drill", "Window"]), [of(0), of(0), of(0), of(1), of(0), of(0)]);
    assert_eq!(transfers(&s), 0);
    assert_eq!(placed(&s), corners, "each body is where it was");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    // The history still builds its body in the new component.
    run(&mut s, "timeline.edit", json!({"feature": "Raise", "set": {"extent.distance": "8"}}));
    assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// With `history`, what something else depends on stays (#37135): a sketch two bodies share, and
/// the whole history of a body built by a feature that builds another one too, which then moves as
/// without the option and is named with the reason.
#[test]
fn from_bodies_leaves_history_that_something_else_needs() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Shared"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Shared", "distance": 5, "body_name": "Low", "name": "Down"}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Shared", "distance": 5, "start_offset": 20, "operation": "new", "body_name": "High", "name": "Up"}),
    );
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0], "body_name": "Seed", "name": "Cube"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "name": "Row"}));
    let corners = placed(&s);
    let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|name| !["Low", "High", "Seed"].contains(&name.as_str())).unwrap();

    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Low", "High", copy.clone()], "history": true}));
    let of = |i: usize| made["components"][i]["component"].as_u64().unwrap();
    assert_eq!(owners_of(&s, &["Shared", "Down", "Up", "Cube", "Row"]), [0, of(0), of(1), 0, 0], "{made}");
    assert_eq!(made["components"][2]["feature"], json!(s.doc.features.last().unwrap().id), "the copy is transferred: {made}");
    let notices = made["notices"].as_array().unwrap();
    assert_eq!(notices.len(), 2, "{made}");
    assert_eq!(notices[0], "Shared stays where it is: Up uses it too", "said once: {made}");
    let why = notices[1].as_str().unwrap();
    assert!(why.starts_with(&format!("{copy} moved without its history: Row also builds or changes ")), "{why}");
    assert_eq!(placed(&s), corners, "each body is where it was");
    assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())));
}

/// With `history`, the features go into a component the design made before its parts were moved
/// or turned, a sketch on another body's face goes along and stays on that face, and a body
/// keeps the look its component gave it (#37135).
#[test]
fn from_bodies_with_history_inside_a_turned_component() {
    let mut s = Session::default();
    let group = run(&mut s, "component.create", json!({"name": "Group"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "body_name": "Floor", "name": "Slab"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 5]}, "name": "Foot"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "diameter": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Foot", "distance": 12, "operation": "new", "body_name": "Pole", "name": "Rise"}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": group["occurrence"], "translate": [50, 0, 0], "axis": [1, 0, 0], "angle": "90 deg", "capture": true, "move_grounded": true}),
    );
    run(&mut s, "appearance.assign", json!({"components": ["Group"], "appearance": "ABS - Blue"}));
    let (at, look) = (placed(&s), s.doc.appearances.components.values().next().cloned().unwrap());

    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Pole"], "history": true}));
    let part = made["components"][0]["component"].as_u64().unwrap();
    assert_eq!(made["components"][0]["history"], json!(["Foot", "Rise"]), "{made}");
    assert_eq!(owners_of(&s, &["Slab", "Foot", "Rise"]), [group["component"].as_u64().unwrap(), part, part]);
    assert_eq!(placed(&s), at, "each body is where it was");
    assert_eq!(s.doc.appearances.bodies.get("Pole"), Some(&look));
    // A thicker floor still lifts the pole.
    run(&mut s, "timeline.edit", json!({"feature": "Slab", "set": {"height": "9"}}));
    assert!(s.model.result(s.doc.find_feature("Rise").unwrap().id).is_some_and(|r| r.error.is_none()));
    assert_ne!(placed(&s)["Pole"], at["Pole"]);
}

/// With `history`, a body that took the name of one used up before is told from it, so neither
/// one's features count as the other's, and a suppressed cut that stays is named (#37135).
#[test]
fn from_bodies_with_history_tells_a_reused_name_apart() {
    let mut s = Session::default();
    let post = |s: &mut Session, x: f64, body: &str, name: &str| {
        run(s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "corner": [x, 2, -5], "body_name": body, "name": name}));
    };
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 6, "body_name": "Plate", "name": "Slab"}));
    post(&mut s, 2.0, "Tool", "Drill");
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Tool"], "operation": "cut", "name": "Window"}));
    post(&mut s, 60.0, "Tool", "Upright");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 2], "p1": [24, 6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 9, "operation": "cut", "name": "Slot"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": true}));
    let corners = placed(&s);

    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Plate", "Tool"], "history": true}));
    assert_eq!(made["components"][0]["history"], json!(["Slab", "Drill", "Window"]), "{made}");
    assert_eq!(made["components"][1]["history"], json!(["Upright"]), "{made}");
    assert_eq!(made["notices"], json!(["Slot is suppressed and stays where it is"]), "{made}");
    assert_eq!(placed(&s), corners, "each body is where it was");
    // Switched on again outside the new component, the cut finds nothing there, so it is named.
    run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": false}));
    let slot = s.doc.find_feature("Slot").unwrap().id;
    assert!(s.model.result(slot).unwrap().error.as_ref().is_some_and(|e| e.contains("no body to cut")));
}

/// A kept measurement (#39287) goes with a body whose history moves, by Create Components from
/// Bodies or by Move Features to Component: to its new component and placement, with the point picked
/// where it was in the world.
#[test]
fn kept_measurements_go_with_a_bodys_history_into_another_frame() {
    let into_a_new_one = |s: &mut Session| {
        let made = run(s, "component.from_bodies", json!({"bodies": ["Post"], "history": true}));
        assert_eq!(made["components"][0]["history"], json!(["Upright"]), "{made}");
        made["components"][0]["component"].as_u64().unwrap()
    };
    let into_the_root = |s: &mut Session| {
        run(s, "component.move_features", json!({"features": ["Upright"], "component": 0}));
        0
    };
    let ways: [&dyn Fn(&mut Session) -> u64; 2] = [&into_a_new_one, &into_the_root];
    for go in ways {
        let mut s = Session::default();
        let group = run(&mut s, "component.create", json!({"name": "Group"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "body_name": "Floor", "name": "Slab"}));
        let post = json!({"length": 4, "width": 4, "height": 12, "corner": [5, 5, 8], "operation": "new", "body_name": "Post", "name": "Upright"});
        run(&mut s, "solid.box", post);
        let items = json!([{"type": "face", "body": "Floor", "at": [10, 10, 0]}, {"type": "face", "body": "Post", "at": [6, 7, 20]}]);
        run(&mut s, "measurement.add", json!({"value": "distance", "items": items}));
        let turn = json!({"occurrence": group["occurrence"], "translate": [50, 0, 0], "axis": [1, 0, 0], "angle": "90 deg", "capture": true, "move_grounded": true});
        run(&mut s, "occurrence.move", turn);
        run(&mut s, "component.activate", json!({"component": 0}));
        let stands = |s: &Session| {
            let item = &s.doc.measurements[0].items[1];
            solidcraft_doc::apply_point(&s.doc.component_transform(item.component), Vec3::from(item.at.unwrap()))
        };
        // The bottom of the floor is at 0 and the top of the post at 8 + 12.
        let assert_number = |s: &mut Session| {
            let row = run(s, "measurement.list", json!({}))["measurements"][0].clone();
            assert!(row["state"] == "ok" && (row["mm"].as_f64().unwrap() - 20.0).abs() < 1e-6, "{row}");
        };
        assert_number(&mut s);
        let (was, at) = (s.doc.measurements.clone(), stands(&s));
        let component = go(&mut s);
        let item = s.doc.measurements[0].items[1].clone();
        assert_eq!((item.component, &item.path), (component, &s.doc.first_path(component)), "{item:?}");
        let name = s.doc.occurrences.iter().find(|o| Some(&o.id) == item.path.last()).map(|o| o.name.clone());
        assert_eq!(item.placed, name.unwrap_or_default());
        assert_ne!(item.at, was[0].items[1].at, "the frames differ");
        assert!(stands(&s).dist(at) < 1e-9, "{:?} was {at:?}", stands(&s));
        assert_eq!(s.doc.measurements[0].items[0], was[0].items[0], "the floor stays");
        assert_number(&mut s);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.measurements, was);
    }
}

/// A bar of `length` x 20 x 10 mm, and a parameter `depth`.
fn bar(length: u32, depth: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "depth", "expression": depth}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": length, "width": 20, "height": 10, "body_name": "Bar"}));
    s
}

/// A slot across the bar: `length` long from `x`, and `height` up from the underside.
fn slot(s: &mut Session, x: i32, length: u32, height: &str) {
    let corner = [x, -5, 0];
    let slot = json!({"corner": corner, "length": length, "width": 30, "height": height, "operation": "cut", "targets": ["Bar"], "name": "Slot"});
    run(s, "solid.box", slot);
}

fn set(s: &mut Session, name: &str, value: &str) {
    run(s, "parameters.change", json!({"name": name, "expression": value}));
}

/// A bar of 60 x 20 x 10 mm with a slot 10 mm wide at x = 30 to 40, `depth` deep, put into a
/// component by Create Components from Bodies, or by the Combine with New Component that cuts the
/// slot, and moved up by 100 mm (#46122). Returned with the component.
fn raised_bar(combined: bool, depth: &str) -> (Session, u64) {
    let mut s = bar(60, depth);
    if !combined {
        slot(&mut s, 30, 10, "depth");
        let component = raised(&mut s, "Bar");
        return (s, component);
    }
    run(&mut s, "solid.box", json!({"corner": [30, -5, 0], "length": 10, "width": 30, "height": "depth", "body_name": "Tool"}));
    let combine = json!({"target": "Bar", "tools": ["Tool"], "operation": "cut", "new_component": true, "component_name": "Part"});
    let component = run(&mut s, "solid.combine", combine)["component"].as_u64().unwrap();
    raise(&mut s, component);
    (s, component)
}

/// Move `component` up by 100 mm.
fn raise(s: &mut Session, component: u64) {
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    run(s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    run(s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, 100]}));
}

/// Create Components from Bodies of `body`, and the component moved up by 100 mm: returned.
fn raised(s: &mut Session, body: &str) -> u64 {
    let created = run(s, "component.from_bodies", json!({"bodies": [body]}));
    let component = created["components"][0]["component"].as_u64().unwrap();
    raise(s, component);
    component
}

/// Each body where the design shows it: its name, component, height above the ground and volume.
fn shown(s: &Session) -> Vec<(String, u64, i64, i64)> {
    for r in &s.model.results {
        assert!(r.error.is_none(), "{}: {:?}", r.name, r.error);
    }
    let round = |v: f64| {
        assert!((v - v.round()).abs() < 1e-4, "{v}");
        v.round() as i64
    };
    let state = s.world_state().unwrap();
    let mut shown: Vec<_> = state
        .bodies
        .iter()
        .map(|b| {
            let measured = solidcraft_kernel::measure(&b.body).unwrap();
            (b.name.clone(), b.component, round(b.body.exact_bounds().unwrap().min.z), round(measured.volume))
        })
        .collect();
    shown.sort();
    shown
}

fn is_shown(s: &Session, expected: &[(&str, u64, i64, i64)], what: &str) {
    let expected: Vec<_> = expected.iter().map(|(name, component, z, volume)| (name.to_string(), *component, *z, *volume)).collect();
    assert_eq!(shown(s), expected, "{what}");
}

fn reopened(s: &Session) -> Session {
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    reopened
}

fn transfer_id(s: &Session) -> u64 {
    s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::BodyTransfer { .. })).unwrap().id
}

/// The names of the pieces that the first transfer leaves.
fn pieces_left(s: &Session) -> Option<Vec<String>> {
    let FeatureKind::BodyTransfer { pieces_left, .. } = &s.doc.feature(transfer_id(s)).unwrap().kind else { panic!("a transfer") };
    pieces_left.as_ref().map(|left| left.iter().map(|piece| piece.body().to_string()).collect())
}

/// What the timeline says of step `feature` beside its warning. Both commands that read it say the same.
fn note(s: &mut Session, feature: u64) -> Option<String> {
    let one = run(s, "timeline.inspect", json!({"feature": feature}));
    let all = run(s, "document.inspect", json!({"bodies": false, "timeline": "summary"}));
    let rows = all["timeline"].as_array().or_else(|| all["timeline"]["features"].as_array()).unwrap();
    let row = rows.iter().find(|row| row["id"] == json!(feature)).unwrap();
    assert_eq!(one["note"].as_str(), row["note"].as_str(), "{one} {row}");
    one["note"].as_str().map(str::to_string)
}

/// The first transfer says that it left these bodies, as information and not as a warning.
fn is_said_to_leave(s: &mut Session, left: &str) {
    let step = transfer_id(s);
    assert_eq!(s.model.result(step).unwrap().warning, None);
    let said = note(s, step).unwrap();
    assert!(said.starts_with(&format!("pieces of the moved bodies left where they were: {left}. ")), "{said}");
}

/// The two scripts of #46122: made deeper, the slot cuts the bar into 30 x 20 x 10 = 6000 and
/// 20 x 20 x 10 = 4000 mm³, and both are in the component, 100 mm up. Made shallow again it is the
/// one body of 11000 mm³.
#[test]
fn a_piece_split_off_later_goes_into_the_component_too() {
    for combined in [false, true] {
        let (mut s, part) = raised_bar(combined, "5 mm");
        let whole = [("Bar", part, 100, 11_000)];
        let both = [("Bar", part, 100, 6_000), ("Bar (1)", part, 100, 4_000)];
        is_shown(&s, &whole, "as made");
        assert_eq!(pieces_left(&s), Some(Vec::new()));
        set(&mut s, "depth", "10 mm");
        is_shown(&s, &both, "made deeper");
        let properties = run(&mut s, "component.properties", json!({"component": part}));
        let volume = properties["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 10_000.0).abs() < 1e-6, "the component has both pieces: {properties}");
        is_shown(&reopened(&s), &both, "saved and opened");
        let step = transfer_id(&s);
        assert_eq!((s.model.result(step).unwrap().warning.clone(), note(&mut s, step)), (None, None));
        set(&mut s, "depth", "5 mm");
        is_shown(&s, &whole, "made shallow again");
        run(&mut s, "edit.undo", json!({}));
        is_shown(&s, &both, "undone");
    }
}

/// A join that only touches its body along an edge, once a value has changed, leaves a body of its
/// own: 20 x 20 x 20 = 8000 and 10 x 20 x 20 = 4000 mm³ of one that had 12000.
#[test]
fn a_piece_that_a_join_keeps_apart_later_goes_into_the_component_too() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "along", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    let second = json!({"corner": [20, "along", 0], "length": 10, "width": 20, "height": 20, "operation": "join", "targets": ["Block"]});
    run(&mut s, "solid.box", second);
    let part = raised(&mut s, "Block");
    for _ in 0..2 {
        is_shown(&s, &[("Block", part, 100, 12_000)], "side by side");
        set(&mut s, "along", "20 mm");
        is_shown(&s, &[("Block", part, 100, 8_000), ("Block (1)", part, 100, 4_000)], "edge to edge");
        set(&mut s, "along", "10 mm");
    }
}

/// With two pieces there, a component made of one of them has only that one, before and after the
/// slot was shallow. The step records the piece it was not given.
#[test]
fn a_piece_left_out_of_a_component_on_purpose_stays_out() {
    for command in ["component.from_bodies", "component.move_bodies"] {
        let mut s = bar(60, "10 mm");
        slot(&mut s, 30, 10, "depth");
        let part = if command == "component.from_bodies" {
            run(&mut s, command, json!({"bodies": ["Bar"]}))["components"][0]["component"].as_u64().unwrap()
        } else {
            let part = run(&mut s, "component.create", json!({"name": "Holder"}))["component"].as_u64().unwrap();
            run(&mut s, command, json!({"bodies": ["Bar"], "component": part}));
            part
        };
        let step = transfer_id(&s);
        let apart = [("Bar", part, 0, 6_000), ("Bar (1)", 0, 0, 4_000)];
        is_shown(&s, &apart, command);
        assert_eq!(pieces_left(&s), Some(vec!["Bar (1)".to_string()]), "{command}");
        set(&mut s, "depth", "5 mm");
        is_shown(&s, &[("Bar", part, 0, 11_000)], command);
        set(&mut s, "depth", "10 mm");
        is_shown(&s, &apart, command);
        is_shown(&reopened(&s), &apart, command);
        assert_eq!(note(&mut s, step), None, "{command}: it was meant");

        // Renamed, the piece is still the one that was left.
        run(&mut s, "body.rename", json!({"body": "Bar (1)", "name": "Stub"}));
        assert_eq!(pieces_left(&s), Some(vec!["Stub".to_string()]), "{command}");
        is_shown(&s, &[("Bar", part, 0, 6_000), ("Stub", 0, 0, 4_000)], command);
        assert_eq!(note(&mut s, step), None, "{command}: it was meant");
    }
}

/// A bar of 100 x 20 x 10 mm with a slot 5 mm deep at x = 70 to 80, which `command` then leaves in
/// two bodies.
fn bar_apart(command: &str, params: Value) -> Session {
    let mut s = bar(100, "5 mm");
    slot(&mut s, 70, 10, "depth");
    run(&mut s, command, params);
    s
}

fn halved_bar() -> Session {
    bar_apart("solid.split_body", json!({"body": "Bar", "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}))
}

/// A component made of one half of a bar that Split Body halved has only that. With the slot in the
/// other half cut through, the two pieces of that one stay, 4000 mm³ each, and the step names them.
#[test]
fn the_other_half_of_a_split_body_stays_out() {
    let mut s = halved_bar();
    let part = raised(&mut s, "Bar");
    is_shown(&s, &[("Bar", part, 100, 10_000), ("Bar (1)", 0, 0, 9_000)], "halved");
    assert_eq!(pieces_left(&s), Some(vec!["Bar (1)".to_string()]));
    let step = transfer_id(&s);
    assert_eq!(note(&mut s, step), None, "it was meant");
    set(&mut s, "depth", "10 mm");
    is_shown(&s, &[("Bar", part, 100, 10_000), ("Bar (1)", 0, 0, 4_000), ("Bar (1)'", 0, 0, 4_000)], "cut through");
    is_said_to_leave(&mut s, "`Bar (1)`, `Bar (1)'`");
}

/// Nor does a component made of each half take a piece of the other, which the next step moves.
#[test]
fn each_half_of_a_split_body_goes_into_its_own_component() {
    let mut s = halved_bar();
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Bar", "Bar (1)"]}));
    let [one, two] = [0_usize, 1].map(|i| made["components"][i]["component"].as_u64().unwrap());
    is_shown(&s, &[("Bar", one, 0, 10_000), ("Bar (1)", two, 0, 9_000)], "halved");
    set(&mut s, "depth", "10 mm");
    is_shown(&s, &[("Bar", one, 0, 10_000), ("Bar (1)", two, 0, 4_000), ("Bar (1)'", 0, 0, 4_000)], "cut through");
}

/// A component made of the piece that was taken off a bar. A slot from before that, in that piece, is
/// then cut through, and what it parts from the piece is one of the bar: it stays, and the step names
/// it, also where the bar had been removed. In a bar of 100 x 20 x 10 mm:
/// - halved at x = 50, a slot at x = 70 to 80 leaves 4000 mm³ on each side of it;
/// - cut at x = 60 to 70, one at x = 88 to 92 leaves 18 x 20 x 10 = 3600 and 8 x 20 x 10 = 1600 mm³.
///
/// The pieces beside the moved one were left on purpose, and so was what a later slot parts of those.
#[test]
fn what_a_slot_parts_from_a_moved_piece_is_named() {
    for (halved, removed) in [(true, false), (true, true), (false, false), (false, true)] {
        let what = format!("halved: {halved}, the bar removed: {removed}");
        let mut s = if halved { halved_bar() } else { bar(100, "5 mm") };
        if !halved {
            slot(&mut s, 88, 4, "depth");
            slot(&mut s, 60, 10, "10 mm");
        }
        if removed {
            run(&mut s, "solid.remove", json!({"bodies": ["Bar"]}));
        }
        let part = raised(&mut s, "Bar (1)");
        let (rest, whole, moved, parted, name) =
            if halved { (10_000, 9_000, 4_000, 4_000, "Bar (1)'") } else { (12_000, 5_600, 1_600, 3_600, "Bar (2)") };
        let other = (!removed).then_some(("Bar", 0, 0, rest));
        let stand = |pieces: &[(&'static str, u64, i64, i64)]| other.into_iter().chain(pieces.iter().copied()).collect::<Vec<_>>();
        is_shown(&s, &stand(&[("Bar (1)", part, 100, whole)]), &what);
        assert_eq!(pieces_left(&s), Some(vec!["Bar".to_string()]), "{what}");
        let step = transfer_id(&s);
        assert_eq!(note(&mut s, step), None, "{what}: it was meant");
        set(&mut s, "depth", "10 mm");
        is_shown(&s, &stand(&[("Bar (1)", part, 100, moved), (name, 0, 0, parted)]), &what);
        is_said_to_leave(&mut s, &format!("`{name}`"));
    }

    let mut s = bar(100, "5 mm");
    slot(&mut s, 20, 5, "10 mm");
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Slot"], "count1": 2, "spacing1": 25, "dir1": [1, 0, 0]}));
    slot(&mut s, 70, 10, "depth");
    let part = raised(&mut s, "Bar (1)");
    let (moved, beside) = (("Bar (1)", part, 100, 4_000), ("Bar (2)", 0, 0, 4_000));
    is_shown(&s, &[("Bar", 0, 0, 9_000), moved, beside], "in three");
    assert_eq!(pieces_left(&s), Some(["Bar", "Bar (2)"].map(str::to_string).to_vec()));
    let step = transfer_id(&s);
    assert_eq!(note(&mut s, step), None, "both were left on purpose");
    set(&mut s, "depth", "10 mm");
    is_shown(&s, &[("Bar", 0, 0, 4_000), moved, beside, ("Bar (3)", 0, 0, 4_000)], "in four");
    assert_eq!(note(&mut s, step), None, "it was part of one left on purpose");
}

/// What a cut keeps of the material it removes, from x = 60 on, is no part of the bar either.
#[test]
fn the_material_a_cut_kept_stays_out() {
    let cut = json!({"corner": [60, -5, -5], "length": 50, "width": 30, "height": 20, "operation": "cut", "targets": ["Bar"], "keep_removed": true});
    let mut s = bar_apart("solid.box", cut);
    let part = raised(&mut s, "Bar");
    is_shown(&s, &[("Bar", part, 100, 12_000), ("Body1", 0, 0, 7_000)], "cut off");
    assert_eq!(pieces_left(&s), Some(vec!["Body1".to_string()]));
    set(&mut s, "depth", "10 mm");
    is_shown(&s, &[("Bar", part, 100, 12_000), ("Bar (1)", 0, 0, 4_000), ("Body1", 0, 0, 2_000)], "cut through");
    is_said_to_leave(&mut s, "`Bar (1)`, `Body1`");
}

/// The copies a pattern makes of a body with a cut are numbered after it and are no pieces of it: a
/// leg of 20 x 20 x 10 - 5 x 5 x 10 = 3750 mm³ put into a component takes no other leg along, nor one
/// that the pattern makes later. Nor does the larger part of a leg cut in two, 2000 of 3000 mm³, and
/// the copies of its smaller part are pieces of those legs. A model saved by 0.80.0 counts all these
/// as pieces of the first leg, and is read without that.
#[test]
fn the_copies_of_a_body_are_not_its_pieces() {
    for (through, older) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("cut in two: {through}, older: {older}");
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10, "name": "Block", "body_name": "Leg"}));
        let (corner, width) = if through { ([5, -5, 0], 30) } else { ([5, 5, 0], 5) };
        let cut = json!({"corner": corner, "length": 5, "width": width, "height": 10, "operation": "cut", "targets": ["Leg"], "name": "Cut"});
        let cut = run(&mut s, "solid.box", cut)["feature"].as_u64().unwrap();
        let pattern = json!({"features": ["Block", "Cut"], "count1": "n", "spacing1": 40, "dir1": [1, 0, 0]});
        let pattern = run(&mut s, "solid.pattern.rectangular", pattern)["feature"].as_u64().unwrap();
        if older {
            let record = |step: u64, pieces: &[&str]| json!([step, {"cut_split": [["Leg", pieces]]}]);
            let records = if through {
                vec![record(cut, &["Leg", "Leg (1)"]), record(pattern, &["Leg", "Leg (2)", "Leg (2) (1)"])]
            } else {
                vec![record(pattern, &["Leg", "Leg (2)"])]
            };
            let mut saved = s.model.saved(&s.doc).unwrap();
            for state in saved.records["states"].as_array_mut().unwrap() {
                state["feature_notes"] = json!([[0, records.len()]]);
            }
            saved.records["feature_notes"] = json!(records);
            s = Session::opened((*s.doc).clone(), Some(&saved));
            assert_eq!(s.model.last_recomputed, 0, "taken from the file");
        }
        assert_eq!(note(&mut s, pattern), None, "{what}");
        let part = raised(&mut s, "Leg");
        assert_eq!(pieces_left(&s).unwrap(), if through { vec!["Leg (1)"] } else { Vec::new() }, "{what}");
        let (each, rest) = if through { (2_000, 1_000) } else { (3_750, 0) };
        let mut legs = vec![("Leg", part, 100, each), ("Leg (1)", 0, 0, rest), ("Leg (2)", 0, 0, each), ("Leg (2) (1)", 0, 0, rest)];
        let there = |legs: &[(&'static str, u64, i64, i64)]| legs.iter().copied().filter(|leg| leg.3 > 0).collect::<Vec<_>>();
        is_shown(&s, &there(&legs), &what);
        set(&mut s, "n", "3");
        legs.extend([("Leg (3)", 0, 0, each), ("Leg (3) (1)", 0, 0, rest)]);
        is_shown(&s, &there(&legs), &what);
        let step = transfer_id(&s);
        assert_eq!(note(&mut s, step), None, "{what}");
    }
}

/// A pattern or mirror that joins its copies leaves one that no longer reaches the body as a body of
/// its own. It is another leg and no piece, whether or not the legs have a hole. It was part of what
/// was moved, though, so the step names it. Two legs of 40 x 20 x 10 mm in one become two of 10.
#[test]
fn a_joined_copy_that_comes_apart_later_stays_and_is_named() {
    let pattern = |features: &[&str]| json!({"features": features, "count1": 2, "spacing1": 20, "dir1": [1, 0, 0], "join": true});
    let mirror = json!({"bodies": ["Leg"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "combine": true});
    for (command, params, each) in [
        ("solid.pattern.rectangular", pattern(&["Block"]), 2_000),
        ("solid.pattern.rectangular", pattern(&["Block", "Bore"]), 1_750),
        ("solid.mirror", mirror, 2_000),
    ] {
        let what = format!("{command} {params}");
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "long", "expression": "20 mm"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "long", "width": 20, "height": 10, "name": "Block", "body_name": "Leg"}));
        if each == 1_750 {
            let bore = json!({"corner": [2, 5, 0], "length": 5, "width": 5, "height": 10, "operation": "cut", "targets": ["Leg"], "name": "Bore"});
            run(&mut s, "solid.box", bore);
        }
        run(&mut s, command, params);
        let copier = s.doc.features.last().unwrap().id;
        let part = raised(&mut s, "Leg");
        is_shown(&s, &[("Leg", part, 100, 4_000 + 2 * each)], &what);
        assert_eq!(pieces_left(&s), Some(Vec::new()), "{what}");
        set(&mut s, "long", "10 mm");
        is_shown(&s, &[("Leg", part, 100, each), ("Leg (2)", 0, 0, each)], &what);
        assert_eq!(note(&mut s, copier), None, "no cut split the leg: {what}");
        is_said_to_leave(&mut s, "`Leg (2)`");
    }
}

/// Where only a copy was left, joined or not, a piece of the leg itself goes along: 1000 of 3000 mm³.
#[test]
fn a_piece_goes_along_where_only_a_copy_was_left() {
    for join in [true, false] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "depth", "expression": "5 mm"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10, "name": "Block", "body_name": "Leg"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Block"], "count1": 2, "spacing1": 40, "dir1": [1, 0, 0], "join": join}));
        let slot = json!({"corner": [5, -5, 0], "length": 5, "width": 30, "height": "depth", "operation": "cut", "targets": ["Leg"]});
        run(&mut s, "solid.box", slot);
        let part = raised(&mut s, "Leg");
        is_shown(&s, &[("Leg", part, 100, 3_500), ("Leg (2)", 0, 0, 4_000)], "two legs");
        set(&mut s, "depth", "10 mm");
        is_shown(&s, &[("Leg", part, 100, 2_000), ("Leg (1)", part, 100, 1_000), ("Leg (2)", 0, 0, 4_000)], "cut through");
        let step = transfer_id(&s);
        assert_eq!(note(&mut s, step), None, "joined: {join}");
    }
}

/// What a slot repeated with a boss leaves of the bar is pieces, and no copies, also where the
/// pattern joins its copies.
#[test]
fn a_slot_repeated_with_join_still_splits_the_bar() {
    let mut s = bar(100, "5 mm");
    slot(&mut s, 20, 5, "10 mm");
    let boss = json!({"corner": [30, 5, 10], "length": 4, "width": 4, "height": 4, "operation": "join", "targets": ["Bar"], "name": "Boss"});
    run(&mut s, "solid.box", boss);
    let pattern = json!({"features": ["Slot", "Boss"], "count1": 3, "spacing1": 25, "dir1": [1, 0, 0], "join": true});
    let pattern = run(&mut s, "solid.pattern.rectangular", pattern)["feature"].as_u64().unwrap();
    let said = note(&mut s, pattern).unwrap();
    assert!(said.contains("the cut split `Bar` into 5 bodies"), "{said}");
}

/// A slot that a mirror repeats splits pieces off the bar too. `combine`, which joins mirrored bodies
/// to those they are made of, makes no copies of them: also where a later cut has changed one, and
/// taken 4 x 4 x 10 = 160 of its 4000 mm³.
#[test]
fn the_pieces_that_a_mirrored_slot_splits_off_go_along() {
    let mut s = bar(100, "5 mm");
    slot(&mut s, 20, 5, "depth");
    let mirror = json!({"features": ["Slot"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}, "combine": true});
    run(&mut s, "solid.mirror", mirror);
    run(&mut s, "solid.box", json!({"corner": [88, 8, 0], "length": 4, "width": 4, "height": 10, "operation": "cut"}));
    let part = raised(&mut s, "Bar");
    is_shown(&s, &[("Bar", part, 100, 18_840)], "as made");
    set(&mut s, "depth", "10 mm");
    is_shown(&s, &[("Bar", part, 100, 10_000), ("Bar (1)", part, 100, 4_000), ("Bar (2)", part, 100, 3_840)], "cut through");
    let step = transfer_id(&s);
    assert_eq!(note(&mut s, step), None);
}

/// A component made of one piece of a bar: when a cut then leaves other pieces, their names are
/// handed out anew, and which of them was part of the piece that was moved isn't known. All that the
/// component did not get stay where they are, and the step names them. In a bar of 100 x 20 x 10 mm:
/// - two slots leave three pieces. With a third at x = 70 to 75, the piece at x = 25 to 45 changes
///   from `Bar (2)` to `Bar (3)`;
/// - a slot before the one that goes through is cut through as well. The piece at x = 70 to 100 is
///   `Bar (2)` then, which was `Bar (1)`;
/// - one slot is made shallow and the other cut through. `Bar (1)` is at x = 70 to 100 then, which
///   was at x = 0 to 20.
#[test]
fn a_new_piece_of_a_body_already_in_pieces_stays_and_is_named() {
    type Bodies = &'static [(&'static str, i64)];
    let cases: [(&str, Bodies, Bodies); 3] = [
        (
            "repeated",
            &[("Bar", 10_000), ("Bar (1)", 4_000), ("Bar (2)", 4_000)],
            &[("Bar", 4_000), ("Bar (1)", 4_000), ("Bar (2)", 5_000), ("Bar (3)", 4_000)],
        ),
        ("deeper", &[("Bar", 11_500), ("Bar (1)", 6_000)], &[("Bar", 7_000), ("Bar (1)", 4_000), ("Bar (2)", 6_000)]),
        ("the other", &[("Bar", 14_000), ("Bar (1)", 4_000)], &[("Bar", 11_500), ("Bar (1)", 6_000)]),
    ];
    for (case, before, after) in cases {
        let mut s = bar(100, "5 mm");
        let (name, more) = if case == "repeated" { ("n", "3") } else { ("depth", "10 mm") };
        if case == "repeated" {
            run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
            slot(&mut s, 20, 5, "10 mm");
            run(&mut s, "solid.pattern.rectangular", json!({"features": ["Slot"], "count1": "n", "spacing1": 25, "dir1": [1, 0, 0]}));
        } else {
            let (early, late) = if case == "deeper" { ("depth", "10 mm") } else { ("15 mm - depth", "depth") };
            slot(&mut s, 20, 5, early);
            slot(&mut s, 60, 10, late);
        }
        let part = raised(&mut s, "Bar");
        let step = transfer_id(&s);
        // The piece that has the bar's name is in the component, and the others where they were.
        let stand = |bodies: Bodies| -> Vec<(&str, u64, i64, i64)> {
            bodies.iter().map(|(name, volume)| if *name == "Bar" { (*name, part, 100, *volume) } else { (*name, 0, 0, *volume) }).collect()
        };
        let others = |bodies: Bodies| -> Vec<&str> { bodies.iter().map(|(name, _)| *name).filter(|name| *name != "Bar").collect() };
        is_shown(&s, &stand(before), case);
        assert_eq!(pieces_left(&s).unwrap(), others(before), "{case}");
        assert_eq!(note(&mut s, step), None, "{case}: these were left on purpose");

        set(&mut s, name, more);
        is_shown(&s, &stand(after), case);
        is_shown(&reopened(&s), &stand(after), case);
        let others = others(after);
        is_said_to_leave(&mut s, &others.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", "));

        // What the step says to do: one goes along, and the others are left on purpose.
        let (one, rest) = others.split_last().unwrap();
        run(&mut s, "timeline.edit", json!({"feature": step, "set": {"bodies": ["Bar", one], "pieces_left": rest}}));
        let moved = stand(after).into_iter().map(|b| if b.0 == *one { (b.0, part, 100, b.3) } else { b });
        is_shown(&s, &moved.collect::<Vec<_>>(), case);
        assert_eq!(note(&mut s, step), None, "{case}");
    }
}

/// A piece cut off a bar and used up, by a Remove or a Join, before a component was made of the bar
/// was not part of what was moved: with that step switched off it comes back where it was. What a
/// later slot splits off the bar was, and goes along: 2000 of 5000 mm³. So with a Combine, which uses
/// up its tool and leaves as many bodies as there were. A model saved by 0.80.0 has no record that
/// this Combine cut the bar in two.
#[test]
fn a_piece_used_up_before_the_component_was_made_keeps_none_back() {
    for (joined, combined, older) in [(false, false, false), (true, false, false), (false, true, false), (false, true, true)] {
        let what = format!("joined: {joined}, combined: {combined}, older: {older}");
        let mut s = bar(60, "5 mm");
        if combined {
            run(&mut s, "solid.box", json!({"corner": [30, -5, 0], "length": 10, "width": 30, "height": 10, "body_name": "Tool"}));
            let cut = run(&mut s, "solid.combine", json!({"target": "Bar", "tools": ["Tool"], "operation": "cut"}));
            let cut = cut["feature"].as_u64().unwrap();
            assert!(note(&mut s, cut).unwrap().contains("split `Bar` into 2 bodies"), "{what}");
        } else {
            slot(&mut s, 30, 10, "10 mm");
        }
        // (the block the piece is joined to: 4000 mm³ of its own)
        let stop = |volume: i64| joined.then_some(("Stop", 0, 0, volume));
        if joined {
            run(&mut s, "solid.box", json!({"corner": [60, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Stop"}));
            run(&mut s, "solid.combine", json!({"target": "Stop", "tools": ["Bar (1)"], "operation": "join", "name": "Use up"}));
        } else {
            run(&mut s, "solid.remove", json!({"bodies": ["Bar (1)"], "name": "Use up"}));
        }
        if older {
            let mut saved = s.model.saved(&s.doc).unwrap();
            saved.records.as_object_mut().unwrap().remove("feature_notes");
            for state in saved.records["states"].as_array_mut().unwrap() {
                state.as_object_mut().unwrap().remove("feature_notes");
            }
            s = Session::opened((*s.doc).clone(), Some(&saved));
            assert_eq!(s.model.last_recomputed, 0, "taken from the file");
        }
        slot(&mut s, 10, 5, "depth");
        let part = raised(&mut s, "Bar");
        assert_eq!(pieces_left(&s), Some(vec!["Bar (1)".to_string()]), "{what}");
        let expect = |s: &Session, bodies: &[(&'static str, u64, i64, i64)], volume: i64| {
            is_shown(s, &bodies.iter().copied().chain(stop(volume)).collect::<Vec<_>>(), &what);
        };
        expect(&s, &[("Bar", part, 100, 5_500)], 8_000);
        set(&mut s, "depth", "10 mm");
        expect(&s, &[("Bar", part, 100, 3_000), ("Bar (1)", part, 100, 2_000)], 8_000);
        run(&mut s, "timeline.suppress", json!({"feature": "Use up", "suppressed": true}));
        expect(&s, &[("Bar", part, 100, 3_000), ("Bar (1)", 0, 0, 4_000), ("Bar (2)", part, 100, 2_000)], 4_000);
        let step = transfer_id(&s);
        assert_eq!(note(&mut s, step), None, "{what}");
    }
}

/// Not so with a slot before the cut that made the offcut. It can be in the offcut, as here, and then
/// splits 8 x 20 x 10 = 1600 mm³ off that. The piece stays, and the step names it.
#[test]
fn a_piece_of_a_used_up_offcut_stays_out() {
    let mut s = bar(100, "5 mm");
    slot(&mut s, 88, 4, "depth");
    slot(&mut s, 80, 5, "10 mm");
    run(&mut s, "body.rename", json!({"body": "Bar (1)", "name": "Offcut"}));
    run(&mut s, "solid.remove", json!({"bodies": ["Offcut"]}));
    let part = raised(&mut s, "Bar");
    is_shown(&s, &[("Bar", part, 100, 16_000)], "the offcut is gone");
    set(&mut s, "depth", "10 mm");
    is_shown(&s, &[("Bar", part, 100, 16_000), ("Bar (1)", 0, 0, 1_600)], "cut through");
    is_said_to_leave(&mut s, "`Bar (1)`");
}

/// A step made once the piece is in the component finds it there: a hole that is now in the piece is
/// repeated and mirrored in it, and an edge of it is rounded, as where both pieces were put into the
/// component by name. Each 4 mm hole takes 40π of the 4000 mm³, and the 2 mm round 40 - 10π.
#[test]
fn a_step_made_later_finds_the_piece_in_the_component() {
    let hole = 40.0 * std::f64::consts::PI;
    let steps = [
        ("solid.pattern.rectangular", json!({"features": ["Hole"], "count1": 2, "spacing1": 8, "dir1": [0, 1, 0]}), hole),
        ("solid.mirror", json!({"features": ["Hole"], "plane": {"origin": [0, 10, 0], "normal": [0, 1, 0]}}), hole),
        ("solid.fillet", json!({"edges": [[60, 20, 105]], "radius": 2, "body": "Bar (1)"}), 40.0 - hole / 4.0),
    ];
    for (command, params, taken) in steps {
        for named in [true, false] {
            let what = format!("{command}, both pieces named: {named}");
            let mut s = bar(60, if named { "10 mm" } else { "5 mm" });
            slot(&mut s, 30, 10, "depth");
            run(&mut s, "solid.hole", json!({"position": [50, 5, 10], "direction": [0, 0, -1], "diameter": 4, "name": "Hole"}));
            let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
            let bodies = if named { json!(["Bar", "Bar (1)"]) } else { json!(["Bar"]) };
            run(&mut s, "component.move_bodies", json!({"bodies": bodies, "component": part}));
            raise(&mut s, part);
            set(&mut s, "depth", "10 mm");
            run(&mut s, command, params.clone());
            for r in &s.model.results {
                assert!(r.error.is_none(), "{what}, {}: {:?}", r.name, r.error);
            }
            let state = s.world_state().unwrap();
            let piece = state.body("Bar (1)").unwrap();
            let (low, volume) = (piece.body.exact_bounds().unwrap().min.z, solidcraft_kernel::measure(&piece.body).unwrap().volume);
            assert_eq!(piece.component, part, "{what}");
            assert!((low - 100.0).abs() < 1e-6 && (volume - (4_000.0 - hole - taken)).abs() < 1e-3, "{what}: at z {low}, {volume} mm³");
        }
    }
}

/// A design saved without the list of pieces opens as it was, with the piece where it was left. Its
/// step names the piece, as information and not as a warning, and either edit it gives is taken.
#[test]
fn a_saved_transfer_says_which_piece_it_leaves() {
    let (mut s, part) = raised_bar(false, "5 mm");
    let step = transfer_id(&s);
    if let FeatureKind::BodyTransfer { pieces_left, .. } = &mut s.doc_mut().feature_mut(step).unwrap().kind {
        *pieces_left = None;
    }
    assert!(!s.doc.to_json().contains("pieces_left"));
    let mut s = reopened(&s);
    assert_eq!(note(&mut s, step), None, "there is no piece yet");
    set(&mut s, "depth", "10 mm");
    let apart = [("Bar", part, 100, 6_000), ("Bar (1)", 0, 0, 4_000)];
    is_shown(&s, &apart, "made deeper");
    for opened in [false, true] {
        if opened {
            s = reopened(&s);
        }
        is_shown(&s, &apart, "nothing is moved");
        is_said_to_leave(&mut s, "`Bar (1)`");
        let said = note(&mut s, step).unwrap();
        assert!(said.contains("set its `pieces_left` to [] to take them, or to their names to keep them there"), "{said}");
    }
    let both = [("Bar", part, 100, 6_000), ("Bar (1)", part, 100, 4_000)];
    for (left, expected) in [(json!(["Bar (1)"]), &apart), (json!([]), &both)] {
        run(&mut s, "timeline.edit", json!({"feature": step, "set": {"pieces_left": left}}));
        is_shown(&s, expected, "with the edit the step names");
        assert_eq!(note(&mut s, step), None);
    }
    for refused in [json!(["  "]), json!(["Bar\n(1)"])] {
        assert!(s.execute("timeline.edit", &json!({"feature": step, "set": {"pieces_left": refused}})).is_err());
        is_shown(&s, &both, "the step is as it was");
    }
}
