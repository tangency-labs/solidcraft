use cad_geom::det;
use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

#[test]
fn linked_sketch_points_keep_separate_capture_poses_through_copy_and_component_moves() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"SourcePart", "grounded":false}));
    let source = run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Source"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[2,3], "radius":1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence":"SourcePart", "translate":[20,0,0], "capture":true}));
    run(&mut s, "component.create", json!({"name":"Part", "parent":"root", "grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part", "translate":[10,0,0], "capture":true}));
    let profile = run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Profile"}))["sketch"].as_u64().unwrap();
    let reference = json!({"refs":[{"sketch":"Source", "point":"c1.center"}]});
    run(&mut s, "sketch.project", reference.clone());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part", "translate":[0,5,0], "capture":true}));
    run(&mut s, "sketch.edit", json!({"sketch":"Profile"}));
    run(&mut s, "sketch.project", reference);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part", "translate":[0,5,0], "capture":true}));
    run(&mut s, "occurrence.move", json!({"occurrence":"SourcePart", "translate":[7,0,0], "capture":true}));
    let points = |s: &Session, id| {
        let state = s.model.state();
        let ss = state.sketch(id).unwrap();
        let frame = s.doc.component_transform(s.doc.feature(id).unwrap().component);
        ss.sketch
            .links
            .iter()
            .map(|link| {
                assert!(!link.lost);
                let point = ss.sketch.points[ss.sketch.link_points(&link.id)[0]].pos;
                solidcraft_doc::apply_point(&frame, ss.plane.to_world(point))
            })
            .collect::<Vec<_>>()
    };
    let captured = [cad_values::Vec3::new(22., 13., 0.), cad_values::Vec3::new(22., 8., 0.)];
    // A sketch in the root reads its sources live: both points sit on the source (#27441).
    let live = [cad_values::Vec3::new(29., 3., 0.); 2];
    let check = |s: &Session, id, expected: [cad_values::Vec3; 2]| {
        let actual = points(s, id);
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(expected) {
            assert!(actual.dist(expected) < 1e-6, "{actual:?} != {expected:?}");
        }
    };
    check(&s, profile, captured);
    run(&mut s, "timeline.copy", json!({"features":["Profile"]}));
    run(&mut s, "timeline.paste", json!({"component":"root"}));
    let copied = s.doc.features.last().unwrap().id;
    check(&s, copied, live);
    // Moving either definition changes local frames, not the geometry the captured reference means.
    run(&mut s, "component.move_features", json!({"features":[source], "component":"Part"}));
    check(&s, profile, captured);
    check(&s, copied, live);
    run(&mut s, "component.move_features", json!({"features":[profile], "component":"root"}));
    check(&s, profile, live);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, profile, live);
    check(&reopened, copied, live);
}

fn sketch_on_another_parts_plane(paste: bool) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Source", "grounded":false}));
    run(&mut s, "construct.plane.offset", json!({"base":"XY", "offset":5, "name":"Guide"}));
    run(&mut s, "component.create", json!({"name":"Part", "parent":"root", "grounded":false}));
    // Exercise a direct plane on move and one beneath a flip on paste.
    let profile = run(&mut s, "sketch.create", json!({"plane":"Guide", "name":"Profile", "flip":paste}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[4,6], "radius":1}));
    run(&mut s, "sketch.finish", json!({}));
    let copy = |s: &mut Session, id: u64, params: Value| {
        run(s, "timeline.copy", json!({"features":[id]}));
        run(s, "timeline.paste", params)["pasted"][0]["id"].as_u64().unwrap()
    };
    let transfer = |s: &mut Session, id: u64| {
        if paste {
            copy(s, id, json!({"component":"root"}))
        } else {
            run(s, "component.move_features", json!({"features":[id], "component":"root"}));
            id
        }
    };

    let mut picks = Session::new((*s.doc).clone());
    run(&mut picks, "solid.box", json!({"corner":[0,0,8], "length":60, "width":20, "height":10, "body_name":"Block"}));
    // A pick on the long edge stays at its world X. The box spans Z = 8..18, so only
    // the shifted plane at Z = 12 cuts it, not the original plane at Z = 5.
    let destination = if paste { "root" } else { "Part" };
    let picked = copy(&mut picks, profile, json!({"component":destination, "translate":[10,3,0]}));
    run(&mut picks, "sketch.edit", json!({"sketch":picked}));
    run(&mut picks, "sketch.line", json!({"points":[{"on_edge":[42,0,18]}, [32,-14]], "ids":["picked"]}));
    run(&mut picks, "sketch.finish", json!({}));
    let state = picks.model.state();
    let ss = state.sketch(picked).unwrap();
    let start = ss.plane.to_world(ss.sketch.point_by_ref("picked.start").unwrap().pos);
    assert!(start.dist(cad_values::Vec3::new(42., 0., 5.)) < 1e-6, "{start:?}");

    let section = copy(&mut picks, profile, json!({"component":destination, "translate":[10,3,7]}));
    run(&mut picks, "sketch.edit", json!({"sketch":section}));
    let cut = run(&mut picks, "sketch.intersect", json!({"refs":[{"body":"Block"}]}));
    assert_eq!(ids(&cut["links"][0]["curves"]).len(), 4, "{cut}");
    run(&mut picks, "sketch.finish", json!({}));

    // A translation requested before, during or after transfer stays separate from the capture.
    let in_part = copy(&mut s, profile, json!({"component":"Part", "translate":[2,3,10]}));
    let direct = copy(&mut s, profile, json!({"component":"root", "translate":[2,3,10]}));
    s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let earlier = transfer(&mut s, in_part);
    let root = transfer(&mut s, profile);
    let later = copy(&mut s, root, json!({"component":"root", "translate":[2,3,10]}));
    let repeated = copy(&mut s, direct, json!({"component":"root"}));
    let check_copies = |s: &Session, z: f64| {
        for id in [earlier, direct, later, repeated] {
            let origin = s.model.state().sketch(id).unwrap().plane.origin;
            assert_eq!([origin.x, origin.y, origin.z], [2., 3., z], "translated sketch {id}");
        }
    };
    check_copies(&s, 15.);
    run(&mut s, "occurrence.move", json!({"occurrence":"Source", "translate":[0,0,10], "capture":true}));
    run(&mut s, "timeline.edit", json!({"feature":"Guide", "set":{"plane.distance":"8"}}));
    let check = |s: &Session| {
        check_copies(s, 28.);
        let state = s.model.state();
        // In the root the plane moves with Source. In Part only the plane's own offset changes.
        let z = state.sketch(root).unwrap().plane.origin.z;
        assert!((z - 18.).abs() < 1e-6, "root sketch at z={z}");
        if paste {
            let z = state.sketch(profile).unwrap().plane.origin.z;
            assert!((z - 8.).abs() < 1e-6, "original sketch at z={z}");
        }
    };
    check(&s);
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    run(&mut s, "sketch.redefine", json!({"sketch":repeated, "plane":"XY"}));
    assert_eq!(s.model.state().sketch(repeated).unwrap().plane.origin, cad_values::Vec3::ZERO);
}

#[test]
fn sketch_moved_into_the_root_follows_its_construction_plane() {
    sketch_on_another_parts_plane(false);
}

#[test]
fn sketch_pasted_into_the_root_follows_its_construction_plane() {
    sketch_on_another_parts_plane(true);
}

#[test]
fn moving_or_pasting_a_root_sketch_into_a_part_captures_new_foreign_references() {
    for paste in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Source"}));
        run(&mut s, "sketch.circle.center", json!({"center":[10,0], "radius":2}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "construct.plane.offset", json!({"base":"XY", "offset":0, "name":"Guide"}));
        let mut profile = run(&mut s, "sketch.create", json!({"plane":"Guide", "name":"Profile"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs":[{"sketch":"Source", "curve":"c1"}]}));
        run(&mut s, "sketch.circle.center", json!({"center":[5,0], "radius":1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.create", json!({"name":"Part", "grounded":false}));
        if paste {
            run(&mut s, "timeline.copy", json!({"features":["Profile"]}));
            run(&mut s, "timeline.paste", json!({"component":"Part"}));
            profile = s.doc.features.last().unwrap().id;
        } else {
            run(&mut s, "component.move_features", json!({"features":["Profile"], "component":"Part"}));
        }
        run(&mut s, "joint.as_built", json!({"type":"revolute", "name":"Hinge", "a":0, "b":"Part"}));
        run(&mut s, "joint.drive", json!({"joint":"Hinge", "value":90}));
        let check = |s: &Session| {
            let state = s.model.state();
            let ss = state.sketch(profile).unwrap();
            let frame = s.doc.component_transform(s.doc.feature(profile).unwrap().component);
            for (curve, y) in ss.sketch.curves.iter().zip([10., 5.]) {
                let solidcraft_sketch::CurveKind::Circle { c, .. } = curve.kind else { panic!("expected circle") };
                let center = solidcraft_doc::apply_point(&frame, ss.plane.to_world(ss.sketch.points[c].pos));
                assert!(center.dist(cad_values::Vec3::new(0., y, 0.)) < 1e-6, "paste={paste}: {center:?}");
            }
        };
        check(&s);
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    }
}

#[test]
fn pasted_sketch_reference_uses_a_sources_pending_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"SourcePart", "grounded":false}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Source"}));
    run(&mut s, "sketch.circle.center", json!({"center":[2,3], "radius":1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Profile"}));
    run(&mut s, "sketch.project", json!({"refs":[{"sketch":"Source", "point":"c1.center"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name":"Part", "parent":"root", "grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":"SourcePart", "translate":[7,0,0], "capture":false}));
    assert!(!s.pending_moves.is_empty());
    run(&mut s, "timeline.copy", json!({"features":["Profile"]}));
    run(&mut s, "timeline.paste", json!({"component":"Part"}));
    let id = s.doc.features.last().unwrap().id;
    let state = s.model.state();
    let ss = state.sketch(id).unwrap();
    let link = &ss.sketch.links[0];
    let point = ss.plane.to_world(ss.sketch.points[ss.sketch.link_points(&link.id)[0]].pos);
    assert!(point.dist(cad_values::Vec3::new(9., 3., 0.)) < 1e-6, "{point:?}");
}

#[test]
fn a_singly_placed_bodys_projections_keep_following_pending_moves() {
    for reference in [json!({"edge":[25,0,10]}), json!({"face":[25,5,10]}), json!({"vertex":[20,0,10]}), json!({})] {
        for explicit_path in [false, true] {
            let mut s = Session::default();
            let part = run(&mut s, "component.create", json!({"name":"SourcePart","grounded":false}));
            let occurrence = part["occurrence"].as_u64().unwrap();
            run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"SourceBody"}));
            run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[20,0,0]}));
            run(&mut s, "component.activate", json!({"component":0}));
            let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Receiver"}))["sketch"].as_u64().unwrap();
            let mut picked = reference.clone();
            picked["body"] = json!("SourceBody");
            if explicit_path {
                picked["path"] = json!([occurrence]);
            }
            let result = run(&mut s, "sketch.project", json!({"refs":[picked]}));
            let link = result["links"][0]["link"].as_str().unwrap().to_string();
            assert!(s.doc.sketch(sketch).unwrap().link(&link).unwrap().placement.is_none(), "{picked}");
            run(&mut s, "sketch.finish", json!({}));
            let points = |s: &Session| {
                let mut current = s.doc.sketch(sketch).unwrap().clone();
                let warnings = super::refresh(s, &s.doc, sketch, &mut current);
                assert!(warnings.is_empty(), "{picked}: {warnings:?}");
                assert!(!current.link(&link).unwrap().lost, "{picked}");
                current.link_points(&link).into_iter().map(|point| (current.points[point].id.clone(), current.points[point].pos)).collect::<Vec<_>>()
            };
            let before = points(&s);
            assert!(!before.is_empty(), "{picked}");
            run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[0,7,0],"capture":false}));
            assert!(!s.pending_moves.is_empty());
            let pending = points(&s);
            assert_eq!(before.len(), pending.len());
            for ((old_id, old), (new_id, new)) in before.iter().zip(&pending) {
                assert_eq!(old_id, new_id, "pending motion preserves point identity: {picked}");
                assert!((new.x - old.x).abs() < 1e-6 && (new.y - old.y - 7.0).abs() < 1e-6, "{picked}: {old:?} -> {new:?}");
            }
            run(&mut s, "component.capture_position", json!({}));
            let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            for current in [&s, &opened] {
                let captured = points(current);
                assert_eq!(pending.len(), captured.len());
                for ((old_id, old), (new_id, new)) in pending.iter().zip(captured) {
                    assert_eq!(old_id, &new_id);
                    assert!(old.dist(new) < 1e-6, "capture and reopen retain the pending position: {picked}: {old:?} -> {new:?}");
                }
            }
        }
    }
}

/// Whether a picked body is singly placed agrees with counting `Document::placements` (#24011):
/// pattern copies behind the timeline marker are not placements, and the deepest path the walk
/// gives (`MAX_PLACEMENT_DEPTH + 1` occurrences) is one.
#[test]
fn a_singly_placed_component_is_counted_as_the_placement_walk_counts_it() {
    let by_walk = |doc: &solidcraft_doc::Document, c: u64| doc.placements().iter().filter(|(p, ..)| *p == c).take(2).count() == 1;

    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Unit"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pattern = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Unit"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    let feature = pattern["feature"].as_u64().unwrap();
    let copy = pattern["occurrences"][0].as_u64().unwrap();
    let unit = s.doc.occurrences.iter().find(|o| o.id == copy).unwrap().component;
    assert!(!by_walk(&s.doc, unit));
    assert!(!super::is_singly_placed(&s.doc, unit));
    let marker = s.doc.feature_index(feature).unwrap();
    run(&mut s, "timeline.roll_to", json!({"position": marker}));
    assert!(by_walk(&s.doc, unit), "the rolled-back copy is not a placement");
    assert!(super::is_singly_placed(&s.doc, unit), "the rolled-back copy is not a placement");

    // A chain of nested components `levels` deep, its last component also placed in the root.
    for levels in [solidcraft_doc::MAX_PLACEMENT_DEPTH, solidcraft_doc::MAX_PLACEMENT_DEPTH + 1, solidcraft_doc::MAX_PLACEMENT_DEPTH + 2] {
        let levels = levels as u64;
        let mut doc = solidcraft_doc::Document::default();
        let occurrence = |id: u64, component: u64, parent: u64| solidcraft_doc::Occurrence {
            id,
            component,
            parent,
            name: format!("O{id}"),
            transform: solidcraft_doc::IDENTITY,
            base_transform: None,
            grounded: false,
            bom_type: None,
            expressed_moves: Vec::new(),
        };
        for component in 1..=levels {
            doc.occurrences.push(occurrence(1000 + component, component, component - 1));
        }
        doc.occurrences.push(occurrence(5000, levels, 0));
        assert_eq!(super::is_singly_placed(&doc, levels), by_walk(&doc, levels), "a chain {levels} deep");
    }
}

#[test]
fn manual_projection_captures_the_requested_coincident_body_producer() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Control","name":"ControlFeature"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Target","name":"TargetFeature"}));
    let producer = s.doc.find_feature("TargetFeature").unwrap().id;
    let id = run(&mut s, "sketch.create", json!({"plane":"XY","offset":10}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs":[{"body":"Target","face":[1,1,10]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let initial_state = s.model.state();
    let initial = &initial_state.sketch(id).unwrap().sketch.links[0];
    assert_eq!(initial.face_name, Some(format!("F{producer}:+z")));
    assert!(!initial.lost);
    let height = s.doc.find_feature("TargetFeature").unwrap().param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":height,"expression":"20 mm"}));
    let verify = |session: &Session| {
        let state = session.model.state();
        let sk = &state.sketch(id).unwrap().sketch;
        assert!(!sk.links[0].lost);
        assert_eq!(sk.links[0].face_name, Some(format!("F{producer}:+z")));
        assert!(matches!(&sk.links[0].source,solidcraft_sketch::LinkSource::Face{body,at} if body=="Target" && (at.z-20.).abs()<1e-6));
        assert!(sk.points.iter().any(|point| point.pos.x > 19.));
        assert!(sk.points.iter().any(|point| point.pos.y > 19.));
        assert!((session.world_state().unwrap().body("Control").unwrap().mesh().bounds().max.z - 10.).abs() < 1e-6);
    };
    verify(&s);
    verify(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
}

#[test]
fn initial_projection_retains_selected_face_when_closest_point_lands_on_shared_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Target"}));
    let state = s.model.state();
    let body = state.body("Target").unwrap();
    let source = solidcraft_sketch::LinkSource::Face { body: "Target".into(), at: cad_values::Vec3::new(-0.1, 5., 10.5) };
    let resolved = solidcraft_doc::project::resolve(
        &s.doc,
        &std::collections::BTreeMap::new(),
        &state,
        &cad_values::Plane::XY,
        solidcraft_sketch::LinkKind::Project,
        &source,
    )
    .unwrap();
    let index = resolved.face_index.unwrap();
    let expected = solidcraft_doc::naming::face_names(body)[index].clone();
    let solidcraft_sketch::LinkSource::Face { at, .. } = resolved.source else { panic!("not face") };
    assert!(at.x.abs() < 1e-6 && (at.z - 10.).abs() < 1e-6, "closestpoint must be on shared top/wall edge: {at:?}");
    let plane = body.body.face_plane(index).unwrap();
    let id = run(&mut s, "sketch.create", json!({"plane":{"origin":plane.origin,"x_dir":plane.x,"y_dir":plane.y}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs":[{"body":"Target","face":[-0.1,5.,10.5]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let current = s.model.state();
    let sk = &current.sketch(id).unwrap().sketch;
    assert_eq!(sk.links[0].face_name, Some(expected));
    assert!(!sk.links[0].lost);
    assert_eq!(sk.curves.len(), 4);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(reopened.model.state().sketch(id).unwrap().sketch.curves, sk.curves);
}

/// A 40 x 30 x 20 box from a sketch whose width is the user parameter `width`.
fn box_part(s: &mut Session) {
    run(s, "parameters.change", json!({"name": "width", "expression": "40 mm"}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    let r = run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    let start = match sk.curves[0].kind {
        solidcraft_sketch::CurveKind::Line { a, .. } => sk.points[a].id.clone(),
        _ => panic!(),
    };
    run(s, "sketch.constraint.coincident", json!({"a": start, "b": "origin"}));
    run(s, "sketch.dimension", json!({"entities": [l[0]], "value": "width"}));
    run(s, "sketch.dimension", json!({"entities": [l[1]], "value": 30}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 20}));
}

fn inspect(s: &mut Session) -> Value {
    run(s, "sketch.inspect", json!({}))
}

fn linked_curves(si: &Value) -> Vec<Value> {
    si["curves"].as_array().unwrap().iter().filter(|c| c.get("link").is_some()).cloned().collect()
}

#[test]
fn projection_from_a_later_sketch_explains_timeline_order_without_changes() {
    for restore_marker in [Value::Null, json!(false)] {
        let mut s = Session::default();
        let earlier = run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Earlier"}))["sketch"].clone();
        run(&mut s, "sketch.finish", json!({}));
        let later = run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Later"}))["sketch"].clone();
        run(&mut s, "sketch.line", json!({"points":[[0,0],[20,10]], "ids":["source_line"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.edit", json!({"sketch":earlier, "restore_marker":restore_marker}));
        let before = s.doc.to_json();
        let undo = s.undo.len();
        for key in [json!("Later"), later] {
            for entity in [json!({"sketch":key, "curve":"source_line"}), json!({"sketch":key, "point":"source_line.start"})] {
                for command in ["sketch.project", "sketch.intersect", "sketch.include_3d"] {
                    let error = s.execute(command, &json!({"refs":["origin", entity]})).unwrap_err().to_string();
                    assert!(error.contains("sketch `Later` comes after this sketch in the timeline"), "{command}: {error}");
                    assert!(error.contains("Move the source sketch earlier if its dependencies allow, or use a sketch after it"), "{error}");
                    assert!(!error.contains("no longer exists"), "{error}");
                    assert_eq!(s.doc.to_json(), before, "{command} must not change the document");
                    assert_eq!(s.undo.len(), undo, "{command} must not add an undo step");
                    assert_eq!(s.active_sketch, earlier.as_u64());
                }
            }
        }
        for (command, params) in [
            ("sketch.project_to_surface", json!({"curves":[{"sketch":"Later", "curve":"source_line"}], "face":[0,0,0]})),
            ("sketch.intersection_curve", json!({"a":{"sketch":"Later", "curve":"source_line"}, "b":{"body":"unused"}})),
        ] {
            let error = s.execute(command, &params).unwrap_err().to_string();
            assert!(error.contains("sketch `Later` comes after this sketch in the timeline"), "{command}: {error}");
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.undo.len(), undo);
        }
    }
}

#[test]
fn projection_in_place_refuses_later_bodies_and_new_geometry_on_an_earlier_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner":[3,3,10],"length":4,"width":4,"height":2,"operation":"join"}));
    // The new body shares an edge with Base. The fallback for a missing source must not pick Base.
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"corner":[10,0,0],"length":10,"width":10,"height":10,"body_name":"Later","operation":"new"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[30,0,0]}));
    run(&mut s, "sketch.edit", json!({"sketch":sketch,"restore_marker":false}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for source in [
        json!({"body":"Later","edge":[10,5,10]}),
        json!({"body":"Later (Part:2)","face":[45,5,10]}),
        json!({"body":"Later"}),
        json!({"body":"Base","edge":[5,3,12]}),
        json!({"body":"Base","face":[5,5,12]}),
        json!({"body":"Base","vertex":[3,3,12]}),
    ] {
        let error = s.execute("sketch.project", &json!({"refs":["origin",source]})).unwrap_err().to_string();
        assert!(error.contains("comes after the sketch in the timeline"), "{source}: {error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    for (cmd, params) in [
        ("sketch.point", json!({"point":{"body":"Later","vertex":[10,0,10]}})),
        ("sketch.isoparametric_curve", json!({"body":"Base","face":[5,5,12],"direction":"u"})),
    ] {
        let error = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(error.contains("comes after the sketch in the timeline"), "{cmd}: {error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    // The edge on Base itself still exists at the sketch.
    run(&mut s, "sketch.project", json!({"refs":[{"body":"Base","edge":[10,5,10]}]}));
}

#[test]
fn in_place_vertex_snaps_do_not_substitute_a_nearby_earlier_corner() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner":[10,0,9],"length":1,"width":1,"height":1,"operation":"new"}));
    run(&mut s, "sketch.edit", json!({"sketch":sketch,"restore_marker":false}));
    let before = s.doc.to_json();
    for (cmd, params) in [
        ("sketch.project", json!({"refs":[{"vertex":[11,0,10]}]})),
        ("sketch.point", json!({"point":"vertex:11,0,10"})),
        ("sketch.point", json!({"point":{"vertex":[11,0,10]}})),
    ] {
        let error = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(error.contains("comes after the sketch in the timeline"), "{cmd}: {error}");
        assert_eq!(s.doc.to_json(), before);
    }
    run(&mut s, "sketch.point", json!({"point":"vertex:10,0,10"}));
}

#[test]
fn in_place_vertex_snap_checks_the_picked_placement_after_switching_occurrences() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":30,"width":20,"height":10,"body_name":"Base"}));
    let id = run(&mut s, "sketch.create", json!({"plane":{"face":[15,10,10]},"project_edges":false}))["sketch"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner":[3,3,10],"length":4,"width":4,"height":2,"operation":"join"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let other = run(&mut s, "occurrence.copy", json!({"component":"Part","translate":[100,0,0]}))["occurrence"].clone();
    run(&mut s, "sketch.edit", json!({"sketch":id,"restore_marker":false}));
    run(&mut s, "component.activate", json!({"component":"Part","occurrence":other,"path":[other]}));
    assert!(!s.can_link_sketch_vertex("Base", cad_values::Vec3::new(3., 3., 12.)));
    assert!(s.can_link_sketch_vertex("Base", cad_values::Vec3::new(30., 20., 10.)));
}

#[test]
fn projection_uses_timeline_order_after_reordering_sketches() {
    let mut s = Session::default();
    let target = run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Target"}))["sketch"].clone();
    run(&mut s, "sketch.finish", json!({}));
    let source = run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Source"}))["sketch"].clone();
    run(&mut s, "sketch.line", json!({"points":[[2,3],[20,10]], "ids":["source_line"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.reorder", json!({"feature":source, "position":0}));
    run(&mut s, "sketch.edit", json!({"sketch":target}));
    let projected = run(&mut s, "sketch.project", json!({"refs":[{"sketch":source, "curve":"source_line"}]}));
    assert_eq!(projected["links"][0]["curves"].as_array().unwrap().len(), 1);
    let sketch = s.doc.sketch(target.as_u64().unwrap()).unwrap();
    assert_eq!(sketch.links.len(), 1);
    assert!(!sketch.links[0].lost);
    assert_eq!(sketch.links[0].source, solidcraft_sketch::LinkSource::SketchCurve { sketch: source.as_u64().unwrap(), curve: "source_line".into() });
}

#[test]
fn projection_keeps_missing_and_self_reference_errors_distinct() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Target"}));
    for (reference, expected) in [
        (json!({"sketch":"Missing", "curve":"line"}), "no sketch `Missing`"),
        (json!({"sketch":"Target", "curve":"line"}), "a sketch cannot project its own geometry"),
    ] {
        let before = s.doc.to_json();
        let error = s.execute("sketch.project", &json!({"refs":[reference]})).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("comes after"), "{error}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// A circle or arc seen edge on projects to the line it covers, out to its own extremes. Sampled,
/// the 12 mm circle of #17482 ended 1 µm short (-40.99901 for -41), and a revolve cut starting
/// there left a 0.236 mm sliver face that a 1 mm round could not cross.
#[test]
fn a_circle_or_arc_seen_edge_on_projects_to_its_exact_extent() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Source"}));
    let circle = run(&mut s, "sketch.circle.center", json!({"center":[-35, 0], "radius":6}))["created"]["curves"][0].clone();
    // From 60 to 300 degrees, through the far side at 180 degrees: -41 to -32 along x.
    let arc =
        run(&mut s, "sketch.arc.center_point", json!({"center":[-35, 0], "start":[-32, 27f64.sqrt()], "sweep":240}))["created"]["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    for (curve, want) in [(circle, [-41.0, -29.0]), (arc, [-41.0, -32.0])] {
        let target = run(&mut s, "sketch.create", json!({"plane":"XZ"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs":[{"sketch":"Source", "curve":curve}]}));
        run(&mut s, "sketch.finish", json!({}));
        let sk = s.doc.sketch(target).unwrap();
        let lines: Vec<[f64; 2]> = sk
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                solidcraft_sketch::CurveKind::Line { a, b } => {
                    let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
                    assert!(a.y.abs() < 1e-9 && b.y.abs() < 1e-9, "{curve}: off the plane's line: {a:?} {b:?}");
                    Some(if a.x < b.x { [a.x, b.x] } else { [b.x, a.x] })
                }
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 1, "{curve}: one line, not {:?}", sk.curves);
        assert!((lines[0][0] - want[0]).abs() < 1e-9 && (lines[0][1] - want[1]).abs() < 1e-9, "{curve}: {:?}, want {want:?}", lines[0]);
    }
}

#[test]
fn sketch_on_face_projects_its_edges_and_follows_edits() {
    let mut s = Session::default();
    box_part(&mut s);
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}}));
    assert!(r["projected"].is_string(), "{r}");
    let si = inspect(&mut s);
    let lc = linked_curves(&si);
    assert_eq!(lc.len(), 4, "{si}");
    assert!(lc.iter().all(|c| c["type"] == "line"));
    // The face loop is one closed profile of projected lines.
    assert_eq!(si["profiles"].as_array().unwrap().len(), 1, "{si}");
    assert!((si["profiles"][0]["area_mm2"].as_f64().unwrap() - 1200.0).abs() < 1e-6);
    // Projected geometry is fixed: the sketch has no degrees of freedom.
    assert_eq!(si["dof"], 0, "{si}");
    // A circle on the face, dimensioned to a projected edge.
    let c = run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    let cid = ids(&c["curves"])[0].clone();
    let e = lc.iter().find(|c| c["start_at"][1].as_f64().unwrap().abs() < 1e-9 && c["end_at"][1].as_f64().unwrap().abs() < 1e-9).unwrap();
    run(&mut s, "sketch.dimension", json!({"entities": [format!("{cid}.center"), e["id"]], "value": 8}));
    let si = inspect(&mut s);
    let center = si["points"].as_array().unwrap().iter().find(|p| p["id"] == format!("{cid}.center")).unwrap();
    assert!((center["at"][1].as_f64().unwrap() - 8.0).abs() < 1e-7, "{center}");
    run(&mut s, "sketch.finish", json!({}));
    // Widen the box: the projected loop follows.
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    let st = s.model.state();
    let ss = st.sketches.last().unwrap();
    assert_eq!(ss.profiles.len(), 2);
    let outer = ss.profiles.iter().map(|p| p.area).fold(0.0, f64::max);
    assert!((outer - (1500.0 - std::f64::consts::PI * 9.0)).abs() < 1e-6, "{outer}");
    let w = s.model.results.last().unwrap().warning.clone();
    assert!(w.is_none(), "{w:?}");
}

/// A plate with a round hole cut through it that touches the plate's side (#34281): the top
/// face's hole loop is tangent to its outer loop. A sketch put on that face shows its border
/// with a current link, Project of the face again is refused as already shown, and the link
/// follows the plate when it gets thicker.
#[test]
fn a_face_whose_hole_touches_its_outer_edge_projects_with_a_current_link() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "h"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [2, 2, 10]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [15, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": -10, "operation": "cut"}));
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [2, 2, 10]}}));
    let sketch = r["sketch"].as_u64().unwrap();
    let link = r["projected"].as_str().unwrap().to_string();
    let refs = run(&mut s, "sketch.references", json!({}));
    let reference = &refs["references"][0];
    assert_eq!(reference["status"], "current", "{refs}");
    assert_eq!(reference["curves"].as_array().unwrap().len(), 5, "four sides and the hole: {refs}");
    let e = s.execute("sketch.project", &json!({"refs": [{"face": [2, 2, 10]}]})).unwrap_err().to_string();
    assert!(e.contains("already projected into this sketch"), "{e}");
    run(&mut s, "sketch.finish", json!({}));
    // A thicker plate: the face moves up, and the link follows it without being lost.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
    let sk = evaluated(&s, sketch);
    assert!(!sk.link(&link).unwrap().lost, "{:?}", sk.link(&link));
    let st = s.model.state();
    assert_eq!(st.sketch(sketch).unwrap().profiles.len(), 2, "the plate around the hole, and the hole");
}

/// A plate with a round hole, and a second hole that touches the first (#38026): the model has a
/// corner point at the touch. A sketch on the plate's top face shows its border with a current
/// link, and the link follows the plate when it gets thicker.
#[test]
fn a_face_whose_holes_touch_at_a_corner_point_projects_with_a_current_link() {
    for (turn, shift) in [(0.0_f64, [0.0, 0.0]), (17.0, [123.4, -56.7])] {
        let (sin, cos) = turn.to_radians().det_sin_cos();
        let at = |x: f64, y: f64| [x * cos - y * sin + shift[0], x * sin + y * cos + shift[1]];
        let top = |z: f64| json!({"plane": {"face": [at(1.0, 1.0)[0], at(1.0, 1.0)[1], z]}});
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "h", "expression": "4 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [at(0.0, 0.0), at(40.0, 0.0), at(40.0, 30.0), at(0.0, 30.0), at(0.0, 0.0)]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": "h"}));
        for (center, radius) in [(at(12.0, 15.0), 8.0), (at(23.0, 15.0), 3.0)] {
            run(&mut s, "sketch.create", top(4.0));
            run(&mut s, "sketch.circle.center", json!({"center": center, "radius": radius}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": -4, "operation": "cut"}));
        }
        let r = run(&mut s, "sketch.create", top(4.0));
        let sketch = r["sketch"].as_u64().unwrap();
        let link = r["projected"].as_str().unwrap().to_string();
        let refs = run(&mut s, "sketch.references", json!({}));
        assert_eq!(refs["references"][0]["status"], "current", "turned {turn}: {refs}");
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "parameters.change", json!({"name": "h", "expression": "6 mm"}));
        let sk = evaluated(&s, sketch);
        assert!(!sk.link(&link).unwrap().lost, "turned {turn}: {:?}", sk.link(&link));
        // The border moved up with the face, from z 4 to 6.
        let state = s.model.state();
        let ss = state.sketch(sketch).unwrap();
        let points = ss.sketch.link_points(&link);
        assert!(!points.is_empty(), "turned {turn}");
        for p in points {
            let at = ss.plane.to_world(ss.sketch.points[p].pos);
            assert!((at.z - 6.0).abs() < 1e-9, "turned {turn}: {at:?}");
        }
    }
}

/// A tab drawn from a corner of a projected face, with its side held on the face's edge,
/// follows the face when the face changes shape (a second hole) and grows: the projection is
/// rebuilt, and the tab keeps its corner and its edge instead of losing its lines or being left
/// behind inside the grown plate.
#[test]
fn a_tab_on_a_projected_face_follows_the_face_when_its_projection_is_rebuilt() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "60 mm"}));
    let plate = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 40], [0, 40]], "closed": true, "infer": true, "ids": ["a", "b", "c", "d"]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "a.start", "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["a"], "value": "w"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["b"], "value": 40}));
    run(&mut s, "sketch.circle.center", json!({"center": [15, 20], "diameter": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.project", json!({"refs": [{"face": [30, 5, 10]}]}));
    let at = |c: &Value, end: &str, axis: usize| c[end][axis].as_f64().unwrap();
    let right = linked_curves(&inspect(&mut s))
        .into_iter()
        .find(|c| (at(c, "start_at", 0) - 60.0).abs() < 1e-9 && (at(c, "end_at", 0) - 60.0).abs() < 1e-9)
        .unwrap();
    let id = right["id"].as_str().unwrap();
    let corner = if (at(&right, "end_at", 1) - 40.0).abs() < 1e-9 { format!("{id}.end") } else { format!("{id}.start") };
    let tab = ids(&run(
        &mut s,
        "sketch.line",
        json!({"points": [corner, [75, 40], [75, 25], format!("on:{id}:60,25")], "closed": true, "infer": true}),
    )["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities": [tab[0]], "value": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "direction": "negative", "operation": "join"}));
    let reach = |s: &Session| s.model.state().body("Plate").unwrap().mesh().bounds().max.x;
    assert!((reach(&s) - 75.0).abs() < 1e-6, "{}", reach(&s));
    // The plate gets a second hole and grows to 80 mm.
    run(&mut s, "sketch.edit", json!({"sketch": plate}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 20], "diameter": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "80 mm"}));
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{failed:?}");
    assert!((reach(&s) - 95.0).abs() < 1e-6, "the tab stays on the plate's grown edge: {}", reach(&s));
}

#[test]
fn auto_project_can_be_turned_off() {
    let mut s = Session::default();
    box_part(&mut s);
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "project_edges": false}));
    assert!(r["projected"].is_null());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.auto_project", json!({"value": false}));
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}}));
    assert!(r["projected"].is_null());
}

/// #680: auto-projection is a preference, not part of a design: turning it off holds for the
/// next design started or opened in the session (`doc.recover` replaces the session the same way).
#[test]
fn auto_project_off_holds_for_designs_started_and_opened() {
    let dir = std::env::temp_dir().join(format!("solidcraft-auto-project-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("box.solidcraft");
    let mut s = Session::default();
    box_part(&mut s);
    run(&mut s, "file.save_as", json!({"path": file.to_string_lossy()}));
    run(&mut s, "sketch.auto_project", json!({"value": false}));
    run(&mut s, "file.new", json!({}));
    assert!(!s.auto_project, "file.new");
    run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
    assert!(!s.auto_project, "doc.open");
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}}));
    assert!(r["projected"].is_null(), "{r}");
    run(&mut s, "sketch.auto_project", json!({"value": true}));
    run(&mut s, "file.new", json!({}));
    assert!(s.auto_project, "turned back on, it stays on");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_edges_bodies_sketches_and_origin() {
    let mut s = Session::default();
    box_part(&mut s);
    run(&mut s, "solid.cylinder", json!({"base": [80, 0, 5], "radius": 6, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    // An edge on the top face projects to a line on XY.
    let r = run(&mut s, "sketch.project", json!({"refs": [{"edge": [20, 30, 20]}]}));
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == r["links"][0]["curves"][0]).unwrap().clone();
    assert_eq!(c["type"], "line");
    let ys: Vec<f64> = [c["start_at"][1].as_f64().unwrap(), c["end_at"][1].as_f64().unwrap()].to_vec();
    assert!(ys.iter().all(|y| (y - 30.0).abs() < 1e-9), "{c}");
    // The cylinder's silhouette seen from above is its circle, exactly.
    let name = s.model.state().bodies[1].name.clone();
    let r = run(&mut s, "sketch.project", json!({"refs": [{"body": name}]}));
    let cid = r["links"][0]["curves"][0].clone();
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == cid).unwrap().clone();
    assert_eq!(c["type"], "circle", "{c}");
    assert!((c["radius"].as_f64().unwrap() - 6.0).abs() < 1e-6, "{c}");
    assert!((c["center_at"][0].as_f64().unwrap() - 80.0).abs() < 1e-6, "{c}");
    // Origin, the Y axis and the YZ plane.
    run(&mut s, "sketch.project", json!({"refs": ["origin", {"axis": "Y"}, {"plane": "YZ"}]}));
    // The box silhouette from above is its 40 x 30 outline.
    let b0 = s.model.state().bodies[0].name.clone();
    let r = run(&mut s, "sketch.project", json!({"refs": [{"body": b0}]}));
    assert_eq!(r["links"][0]["curves"].as_array().unwrap().len(), 4, "{r}");
    run(&mut s, "sketch.finish", json!({}));
    let first = s.active_sketch;
    assert!(first.is_none());
    let sk1 = s.doc.features.last().unwrap().id;
    // Another sketch projects a curve of the first one.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 50}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"sketch": sk1, "curve": cid}]}));
    let c2 = r["links"][0]["curves"][0].clone();
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == c2).unwrap().clone();
    assert_eq!(c["type"], "circle");
    // Bad references fail cleanly.
    assert!(s.execute("sketch.project", &json!({"refs": [{"edge": [1000, 1000, 1000]}]})).is_err());
    assert!(s.execute("sketch.project", &json!({"refs": [{"plane": "XY"}]})).is_err(), "parallel plane projects to nothing");
}

/// #34442: a sketch made on a selected construction plane, then Project with that plane still in
/// the selection next to a face. The plane has no line on itself, and it refused the whole
/// projection ("the Plane1 plane projects to nothing on this sketch plane"), the face too. The
/// face projects its four edges and the plane is named as left out; picked alone, the plane is
/// refused as before.
#[test]
fn the_sketchs_own_plane_picked_with_a_face_leaves_the_face_projected() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10}));
    run(&mut s, "construct.plane.offset", json!({"base": "xy", "offset": "5"}));
    run(&mut s, "sketch.create", json!({"plane": "Plane1"}));
    let alone = s.execute("sketch.project", &json!({"refs": [{"plane": "Plane1"}]})).unwrap_err().to_string();
    assert!(alone.contains("projects to nothing on this sketch plane"), "{alone}");
    let r = run(&mut s, "sketch.project", json!({"refs": [{"plane": "Plane1"}, {"body": "Body1", "face": [0, 0, 10]}], "projection_link": true}));
    let links = r["links"].as_array().unwrap();
    assert_eq!(links.len(), 1, "{r}");
    assert_eq!(links[0]["curves"].as_array().unwrap().len(), 4, "{r}");
    assert_eq!(r["projects_to_nothing"], json!(["Plane1 plane"]), "{r}");
    assert!(r.get("already_projected").is_none(), "{r}");
}

/// A construction axis projects as an origin axis does, as its line in the sketch plane, and stays
/// linked to it: the projection follows when the axis moves and when it is renamed. The report's
/// steps (#9324): the axis made after the sketch, then moved before it.
#[test]
fn a_construction_axis_projects_and_stays_linked() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let axis = |x: f64| json!({"a": {"point": [x, 0, 0]}, "b": {"point": [x, 30, 0]}, "name": "Axis1"});
    run(&mut s, "construct.axis.two_points", axis(10.0));
    run(&mut s, "timeline.reorder", json!({"feature": "Axis1", "position": 0}));
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"axis": "Axis1"}]}));
    let line = r["links"][0]["curves"][0].clone();
    // Where the projected line runs: its two ends' x, and its length along y.
    let at = |s: &mut Session| {
        run(s, "sketch.edit", json!({"sketch": sketch}));
        let si = inspect(s);
        let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == line).cloned().unwrap();
        run(s, "sketch.finish", json!({}));
        let n = |v: &Value| v.as_f64().unwrap();
        (n(&c["start_at"][0]), n(&c["end_at"][0]), (n(&c["end_at"][1]) - n(&c["start_at"][1])).abs())
    };
    run(&mut s, "sketch.finish", json!({}));
    let (x0, x1, length) = at(&mut s);
    assert!((x0 - 10.0).abs() < 1e-9 && (x1 - 10.0).abs() < 1e-9 && length > 30.0, "{x0} {x1} {length}");
    run(&mut s, "timeline.redefine", json!({"feature": "Axis1", "command": "construct.axis.two_points", "params": axis(25.0)}));
    let (x0, x1, _) = at(&mut s);
    assert!((x0 - 25.0).abs() < 1e-9 && (x1 - 25.0).abs() < 1e-9, "the projection follows the axis: {x0} {x1}");
    run(&mut s, "timeline.rename", json!({"feature": "Axis1", "name": "Hinge axis"}));
    let state = s.model.state();
    let link = &state.sketch(sketch).unwrap().sketch.links[0];
    assert_eq!(link.source, solidcraft_sketch::LinkSource::ConstructionAxis { feature: s.doc.find_feature("Hinge axis").unwrap().id });
    assert!(!link.lost, "renamed, the axis is still found");
    // Moved after the sketch, the axis can't be found from it: the link is lost, saying why, at
    // once and when the design is opened again (#9544). Moved back, it is found again.
    run(&mut s, "timeline.reorder", json!({"feature": "Hinge axis", "position": 1}));
    let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &opened] {
        assert!(session.model.state().sketch(sketch).unwrap().sketch.links[0].lost);
        let warnings = session.model.result(sketch).and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(warnings.contains("it must come earlier in the timeline"), "{warnings}");
    }
    run(&mut s, "timeline.reorder", json!({"feature": "Hinge axis", "position": 0}));
    assert!(!s.model.state().sketch(sketch).unwrap().sketch.links[0].lost);
    // An axis that is no origin axis and no construction axis is refused, by its name.
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let error = s.execute("sketch.project", &json!({"refs": [{"axis": "Axis9"}]})).unwrap_err().to_string();
    assert!(error.contains("unknown axis `Axis9`"), "{error}");
}

/// A named construction point projects as a fixed point linked to it, on a sketch plane that
/// is not the plane it was made on, and the projection follows when the point moves and when it
/// is renamed (#12075).
#[test]
fn a_construction_point_projects_and_stays_linked() {
    let mut s = Session::default();
    let point = |x: f64, z: f64| json!({"point": {"point": [x, 5, z]}, "name": "Point1"});
    run(&mut s, "construct.point.vertex", point(10.0, 20.0));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "YZ"}))["sketch"].as_u64().unwrap();
    let r = run(&mut s, "sketch.project", json!({"refs": [{"point": "Point1"}]}));
    let projected = r["links"][0]["points"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    // Where the projected point is, against where the construction point projects in 3D.
    let check = |s: &mut Session, world: cad_values::Vec3| {
        let plane = s.model.state().sketch(sketch).unwrap().plane;
        let want = plane.to_local(world);
        run(s, "sketch.edit", json!({"sketch": sketch}));
        let si = inspect(s);
        let p = si["points"].as_array().unwrap().iter().find(|p| p["id"] == projected).cloned().unwrap();
        run(s, "sketch.finish", json!({}));
        assert!(p["link"].is_string() && p["fixed"] == true, "{p}");
        let at = (p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap());
        assert!((at.0 - want.x).abs() < 1e-9 && (at.1 - want.y).abs() < 1e-9, "{at:?} {want:?}");
    };
    check(&mut s, cad_values::Vec3::new(10.0, 5.0, 20.0));
    run(&mut s, "timeline.redefine", json!({"feature": "Point1", "command": "construct.point.vertex", "params": point(10.0, 35.0)}));
    check(&mut s, cad_values::Vec3::new(10.0, 5.0, 35.0));
    run(&mut s, "timeline.rename", json!({"feature": "Point1", "name": "Pivot"}));
    let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &opened] {
        let state = session.model.state();
        let link = &state.sketch(sketch).unwrap().sketch.links[0];
        assert_eq!(link.source, solidcraft_sketch::LinkSource::ConstructionPoint { feature: session.doc.find_feature("Pivot").unwrap().id });
        assert!(!link.lost, "renamed, the point is still found");
    }
    // A name that is no construction point is refused, by its name.
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let error = s.execute("sketch.project", &json!({"refs": [{"point": "Point9"}]})).unwrap_err().to_string();
    assert!(error.contains("unknown point `Point9`"), "{error}");
}

/// A construction point of a component that is moved projects where the component puts it: into a
/// sketch of the root, where it moves with the component, and into a sketch of the component
/// itself, where it stays where the component's own coordinates put it (#12075).
#[test]
fn a_construction_point_of_a_moved_component_projects_where_it_is_placed() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [10, 5, 20]}, "name": "Point1"}));
    let own = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"point": "Point1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let root = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"point": "Point1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    // The projected point of each sketch, in its sketch's coordinates.
    let at = |s: &Session, id: u64| {
        let state = s.model.state();
        let sk = &state.sketch(id).unwrap().sketch;
        assert!(sk.links.iter().all(|l| !l.lost), "{:?}", sk.links);
        let link = sk.links.first().unwrap();
        let p = sk.link_points(&link.id).first().and_then(|p| sk.points.get(*p)).unwrap().pos;
        (p.x, p.y)
    };
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    assert!(near(at(&s, own), (10.0, 5.0)), "{:?}", at(&s, own));
    assert!(near(at(&s, root), (10.0, 5.0)), "{:?}", at(&s, root));
    let placement = s.doc.occurrences.iter().find(|o| o.component == part).map(|o| o.id).unwrap();
    run(&mut s, "occurrence.ground", json!({"occurrence": placement, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": placement, "translate": [100, 0, 0], "capture": true}));
    let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &opened] {
        assert!(near(at(session, root), (110.0, 5.0)), "the root's projection moves with the part: {:?}", at(session, root));
        assert!(near(at(session, own), (10.0, 5.0)), "the part's own projection stays: {:?}", at(session, own));
    }
}

/// A face-attached sketch authored through the second occurrence must not translate a point
/// of its own definition by the difference from the first occurrence (#12075).
#[test]
fn a_construction_point_of_the_second_author_occurrence_stays_in_its_own_frame() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    let component = part["component"].as_u64().unwrap();
    run(&mut s, "construct.point.vertex", json!({"point":{"point":[3,4,10]},"name":"Pivot"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":part["occurrence"],"translate":[40,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":component,"occurrence":second,"path":[second]}));
    let pick = {
        let world = s.world_state().unwrap();
        let body = world.body("Base (Part:2)").unwrap();
        let face = body.body.faces(0.01).unwrap().into_iter().find(|face| face.plane_normal.is_some_and(|normal| normal.z > 0.999)).unwrap();
        json!({"body":body.name,"index":face.index,"face":[face.centroid.x,face.centroid.y,face.centroid.z]})
    };
    let id = run(&mut s, "sketch.create", json!({"plane":pick,"project_edges":false}))["sketch"].as_u64().unwrap();
    let feature = s.doc.feature(id).unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &feature.kind else { panic!("not a sketch") };
    assert_eq!(solidcraft_doc::face_anchor::plane_face_anchor(plane).unwrap().author_path, vec![second]);
    run(&mut s, "sketch.project", json!({"refs":[{"point":"Pivot"}]}));
    // Check the immediate creation path as well as the later model refresh.
    let check = |s: &Session| {
        assert!(s.model.result(id).unwrap().error.is_none());
        let state = s.model.state();
        let ss = state.sketch(id).unwrap();
        let link = ss.sketch.links.first().unwrap();
        assert!(!link.lost);
        let point = ss.sketch.link_points(&link.id).first().and_then(|p| ss.sketch.points.get(*p)).unwrap();
        let at = ss.plane.to_world(point.pos);
        assert!((at.x - 3.).abs() < 1e-7 && (at.y - 4.).abs() < 1e-7 && (at.z - 10.).abs() < 1e-7, "{at:?}");
    };
    check(&s);
    run(&mut s, "sketch.finish", json!({}));
    check(&s);
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.ground", json!({"occurrence":second,"grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[0,15,0],"capture":true}));
    check(&s);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened);
    run(&mut reopened, "sketch.edit", json!({"sketch":id}));
    check(&reopened);
    run(&mut reopened, "sketch.finish", json!({}));
    check(&reopened);
}

#[test]
fn project_whole_body_can_create_unlinked_geometry() {
    let mut s = Session::default();
    box_part(&mut s);
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    let body = s.model.state().bodies[0].name.clone();
    let r = run(&mut s, "sketch.project", json!({"refs":[{"body":body}],"projection_link":false}));
    assert_eq!(r["links"][0]["link"], Value::Null);
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.links.is_empty());
    assert_eq!(sk.curves.len(), 4);
    assert!(s.execute("sketch.project", &json!({"refs":[{"body":body}],"projection_link":"false"})).is_err());
}

#[test]
fn intersect_cuts_a_body_with_the_sketch_plane() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 7, "height": 30}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 12}));
    let name = s.model.state().bodies[0].name.clone();
    let r = run(&mut s, "sketch.intersect", json!({"refs": [{"body": name}]}));
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == r["links"][0]["curves"][0]).unwrap().clone();
    assert_eq!(c["type"], "circle", "{c}");
    assert!((c["radius"].as_f64().unwrap() - 7.0).abs() < 1e-6, "{c}");
    assert_eq!(si["profiles"].as_array().unwrap().len(), 1);
}

/// Four vertical R5 rounds leave four straight sides and four quarter circles at z = 5.
/// Resolving all record faces together exercises the batched multi-face Intersect path.
#[test]
fn intersect_multiple_faces_of_a_filleted_box_keeps_the_exact_rounds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10}));
    run(&mut s, "solid.fillet", json!({"edges":[[0,0,5],[40,0,5],[40,30,5],[0,30,5]],"radius":5}));
    let state = s.model.state();
    let body = &state.bodies[0];
    let indices: Vec<_> = (0..body.body.face_count()).collect();
    let plane = cad_values::Plane { origin: cad_values::Vec3::new(0., 0., 5.), ..cad_values::Plane::XY };
    let resolved = solidcraft_doc::project::resolve_face_indices(
        &state,
        &plane,
        solidcraft_sketch::LinkKind::Intersect,
        &body.name,
        &indices,
        &Default::default(),
        None,
        false,
    )
    .unwrap();
    assert_eq!(resolved.section_mesh_faces, 0);
    assert_eq!(resolved.geom.len(), 8, "{:?}", resolved.geom);
    let mut rounds = 0;
    for piece in resolved.geom {
        match piece {
            solidcraft_sketch::LinkGeom::Line(..) => {}
            solidcraft_sketch::LinkGeom::Arc { c, a, b } => {
                rounds += 1;
                assert!((a.dist(c) - 5.).abs() < 1e-8);
                assert!((b.dist(c) - 5.).abs() < 1e-8);
                assert!([5., 35.].iter().any(|x| (c.x - x).abs() < 1e-8));
                assert!([5., 25.].iter().any(|y| (c.y - y).abs() < 1e-8));
            }
            other => panic!("unexpected section {other:?}"),
        }
    }
    assert_eq!(rounds, 4);
}

/// #29763: Sketch Intersect of a whole turned body through its axis must place the lines on the
/// exact cylindrical and planar faces rather than display-mesh chords, even when the plane falls
/// between mesh meridians, and still fall back to the mesh for faces without an exact axial
/// section.
#[test]
fn intersect_whole_turned_body_uses_exact_face_sections() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[4, 0], [9, 0], [9, 20], [4, 20], [4, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Z", "body_name": "Ring"}));
    let deg7 = 7.0_f64.to_radians();
    let (s7, c7) = (cad_geom::det::sin(deg7), cad_geom::det::cos(deg7));
    run(
        &mut s,
        "sketch.create",
        json!({
            "plane": {
                "origin": [0, 0, 0],
                "x_dir": [0, 0, 1],
                "y_dir": [c7, s7, 0],
            },
            "name": "Section",
        }),
    );
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Ring"}]}));
    let si = inspect(&mut s);
    let curves = si["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 8, "{curves:?}");
    assert_eq!(si["profiles"].as_array().unwrap().len(), 2, "{si}");

    let mut axial_radii: Vec<f64> = Vec::new();
    let mut end_xs: Vec<f64> = Vec::new();
    for c in curves {
        assert_eq!(c["type"], "line", "{c}");
        let a = [c["start_at"][0].as_f64().unwrap(), c["start_at"][1].as_f64().unwrap()];
        let b = [c["end_at"][0].as_f64().unwrap(), c["end_at"][1].as_f64().unwrap()];
        if (a[1] - b[1]).abs() < 1e-9 {
            // Cylindrical wall: XZ plane has y_dir = -Z, so axial span is [-20, 0] at exact radius ±4 or ±9.
            let x_lo = a[0].min(b[0]);
            let x_hi = a[0].max(b[0]);
            assert!((x_lo + 20.0).abs() < 1e-12 && x_hi.abs() < 1e-12, "axial line ends off [-20, 0]: {a:?}..{b:?}");
            axial_radii.push(a[1]);
        } else {
            // Planar end cap at x = -20 or x = 0 spanning radial [4, 9] or [-9, -4].
            assert!((a[0] - b[0]).abs() < 1e-12, "end line not vertical: {a:?}..{b:?}");
            let r_lo = a[1].abs().min(b[1].abs());
            let r_hi = a[1].abs().max(b[1].abs());
            assert!((r_lo - 4.0).abs() < 1e-12 && (r_hi - 9.0).abs() < 1e-12, "end cap radial span off [4, 9]: {a:?}..{b:?}");
            end_xs.push(a[0]);
        }
    }
    axial_radii.sort_by(f64::total_cmp);
    end_xs.sort_by(f64::total_cmp);
    assert_eq!(axial_radii.len(), 4, "{axial_radii:?}");
    for (got, want) in axial_radii.iter().zip([-9.0, -4.0, 4.0, 9.0]) {
        assert!((got - want).abs() < 1e-12, "radius {got} differs from exact {want} by {:.3e}", (got - want).abs());
    }
    assert_eq!(end_xs.len(), 4, "{end_xs:?}");
    for (got, want) in end_xs.iter().zip([-20.0, -20.0, 0.0, 0.0]) {
        assert!((got - want).abs() < 1e-12, "end x {got} differs from exact {want}");
    }
    run(&mut s, "sketch.finish", json!({}));

    // Mixed body: add a tilted off-axis boss on the ring's z = 0 cap so some faces lack an exact
    // axial section. The revolved ring walls still sit at exact radius, and the non-axial faces
    // still intersect cleanly via the mesh fallback.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BossSk"}));
    run(&mut s, "sketch.line", json!({"points": [[5, -2], [8, 1], [6, 3], [3, 0], [5, -2]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "BossSk", "distance": 5, "operation": "join", "targets": ["Ring"]}));
    run(
        &mut s,
        "sketch.create",
        json!({
            "plane": {
                "origin": [0, 0, 0],
                "x_dir": [0, 0, 1],
                "y_dir": [c7, s7, 0],
            },
            "name": "MixedSection",
        }),
    );
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Ring"}]}));
    let mixed = inspect(&mut s);
    let mixed_curves = mixed["curves"].as_array().unwrap();
    // Outer cylindrical line (y = 9) remains exact, and the tilted boss above z = 0 contributes
    // its two vertical side walls (from the mesh fallback, spanning x = 0..5) and its exact top
    // cap at x = 5.
    let has_exact_outer = mixed_curves.iter().any(|c| {
        c["type"] == "line" && (c["start_at"][1].as_f64().unwrap() - 9.0).abs() < 1e-12 && (c["end_at"][1].as_f64().unwrap() - 9.0).abs() < 1e-12
    });
    let boss_walls = mixed_curves
        .iter()
        .filter(|c| {
            c["type"] == "line" && {
                let x0 = c["start_at"][0].as_f64().unwrap();
                let x1 = c["end_at"][0].as_f64().unwrap();
                x0.min(x1).abs() < 1e-6 && (x0.max(x1) - 5.0).abs() < 1e-6
            }
        })
        .count();
    let has_boss_top = mixed_curves.iter().any(|c| {
        c["type"] == "line" && (c["start_at"][0].as_f64().unwrap() - 5.0).abs() < 1e-9 && (c["end_at"][0].as_f64().unwrap() - 5.0).abs() < 1e-9
    });
    assert!(has_exact_outer, "expected exact outer cylinder line at r=9: {mixed_curves:?}");
    assert_eq!(boss_walls, 2, "expected 2 tilted boss side walls from mesh fallback spanning x=0..5: {mixed_curves:?}");
    assert!(has_boss_top, "expected boss top line at x=5: {mixed_curves:?}");
    run(&mut s, "sketch.finish", json!({}));

    // Far-from-origin thin box: size-based deduplication must keep both parallel walls separated
    // by 0.05 mm at x = 1_000_000 (instead of scaling tolerance with distance from the origin).
    run(&mut s, "solid.box", json!({"corner": [1_000_000.0, 0.0, 0.0], "length": 0.05, "width": 10.0, "height": 10.0, "body_name": "FarThin"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 5.0, "name": "FarSection"}));
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "FarThin"}]}));
    let far = inspect(&mut s);
    assert_eq!(far["curves"].as_array().unwrap().len(), 4, "thin box far from origin must keep all 4 walls: {far}");
    assert_eq!(far["profiles"].as_array().unwrap().len(), 1, "thin box far from origin must stay a closed profile: {far}");
}

/// The linked points of an Intersect with edge `at` of `body` on the plane through `origin`
/// spanned by `x` and `y`, in that plane's coordinates.
fn intersected_edge(s: &mut Session, body: &str, at: [f64; 3], (origin, x, y): ([f64; 3], [f64; 3], [f64; 3])) -> Vec<[f64; 2]> {
    run(s, "sketch.create", json!({"plane":{"origin":origin,"x_dir":x,"y_dir":y}}));
    run(s, "sketch.intersect", json!({"refs":[{"edge":at,"body":body}]}));
    let si = inspect(s);
    let points = si["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null());
    let out = points.map(|p| [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()]).collect();
    run(s, "sketch.finish", json!({}));
    out
}

/// Intersect put a curved edge's points where its display mesh crosses the plane, on a chord:
/// 0.011 mm inside a radius-10 circle (#19867). A plane through the circle's seam still gives
/// its two points once each.
#[test]
fn intersecting_a_circular_edge_puts_its_points_on_the_circle() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":10,"body_name":"C"}));
    // The plane X = 3 meets the top circle at Y = ±√(10² − 3²).
    let mut got = intersected_edge(&mut s, "C", [0.0, 10.0, 10.0], ([3.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));
    got.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(got.len(), 2, "{got:?}");
    for (p, y) in got.iter().zip([-(91f64.sqrt()), 91f64.sqrt()]) {
        assert!((p[0] - y).abs() < 1e-9 && (p[1] - 10.0).abs() < 1e-9, "{got:?}");
    }
    // The plane Y = 0 meets it at X = ±10, one of them where the closed edge starts and ends.
    let mut got = intersected_edge(&mut s, "C", [0.0, 10.0, 10.0], ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
    got.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(got.len(), 2, "{got:?}");
    for (p, x) in got.iter().zip([-10.0, 10.0]) {
        assert!((p[0] - x).abs() < 1e-9 && (p[1] - 10.0).abs() < 1e-9, "{got:?}");
    }
}

#[cfg(feature = "solidcore")]
/// An edge where two cylinders meet has no closed form: Intersect crosses the spline the kernel
/// holds for it, so the points lie on both cylinders within the edge's tolerance.
#[test]
fn intersecting_where_two_cylinders_meet_puts_the_points_on_both() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":40,"body_name":"C"}));
    run(&mut s, "solid.cylinder", json!({"radius":5,"height":40,"base":[-20,0,20],"axis":"X","operation":"join","targets":["C"]}));
    // The kernel holds each meeting curve as a spline within its edge's tolerance of both cylinders.
    let state = s.model.state();
    let meeting: Vec<f64> = state
        .body("C")
        .unwrap()
        .body
        .record()
        .edges
        .iter()
        .filter(|e| matches!(e.curve, solidcraft_kernel::api::record::brep::Curve::Spline { .. }))
        .map(|e| e.tolerance)
        .collect();
    assert_eq!(meeting.len(), 2, "the cylinders meet along two splines");
    let tol = meeting.iter().fold(0.0, |m: f64, t| m.max(*t));
    drop(state);
    // The plane Y = 3 meets the meeting curve on the +X side at X = √(10² − 3²), Z = 20 ± √(5² − 3²).
    let mut got = intersected_edge(&mut s, "C", [91f64.sqrt(), 3.0, 24.0], ([0.0, 3.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
    got.sort_by(|a, b| a[1].total_cmp(&b[1]));
    assert_eq!(got.len(), 2, "{got:?}");
    for (p, z) in got.iter().zip([16.0, 24.0]) {
        let (on_upright, on_cross) = ((p[0].det_powi(2) + 9.0).sqrt() - 10.0, (9.0 + (p[1] - 20.0).det_powi(2)).sqrt() - 5.0);
        assert!(on_upright.abs() <= tol && on_cross.abs() <= tol && (p[1] - z).abs() < 0.5, "{got:?}, edge tolerance {tol}");
    }
}

/// An edge lying in the sketch plane meets it along its whole length: Intersect gives the edge
/// itself (the old mesh section gave one end of a straight edge and every mesh vertex of a circle).
#[test]
fn intersecting_an_edge_lying_in_the_plane_gives_the_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Post"}));
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":10,"base":[100,0,0],"body_name":"C"}));
    for (body, at, height) in [("Post", [20.0, 0.0, 20.0], 20), ("C", [100.0, 10.0, 10.0], 10)] {
        run(&mut s, "sketch.create", json!({"plane":"XY","offset":height}));
        let r = run(&mut s, "sketch.intersect", json!({"refs":[{"edge":at,"body":body}]}));
        let si = inspect(&mut s);
        let curves = linked_curves(&si);
        assert_eq!(curves.len(), 1, "{body}: {r} {si}");
        let c = &curves[0];
        if body == "Post" {
            assert_eq!(c["type"], "line", "{c}");
            let mut xs = [c["start_at"][0].as_f64().unwrap(), c["end_at"][0].as_f64().unwrap()];
            xs.sort_by(f64::total_cmp);
            assert!((xs[0]).abs() < 1e-9 && (xs[1] - 40.0).abs() < 1e-9, "{c}");
            assert!(c["start_at"][1].as_f64().unwrap().abs() < 1e-9 && c["end_at"][1].as_f64().unwrap().abs() < 1e-9, "{c}");
        } else {
            assert_eq!(c["type"], "circle", "{c}");
            assert!((c["radius"].as_f64().unwrap() - 10.0).abs() < 1e-9, "{c}");
        }
        run(&mut s, "sketch.finish", json!({}));
    }
}

/// A spline edge that lies in the sketch plane over parts of its length gives those parts. The
/// profile on XZ has a cubic control-point spline from (0, 0) to (80, 0): its first four and
/// last four control points lie on the X axis, so its first and last spans do (a cubic span
/// depends on four control points), and a bump rises between them. Extruded, the spline's edge
/// on XZ lies in XY at both ends and leaves it between. Intersect on XY gives the two parts, one
/// from X = 0 and one to X = 80, not the whole edge with its bump flattened into the plane.
#[test]
fn intersecting_an_edge_partly_in_the_plane_gives_the_parts_in_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 0], [20, 0], [30, 0], [40, 20], [50, 0], [60, 0], [70, 0], [80, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[80, 0], [80, -10], [0, -10], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "body_name": "Bump"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.intersect", json!({"refs": [{"edge": [5, 0, 0], "body": "Bump"}]}));
    let si = inspect(&mut s);
    let curves = linked_curves(&si);
    assert_eq!(curves.len(), 2, "{r} {si}");
    let mut spans: Vec<[f64; 2]> = curves
        .iter()
        .map(|c| {
            let (a, b) = (&c["start_at"], &c["end_at"]);
            for p in [a, b] {
                assert!(p[1].as_f64().is_some_and(|y| y.abs() < 1e-9), "{c}");
            }
            let (xa, xb) = (a[0].as_f64().unwrap_or(f64::NAN), b[0].as_f64().unwrap_or(f64::NAN));
            [xa.min(xb), xa.max(xb)]
        })
        .collect();
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let [first, last] = spans[..] else { panic!("{spans:?}") };
    assert!(first[0].abs() < 1e-9 && first[1] > 0.0 && first[1] < 40.0, "{spans:?}");
    assert!((last[1] - 80.0).abs() < 1e-9 && last[0] > 40.0 && last[0] < 80.0, "{spans:?}");
    assert!(first[1] < last[0], "{spans:?}");
}

#[test]
fn break_link_makes_normal_geometry() {
    let mut s = Session::default();
    box_part(&mut s);
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}}));
    let link = r["projected"].as_str().unwrap().to_string();
    run(&mut s, "sketch.break_link", json!({"link": link}));
    let si = inspect(&mut s);
    assert!(linked_curves(&si).is_empty());
    assert!(si["links"].as_array().unwrap().is_empty());
    // Now free: 4 lines with 4 shared corners, 8 degrees of freedom.
    assert_eq!(si["dof"], 8, "{si}");
    assert!(s.execute("sketch.break_link", &json!({"link": "j99"})).is_err());
}

/// A box_part sketch on its top face (a 40 x 30 projected loop) and the id of the projected edge
/// along y = 0, the one along x = 40, and the sketch.
fn top_face_sketch(s: &mut Session) -> (u64, String, String) {
    box_part(s);
    run(s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}}));
    let sid = s.active_sketch.unwrap();
    let si = inspect(s);
    let edge = |on: usize, v: f64| {
        linked_curves(&si)
            .iter()
            .find(|c| (c["start_at"][on].as_f64().unwrap() - v).abs() < 1e-9 && (c["end_at"][on].as_f64().unwrap() - v).abs() < 1e-9)
            .map(|c| c["id"].as_str().unwrap().to_string())
            .unwrap()
    };
    (sid, edge(1, 0.0), edge(0, 40.0))
}

/// The evaluated sketch (links refreshed, solved) of sketch `id`.
fn evaluated(s: &Session, id: u64) -> solidcraft_sketch::Sketch {
    s.model.state().sketch(id).unwrap().sketch.clone()
}

/// The two end positions of a line, ordered by x.
fn piece_ends(sk: &solidcraft_sketch::Sketch, id: &str) -> [[f64; 2]; 2] {
    let c = &sk.curves[sk.curve_index(id).unwrap()];
    let solidcraft_sketch::CurveKind::Line { a, b } = c.kind else { panic!("{id} is not a line") };
    let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
    if a.x <= b.x { [[a.x, a.y], [b.x, b.y]] } else { [[b.x, b.y], [a.x, a.y]] }
}

/// Trim works on a projected edge and the result stays live (#8979): the edge stays whole in its
/// link, hidden, and the kept piece is a curve of the sketch that follows it. This was a refusal
/// that told the user to Break Link first.
#[test]
fn trim_keeps_projected_edge_live() {
    let mut s = Session::default();
    let (sid, bottom, right) = top_face_sketch(&mut s);
    // A line 30 mm from the face's right edge, crossing the bottom edge at x = 10.
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 10]], "ids": ["cut"]}));
    for end in ["cut.start", "cut.end"] {
        run(&mut s, "sketch.dimension", json!({"entities": [end, right], "value": 30}));
    }
    let r = run(&mut s, "sketch.trim", json!({"curve": bottom, "at": [5, 0]}));
    assert!(r["result"]["trimmed"].is_string(), "{r}");
    let piece = r["result"]["trimmed"].as_str().unwrap().to_string();
    assert_ne!(piece, bottom, "the kept piece is the sketch's own curve, with a new id");
    let sk = s.doc.sketch(sid).unwrap();
    let source = &sk.curves[sk.curve_index(&bottom).unwrap()];
    assert!(source.link.is_some() && source.construction, "the source stays in its link, as construction");
    assert!(sk.cut_source_of(sk.curve_index(&bottom).unwrap()));
    assert!(!crate::view::sketch_curve_visible(sk, sk.curve_index(&bottom).unwrap()), "and is not drawn or picked");
    let kept = &sk.curves[sk.curve_index(&piece).unwrap()];
    assert!(kept.link.is_none() && kept.cut_from.as_deref() == Some(bottom.as_str()));
    let [a, b] = piece_ends(sk, &piece);
    assert!((a[0] - 10.0).abs() < 1e-6 && a[1].abs() < 1e-6 && (b[0] - 40.0).abs() < 1e-6 && b[1].abs() < 1e-6, "{a:?} {b:?}");
    // Flex: the face's edge moves, and the piece's ends stay on their crossings.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    let sk = evaluated(&s, sid);
    let [a, b] = piece_ends(&sk, &piece);
    assert!((a[0] - 20.0).abs() < 1e-6 && a[1].abs() < 1e-6, "the cut end follows the crossing: {a:?}");
    assert!((b[0] - 50.0).abs() < 1e-6 && b[1].abs() < 1e-6, "the far end follows the model: {b:?}");
    assert_eq!(sk.curves[sk.curve_index(&piece).unwrap()].id, piece);
}

/// Extend and Break work on a projected edge and stay live (#8979): the extended end keeps to the
/// curve it ran to, and the break point keeps to the cutter, when the model edge moves.
#[test]
fn extend_and_break_a_projected_edge_stay_live() {
    let mut s = Session::default();
    let (sid, bottom, right) = top_face_sketch(&mut s);
    run(&mut s, "sketch.line", json!({"points": [[-10, -5], [80, -5]], "ids": ["floor"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "floor", "fixed": true}));
    let r = run(&mut s, "sketch.extend", json!({"curve": right, "at": [40, 2]}));
    assert!(r["moved"].is_string() || r["moved"].is_array(), "{r}");
    let sk = s.doc.sketch(sid).unwrap();
    let ri = sk.curve_index(&right).unwrap();
    assert!(sk.cut_source_of(ri), "the edge stays whole in its link, hidden");
    let copy = sk.curves.iter().find(|c| c.cut_from.as_deref() == Some(right.as_str())).unwrap().id.clone();
    let reach = |sk: &solidcraft_sketch::Sketch| {
        let ends = piece_ends(sk, &copy);
        [ends[0], ends[1]].into_iter().map(|e| e[1]).fold(f64::MAX, f64::min)
    };
    assert!((reach(sk) + 5.0).abs() < 1e-6, "the line runs out to the floor: {}", reach(sk));
    // Break the bottom edge at x = 12 next to it.
    let r = run(&mut s, "sketch.break", json!({"curve": bottom, "points": [[12, 0]]}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 2, "{r}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    let sk = evaluated(&s, sid);
    let ends = piece_ends(&sk, &copy);
    assert!(ends.iter().all(|e| (e[0] - 50.0).abs() < 1e-6), "the extended edge moved with the model: {ends:?}");
    assert!((reach(&sk) + 5.0).abs() < 1e-6);
}

/// A projected arc trimmed at both ends keeps to its source circle (#8979): the middle piece
/// names neither end of the source, and still takes the source's new radius.
#[test]
fn a_projected_arc_trimmed_at_both_ends_keeps_its_radius_live() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "sweep": 180}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{arc}.center"), "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [arc], "type": "radius", "value": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Source", "curve": arc}]}));
    let projected = s.doc.sketch(target).unwrap().curves.iter().find(|c| c.link.is_some()).unwrap().id.clone();
    for (id, x) in [("left", -5), ("right", 5)] {
        run(&mut s, "sketch.line", json!({"points": [[x, -30], [x, 30]], "ids": [id]}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": id, "fixed": true}));
    }
    let t = 15f64.to_radians();
    let first = run(&mut s, "sketch.trim", json!({"curve": projected, "at": [10.0 * t.det_cos(), 10.0 * t.det_sin()]}));
    let piece = first["result"]["trimmed"].as_str().unwrap().to_string();
    assert_eq!(first["result"]["follows"], json!(projected), "{first}");
    // The trimmed-away end is not left as a point to see or snap to.
    let sk = s.doc.sketch(target).unwrap();
    let at_end = |sk: &solidcraft_sketch::Sketch| {
        (0..sk.points.len()).filter(|&i| sk.points[i].pos.dist(cad_values::Vec2::new(10.0, 0.0)) < 1e-6).collect::<Vec<_>>()
    };
    assert!(!at_end(sk).is_empty() && at_end(sk).iter().all(|&i| !crate::view::sketch_point_visible(sk, i)), "{:?}", at_end(sk));
    run(&mut s, "sketch.trim", json!({"curve": piece,"at": [-10.0 * t.det_cos(), 10.0 * t.det_sin()]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "15 mm"}));
    let sk = evaluated(&s, target);
    let ci = sk.curve_index(&piece).unwrap();
    let solidcraft_sketch::CurveKind::Arc { c, a, b } = sk.curves[ci].kind else { panic!("{piece} is not an arc") };
    let (c, a, b) = (sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap());
    for end in [a, b] {
        assert!(((end - c).len() - 15.0).abs() < 1e-6, "the piece keeps to the source's circle: {c:?} {end:?}");
        assert!((end.x.abs() - 5.0).abs() < 1e-6, "and its ends to the cutters: {end:?}");
    }
}

/// The rest of a projected edge's life after a live trim (#8979): one undo step, save and
/// reload, Break Link making the pieces plain geometry, and the last piece going with its source.
#[test]
fn a_live_trimmed_edge_undoes_reloads_and_breaks_free() {
    let mut s = Session::default();
    let (sid, bottom, _) = top_face_sketch(&mut s);
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 10]], "ids": ["cut"]}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let r = run(&mut s, "sketch.trim", json!({"curve": bottom, "at": [5, 0]}));
    let piece = r["result"]["trimmed"].as_str().unwrap().to_string();
    let after = s.doc.to_json();
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    // Save and reload: the piece still names its source, and the source stays hidden.
    let mut reloaded = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let sk = reloaded.doc.sketch(sid).unwrap();
    assert_eq!(sk.curves[sk.curve_index(&piece).unwrap()].cut_from.as_deref(), Some(bottom.as_str()));
    assert!(sk.cut_source_of(sk.curve_index(&bottom).unwrap()));
    // Reloaded, the piece still follows the model.
    run(&mut reloaded, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    let [_, b] = piece_ends(&evaluated(&reloaded, sid), &piece);
    assert!((b[0] - 50.0).abs() < 1e-6 && b[1].abs() < 1e-6, "{b:?}");
    // Undo puts the edge back whole.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    // Redo makes the same cut again, in one step.
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), after);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "sketch.trim", json!({"curve": bottom, "at": [5, 0]}));
    // Deleting the only piece takes the hidden source with it, and the link stays for the rest.
    run(&mut s, "sketch.delete", json!({"entities": [piece]}));
    let sk = s.doc.sketch(sid).unwrap();
    assert!(sk.curve_index(&bottom).is_none() && sk.curves.iter().all(|c| c.cut_from.is_none()));
    assert_eq!(sk.links.len(), 1, "the link stays for its other edges");
    // Break Link after a trim leaves the pieces, free, and no hidden source.
    run(&mut s, "edit.undo", json!({}));
    let link = s.doc.sketch(sid).unwrap().links[0].id.clone();
    run(&mut s, "sketch.break_link", json!({"link": link}));
    let sk = s.doc.sketch(sid).unwrap();
    assert!(sk.curves.iter().all(|c| c.link.is_none() && c.cut_from.is_none()), "plain geometry now");
    assert!(sk.curve_index(&bottom).is_none(), "the hidden source is gone");
    assert!(sk.curve_index(&piece).is_some(), "the piece stays where it was");
}

/// The ids of the curves cut from `source` (#8979), in sketch order.
fn pieces_of(sk: &solidcraft_sketch::Sketch, source: &str) -> Vec<String> {
    sk.curves.iter().filter(|c| c.cut_from.as_deref() == Some(source)).map(|c| c.id.clone()).collect()
}

/// How many Collinear or Equal constraints tie curve `piece` to curve `source` directly.
fn source_ties(sk: &solidcraft_sketch::Sketch, piece: &str, source: &str) -> usize {
    use solidcraft_sketch::ConstraintKind::{Collinear, Equal};
    let (p, q) = (sk.curve_index(piece), sk.curve_index(source));
    sk.constraints
        .iter()
        .filter(|k| matches!(k.kind, Collinear { a, b } | Equal { a, b } if (Some(a) == p && Some(b) == q) || (Some(a) == q && Some(b) == p)))
        .count()
}

/// The sketch solves (the ties do not over-define it).
fn assert_solved(s: &mut Session) {
    let si = inspect(s);
    assert_eq!(si["status"], "solved", "{si}");
}

/// Every piece cut from `source` has exactly one tie to it (#8979), and none is tied to a sibling
/// as well, which would over-define the sketch.
fn assert_each_piece_tied(sk: &solidcraft_sketch::Sketch, source: &str) {
    let pieces = pieces_of(sk, source);
    for piece in &pieces {
        assert_eq!(source_ties(sk, piece, source), 1, "{piece} carries its own tie to {source}");
        for other in pieces.iter().filter(|o| *o != piece) {
            assert_eq!(source_ties(sk, piece, other), 0, "{piece} is tied to {other} as well as to {source}");
        }
    }
}

/// Both halves of a projected edge broken mid-edge follow the model when the edge moves sideways
/// (#8979), not only the half that kept the original id; same for an arc and its radius.
#[test]
fn breaking_a_projected_edge_keeps_both_halves_on_it() {
    let mut s = Session::default();
    let (sid, _, right) = top_face_sketch(&mut s);
    let r = run(&mut s, "sketch.break", json!({"curve": right, "points": [[40, 12]]}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(pieces_of(s.doc.sketch(sid).unwrap(), &right).len(), 2);
    assert_solved(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    let sk = evaluated(&s, sid);
    for piece in pieces_of(&sk, &right) {
        let ends = piece_ends(&sk, &piece);
        assert!(ends.iter().all(|e| (e[0] - 50.0).abs() < 1e-6), "{piece} follows the edge: {ends:?}");
    }
    assert_each_piece_tied(&sk, &right);
}

#[test]
fn breaking_a_projected_arc_keeps_both_halves_on_its_circle() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "sweep": 180}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{arc}.center"), "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [arc], "type": "radius", "value": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Source", "curve": arc}]}));
    let projected = s.doc.sketch(target).unwrap().curves.iter().find(|c| c.link.is_some()).unwrap().id.clone();
    let r = run(&mut s, "sketch.break", json!({"curve": projected, "points": [[0, 10]]}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 2, "{r}");
    assert_solved(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "15 mm"}));
    let sk = evaluated(&s, target);
    let pieces = pieces_of(&sk, &projected);
    assert_eq!(pieces.len(), 2);
    for piece in pieces {
        let solidcraft_sketch::CurveKind::Arc { c, a, b } = sk.curves[sk.curve_index(&piece).unwrap()].kind else { panic!("{piece} is not an arc") };
        let c = sk.point(c).unwrap();
        for end in [sk.point(a).unwrap(), sk.point(b).unwrap()] {
            assert!(((end - c).len() - 15.0).abs() < 1e-6, "{piece} keeps to the source's circle: {end:?}");
        }
    }
    assert_each_piece_tied(&sk, &projected);
}

/// Trimming the middle out of a projected edge, and then a piece of a piece, leaves every piece
/// following the edge (#8979).
#[test]
fn every_piece_of_a_trimmed_projected_edge_follows_it() {
    let mut s = Session::default();
    let (sid, _, right) = top_face_sketch(&mut s);
    for (id, y) in [("lo", 10), ("hi", 20), ("under", 5)] {
        run(&mut s, "sketch.line", json!({"points": [[30, y], [60, y]], "ids": [id]}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": id, "fixed": true}));
    }
    run(&mut s, "sketch.trim", json!({"curve": right, "at": [40, 15]}));
    assert_eq!(pieces_of(s.doc.sketch(sid).unwrap(), &right).len(), 2, "two pieces are left");
    // Trim a piece of a piece: the bottom 5 mm of the lower piece.
    let lower = pieces_of(s.doc.sketch(sid).unwrap(), &right)[0].clone();
    run(&mut s, "sketch.trim", json!({"curve": lower, "at": [40, 2]}));
    assert_solved(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    let sk = evaluated(&s, sid);
    let pieces = pieces_of(&sk, &right);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    for piece in pieces {
        let ends = piece_ends(&sk, &piece);
        assert!(ends.iter().all(|e| (e[0] - 50.0).abs() < 1e-6), "{piece} follows the edge: {ends:?}");
    }
    assert_each_piece_tied(&sk, &right);
}

/// Deleting the piece that was first tied to the source leaves its sibling following it (#8979).
#[test]
fn deleting_the_anchor_piece_leaves_its_sibling_following_the_edge() {
    let mut s = Session::default();
    let (sid, _, right) = top_face_sketch(&mut s);
    run(&mut s, "sketch.break", json!({"curve": right, "points": [[40, 12]]}));
    let sk = s.doc.sketch(sid).unwrap();
    let pieces = pieces_of(sk, &right);
    // The anchor is the piece with the oldest (lowest numbered) id: the copy detach made.
    let anchor = pieces[0].clone();
    run(&mut s, "sketch.delete", json!({"entities": [anchor.clone()]}));
    let sk = s.doc.sketch(sid).unwrap();
    let left = pieces_of(sk, &right);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_ne!(left[0], anchor);
    assert_solved(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    let sk = evaluated(&s, sid);
    let ends = piece_ends(&sk, &left[0]);
    assert!(ends.iter().all(|e| (e[0] - 50.0).abs() < 1e-6), "the sibling follows the edge: {ends:?}");
    assert_each_piece_tied(&sk, &right);
}

/// Deleting the hidden source of cut pieces by id releases them to plain curves at once, not
/// at the next reload (#8979).
#[test]
fn deleting_a_cut_source_releases_its_pieces() {
    let mut s = Session::default();
    let (sid, bottom, _) = top_face_sketch(&mut s);
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 10]], "ids": ["cut"]}));
    let r = run(&mut s, "sketch.trim", json!({"curve": bottom, "at": [5, 0]}));
    let piece = r["result"]["trimmed"].as_str().unwrap().to_string();
    run(&mut s, "sketch.delete", json!({"entities": [bottom.clone()]}));
    let sk = s.doc.sketch(sid).unwrap();
    let i = sk.curve_index(&piece).expect("the piece stays when its source is deleted");
    assert!(sk.curves[i].cut_from.is_none(), "an orphan piece names no source");
    assert!(sk.curves.iter().all(|c| c.cut_from.as_deref() != Some(bottom.as_str())));
}

/// The pieces of a broken projected arc share one centre tied to the source's (#8979), so they
/// follow the source when its centre moves, not only its radius, even after the piece that was
/// tied there first is deleted.
#[test]
fn a_broken_projected_arc_follows_its_moving_centre() {
    for delete_anchor in [false, true] {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "r", "expression": "10 mm"}));
        run(&mut s, "parameters.change", json!({"name": "cx", "expression": "3 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
        let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [3, 4], "start": [13, 4], "sweep": 180}))["created"]["curves"][0]
            .as_str()
            .unwrap()
            .to_string();
        let centre = format!("{arc}.center");
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", centre.clone()], "type": "horizontal", "value": "cx"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", centre], "type": "vertical", "value": 4}));
        run(&mut s, "sketch.dimension", json!({"entities": [arc], "type": "radius", "value": "r"}));
        run(&mut s, "sketch.finish", json!({}));
        let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Source", "curve": arc}]}));
        let projected = s.doc.sketch(target).unwrap().curves.iter().find(|c| c.link.is_some()).unwrap().id.clone();
        run(&mut s, "sketch.break", json!({"curve": projected, "points": [[3, 14]]}));
        let pieces = pieces_of(s.doc.sketch(target).unwrap(), &projected);
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        if delete_anchor {
            run(&mut s, "sketch.delete", json!({"entities": [pieces[0].clone()]}));
        }
        assert_solved(&mut s);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "parameters.change", json!({"name": "cx", "expression": "8 mm"}));
        run(&mut s, "parameters.change", json!({"name": "r", "expression": "12 mm"}));
        let sk = evaluated(&s, target);
        let left = pieces_of(&sk, &projected);
        assert_eq!(left.len(), if delete_anchor { 1 } else { 2 }, "{left:?}");
        for piece in left {
            let solidcraft_sketch::CurveKind::Arc { c, a, b } = sk.curves[sk.curve_index(&piece).unwrap()].kind else {
                panic!("{piece} is not an arc")
            };
            let c = sk.point(c).unwrap();
            assert!((c.x - 8.0).abs() < 1e-6 && (c.y - 4.0).abs() < 1e-6, "{piece} keeps the source's centre: {c:?}");
            for end in [sk.point(a).unwrap(), sk.point(b).unwrap()] {
                assert!(((end - c).len() - 12.0).abs() < 1e-6, "{piece} keeps to the source's circle: {end:?}");
            }
        }
    }
}

/// A Fillet that splits a cut piece of a projected edge leaves the new piece following the model
/// too (#8979), for a line and for an arc: each piece has exactly one tie to its source.
#[test]
fn a_fillet_that_splits_a_cut_piece_keeps_the_new_piece_tied_to_its_source() {
    // A line: trim the bottom edge, then round a free stem that ends on the middle of the piece.
    let mut s = Session::default();
    let (sid, bottom, _) = top_face_sketch(&mut s);
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 10]], "ids": ["cut"]}));
    run(&mut s, "sketch.trim", json!({"curve": bottom, "at": [5, 0]}));
    let piece = pieces_of(s.doc.sketch(sid).unwrap(), &bottom)[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[25, 15], [25, 0]], "ids": ["stem"]}));
    run(&mut s, "sketch.fillet", json!({"a": "stem", "b": piece, "radius": 2}));
    let sk = s.doc.sketch(sid).unwrap();
    assert!(pieces_of(sk, &bottom).len() >= 2, "the fillet split the piece: {:?}", pieces_of(sk, &bottom));
    assert_each_piece_tied(sk, &bottom);
    assert_solved(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    let sk = evaluated(&s, sid);
    assert_each_piece_tied(&sk, &bottom);

    // An arc: trim the projected half circle at both ends, then round a stem on its middle.
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "sweep": 180}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{arc}.center"), "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [arc], "type": "radius", "value": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Source", "curve": arc}]}));
    let projected = s.doc.sketch(target).unwrap().curves.iter().find(|c| c.link.is_some()).unwrap().id.clone();
    for (id, x) in [("left", -5), ("right", 5)] {
        run(&mut s, "sketch.line", json!({"points": [[x, -30], [x, 30]], "ids": [id]}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": id, "fixed": true}));
    }
    let t = 15f64.to_radians();
    let first = run(&mut s, "sketch.trim", json!({"curve": projected, "at": [10.0 * t.det_cos(), 10.0 * t.det_sin()]}));
    let piece = first["result"]["trimmed"].as_str().unwrap().to_string();
    run(&mut s, "sketch.trim", json!({"curve": piece, "at": [-10.0 * t.det_cos(), 10.0 * t.det_sin()]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 10]], "ids": ["stem"]}));
    run(&mut s, "sketch.fillet", json!({"a": "stem", "b": piece, "radius": 1}));
    let sk = s.doc.sketch(target).unwrap();
    assert!(pieces_of(sk, &projected).len() >= 2, "the fillet split the piece: {:?}", pieces_of(sk, &projected));
    assert_each_piece_tied(sk, &projected);
    assert_solved(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "15 mm"}));
    let sk = evaluated(&s, target);
    for piece in pieces_of(&sk, &projected) {
        let solidcraft_sketch::CurveKind::Arc { c, a, b } = sk.curves[sk.curve_index(&piece).unwrap()].kind else { panic!("{piece} is not an arc") };
        let c = sk.point(c).unwrap();
        for end in [sk.point(a).unwrap(), sk.point(b).unwrap()] {
            assert!(((end - c).len() - 15.0).abs() < 1e-6, "{piece} follows the source's radius: {end:?}");
        }
    }
}

/// A projected spline whose link is lost is refused for a live cut, here where a line crosses it,
/// with the way out named. With its link it is cut live since #40069.
#[test]
fn live_cut_refuses_what_it_cannot_follow() {
    let mut s = Session::default();
    let (station, target) = s_station_projected(&mut s);
    rail(&mut s, "cut", 12.0);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": station}));
    run(&mut s, "sketch.delete", json!({"entities": ["s1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": target}));
    let before = s.doc.to_json();
    for cmd in ["sketch.trim", "sketch.break"] {
        let e = s.execute(cmd, &json!({"curve": "s1", "at": [0, 0]})).unwrap_err().to_string();
        assert!(e.contains("lost") && e.contains("Break Link"), "{cmd}: {e}");
    }
    assert_eq!(s.doc.to_json(), before, "a refusal changes nothing");
}

/// The sketch's curves as evaluated (after its links were refreshed): (id, construction).
fn evaluated_curves(s: &Session, id: u64) -> Vec<(String, bool)> {
    s.model.state().sketch(id).unwrap().sketch.curves.iter().map(|c| (c.id.clone(), c.construction)).collect()
}

#[test]
fn deleting_part_of_an_intersection_does_not_bring_it_back() {
    // #5098: a dome, its section on XZ (arc `a1`, line `l1`) as construction, then the arc deleted.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [0, -10], "end": [10, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -10], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": 1, "axis": "Z"}));
    let id = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    let r = run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Body1"}]}));
    let mut made = ids(&r["created"]["curves"]);
    made.sort();
    assert_eq!(made, ["a1", "l1"], "{r}");
    run(&mut s, "sketch.construction", json!({"curves": ["a1", "l1"], "value": true}));
    run(&mut s, "sketch.delete", json!({"entities": ["a1"]}));
    run(&mut s, "sketch.finish", json!({}));
    // Evaluated, the arc stays gone and the line stays construction: nothing was rebuilt.
    assert_eq!(evaluated_curves(&s, id), [("l1".to_string(), true)]);
    // The line no longer follows the body; it kept its place on the section (x from -10 to 10).
    let sk = s.doc.sketch(id).unwrap();
    assert!(sk.links.is_empty() && sk.curves.iter().all(|c| c.link.is_none()), "{:?}", sk.links);
    let mut xs: Vec<f64> = sk.points.iter().filter(|p| p.id != "origin").map(|p| p.pos.x).collect();
    xs.sort_by(f64::total_cmp);
    assert!(xs.len() == 2 && (xs[0] + 10.0).abs() < 1e-6 && (xs[1] - 10.0).abs() < 1e-6, "{xs:?}");
    // Reopened, the same.
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(evaluated_curves(&reopened, id), [("l1".to_string(), true)]);
}

#[test]
fn deleting_one_edge_of_a_projected_face_keeps_the_others_as_they_were() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10}));
    let id = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15}))["sketch"].as_u64().unwrap();
    let r = run(&mut s, "sketch.project", json!({"refs": [{"face": [10, 10, 10]}]}));
    let lines = ids(&r["created"]["curves"]);
    assert_eq!(lines.len(), 4, "{r}");
    run(&mut s, "sketch.construction", json!({"curves": lines, "value": true}));
    run(&mut s, "sketch.delete", json!({"entities": [lines[0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let kept: Vec<(String, bool)> = lines[1..].iter().map(|l| (l.clone(), true)).collect();
    assert_eq!(evaluated_curves(&s, id), kept);

    // Deleting the whole link still just removes it.
    let id = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15}))["sketch"].as_u64().unwrap();
    let r = run(&mut s, "sketch.project", json!({"refs": [{"face": [10, 10, 10]}]}));
    run(&mut s, "sketch.delete", json!({"entities": ids(&r["created"]["curves"])}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(evaluated_curves(&s, id).is_empty());
    assert!(s.doc.sketch(id).unwrap().links.is_empty());
}

/// The edge a projection was made from goes with its body: the sketch fails, naming the
/// projection by its body and curve, instead of keeping a lost link.
#[test]
fn a_reference_whose_body_is_gone_fails_its_sketch_naming_the_lost_projection() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let boxf = s.doc.features.last().unwrap().id;
    let box_name = s.doc.features.last().unwrap().name.clone();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [5, 0, 10]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let name = s.doc.sketch(s.doc.features.last().unwrap().id).unwrap().links[0].edge_name.clone().unwrap();
    run(&mut s, "timeline.suppress", json!({"feature": boxf, "suppressed": true}));
    let r = s.model.results.last().unwrap();
    let error = r.error.as_deref().unwrap_or_default();
    let read = solidcraft_doc::lost_projection_parts(error).map(|t| (t.feature, t.count, t.listed));
    // The suppressed box is still in the design: the message names it as where the edge came from.
    let listed = format!("projected edge of Body1 (curve l1; made by {box_name})");
    assert_eq!(read, Some((r.name.as_str(), 1, listed.as_str())), "{r:?}");
    assert!(!error.contains(&name), "{error}");
}

/// #25835: a design saved when a join took a sweep's two collinear walls into the face beside
/// them named the projected edge past them by that face. A sweep saved before `whole_curves`
/// sweeps a wall per profile segment, and its join leaves the outer one, a strip, a face of its
/// own between them: the projection is found again on the edge at its saved point, past the
/// strip, not on the strip's edge beside the block's face.
#[test]
fn a_projection_saved_past_an_old_sweep_s_coplanar_strip_is_found_again() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"infer": false, "points": [[0, 0], [20, 0], [20, 10], [0, 10], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "body_name": "Block"}));
    // A ledge along the block's front wall (y = 0), on the block's side of it: its profile's two
    // lines on the wall's plane run from z 9 to 12 and from 12 to 12.6, the ledge's top.
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Ledge profile"}));
    run(&mut s, "sketch.line", json!({"infer": false, "points": [[0, 9], [0, 12], [0, 12.6], [3, 12.6], [3, 9], [0, 9]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ledge path"}));
    run(&mut s, "sketch.line", json!({"infer": false, "points": [[0, 0], [20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let path = s.doc.features.last().unwrap().id;
    run(
        &mut s,
        "solid.sweep",
        json!({"sketch": "Ledge profile", "path_sketch": path, "path": ["l1"], "operation": "join", "targets": ["Block"], "name": "Ledge"}),
    );
    let ledge = s.doc.features.last().unwrap().id;
    // The front edge of the ledge's top, seen from the front: it projects at z 12.6, the strip's
    // edge beside the block's wall at z 12.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Front"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [10, 0, 12.6], "body": "Block"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let front = s.doc.features.last().unwrap().id;
    let name = s.doc.sketch(front).unwrap().links[0].edge_name.clone().unwrap();
    // A wall per straight run of the profile: the block's front wall reaches the ledge's top.
    assert!(!name.contains("side:l2"), "{name}");
    let heights = |s: &Session| {
        let state = s.model.state();
        let ss = state.sketch(front).unwrap();
        let link = &ss.sketch.links[0];
        assert!(!link.lost);
        ss.sketch.link_points(&link.id).into_iter().map(|i| ss.plane.to_world(ss.sketch.points[i].pos).z).collect::<Vec<_>>()
    };
    assert!(heights(&s).iter().all(|z| (z - 12.6).abs() < 1e-9), "{:?}", heights(&s));
    // Swept a wall per segment, as a design saved before `whole_curves` sweeps it: the wall from
    // 12 to 12.6 is a face of its own now, between the block's wall and the ledge's top.
    let solidcraft_doc::FeatureKind::Sweep { whole_curves, .. } = &mut s.doc_mut().feature_mut(ledge).unwrap().kind else {
        panic!("the ledge is a sweep");
    };
    *whole_curves = false;
    s.refresh();
    assert_eq!(error_of(&s, "Front"), None);
    assert!(heights(&s).iter().all(|z| (z - 12.6).abs() < 1e-9), "{:?}", heights(&s));
}

#[test]
fn drawing_on_a_model_vertex_projects_it() {
    let mut s = Session::default();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.line", json!({"points": ["vertex:40,30,20", [60, 45]]}));
    let l = ids(&r["curves"])[0].clone();
    let si = inspect(&mut s);
    let start = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == l).unwrap()["start"].clone();
    let p = si["points"].as_array().unwrap().iter().find(|p| p["id"] == start).unwrap().clone();
    assert!(p["link"].is_string(), "{p}");
    assert_eq!(p["fixed"], true);
    assert!((p["at"][0].as_f64().unwrap() - 40.0).abs() < 1e-9);
    // Snapping onto an edge projects it and keeps the point on it.
    let r = run(&mut s, "sketch.line", json!({"points": [{"on_edge": [20, 0, 20]}, [20, -15]]}));
    assert_eq!(ids(&r["curves"]).len(), 1);
    let si = inspect(&mut s);
    assert!(si["constraints"].as_array().unwrap().iter().any(|c| c["type"] == "point_on_curve"), "{si}");
}

/// A model vertex or edge snapped to while drawing in a sketch of a moved and turned part, or
/// given as a constraint's operand there, is picked where the world shows it, as
/// `sketch.project`'s references are: it lands on that corner and that edge. They used to be
/// looked for at the world point in the part's own frame, and were refused ("the vertex no
/// longer exists").
#[test]
fn drawing_on_a_model_vertex_of_a_moved_part_projects_it() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, -12, 5]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 1, 0], "angle": "30 deg", "origin": [40, 0, 0]}));
    let frame = s.active_component_frame();
    let world = |x: f64, y: f64, z: f64| {
        let p = solidcraft_doc::apply_point(&frame, cad_values::Vec3::new(x, y, z));
        [p.x, p.y, p.z]
    };
    // The part's own XY plane: its top corner (30, 20, 10) projects to (30, 20) there, and a
    // point on its top front edge to the line y = 0.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let [x, y, z] = world(30.0, 20.0, 10.0);
    for corner in [json!({"vertex": [x, y, z]}), json!(format!("vertex:{x},{y},{z}"))] {
        let r = run(&mut s, "sketch.line", json!({"points": [corner, [60, 45]]}));
        let l = ids(&r["curves"])[0].clone();
        let si = inspect(&mut s);
        let start = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == l).unwrap()["start"].clone();
        let p = si["points"].as_array().unwrap().iter().find(|p| p["id"] == start).unwrap().clone();
        assert!(p["link"].is_string(), "{p}");
        let at = [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()];
        assert!((at[0] - 30.0).abs() < 1e-6 && (at[1] - 20.0).abs() < 1e-6, "{corner}: {at:?}");
    }
    let r = run(&mut s, "sketch.line", json!({"points": [{"on_edge": world(15.0, 0.0, 10.0)}, [15, -15]]}));
    let l = ids(&r["curves"])[0].clone();
    let si = inspect(&mut s);
    let start = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == l).unwrap()["start"].clone();
    let p = si["points"].as_array().unwrap().iter().find(|p| p["id"] == start).unwrap().clone();
    let at = [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()];
    assert!((at[0] - 15.0).abs() < 1e-6 && at[1].abs() < 1e-6, "{at:?}");
    // A constraint's operand on the model is picked in the world alike: a point made coincident
    // with the corner goes to (30, 20).
    run(&mut s, "sketch.point", json!({"point": [3, 4], "id": "free"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "free", "b": {"vertex": [x, y, z]}}));
    let si = inspect(&mut s);
    let p = si["points"].as_array().unwrap().iter().find(|p| p["id"] == "free").unwrap().clone();
    let at = [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()];
    assert!((at[0] - 30.0).abs() < 1e-6 && (at[1] - 20.0).abs() < 1e-6, "{at:?}");
}

/// A sketch on a face of a part's first placement reads the model where that placement is, even
/// with another placement of the part active: a snap to the first placement's corner lands on it
/// as it did before the other placement was activated.
#[test]
fn a_face_sketch_snaps_where_its_own_placement_is() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let other = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let first = s.doc.occurrences.iter().find(|o| o.id != other).unwrap().id;
    run(&mut s, "component.activate", json!({"component": "Part", "occurrence": first, "path": [first]}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [15, 10, 10]}, "project_edges": false}));
    let snapped = |s: &mut Session| {
        let before: Vec<Value> = inspect(s)["points"].as_array().unwrap().iter().map(|p| p["id"].clone()).collect();
        run(s, "sketch.point", json!({"point": {"vertex": [30, 20, 10]}}));
        let si = inspect(s);
        let p = si["points"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| !before.contains(&p["id"]) && p["link"].is_string())
            .unwrap_or_else(|| panic!("{si}"))
            .clone();
        [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()]
    };
    let at_first = snapped(&mut s);
    run(&mut s, "component.activate", json!({"component": "Part", "occurrence": other, "path": [other]}));
    let at_other = snapped(&mut s);
    assert!((at_first[0] - at_other[0]).abs() < 1e-6 && (at_first[1] - at_other[1]).abs() < 1e-6, "{at_first:?} {at_other:?}");
}

/// A drawing tool in a root sketch snaps to a corner of a part's further placement, picked
/// without a body, and the point stays on that placement's corner when it moves (#33715). A
/// 50 x 50 x 90 box, placed again 200 mm up: its copy's corner (50, 50, 290) is (50, 290) on the
/// YZ plane. The snap used to be refused ("vertex: the vertex no longer exists"), as only the
/// first placement was searched for it.
#[test]
fn a_root_sketch_snaps_to_a_vertex_of_a_further_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pack"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 90}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": 1, "translate": [0, 0, 200]}))["occurrence"].as_u64().unwrap();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "YZ"}))["sketch"].as_u64().unwrap();
    // A linked point at (y, z) on the plane, and with `corner` a rectangle's corner held there.
    let linked_at = |s: &mut Session, y: f64, z: f64, corner: bool| {
        let si = inspect(s);
        let near = |p: &Value| (p["at"][0].as_f64().unwrap() - y).abs() < 1e-6 && (p["at"][1].as_f64().unwrap() - z).abs() < 1e-6;
        let points = si["points"].as_array().unwrap();
        assert!(points.iter().any(|p| p["link"].is_string() && near(p)), "no linked point at ({y}, {z}): {si}");
        assert!(!corner || points.iter().any(|p| p["link"].is_null() && near(p)), "no corner at ({y}, {z}): {si}");
    };
    // The first placement's corner, as before, and the copy's.
    run(&mut s, "sketch.line", json!({"points": [{"vertex": [50, 50, 90]}, [80, 130]]}));
    linked_at(&mut s, 50.0, 90.0, false);
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": {"vertex": [50, 50, 290]}, "p1": [80, 330]}));
    linked_at(&mut s, 50.0, 290.0, true);
    // The point follows the copy, not the first placement.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": copy, "translate": [0, 0, 10], "capture": true}));
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    linked_at(&mut s, 50.0, 300.0, true);
}

/// A drawing tool in a root sketch snaps onto an edge of a part's further placement, picked
/// without a body, and the point stays on that placement's edge when it moves (#33715). The
/// copy's top edge along Y, through (50, 25, 290), is the line z = 290 on the YZ plane.
#[test]
fn a_root_sketch_snaps_onto_an_edge_of_a_further_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pack"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 90}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": 1, "translate": [0, 0, 200]}))["occurrence"].as_u64().unwrap();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "YZ"}))["sketch"].as_u64().unwrap();
    // The line's start, kept on a projected edge.
    let start_at = |s: &mut Session, line: &str| {
        let si = inspect(s);
        assert!(si["constraints"].as_array().unwrap().iter().any(|c| c["type"] == "point_on_curve"), "{si}");
        let start = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == line).unwrap()["start"].clone();
        let p = si["points"].as_array().unwrap().iter().find(|p| p["id"] == start).unwrap().clone();
        (p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap())
    };
    let r = run(&mut s, "sketch.line", json!({"points": [{"on_edge": [50, 25, 290]}, [80, 330]]}));
    let line = ids(&r["curves"])[0].clone();
    let (y, z) = start_at(&mut s, &line);
    assert!((y - 25.0).abs() < 1e-6 && (z - 290.0).abs() < 1e-6, "({y}, {z})");
    // The point follows the copy, not the first placement.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": copy, "translate": [0, 0, 10], "capture": true}));
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let (y, z) = start_at(&mut s, &line);
    assert!((y - 25.0).abs() < 1e-6 && (z - 300.0).abs() < 1e-6, "({y}, {z})");
}

/// A root sketch edited with the timeline left in place looks for a further placement's edge
/// only among the bodies before it, as the link reads them (#33715): an edge snap 0.5 mm off
/// the root box's top edge, right on the edge of a part's copy made after the sketch, keeps
/// to the root box's edge instead of failing on a body the sketch cannot read.
#[test]
fn an_edge_snap_in_a_sketch_edited_in_place_ignores_later_placements() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pack"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": 1, "translate": [0, 0, 40.5]}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 90}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "YZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [-20, -20]}));
    run(&mut s, "sketch.finish", json!({}));
    // After the sketch: a box in the part, its copy's top edge through (50, 25, 90.5).
    run(&mut s, "component.activate", json!({"component": 1}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 50}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.edit", json!({"sketch": sketch, "restore_marker": false}));
    let r = run(&mut s, "sketch.line", json!({"points": [{"on_edge": [50, 25, 90.5]}, [80, 130]]}));
    let line = ids(&r["curves"])[0].clone();
    let si = inspect(&mut s);
    let start = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == line).unwrap()["start"].clone();
    let p = si["points"].as_array().unwrap().iter().find(|p| p["id"] == start).unwrap().clone();
    let (y, z) = (p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap());
    assert!((z - 90.0).abs() < 1e-6, "({y}, {z}): {si}");
}

/// A sketch on a face of a part's first placement, with another placement of the part active,
/// snaps to a further placement of another part where the snap is, not where the active
/// placement would put it (#33715): the second part's corner (30, 50, 10) on its first
/// placement lands where it does with the sketch's own placement active, not on its copy 100 mm
/// along X.
#[test]
fn a_face_sketch_snaps_to_the_placement_under_the_snap_with_another_placement_active() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let other = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let first = s.doc.occurrences.iter().find(|o| o.id != other).unwrap().id;
    run(&mut s, "component.create", json!({"name": "Bar", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let bar_copy = run(&mut s, "occurrence.copy", json!({"component": "Bar", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    // Both bars 40 mm along Y, clear of the part's top face: corners (30, 50, 10) and (130, 50, 10).
    let bar = s.doc.occurrences.iter().find(|o| o.id == bar_copy).unwrap().component;
    let bars: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component == bar).map(|o| o.id).collect();
    for o in bars {
        run(&mut s, "occurrence.move", json!({"occurrence": o, "translate": [0, 40, 0], "capture": true}));
    }
    run(&mut s, "component.activate", json!({"component": "Part", "occurrence": first, "path": [first]}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [15, 10, 10]}, "project_edges": false}));
    let snapped = |s: &mut Session| {
        let before: Vec<Value> = inspect(s)["points"].as_array().unwrap().iter().map(|p| p["id"].clone()).collect();
        run(s, "sketch.point", json!({"point": {"vertex": [30, 50, 10]}}));
        let si = inspect(s);
        let p = si["points"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| !before.contains(&p["id"]) && p["link"].is_string())
            .unwrap_or_else(|| panic!("{si}"))
            .clone();
        [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()]
    };
    let at_first = snapped(&mut s);
    run(&mut s, "component.activate", json!({"component": "Part", "occurrence": other, "path": [other]}));
    let at_other = snapped(&mut s);
    assert!((at_first[0] - at_other[0]).abs() < 1e-6 && (at_first[1] - at_other[1]).abs() < 1e-6, "{at_first:?} {at_other:?}");
}

#[test]
fn fit_curves_to_a_mesh_section() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 7, "height": 30}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    let name = s.model.state().bodies[0].name.clone();
    let r = run(&mut s, "sketch.fit_curves_to_section", json!({"body": name}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 1, "{r}");
    let si = inspect(&mut s);
    assert!(si["links"].as_array().unwrap().is_empty());
    let c = &si["curves"][0];
    assert_eq!(c["type"], "circle");
    assert!(c.get("link").is_none());
    assert!(s.execute("sketch.fit_curves_to_section", &json!({"body": "nope"})).is_err());
}

/// Fit Curves to Section takes a part's further placement by the name the world gives it, as
/// Intersect does, and fits that placement's section. A 30 x 20 x 10 box in a part, placed again
/// 50 mm up: the plane z = 55 crosses only the second placement, in a 30 x 20 rectangle. The name
/// used to be refused ("no body `Body1 (Part:2)`").
#[test]
fn fit_curves_to_the_section_of_a_further_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 0, 50]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 55}));
    let r = run(&mut s, "sketch.fit_curves_to_section", json!({"body": "Body1 (Part:2)"}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 4, "{r}");
    let si = inspect(&mut s);
    assert!(si["links"].as_array().unwrap().is_empty(), "{si}");
    let mut corners: Vec<[i64; 2]> = si["points"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["id"] != "origin")
        .map(|p| [p["at"][0].as_f64().unwrap().round() as i64, p["at"][1].as_f64().unwrap().round() as i64])
        .collect();
    corners.sort();
    corners.dedup();
    assert_eq!(corners, [[0, 0], [0, 20], [30, 0], [30, 20]], "{si}");
    run(&mut s, "sketch.finish", json!({}));
    // A move not yet captured counts too: the first placement moved up to z = 100, uncaptured,
    // is fitted where it is shown, on the plane z = 105.
    let first = s.doc.occurrences.iter().map(|o| o.id).min().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [0, 0, 100], "capture": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 105}));
    let r = run(&mut s, "sketch.fit_curves_to_section", json!({"body": "Body1"}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 4, "{r}");
}

/// A 60 x 40 x 12 mm plate with its four upright edges rounded (radius 10), a boss of radius 12
/// on it up to z = 30, a bore of radius 7 through both and two bolt holes of radius 3: the body
/// `Mount`.
fn mount(s: &mut Session) {
    for (id, p) in [
        ("solid.box", json!({"length": 60, "width": 40, "height": 12, "body_name": "Mount"})),
        ("solid.fillet", json!({"edges": [[0, 0, 6], [60, 0, 6], [0, 40, 6], [60, 40, 6]], "radius": 10})),
        ("solid.cylinder", json!({"base": [30, 20, 12], "radius": 12, "height": 18, "operation": "join"})),
        ("solid.cylinder", json!({"base": [30, 20, -1], "radius": 7, "height": 40, "operation": "cut"})),
        ("solid.cylinder", json!({"base": [10, 20, -1], "radius": 3, "height": 20, "operation": "cut"})),
        ("solid.cylinder", json!({"base": [50, 20, -1], "radius": 3, "height": 20, "operation": "cut"})),
    ] {
        run(s, id, p);
    }
}

/// A design whose only feature imports one mesh body, `Mesh`, with no shading normals (as an STL
/// has none).
fn mesh_design(positions: Vec<f64>, triangles: Vec<u32>) -> Session {
    let mut doc = solidcraft_doc::Document::default();
    let mesh = solidcraft_doc::MeshData {
        name: "Mesh".into(),
        positions: positions.into(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    doc.add_feature(solidcraft_doc::FeatureKind::MeshImport { file: "shapes.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    Session::new(doc)
}

/// Fit Curves to Mesh Section on a new sketch `z` mm above XY, then the sketch as inspected.
fn fit_section_at(s: &mut Session, body: &str, z: f64) -> Value {
    run(s, "sketch.create", json!({"plane": "XY", "offset": format!("{z} mm")}));
    run(s, "sketch.fit_curves_to_section", json!({"body": body}));
    let si = inspect(s);
    run(s, "sketch.finish", json!({}));
    si
}

fn at(v: &Value) -> [f64; 2] {
    [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()]
}

/// Whether every line and arc of a sketch ends where another of its curves ends: the outlines
/// the fit made are closed.
fn ends_meet(si: &Value) -> bool {
    let curves = si["curves"].as_array().unwrap();
    let ends: Vec<(usize, [f64; 2])> = curves
        .iter()
        .enumerate()
        .filter(|(_, c)| c["type"] == "line" || c["type"] == "arc")
        .flat_map(|(i, c)| [(i, at(&c["start_at"])), (i, at(&c["end_at"]))])
        .collect();
    ends.iter().all(|(i, e)| ends.iter().any(|(j, f)| i != j && (e[0] - f[0]).det_hypot(e[1] - f[1]) < 1e-9))
}

/// Checks a section of [`mount`] through its plate (0 < z < 12) against the part, every curve
/// within `tol` of it: the four sides, the four corner rounds and the three holes, closed, with
/// the plate's area and the holes'.
fn assert_plate_section(si: &Value, tol: f64) {
    let curves = si["curves"].as_array().unwrap();
    let of = |kind: &str| curves.iter().filter(|c| c["type"] == kind).cloned().collect::<Vec<_>>();
    let (lines, arcs, circles) = (of("line"), of("arc"), of("circle"));
    assert_eq!((lines.len(), arcs.len(), circles.len(), curves.len()), (4, 4, 3, 11), "{si}");
    let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).det_hypot(p[1] - q[1]) <= tol;
    let sides = [[[0., 10.], [0., 30.]], [[60., 10.], [60., 30.]], [[10., 0.], [50., 0.]], [[10., 40.], [50., 40.]]];
    for side in sides {
        let found = lines.iter().any(|l| {
            let (a, b) = (at(&l["start_at"]), at(&l["end_at"]));
            (near(a, side[0]) && near(b, side[1])) || (near(a, side[1]) && near(b, side[0]))
        });
        assert!(found, "no side {side:?} in {si}");
    }
    for c in [[10., 10.], [50., 10.], [50., 30.], [10., 30.]] {
        assert!(arcs.iter().any(|a| near(at(&a["center_at"]), c) && (a["radius"].as_f64().unwrap() - 10.).abs() <= tol), "no round at {c:?} in {si}");
    }
    for (c, r) in [([10., 20.], 3.), ([30., 20.], 7.), ([50., 20.], 3.)] {
        assert!(circles.iter().any(|h| near(at(&h["center_at"]), c) && (h["radius"].as_f64().unwrap() - r).abs() <= tol), "no hole at {c:?} in {si}");
    }
    assert!(ends_meet(si), "{si}");
    // The plate, rounded and less its holes, and the holes: each within its outline's length
    // times the tolerance.
    let pi = std::f64::consts::PI;
    let mut areas: Vec<f64> = si["profiles"].as_array().unwrap().iter().map(|p| p["area_mm2"].as_f64().unwrap()).collect();
    areas.sort_by(f64::total_cmp);
    let want = [9. * pi, 9. * pi, 49. * pi, 2000. + 100. * pi - 67. * pi];
    let lengths = [6. * pi, 6. * pi, 14. * pi, 120. + 20. * pi];
    assert_eq!(areas.len(), 4, "{si}");
    for ((got, want), length) in areas.iter().zip(want).zip(lengths) {
        assert!((got - want).abs() <= length * tol, "area {got} vs {want} in {si}");
    }
}

/// An STL carries no shading normals, so every facet of its mesh body was shaded flat and the
/// section took each vertex of a round for a crease: its crossings fell on the facets' chords,
/// inside the surface by up to the mesh's sag, and the fit broke each round and hole into
/// hundreds of short lines and could leave the outline open. The section now takes the surface
/// from the facets, and fits it to their sag: the curves are the part's own, within the export's
/// chord (2e-4 of the part's 78 mm box diagonal) of it.
#[test]
fn an_stl_section_is_fitted_with_the_parts_lines_arcs_and_circles() {
    let dir = crate::tests::Folder::new("fit-stl-section");
    let stl = dir.path("mount.stl");
    let mut src = Session::default();
    mount(&mut src);
    run(&mut src, "file.export_stl", json!({ "path": stl }));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({ "path": stl }));
    let body = s.model.state().bodies[0].name.clone();
    let chord = 2e-4 * (60f64.det_powi(2) + 40f64.det_powi(2) + 30f64.det_powi(2)).sqrt();
    for z in [3.0, 6.0, 10.0] {
        assert_plate_section(&fit_section_at(&mut s, &body, z), chord);
    }
    // Through the boss: two circles, its wall and the bore.
    let si = fit_section_at(&mut s, &body, 20.0);
    let mut radii: Vec<f64> =
        si["curves"].as_array().unwrap().iter().filter(|c| c["type"] == "circle").map(|c| c["radius"].as_f64().unwrap()).collect();
    radii.sort_by(f64::total_cmp);
    assert_eq!(si["curves"].as_array().unwrap().len(), 2, "{si}");
    assert!(radii.len() == 2 && (radii[0] - 7.).abs() <= chord && (radii[1] - 12.).abs() <= chord, "{si}");
}

/// How far `p` lies from [`mount`]'s outline through its plate: its rounded rectangle, or the
/// nearest of its three holes.
fn off_the_plate(p: [f64; 2]) -> f64 {
    let (x, y) = (p[0], p[1]);
    let (cx, cy) = (x.clamp(10., 50.), y.clamp(10., 30.));
    let outer = if x != cx && y != cy {
        ((x - cx).det_hypot(y - cy) - 10.).abs()
    } else {
        [x.abs(), (60. - x).abs(), y.abs(), (40. - y).abs()].into_iter().fold(f64::MAX, f64::min)
    };
    [([10., 20.], 3.), ([30., 20.], 7.), ([50., 20.], 3.)].iter().map(|(c, r)| ((x - c[0]).det_hypot(y - c[1]) - r).abs()).fold(outer, f64::min)
}

/// A scan's mesh is noisy: the mount's mesh with each vertex moved up to `amp` mm along each axis
/// (by a fixed formula of where it is, so the copies of a vertex the display mesh keeps for each
/// face move alike and the mesh stays closed), as a mesh body without normals.
fn noisy_mount(amp: f64) -> Session {
    let mut src = Session::default();
    mount(&mut src);
    let mesh = src.model.state().bodies[0].body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let jitter = |p: cad_values::Vec3, axis: f64| {
        let x = (p.x * 12.9898 + p.y * 78.233 + p.z * 37.719 + axis * 4.581).det_sin() * 43758.5453;
        (x - x.floor()) * 2.0 - 1.0
    };
    let positions =
        mesh.positions.iter().flat_map(|p| [p.x + amp * jitter(*p, 0.), p.y + amp * jitter(*p, 1.), p.z + amp * jitter(*p, 2.)]).collect();
    mesh_design(positions, mesh.triangles.iter().flatten().copied().collect())
}

/// A noisy mesh's section keeps its outlines closed, the holes circles, every curve within its
/// noise of the part: each vertex lies within amp·√3 of the surface plus the mesh's 0.01 mm
/// chord, the lines run between points of the section and the arcs and circles are
/// least-squares fits through them. Noise tilts the normals of a round's narrow facets, so its
/// surface is not taken from them: the rounds come out as short lines, as before.
#[test]
fn a_noisy_mesh_section_keeps_its_outlines_closed() {
    for amp in [0.01, 0.05] {
        let mut s = noisy_mount(amp);
        let tol = amp * 3f64.sqrt() + 0.01;
        for z in [3.0, 6.0, 9.0] {
            let si = fit_section_at(&mut s, "Mesh", z);
            assert!(ends_meet(&si) && si["profiles"].as_array().unwrap().len() == 4, "{amp} mm at z {z}: {si}");
            let curves = si["curves"].as_array().unwrap();
            let of = |kind: &str| curves.iter().filter(|c| c["type"] == kind).collect::<Vec<_>>();
            let circles = of("circle");
            assert_eq!(circles.len(), 3, "{amp} mm at z {z}: {si}");
            for c in curves {
                let ends: Vec<[f64; 2]> = match c["type"].as_str() {
                    Some("circle") => {
                        let (o, r) = (at(&c["center_at"]), c["radius"].as_f64().unwrap());
                        vec![[o[0] + r, o[1]], [o[0], o[1] + r], [o[0] - r, o[1]], [o[0], o[1] - r]]
                    }
                    _ => vec![at(&c["start_at"]), at(&c["end_at"])],
                };
                assert!(ends.iter().all(|e| off_the_plate(*e) <= tol), "{amp} mm at z {z}: {c}");
            }
        }
    }
}

/// A prism of radius 7 and 30 mm tall with `n` sides, as a mesh without normals: its sides, a
/// quad of two triangles each, and a fan at each end.
fn prism(n: u32) -> Session {
    let ring =
        |z: f64| (0..n).map(move |k| f64::from(k) * std::f64::consts::TAU / f64::from(n)).flat_map(move |a| [7. * a.det_cos(), 7. * a.det_sin(), z]);
    let positions: Vec<f64> = ring(0.).chain(ring(30.)).chain([0., 0., 0., 0., 0., 30.]).collect();
    let (bottom, top) = (2 * n, 2 * n + 1);
    let mut triangles = Vec::new();
    for k in 0..n {
        let j = (k + 1) % n;
        triangles.extend([k, j, n + j, k, n + j, n + k, bottom, j, k, top, n + k, n + j]);
    }
    mesh_design(positions, triangles)
}

/// A slot's outline as a mesh without normals, 30 mm tall: a 30 mm bottom, a round of radius 3
/// that runs on tangentially into one of radius 6, the top, and a flat left side; each side a
/// quad of two triangles, a fan at each end. Its rounds' facets stray 3·(1 − cos 2.25°) = 0.0023
/// mm from them, within an STL export's chord.
fn slot_with_two_rounds() -> Session {
    let mut outline: Vec<[f64; 2]> = vec![[0., 0.]];
    let arc = |c: [f64; 2], r: f64, from: f64| {
        (0..20).map(move |k| (from + 4.5 * f64::from(k)).to_radians()).map(move |a| [c[0] + r * a.det_cos(), c[1] + r * a.det_sin()])
    };
    outline.extend(arc([30., 3.], 3., -90.));
    outline.extend(arc([27., 3.], 6., 0.));
    outline.extend([[27., 9.], [0., 9.]]);
    let n = u32::try_from(outline.len()).unwrap();
    let ring = |z: f64| outline.clone().into_iter().flat_map(move |[x, y]| [x, y, z]);
    let positions: Vec<f64> = ring(0.).chain(ring(30.)).chain([15., 4.5, 0., 15., 4.5, 30.]).collect();
    let (bottom, top) = (2 * n, 2 * n + 1);
    let mut triangles = Vec::new();
    for k in 0..n {
        let j = (k + 1) % n;
        triangles.extend([k, j, n + j, k, n + j, n + k, bottom, j, k, top, n + k, n + j]);
    }
    mesh_design(positions, triangles)
}

/// Where two rounds of a mesh without normals meet, each arc ends on its own fitted circle, a
/// few microns from the other's end: the outline did not close, and the sketch had nothing to
/// extrude. The two ends now meet, and each arc keeps its radius.
#[test]
fn a_mesh_section_closes_where_two_rounds_meet() {
    let si = fit_section_at(&mut slot_with_two_rounds(), "Mesh", 10.0);
    assert!(ends_meet(&si), "{si}");
    let radii: Vec<f64> = si["curves"].as_array().unwrap().iter().filter(|c| c["type"] == "arc").map(|c| c["radius"].as_f64().unwrap()).collect();
    assert!([3., 6.].iter().all(|r| radii.iter().any(|q| (q - r).abs() < 0.01)), "{si}");
}

/// A prism's mesh cut across. With 48 sides it stands for a cylinder: its facets stray from one
/// by 7·(1 − cos 3.75°) = 0.015 mm, within an STL export's chord (2e-4 of its 36.2 mm box
/// diagonal) of the surface the section takes from them, and its section is one circle through
/// the corners, exactly radius 7 (they lie on the surface). With 12 sides (0.24 mm off a circle)
/// or 8 (sides turning 45 degrees, a crease) it is the polygon it is: a line on each side
/// between its corners.
#[test]
fn a_mesh_without_normals_is_round_only_where_its_facets_follow_a_round_closely() {
    let si = fit_section_at(&mut prism(48), "Mesh", 10.0);
    let c = &si["curves"][0];
    assert!(si["curves"].as_array().unwrap().len() == 1 && c["type"] == "circle", "{si}");
    assert!((c["radius"].as_f64().unwrap() - 7.).abs() < 1e-6 && at(&c["center_at"]).iter().all(|x| x.abs() < 1e-6), "{c}");
    for n in [12u32, 8] {
        let si = fit_section_at(&mut prism(n), "Mesh", 10.0);
        let curves = si["curves"].as_array().unwrap();
        assert!(curves.len() == n as usize && curves.iter().all(|c| c["type"] == "line"), "{n} sides: {si}");
        let step = std::f64::consts::TAU / f64::from(n);
        let corner = |k: u32| [7. * (f64::from(k) * step).det_cos(), 7. * (f64::from(k) * step).det_sin()];
        for c in curves {
            for end in [at(&c["start_at"]), at(&c["end_at"])] {
                assert!((0..n).any(|k| (end[0] - corner(k)[0]).det_hypot(end[1] - corner(k)[1]) < 1e-9), "{n} sides: {c}");
            }
        }
        assert!(ends_meet(&si), "{n} sides: {si}");
    }
}

/// Build an extruded flat-shaded mesh from a 2D closed outline `(point, outward_normal)` over
/// `layers` vertical bands of height `height`, jittering each wall vertex along its outward normal
/// by up to `amp` mm using a deterministic hash of its position.
fn noisy_extruded_mesh(outline: &[([f64; 2], [f64; 2])], height: f64, layers: u32, amp: f64) -> Session {
    let n = u32::try_from(outline.len()).unwrap();
    let rings = layers + 1;
    let jitter = |x: f64, y: f64, z: f64| {
        let h = (x * 12.9898 + y * 78.233 + z * 37.719).det_sin() * 43758.5453;
        (h - h.floor()) * 2.0 - 1.0
    };
    let mut positions = Vec::with_capacity(usize::try_from((rings * n + 2) * 3).unwrap());
    let (mut cx, mut cy) = (0.0, 0.0);
    for (p, _) in outline {
        cx += p[0];
        cy += p[1];
    }
    cx /= outline.len() as f64;
    cy /= outline.len() as f64;
    for r in 0..rings {
        let z = height * f64::from(r) / f64::from(layers);
        for &(p, normal) in outline {
            let offset = amp * jitter(p[0], p[1], z);
            positions.extend([p[0] + normal[0] * offset, p[1] + normal[1] * offset, z]);
        }
    }
    let bottom = rings * n;
    let top = bottom + 1;
    positions.extend([cx, cy, 0.0, cx, cy, height]);
    let mut triangles = Vec::new();
    for r in 0..layers {
        let a = r * n;
        let b = (r + 1) * n;
        for k in 0..n {
            let j = (k + 1) % n;
            triangles.extend([a + k, a + j, b + j, a + k, b + j, b + k]);
        }
    }
    let top_ring = layers * n;
    for k in 0..n {
        let j = (k + 1) % n;
        triangles.extend([bottom, j, k, top, top_ring + k, top_ring + j]);
    }
    mesh_design(positions, triangles)
}

/// A 200 × 100 × 40 mm flat-shaded mesh with R25 rounded corners, sampled ~2 mm apart with
/// deterministic normal noise of amplitude `amp` mm.
fn noisy_rounded_rect(amp: f64) -> Session {
    let mut outline: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let straight = |out: &mut Vec<([f64; 2], [f64; 2])>, a: [f64; 2], b: [f64; 2], normal: [f64; 2], steps: usize| {
        for k in 0..steps {
            let t = k as f64 / steps as f64;
            out.push(([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], normal));
        }
    };
    let corner = |out: &mut Vec<([f64; 2], [f64; 2])>, c: [f64; 2], from_deg: f64, steps: usize| {
        for k in 0..steps {
            let a = (from_deg + 90.0 * k as f64 / steps as f64).to_radians();
            let (ca, sa) = (a.det_cos(), a.det_sin());
            out.push(([c[0] + 25.0 * ca, c[1] + 25.0 * sa], [ca, sa]));
        }
    };
    straight(&mut outline, [25., 0.], [175., 0.], [0., -1.], 75);
    corner(&mut outline, [175., 25.], -90., 20);
    straight(&mut outline, [200., 25.], [200., 75.], [1., 0.], 25);
    corner(&mut outline, [175., 75.], 0., 20);
    straight(&mut outline, [175., 100.], [25., 100.], [0., 1.], 75);
    corner(&mut outline, [25., 75.], 90., 20);
    straight(&mut outline, [0., 75.], [0., 25.], [-1., 0.], 25);
    corner(&mut outline, [25., 25.], 180., 20);
    noisy_extruded_mesh(&outline, 40.0, 20, amp)
}

/// #34018: a noisy flat-shaded rounded rectangle keeps its four straight sides and four R25 corner
/// arcs as one closed profile.
#[test]
fn a_noisy_rounded_rectangle_mesh_section_keeps_four_lines_and_four_arcs() {
    for amp in [0.01, 0.05] {
        let mut s = noisy_rounded_rect(amp);
        let si = fit_section_at(&mut s, "Mesh", 21.0);
        assert!(ends_meet(&si), "amp {amp}: {si}");
        assert_eq!(si["profiles"].as_array().unwrap().len(), 1, "amp {amp}: {si}");
        let curves = si["curves"].as_array().unwrap();
        let lines: Vec<_> = curves.iter().filter(|c| c["type"] == "line").collect();
        let arcs: Vec<_> = curves.iter().filter(|c| c["type"] == "arc").collect();
        assert_eq!((lines.len(), arcs.len(), curves.len()), (4, 4, 8), "amp {amp}: {si}");
        for arc in &arcs {
            let r = arc["radius"].as_f64().unwrap();
            assert!((r - 25.0).abs() <= 0.5, "amp {amp}: corner radius {r} in {si}");
        }
    }
}

/// A flat-shaded sharp rectangle (147.4 × 70 × 20 mm) with low noise (0.0015 mm), ~1.8 mm sample
/// spacing, and samples 0.3 mm from its corners keeps all four exact corners rather than tilting a
/// side round a corner.
#[test]
fn a_sharp_rectangle_mesh_section_with_point_near_corner_keeps_its_corners() {
    let (w, h) = (147.4, 70.0);
    let mut outline: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let side = |out: &mut Vec<([f64; 2], [f64; 2])>, a: [f64; 2], b: [f64; 2], normal: [f64; 2]| {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.det_hypot(dy);
        let (ux, uy) = (dx / len, dy / len);
        out.push((a, normal));
        out.push(([a[0] + ux * 0.3, a[1] + uy * 0.3], normal));
        let mut t = 1.8;
        while t < len - 0.5 {
            out.push(([a[0] + ux * t, a[1] + uy * t], normal));
            t += 1.8;
        }
    };
    side(&mut outline, [0., 0.], [w, 0.], [0., -1.]);
    side(&mut outline, [w, 0.], [w, h], [1., 0.]);
    side(&mut outline, [w, h], [0., h], [0., 1.]);
    side(&mut outline, [0., h], [0., 0.], [-1., 0.]);
    let mut s = noisy_extruded_mesh(&outline, 20.0, 10, 0.0015);
    let si = fit_section_at(&mut s, "Mesh", 7.3);
    assert!(ends_meet(&si), "{si}");
    let curves = si["curves"].as_array().unwrap();
    assert!(curves.len() == 4 && curves.iter().all(|c| c["type"] == "line"), "{si}");
    let corners = [[0., 0.], [w, 0.], [w, h], [0., h]];
    for c in curves {
        for end in [at(&c["start_at"]), at(&c["end_at"])] {
            assert!(corners.iter().any(|corner| (end[0] - corner[0]).det_hypot(end[1] - corner[1]) <= 0.02), "corner drifted to {end:?} in {si}");
        }
    }
    let area = si["profiles"][0]["area_mm2"].as_f64().unwrap();
    assert!((area - w * h).abs() <= 1.0, "area {area} vs {} in {si}", w * h);

    // A 45-degree bevelled rectangle with the same 0.3 mm sample near each bevel corner must keep
    // all eight straight sides and exact bevel corners as well.
    let c = 10.0;
    let mut bevel_outline: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let d = std::f64::consts::FRAC_1_SQRT_2;
    side(&mut bevel_outline, [c, 0.], [w - c, 0.], [0., -1.]);
    side(&mut bevel_outline, [w - c, 0.], [w, c], [d, -d]);
    side(&mut bevel_outline, [w, c], [w, h - c], [1., 0.]);
    side(&mut bevel_outline, [w, h - c], [w - c, h], [d, d]);
    side(&mut bevel_outline, [w - c, h], [c, h], [0., 1.]);
    side(&mut bevel_outline, [c, h], [0., h - c], [-d, d]);
    side(&mut bevel_outline, [0., h - c], [0., c], [-1., 0.]);
    side(&mut bevel_outline, [0., c], [c, 0.], [-d, -d]);
    let mut sb = noisy_extruded_mesh(&bevel_outline, 20.0, 10, 0.0015);
    let sib = fit_section_at(&mut sb, "Mesh", 7.3);
    assert!(ends_meet(&sib), "{sib}");
    let bcurves = sib["curves"].as_array().unwrap();
    assert!(bcurves.len() == 8 && bcurves.iter().all(|k| k["type"] == "line"), "{sib}");
    let barea = sib["profiles"][0]["area_mm2"].as_f64().unwrap();
    let want_barea = w * h - 2.0 * c * c;
    assert!((barea - want_barea).abs() <= 1.0, "bevel area {barea} vs {want_barea} in {sib}");
}

/// A design saved before scan-aware arc fitting (without `scan_fit` on its linked mesh section)
/// keeps the older fit on open so editing a downstream extrude changes the body's height instead
/// of silently restoring the saved body.
#[test]
fn a_saved_mesh_section_without_scan_fit_mark_keeps_following_extrude_edits() {
    let mut s = noisy_rounded_rect(0.05);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "21 mm"}));
    let sketch_id = s.active_sketch.unwrap();
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Mesh"}]}));
    run(&mut s, "sketch.finish", json!({}));

    // Newly linked noisy mesh sections save `scan_fit: true` and fit 4 lines + 4 arcs.
    {
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &s.doc.feature(sketch_id).unwrap().kind else {
            panic!("expected sketch");
        };
        assert!(sketch.links[0].scan_fit, "new linked mesh section must carry scan_fit mark");
        assert_eq!(sketch.curves.len(), 8, "new link should fit 4 lines + 4 arcs");
    }

    // Simulate a design saved by 0.70.0: clear `scan_fit` and refresh the sketch so its saved
    // curves are the older fitter's straight chords, then extrude 5 mm and save to disk.
    let before = s.model.state_before(sketch_id);
    let plane = cad_values::Plane { origin: cad_values::Vec3::new(0., 0., 21.), ..cad_values::Plane::XY };
    let doc_snap = s.doc.clone();
    {
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut s.doc_mut().feature_mut(sketch_id).unwrap().kind else {
            panic!("expected sketch");
        };
        sketch.links[0].scan_fit = false;
        solidcraft_doc::project::refresh_links(&doc_snap, &std::collections::BTreeMap::new(), &before, &plane, sketch).unwrap();
        assert!(sketch.curves.len() > 8, "unmarked link must revert to the old chord fit, got {} curves", sketch.curves.len());
    }
    run(&mut s, "timeline.compute_all", json!({}));

    let extrude = run(&mut s, "solid.extrude", json!({"sketch": sketch_id, "distance": "5 mm", "body_name": "Pad"}));
    let extrude_id = extrude["feature"].as_u64().unwrap();
    let pad_height = |s: &Session| {
        let b = s.model.state().body("Pad").unwrap().mesh().bounds();
        b.max.z - b.min.z
    };
    assert!((pad_height(&s) - 5.0).abs() < 1e-3, "initial extrude height {}", pad_height(&s));
    assert!(!s.doc.to_json().contains("scan_fit"), "older-style saved design must omit scan_fit");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked-section-0.70.0.sc");
    run(&mut s, "file.save", json!({"path": path}));

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    let edited = run(&mut opened, "timeline.edit", json!({"feature": extrude_id, "set": {"extent": {"distance": "6 mm"}}}));
    assert_eq!(edited.get("restored").and_then(Value::as_u64).unwrap_or(0), 0, "edit must not restore saved body: {edited}");
    assert!((pad_height(&opened) - 6.0).abs() < 1e-3, "extrude height should follow edit to 6 mm, got {}", pad_height(&opened));
    let computed = run(&mut opened, "timeline.compute_all", json!({}));
    assert_eq!(computed.get("errors").and_then(Value::as_u64), Some(0), "compute_all errors: {computed}");
    assert!((pad_height(&opened) - 6.0).abs() < 1e-3, "height after compute_all: {}", pad_height(&opened));
}

/// A 300 × 200 mm flat-shaded mesh plate with 0.002 mm noise and ~2 mm sample spacing must keep a
/// 0.5 mm step and a 0.5 mm notch in its lower edge rather than flattening them away.
#[test]
fn a_plate_mesh_section_at_low_noise_keeps_small_step_and_notch() {
    let build_outline = |corners: &[[f64; 2]]| -> Vec<([f64; 2], [f64; 2])> {
        let mut outline = Vec::new();
        for w in corners.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.det_hypot(dy);
            let normal = [dy / len, -dx / len];
            let steps = (len / 2.0).round().max(1.0) as usize;
            for k in 0..steps {
                let t = k as f64 / steps as f64;
                outline.push(([a[0] + dx * t, a[1] + dy * t], normal));
            }
        }
        outline
    };
    let assert_corners = |si: &Value, expected_corners: &[[f64; 2]], expected_lines: usize, label: &str| {
        assert!(ends_meet(si), "{label}: {si}");
        let curves = si["curves"].as_array().unwrap();
        assert!(
            curves.len() >= expected_lines && curves.len() <= expected_lines + 2 && curves.iter().all(|c| c["type"] == "line"),
            "{label}: expected ~{expected_lines} lines, got {} in {si}",
            curves.len()
        );
        for corner in expected_corners {
            let found = curves
                .iter()
                .any(|c| [at(&c["start_at"]), at(&c["end_at"])].into_iter().any(|end| (end[0] - corner[0]).det_hypot(end[1] - corner[1]) <= 0.02));
            assert!(found, "{label}: missing corner {corner:?} in {si}");
        }
    };

    let step_corners = [[0., 0.], [150., 0.], [150., 0.5], [300., 0.5], [300., 200.], [0., 200.], [0., 0.]];
    let mut s_step = noisy_extruded_mesh(&build_outline(&step_corners), 40.0, 20, 0.002);
    let si_step = fit_section_at(&mut s_step, "Mesh", 21.0);
    assert_corners(&si_step, &step_corners[..6], 6, "0.5 mm step");

    let tiny_step_corners = [[0., 0.], [150., 0.], [150., 0.1], [300., 0.1], [300., 200.], [0., 200.], [0., 0.]];
    let mut s_tiny = noisy_extruded_mesh(&build_outline(&tiny_step_corners), 40.0, 20, 0.002);
    let si_tiny = fit_section_at(&mut s_tiny, "Mesh", 21.0);
    assert_corners(&si_tiny, &tiny_step_corners[..6], 6, "0.1 mm step");

    let notch_corners = [[0., 0.], [140., 0.], [140., 0.5], [160., 0.5], [160., 0.], [300., 0.], [300., 200.], [0., 200.], [0., 0.]];
    let mut s_notch = noisy_extruded_mesh(&build_outline(&notch_corners), 40.0, 20, 0.002);
    let si_notch = fit_section_at(&mut s_notch, "Mesh", 21.0);
    assert_corners(&si_notch, &notch_corners[..8], 8, "0.5 mm notch");

    let rib_corners = [[0., 0.], [140., 0.], [140., -0.5], [160., -0.5], [160., 0.], [300., 0.], [300., 200.], [0., 200.], [0., 0.]];
    let mut s_rib = noisy_extruded_mesh(&build_outline(&rib_corners), 40.0, 20, 0.002);
    let si_rib = fit_section_at(&mut s_rib, "Mesh", 21.0);
    assert_corners(&si_rib, &rib_corners[..8], 8, "0.5 mm rib");

    // Corner-only meshes (no interior samples along walls, 8 layers in height): real corners
    // make up ~50% of the cut vertices and must be excluded from the noise estimate so small
    // steps, notches, and ribs stay intact.
    let corner_only = |corners: &[[f64; 2]]| -> Vec<([f64; 2], [f64; 2])> {
        corners
            .windows(2)
            .map(|w| {
                let (dx, dy) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
                let len = dx.det_hypot(dy);
                (w[0], [dy / len, -dx / len])
            })
            .collect()
    };
    let mut s_step_corners = noisy_extruded_mesh(&corner_only(&step_corners), 40.0, 8, 0.002);
    let si_step_corners = fit_section_at(&mut s_step_corners, "Mesh", 21.0);
    assert_corners(&si_step_corners, &step_corners[..6], 6, "corner-only 0.5 mm step");

    let step07_corners = [[0., 0.], [150., 0.], [150., 0.7], [300., 0.7], [300., 200.], [0., 200.], [0., 0.]];
    let mut s_step07 = noisy_extruded_mesh(&corner_only(&step07_corners), 40.0, 8, 0.002);
    let si_step07 = fit_section_at(&mut s_step07, "Mesh", 21.0);
    assert_corners(&si_step07, &step07_corners[..6], 6, "corner-only 0.7 mm step");

    let mut s_notch_corners = noisy_extruded_mesh(&corner_only(&notch_corners), 40.0, 8, 0.002);
    let si_notch_corners = fit_section_at(&mut s_notch_corners, "Mesh", 21.0);
    assert_corners(&si_notch_corners, &notch_corners[..8], 8, "corner-only 0.5 mm notch");
}

/// Repairing an intersect link from a box onto a noisy flat-shaded rounded-rectangle mesh must
/// copy `scan_fit` from the new link so the repaired link keeps its 4 lines + 4 arcs across
/// refresh and recompute.
#[test]
fn repair_link_onto_noisy_mesh_copies_scan_fit_mark() {
    let mut s = noisy_rounded_rect(0.05);
    run(&mut s, "solid.box", json!({"origin": [250, 0, 0], "length": 40, "width": 40, "height": 40, "body_name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "21 mm"}));
    let sketch_id = s.active_sketch.unwrap();
    let link_id = run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Box"}]}))["links"][0]["link"].as_str().unwrap().to_string();
    assert!(!s.doc.sketch(sketch_id).unwrap().link(&link_id).unwrap().scan_fit);

    run(&mut s, "sketch.repair_link", json!({"link": link_id, "ref": {"body": "Mesh"}}));
    assert!(s.doc.sketch(sketch_id).unwrap().link(&link_id).unwrap().scan_fit, "repaired link must copy scan_fit");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.compute_all", json!({}));

    run(&mut s, "sketch.edit", json!({"sketch": sketch_id}));
    let si = inspect(&mut s);
    let curves = si["curves"].as_array().unwrap();
    let lines = curves.iter().filter(|c| c["type"] == "line").count();
    let arcs = curves.iter().filter(|c| c["type"] == "arc").count();
    assert_eq!((lines, arcs, curves.len()), (4, 4, 8), "repaired link lost scan_fit after recompute: {si}");
}

/// In a design saved before `scan_fit` existed (unmarked intersect link to a mesh section),
/// picking the same mesh again with `sketch.intersect` is still refused as already intersected
/// rather than laying a second scan-fitted outline on top of the old curves.
#[test]
fn intersecting_an_unmarked_saved_mesh_section_again_is_refused() {
    let mut s = noisy_rounded_rect(0.05);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "21 mm"}));
    let sketch_id = s.active_sketch.unwrap();
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Mesh"}]}));
    run(&mut s, "sketch.finish", json!({}));

    // Simulate a 0.70.0 saved link without `scan_fit` and refresh to its legacy chord curves.
    let before = s.model.state_before(sketch_id);
    let plane = cad_values::Plane { origin: cad_values::Vec3::new(0., 0., 21.), ..cad_values::Plane::XY };
    let doc_snap = s.doc.clone();
    let legacy_count = {
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut s.doc_mut().feature_mut(sketch_id).unwrap().kind else {
            panic!("expected sketch");
        };
        sketch.links[0].scan_fit = false;
        solidcraft_doc::project::refresh_links(&doc_snap, &std::collections::BTreeMap::new(), &before, &plane, sketch).unwrap();
        assert!(sketch.curves.len() > 8, "premise: legacy fit has more than 8 curves");
        sketch.curves.len()
    };
    run(&mut s, "timeline.compute_all", json!({}));

    run(&mut s, "sketch.edit", json!({"sketch": sketch_id}));
    let err = s.execute("sketch.intersect", &json!({"refs": [{"body": "Mesh"}]})).unwrap_err().to_string();
    assert!(err.contains("already intersected into this sketch"), "{err}");
    assert!(err.contains("intersected reference"), "{err}");
    assert_eq!(s.doc.sketch(sketch_id).unwrap().curves.len(), legacy_count, "refused intersect must not add a second outline");
    assert_eq!(s.doc.sketch(sketch_id).unwrap().links.len(), 1);
}

#[test]
fn three_d_sketch_curves() {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let mut s = Session::default();
    // Include keeps an out-of-plane edge 3D.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.include_3d", json!({"refs": [{"edge": [10, 10, 5]}]}));
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.wires.len(), 1, "{r}");
    assert!((sk.wires[0].pts.iter().map(|p| p.z).fold(0.0, f64::max) - 10.0).abs() < 1e-9);
    run(&mut s, "sketch.finish", json!({}));

    // Project a line onto a sphere along the sketch normal.
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 50}));
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, 0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let src = s.doc.features.last().unwrap().id;
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": l}], "face": [0, 0, 20]}));
    // The line's projection where it first meets the sphere: the arc of the great circle in y = 0
    // from x = -10 to 10 over the top (z = √(400 − x²)), one wire though SMLib splits it at the
    // pole, and no curve on the far side.
    assert_eq!(r["links"][0]["wires"].as_array().unwrap().len(), 1, "{r}");
    let wid = r["links"][0]["wires"][0].as_str().unwrap().to_string();
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    let w = &sk.wires[sk.wire_index(&wid).unwrap()];
    assert!(!w.exact.is_empty());
    // SMLib makes projected curves to a millionth of the body's size (the sphere's 40 mm box).
    let tol = 40.0 * 1e-6;
    let ends = [*w.pts.first().unwrap(), *w.pts.last().unwrap()];
    let top = 300f64.sqrt();
    assert!(ends.iter().all(|e| (e.x.abs() - 10.0).abs() < tol && e.y.abs() < tol && (e.z - top).abs() < tol), "{ends:?}");
    assert!((ends[0].x + ends[1].x).abs() < tol, "{ends:?}");
    // Along its exact curves (the wire's points are its spans' polygon), on the sphere's top.
    for c in &w.exact {
        let eval = solidcraft_kernel::record_curve(&c.curve).unwrap();
        for k in 0..=32 {
            let p = eval.point(c.interval[0] + (c.interval[1] - c.interval[0]) * f64::from(k) / 32.0).unwrap();
            assert!((p.len() - 20.0).abs() < tol && p.y.abs() < tol && p.z >= top - tol, "{p:?}");
        }
    }
    // Delete the wire.
    run(&mut s, "sketch.delete", json!({"entities": [wid]}));
    assert!(s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.wires.is_empty());
    run(&mut s, "sketch.finish", json!({}));

    // Two crossing cylinders meet in 3D curves.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -20], "radius": 5, "height": 40}));
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 0], "axis": [1, 0, 0], "radius": 4, "height": 40, "operation": "new"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.intersection_curve", json!({"a": {"body": names[0]}, "b": {"body": names[1]}}));
    assert!(!r["wires"].as_array().unwrap().is_empty(), "{r}");
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    for w in &sk.wires {
        for p in &w.pts {
            assert!(((p.x * p.x + p.y * p.y).sqrt() - 5.0).abs() < 0.1, "{p:?}");
            assert!(((p.y * p.y + p.z * p.z).sqrt() - 4.0).abs() < 0.1, "{p:?}");
        }
    }
    run(&mut s, "sketch.finish", json!({}));

    // Spun profile of a cylinder about Z, on the XZ plane: a straight outline 6 from the axis.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 6, "height": 20}));
    let name = s.model.state().bodies[0].name.clone();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let r = run(&mut s, "sketch.spun_profile", json!({"body": name, "axis": "Z"}));
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == r["curves"][0]).unwrap().clone();
    assert_eq!(c["type"], "line", "{c}");
    assert!((c["start_at"][0].as_f64().unwrap().abs() - 6.0).abs() < 1e-3, "{c}");
}

/// #9009: picked faces intersect as the viewport picks them, the whole surface patch, not just the
/// B-rep piece under the pick; a fit-point spline's wall is one face per span joined by hidden seams.
#[test]
fn intersection_curve_of_picked_faces_spans_the_whole_surface() {
    use cad_values::Plane;
    use solidcraft_doc::project::resolve;
    use solidcraft_sketch::{LinkKind, LinkSource};
    use std::collections::BTreeMap;

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "wall_h", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wave"}));
    let wave = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [9.5, 12], [30.5, 7], [52, 15]]}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    // A wall per span, as Surface Extrudes saved before #27717 have: what #9009 is about.
    run(&mut s, "surface.extrude", json!({"sketch": "Wave", "curves": [wave], "distance": "wall_h", "body_name": "Wall", "whole_curves": false}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Roof"}));
    // XZ sketch y is world -Z, so the arc peaks at world z = 15.
    let arc = run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [50, 0], "through": [25, -15]}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Roof", "curves": [arc], "distance": 30, "body_name": "Roof"}));

    let st = s.model.state();
    let wall = st.body("Wall").unwrap();
    let m = wall.mesh();
    assert!(wall.body.face_count() > 1, "premise of #9009: one face per spline span");
    // A pick on the middle span, away from the joins at x = 9.5 and x = 30.5.
    let pick =
        *m.positions.iter().min_by(|a, b| ((a.x - 20.).abs() + (a.z - 10.).abs()).total_cmp(&((b.x - 20.).abs() + (b.z - 10.).abs()))).unwrap();

    let check = |s: &Session, id: u64| {
        let st = s.model.state();
        let sk = &st.sketch(id).unwrap().sketch;
        assert!(sk.links.iter().all(|l| !l.lost), "no link lost");
        let pts: Vec<_> = sk.wires.iter().flat_map(|w| w.pts.iter().copied()).collect();
        assert!(!pts.is_empty());
        let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.x), h.max(p.x)));
        assert!(lo < 1.0 && hi > 49.0, "the whole crossing, not one span: x {lo}..{hi}");
        for p in &pts {
            assert!((((p.x - 25.).det_powi(2) + (p.z + 40. / 3.).det_powi(2)).sqrt() - 85. / 3.).abs() < 0.1, "{p:?}");
            assert!(p.y > -1e-6 && p.y < 30. + 1e-6, "{p:?}");
        }
    };

    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let id = s.active_sketch.unwrap();
    let r = run(
        &mut s,
        "sketch.intersection_curve",
        json!({"a": {"face": [pick.x, pick.y, pick.z], "body": "Wall"}, "b": {"face": [25, 15, 15], "body": "Roof"}}),
    );
    assert!(!r["wires"].as_array().unwrap().is_empty(), "{r}");
    check(&s, id);

    // The same as giving the two bodies.
    let st = s.model.state();
    let body = |n: &str| Box::new(LinkSource::Body { body: n.to_string() });
    let whole = resolve(&s.doc, &BTreeMap::new(), &st, &Plane::XY, LinkKind::Include, &LinkSource::Intersection { a: body("Wall"), b: body("Roof") })
        .unwrap();
    let sk = &st.sketch(id).unwrap().sketch;
    assert_eq!(sk.wires.len(), whole.wires.len());

    // Editing the wall re-resolves the stored pick to the same patch.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "wall_h", "expression": "25 mm"}));
    check(&s, id);
}

/// #11048: two sketch curves meet as their extrusions along their sketches' normals would, with no
/// helper surfaces; a curve also meets a face, and parallel sketches are refused.
#[test]
fn intersection_curve_of_a_picked_flat_face_or_fillet_is_that_face_alone() {
    let mut s = Session::default();
    box_part(&mut s);
    // A tangent round on the vertical edge at x = 40, y = 0: the front face now ends at x = 35.
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 10]], "radius": 5}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Level"}));
    let level = ids(&run(&mut s, "sketch.line", json!({"points": [[-10, -10], [60, -10]]}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));

    let crossing = |s: &mut Session, at: [f64; 3]| {
        run(s, "sketch.create", json!({"plane": "XY"}));
        let id = s.active_sketch.unwrap();
        run(s, "sketch.intersection_curve", json!({"a": {"face": at, "body": "Body1"}, "b": {"sketch": "Level", "curve": level}}));
        run(s, "sketch.finish", json!({}));
        let st = s.model.state();
        let pts: Vec<_> = st.sketch(id).unwrap().sketch.wires.iter().flat_map(|w| w.pts.iter().copied()).collect();
        assert!(!pts.is_empty(), "a crossing at {at:?}");
        for p in &pts {
            assert!((p.z - 10.).abs() < 1e-3, "{p:?}");
        }
        pts
    };
    // The flat front face, not the round it runs smoothly into nor the side beyond.
    let front = crossing(&mut s, [20., 0., 10.]);
    for p in &front {
        assert!(p.y.abs() < 1e-3 && p.x > -1e-3 && p.x < 35. + 1e-3, "off the front face: {p:?}");
    }
    let (lo, hi) = front.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.x), h.max(p.x)));
    assert!(lo < 0.1 && hi > 34.9, "the whole front face: x {lo}..{hi}");
    // The round, not the flat faces either side of it.
    let h = 5. * std::f64::consts::FRAC_1_SQRT_2;
    for p in &crossing(&mut s, [35. + h, 5. - h, 10.]) {
        assert!(p.x > 35. - 1e-3 && p.y < 5. + 1e-3, "off the round: {p:?}");
    }
}

#[test]
fn intersection_curve_of_two_sketch_curves_is_one_curve_at_any_scale() {
    // The pieces are joined within the kernel's own tolerance, so a tiny part still gives one
    // curve and a large one does not fall apart into pieces.
    for k in [0.01, 100.0] {
        let mut s = Session::default();
        let pts = |p: [[f64; 2]; 4]| json!(p.map(|q| q.map(|v| v * k)));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Top"}));
        let top =
            ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": pts([[0., 0.], [9.5, 12.], [30.5, 7.], [52., 15.]])}))["curves"])[0].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
        let side = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": pts([[-2., -15.], [15., -3.], [35., -17.], [55., -5.]])}))["curves"])
            [0]
        .clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let r = run(&mut s, "sketch.intersection_curve", json!({"a": {"sketch": "Top", "curve": top}, "b": {"sketch": "Side", "curve": side}}));
        assert_eq!(r["wires"].as_array().unwrap().len(), 1, "scale {k}: {r}");
    }
}

/// A solid whose top is one wall over a whole spline (Extrude's, #11687) and a sketch spline
/// crossing it: the intersection curve runs the whole way across, where 0.57.0 refused it ("projects
/// to nothing": the curve's sheet stops inside that wall, so its imprint cut no face, and an
/// imprint that cut no face was taken for one that met nothing).
#[test]
fn intersection_curve_of_a_solids_spline_wall_and_a_sketch_curve() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Top"}));
    let top = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [9.5, 12], [30.5, 7], [52, 15]]}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
    let side = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[-2, -15], [15, -3], [35, -17], [55, -5]]}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{side}.end"), [55, -25], [-2, -25], format!("{side}.start")]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Side", "distance": 30, "body_name": "Solid"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let on = s.active_sketch.unwrap();
    run(&mut s, "sketch.intersection_curve", json!({"a": {"face": [10, 15, 6], "body": "Solid"}, "b": {"sketch": "Top", "curve": top}}));
    run(&mut s, "sketch.finish", json!({}));
    let st = s.model.state();
    let pts: Vec<_> = st.sketch(on).unwrap().sketch.wires.iter().flat_map(|w| w.pts.iter().copied()).collect();
    let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.x), h.max(p.x)));
    assert!(lo < 0.5 && hi > 51.5, "curve against the solid's spline wall: x {lo}..{hi}");
}

#[test]
fn intersection_curve_of_two_sketch_curves() {
    use cad_values::{Vec2, Vec3};

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Top"}));
    let top = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [9.5, 12], [30.5, 7], [52, 15]]}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    // XZ sketch y is world -Z: this spline runs between z = 3 and 17.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
    let side = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[-2, -15], [15, -3], [35, -17], [55, -5]]}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));

    // Every point lies over both curves: on the top one seen from above, on the side one from the side.
    let off = |poly: &[Vec2], q: Vec2| {
        poly.windows(2)
            .map(|w| Vec3::new(q.x, q.y, 0.).dist_to_segment(Vec3::new(w[0].x, w[0].y, 0.), Vec3::new(w[1].x, w[1].y, 0.)))
            .fold(f64::INFINITY, f64::min)
    };
    let check = |s: &Session, id: u64, x_to: f64| {
        let st = s.model.state();
        let sk = &st.sketch(id).unwrap().sketch;
        assert!(sk.links.iter().all(|l| !l.lost), "no link lost");
        let pts: Vec<_> = sk.wires.iter().flat_map(|w| w.pts.iter().copied()).collect();
        assert!(pts.len() > 10, "{} points", pts.len());
        let curve = |name: &str, c: &str| {
            let ss = st.sketch(s.doc.find_feature(name).unwrap().id).unwrap();
            (ss.plane, ss.sketch.polyline(ss.sketch.curve_index(c).unwrap()))
        };
        let ((tp, tpoly), (sp, spoly)) = (curve("Top", &top), curve("Side", &side));
        for p in &pts {
            assert!(off(&tpoly, tp.to_local(*p)) < 0.05, "off the top curve: {p:?}");
            assert!(off(&spoly, sp.to_local(*p)) < 0.05, "off the side curve: {p:?}");
        }
        let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.x), h.max(p.x)));
        assert!(lo < 0.5 && hi > x_to - 0.5, "the whole crossing: x {lo}..{hi}");
    };

    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let id = s.active_sketch.unwrap();
    let r = run(&mut s, "sketch.intersection_curve", json!({"a": {"sketch": "Top", "curve": top}, "b": {"sketch": "Side", "curve": side}}));
    assert_eq!(r["wires"].as_array().unwrap().len(), 1, "{r}");
    run(&mut s, "sketch.finish", json!({}));
    check(&s, id, 52.0);

    // Editing a source curve moves the result with it.
    run(&mut s, "sketch.edit", json!({"sketch": "Top"}));
    run(&mut s, "sketch.move_point", json!({"point": "p4", "to": [45, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    check(&s, id, 45.0);

    // A curve against a face: the side curve's surface, extruded for real, gives the same crossing.
    run(&mut s, "surface.extrude", json!({"sketch": "Side", "curves": [side], "distance": 30, "body_name": "Roof"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let on_face = s.active_sketch.unwrap();
    run(&mut s, "sketch.intersection_curve", json!({"a": {"face": [10, 15, 6], "body": "Roof"}, "b": {"sketch": "Top", "curve": top}}));
    run(&mut s, "sketch.finish", json!({}));
    let st = s.model.state();
    let pts: Vec<_> = st.sketch(on_face).unwrap().sketch.wires.iter().flat_map(|w| w.pts.iter().copied()).collect();
    let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.x), h.max(p.x)));
    assert!(lo < 0.5 && hi > 44.5, "curve against face: x {lo}..{hi}");

    // Curves on parallel sketches have no crossing curve: refused, saying why.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Above"}));
    let above = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 10]]}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let e =
        s.execute("sketch.intersection_curve", &json!({"a": {"sketch": "Top", "curve": top}, "b": {"sketch": "Above", "curve": above}})).unwrap_err();
    assert!(e.to_string().contains("parallel"), "{e}");
}

#[test]
fn isoparametric_curves_of_a_cylinder() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 6, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    // u: around (a circle at z = 10); v: along (a line from z 0 to 20).
    let r = run(&mut s, "sketch.isoparametric_curve", json!({"face": [6, 0, 10]}));
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    let w = &sk.wires[sk.wire_index(r["wires"][0].as_str().unwrap()).unwrap()];
    assert!(w.pts.iter().all(|p| (p.z - 10.0).abs() < 1e-6 && ((p.x * p.x + p.y * p.y).sqrt() - 6.0).abs() < 1e-3), "{:?}", &w.pts[..3]);
    let r = run(&mut s, "sketch.isoparametric_curve", json!({"face": [6, 0, 10], "direction": "v"}));
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    let w = &sk.wires[sk.wire_index(r["wires"][0].as_str().unwrap()).unwrap()];
    // x² + y² = 36 at angular parameter zero gives (6, 0, z).
    // The cap planes z = 0 and z = 20 trim this generator exactly.
    let mut ends = [*w.pts.first().unwrap(), *w.pts.last().unwrap()];
    ends.sort_by(|a, b| a.z.total_cmp(&b.z));
    for (end, z) in ends.iter().zip([0.0, 20.0]) {
        // Within rounding of cos 0 and sin 2π on a radius of 6.
        assert!((end.x - 6.0).abs() < 1e-12 && end.y.abs() < 1e-12 && (end.z - z).abs() < 1e-12, "{ends:?}");
    }
}

#[test]
fn projection_fidelity_keeps_the_full_edge_on_spline_interval() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0,0], [90,10], [17,20], [0,30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Source", "curve": "s1"}]}));
    let result = inspect(&mut s);
    let curves = result["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "{result}");
    assert_eq!(curves[0]["type"], "line", "{result}");
    let t = (978.0 - f64::sqrt(978.0 * 978.0 - 4.0 * 657.0 * 270.0)) / (2.0 * 657.0);
    let maximum = 270.0 * t - 489.0 * t * t + 219.0 * t * t * t;
    let ends = [&curves[0]["start_at"], &curves[0]["end_at"]];
    let hi = ends.iter().map(|p| p[0].as_f64().unwrap()).fold(f64::NEG_INFINITY, f64::max);
    let lo = ends.iter().map(|p| p[0].as_f64().unwrap()).fold(f64::INFINITY, f64::min);
    assert!((hi - maximum).abs() < 1e-8 && lo.abs() < 1e-8, "expected [0, {maximum}], got [{lo}, {hi}]");
}

#[test]
fn projection_fidelity_keeps_a_large_fit_spline_exact() {
    let mut s = Session::default();
    let points: Vec<[f64; 2]> =
        (0..168).map(|i| [10.0 * f64::from(i) / 167.0, 5.0 * (3.0 * std::f64::consts::PI * f64::from(i) / 167.0).det_sin()]).collect();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": points}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"x_dir": [0.8,0,0.6], "y_dir": [0,1,0]}}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Source", "curve": "s1"}], "projection_link": false}));
    let result = inspect(&mut s);
    let curves = result["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "the fit spline must stay one exact spline, got {} curves", curves.len());
    assert_eq!(curves[0]["type"], "spline", "{result}");
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    let ci = sk.curve_index(curves[0]["id"].as_str().unwrap()).unwrap();
    let solidcraft_sketch::CurveKind::Spline { pts, degree, nurbs: Some(nurbs), .. } = &sk.curves[ci].kind else { panic!("expected exact NURBS") };
    let controls: Vec<_> = pts.iter().map(|p| sk.point(*p).unwrap()).collect();
    let h: Vec<_> = points.windows(2).map(|w| det::hypot(w[1][0] - w[0][0], w[1][1] - w[0][1])).collect();
    let total: f64 = h.iter().sum();
    let mut distance = 0.0;
    for (i, [x, y]) in points.iter().enumerate() {
        let actual = nurbs.point(&controls, *degree, distance / total).unwrap();
        let expected = cad_values::Vec2::new(0.8 * x, *y);
        assert!(actual.dist(expected) < 1e-8, "fit point {i}: {actual:?} != {expected:?}");
        distance += h.get(i).copied().unwrap_or(0.0);
    }
}

#[test]
fn projection_fidelity_keeps_a_spline_that_collapses_to_a_point() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[5,0], [5,10], [5,20], [5,30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Source", "curve": "s1"}]}));
    let result = inspect(&mut s);
    assert!(result["curves"].as_array().unwrap().is_empty(), "{result}");
    assert!(result["points"].as_array().unwrap().iter().any(|p| p["link"].is_string() && p["at"] == json!([5.0, 0.0])), "{result}");
}

#[test]
fn projection_fidelity_does_not_round_an_almost_circular_edge() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0,0], "major": [10,0], "minor_radius": 8.00001}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0,0,5], "x_dir": [0.8,0,0.6], "y_dir": [0,1,0]}}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [10,0,5]}]}));
    let result = inspect(&mut s);
    let curves = result["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "{result}");
    assert_eq!(curves[0]["type"], "spline", "the almost-circular ellipse must retain its exact spline: {result}");
}

#[test]
fn projection_fidelity_preserves_a_thin_curve_and_its_distinct_endpoints() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0,0], [90,10], [17,20], [0,30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"x_dir": [1,0,0], "y_dir": [0,1e-10,1]}}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch":"Source", "curve":"s1"}]}));
    let result = inspect(&mut s);
    let curve = &result["curves"][0];
    assert_eq!(curve["type"], "spline", "{result}");
    let points = curve["points_at"].as_array().unwrap();
    assert_eq!(points.len(), 4);
    let last = points[3][1].as_f64().unwrap();
    assert!((last - 3e-9).abs() < 1e-20, "a thin projected endpoint must not merge into the start: {result}");
}

#[test]
fn projection_fidelity_keeps_the_full_edge_on_circle_interval() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0], "radius":10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":5}));
    run(&mut s, "sketch.create", json!({"plane":"XZ"}));
    run(&mut s, "sketch.project", json!({"refs":[{"edge":[10,0,5]}]}));
    let result = inspect(&mut s);
    let curves = result["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "{result}");
    assert_eq!(curves[0]["type"], "line", "{result}");
    let mut xs = [curves[0]["start_at"][0].as_f64().unwrap(), curves[0]["end_at"][0].as_f64().unwrap()];
    xs.sort_by(f64::total_cmp);
    assert!((xs[0] + 10.).abs() < 1e-8 && (xs[1] - 10.).abs() < 1e-8, "{result}");
}

#[test]
fn projection_fidelity_follows_tangent_handle_edits_through_reload_and_undo() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Source"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points":[[0,0],[8,13],[20,-2]]}));
    let handle = run(&mut s, "sketch.spline.handles", json!({"curve":"s1"}))["handles"][1].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane":{"x_dir":[0.8,0,0.6],"y_dir":[0,1,0]},"name":"Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs":[{"sketch":"Source","curve":"s1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let controls = |session: &Session| {
        let state = session.model.state();
        let sk = &state.sketch(target).unwrap().sketch;
        assert_eq!(sk.curves.len(), 2);
        assert!(!sk.links[0].lost);
        sk.curves
            .iter()
            .map(|curve| {
                let solidcraft_sketch::CurveKind::Spline { pts, control: true, .. } = &curve.kind else { panic!("not an exact spline") };
                (curve.id.clone(), pts.iter().map(|p| sk.point(*p).unwrap()).collect::<Vec<_>>())
            })
            .collect::<Vec<_>>()
    };
    let original = controls(&s);
    run(&mut s, "sketch.edit", json!({"sketch":"Source"}));
    run(&mut s, "sketch.move_point", json!({"point":handle,"to":[15,4]}));
    run(&mut s, "sketch.finish", json!({}));
    let edited = controls(&s);
    assert_ne!(original, edited);
    assert_eq!(original.iter().map(|c| &c.0).collect::<Vec<_>>(), edited.iter().map(|c| &c.0).collect::<Vec<_>>());
    let reloaded = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(edited, controls(&reloaded));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(original, controls(&s));
}

#[test]
fn projection_fidelity_refreshes_a_split_fit_spline_after_source_edit_and_reload() {
    let mut s = Session::default();
    let points: Vec<_> = (0..498).map(|i| [i as f64 * 0.1, (i as f64 * 0.07).det_sin()]).collect();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Source"}));
    let made = run(&mut s, "sketch.spline.fit_point", json!({"points":points}));
    let middle = made["created"]["points"][250].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane":{"x_dir":[0.8,0,0.6], "y_dir":[0,1,0]}, "name":"Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs":[{"sketch":"Source", "curve":"s1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.model.state().sketch(target).unwrap().sketch.curves.len(), 1);
    run(&mut s, "sketch.edit", json!({"sketch":"Source"}));
    let added = run(&mut s, "sketch.spline.insert_point", json!({"curve":"s1", "at":[49.8,0.5], "end":"end"}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.move_point", json!({"point":middle, "to":[25.,4.]}));
    run(&mut s, "sketch.finish", json!({}));
    let verify = |session: &Session| {
        let state = session.model.state();
        let sk = &state.sketch(target).unwrap().sketch;
        assert_eq!(sk.curves.len(), 2);
        assert!(!sk.links[0].lost);
        let all: Vec<Vec<_>> = sk
            .curves
            .iter()
            .map(|c| {
                let solidcraft_sketch::CurveKind::Spline { pts, control: true, nurbs: Some(nurbs), .. } = &c.kind else {
                    panic!("not an exact spline")
                };
                nurbs.check(pts.len(), 3).unwrap();
                pts.iter().map(|p| sk.point(*p).unwrap()).collect()
            })
            .collect();
        assert_eq!(all[0].last(), all[1].first());
        assert!(all.iter().flatten().any(|p| p.y > 3.), "source edit must reach the projected curve");
    };
    verify(&s);
    verify(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    run(&mut s, "sketch.edit", json!({"sketch":"Source"}));
    run(&mut s, "sketch.spline.remove_point", json!({"curve":"s1", "point":added}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.model.state().sketch(target).unwrap().sketch.curves.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    verify(&s);
}

#[test]
fn projection_fidelity_keeps_control_splines_with_fewer_points_than_their_degree() {
    for points in [json!([[0, 0], [10, 10]]), json!([[0, 0], [5, 10], [10, 0]])] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Source"}));
        run(&mut s, "sketch.spline.control_point", json!({"points":points}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane":{"x_dir":[0.8,0,0.6], "y_dir":[0,1,0]}}));
        run(&mut s, "sketch.project", json!({"refs":[{"sketch":"Source", "curve":"s1"}], "projection_link":false}));
        let result = inspect(&mut s);
        assert_eq!(result["curves"][0]["type"], "spline", "{result}");
        for (actual, source) in result["curves"][0]["points_at"].as_array().unwrap().iter().zip(points.as_array().unwrap()) {
            assert!((actual[0].as_f64().unwrap() - 0.8 * source[0].as_f64().unwrap()).abs() < 1e-12);
            assert!((actual[1].as_f64().unwrap() - source[1].as_f64().unwrap()).abs() < 1e-12);
        }
    }
}

#[test]
fn edge_on_sketch_lines_project_to_points_and_a_rectangle_outline() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Front"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0,0], "p1": [20,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let refs: Vec<Value> = (1..=4).map(|i| json!({"sketch": "Front", "curve": format!("l{i}")})).collect();
    run(&mut s, "sketch.project", json!({"refs": refs}));
    let result = inspect(&mut s);
    let curves = result["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "{result}");
    assert_eq!(curves[0]["type"], "line", "{result}");
    let points = result["points"].as_array().unwrap();
    for x in [0., 20.] {
        assert!(points.iter().any(|p| p["link"].is_string() && p["at"] == json!([x, 0.])), "{result}");
    }
}

#[test]
fn a_linked_sketch_line_can_refresh_to_a_projected_point() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Front"}));
    run(&mut s, "sketch.line", json!({"points": [[5,0], [8,10]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Front", "curve": "l1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": "Front"}));
    run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [5,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": "Top"}));
    let result = inspect(&mut s);
    assert!(result["curves"].as_array().unwrap().is_empty(), "{result}");
    let links = result["links"].as_array().unwrap();
    assert_eq!(links.len(), 1, "{result}");
    assert_ne!(links[0]["lost"], json!(true), "{result}");
    assert!(result["points"].as_array().unwrap().iter().any(|p| p["link"].is_string() && p["at"] == json!([5., 0.])), "{result}");
}

#[test]
fn tilted_spline_edges_keep_straight_seams_and_edge_on_boundaries_as_lines() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0,0], [10,12], [25,12], [40,0]]}));
    run(&mut s, "sketch.line", json!({"points": [[40,0], [0,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "body_name": "Curved"}));
    for (plane, reference) in [
        (json!({"x_dir": [0.8,0,0.6], "y_dir": [0,1,0]}), json!({"body": "Curved", "edge": [0,0,2.5]})),
        (json!("XZ"), json!({"body": "Curved", "face": [20,4,5]})),
        (json!("XZ"), json!({"sketch": "Outline", "curve": "s1"})),
    ] {
        run(&mut s, "sketch.create", json!({"plane": plane}));
        run(&mut s, "sketch.project", json!({"refs": [reference]}));
        let result = inspect(&mut s);
        let curves = result["curves"].as_array().unwrap();
        assert_eq!(curves.len(), 1, "{reference}: {curves:?}");
        assert_eq!(curves[0]["type"], "line", "{reference}: {curves:?}");
        run(&mut s, "sketch.finish", json!({}));
    }
}

#[test]
fn tilted_circular_nurbs_edges_project_as_ellipses() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10}));
    run(&mut s, "solid.fillet", json!({"edges": [[10,0,10]], "radius": 2}));
    run(&mut s, "sketch.create", json!({"plane": {"x_dir": [0.8,0,0.6], "y_dir": [0,1,0]}}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [8,0,10]}]}));
    let result = inspect(&mut s);
    let curves = result["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "{curves:?}");
    assert_eq!(curves[0]["type"], "ellipse", "{curves:?}");
    assert!((curves[0]["minor_radius"].as_f64().unwrap() - 6.4).abs() < 1e-7, "{curves:?}");
}

/// A Split Face edge across a cylinder, projected into a sketch on the splitting plane, is that
/// edge: its ellipse, half-axes 10 along x and 10 / cos 30° along y. The edge lies between two
/// pieces of one smooth surface, so the projection's pick passed it over and took the nearest
/// other edge, the cylinder's top rim, when that was close enough (the 30 mm cylinder: an ellipse
/// through (10, 5), #31921), and refused the pick when it was not (the 40 mm one).
#[test]
fn a_split_face_edge_on_a_cylinder_projects_as_itself() {
    let (sin, cos) = 30f64.to_radians().det_sin_cos();
    for height in [30.0, 40.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": height, "body_name": "Body3"}));
        run(&mut s, "solid.split_face", json!({"faces": [[10, 0, 10]], "body": "Body3", "plane": {"origin": [0, 0, 20], "normal": [0, -sin, cos]}}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, cos, sin]}}));
        // A point on the edge, 60° round from +X, on the long piece of the split.
        let (x, y) = (5.0, 10.0 * 60f64.to_radians().det_sin());
        let r = run(&mut s, "sketch.project", json!({"refs": [{"edge": [x, y, 20.0 + y * sin / cos], "body": "Body3"}]}));
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        let link = r["links"][0]["link"].as_str().unwrap();
        let points: Vec<cad_values::Vec2> = sk.link_curves(link).into_iter().flat_map(|ci| sk.polyline(ci)).collect();
        assert!(!points.is_empty(), "height {height}: {r}");
        for q in points {
            let e = (q.x / 10.0).det_powi(2) + (q.y * cos / 10.0).det_powi(2);
            assert!((e - 1.0).abs() < 1e-6, "height {height}: {q:?} is off the split edge's ellipse");
        }
    }
}

#[test]
fn tilted_circles_project_to_exact_ellipses_and_splines_stay_splines() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [1, 0, 1], "radius": 5, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": -10}));
    // The base circle (centred at the origin) seen from above.
    let r = run(&mut s, "sketch.project", json!({"refs": [{"edge": [0, 5, 0]}]}));
    // The rim is one closed circle edge: an exact ellipse, x semi-axis 5·cos 45° (the tilt), y 5.
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == r["links"][0]["curves"][0]).unwrap().clone();
    assert_eq!(c["type"], "ellipse", "{c}");
    assert!((c["minor_radius"].as_f64().unwrap() - 5.0 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9, "{c}");
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    for ci in sk.link_curves(r["links"][0]["link"].as_str().unwrap()) {
        for q in sk.polyline(ci) {
            // On the ellipse x²/(5/√2)² + y²/5² = 1.
            let e = (q.x / (5.0 * std::f64::consts::FRAC_1_SQRT_2)).det_powi(2) + (q.y / 5.0).det_powi(2);
            assert!((e - 1.0).abs() < 1e-9, "{q:?}");
        }
    }
    // The whole face (its rim, plus its seam) gives the full ellipse.
    let r = run(&mut s, "sketch.project", json!({"refs": [{"face": [0, 0, 0]}]}));
    let si = inspect(&mut s);
    let types: Vec<String> = r["links"][0]["curves"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| si["curves"].as_array().unwrap().iter().find(|c| c["id"] == *id).unwrap()["type"].as_str().unwrap().to_string())
        .collect();
    assert!(types.iter().all(|t| t == "conic" || t == "ellipse"), "{types:?}");
    let r = run(&mut s, "sketch.project", json!({"refs": [{"edge": [0, -5, 0]}]}));
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == r["links"][0]["curves"][0]).unwrap().clone();
    if c["type"] == "ellipse" {
        assert!((c["minor_radius"].as_f64().unwrap() - 5.0 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6, "{c}");
        let major = &c["major_at"];
        assert!(((major[0].as_f64().unwrap().det_powi(2) + major[1].as_f64().unwrap().det_powi(2)).sqrt() - 5.0).abs() < 1e-6, "{c}");
    }
    run(&mut s, "sketch.finish", json!({}));
    // A spline of a parallel sketch projects as the same spline.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30}));
    let sp = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, 0]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let sk1 = s.doc.features.last().unwrap().id;
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"sketch": sk1, "curve": sp}]}));
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == r["links"][0]["curves"][0]).unwrap().clone();
    assert_eq!(c["type"], "spline", "{c}");
    assert_eq!(c["points"].as_array().unwrap().len(), 3);
}

/// Project to Surface along the normal of the curves' own sketch (#6994): a rectangle drawn on a
/// front (XZ) plane, projected while a top (XY) sketch is open, lands on a vertical cylinder.
/// Along the open sketch's normal (the default, kept) the lines run parallel to the cylinder's
/// wall and meet nothing.
#[test]
fn project_to_surface_along_the_curves_sketch() {
    use solidcraft_kernel::api::eval::CurveEval as _;
    fn on_surface_links(v: &Value, out: &mut Vec<Value>) {
        match v {
            Value::Object(o) => {
                if o.get("type").and_then(Value::as_str) == Some("on_surface") {
                    out.push(v.clone());
                }
                o.values().for_each(|x| on_surface_links(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| on_surface_links(x, out)),
            _ => {}
        }
    }
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 40}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 50}));
    // On XZ the sketch's y runs along world -Z: this rectangle is x -8..8, z 10..30, at y = 40.
    let src = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 40}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[-8, -10], [8, -10], [8, -30], [-8, -30]], "closed": true, "ids": ["l0", "l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let curves: Vec<Value> = ["l0", "l1", "l2", "l3"].iter().map(|c| json!({"sketch": src, "curve": c})).collect();
    let error = s.execute("sketch.project_to_surface", &json!({"curves": curves, "face": [0, 20, 20]})).unwrap_err().to_string();
    assert!(error.contains("no curve on the face"), "{error}");
    let error = s.execute("sketch.project_to_surface", &json!({"curves": curves, "face": [0, 20, 20], "direction": "up"})).unwrap_err().to_string();
    assert!(error.contains("`direction` must be sketch or curve"), "{error}");

    let r = run(&mut s, "sketch.project_to_surface", json!({"curves": curves, "face": [0, 20, 20], "direction": "curve"}));
    let links = r["links"].as_array().unwrap();
    assert_eq!(links.len(), 4, "{r}");
    // SMLib makes projected curves to a millionth of the body's size; a few times that.
    let tol = 4.0 * 60.0 * 1e-6;
    let near_y = (400.0f64 - 64.0).sqrt();
    let sketch = s.active_sketch.unwrap();
    let check = |s: &Session| {
        let st = s.model.state();
        let sk = &st.sketch(sketch).unwrap().sketch;
        assert_eq!(sk.wires.len(), 4);
        for w in &sk.wires {
            assert!(!w.exact.is_empty(), "{}", w.id);
            for p in &w.pts {
                assert!((p.x.det_hypot(p.y) - 20.0).abs() < tol && p.y > 0.0 && p.z > 10.0 - tol && p.z < 30.0 + tol, "{}: {p:?}", w.id);
            }
            for e in [*w.pts.first().unwrap(), *w.pts.last().unwrap()] {
                assert!((e.x.abs() - 8.0).abs() < tol && (e.y - near_y).abs() < tol, "{}: {e:?}", w.id);
                assert!((e.z - 10.0).abs() < tol || (e.z - 30.0).abs() < tol, "{}: {e:?}", w.id);
            }
            for c in &w.exact {
                let eval = solidcraft_kernel::record_curve(&c.curve).unwrap();
                for k in 0..=32 {
                    let p = eval.point(c.interval[0] + (c.interval[1] - c.interval[0]) * f64::from(k) / 32.0).unwrap();
                    assert!((p.x.det_hypot(p.y) - 20.0).abs() < tol && p.y > 0.0, "{}: {p:?}", w.id);
                }
            }
        }
    };
    check(&s);
    run(&mut s, "sketch.finish", json!({}));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let mut found = Vec::new();
    on_surface_links(&saved, &mut found);
    assert_eq!(found.len(), 4);
    assert!(found.iter().all(|l| l["direction"] == "curve"), "{found:?}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened);

    // The default saves no `direction`, as before.
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 20}));
    let src = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 50}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": "l"}], "face": [0, 0, 20], "direction": "sketch"}));
    run(&mut s, "sketch.finish", json!({}));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let mut found = Vec::new();
    on_surface_links(&saved, &mut found);
    assert_eq!(found.len(), 1);
    assert!(found[0].get("direction").is_none(), "{found:?}");
}

/// Project to Surface past the face's edge (#34823): a line at x = 0, y = 40 from z = 40 up to
/// z = 60 projected along -y onto a cylinder of radius 20 up to z = 50 meets its wall where
/// x² + y² = 400, x = 0: y = 20. Without `past_edge` it stops at the top edge, z = 50, as before;
/// with it, it goes on along the cylinder to the line's end, z = 60, and is not cut. The far
/// side's piece (y = -20) stays hidden behind the near wall. The design saves `past_edge` and
/// reopens to the same curve; one made without it saves none.
#[test]
fn project_to_surface_past_the_face_s_edge_goes_on_along_its_surface() {
    fn on_surface_links(v: &Value, out: &mut Vec<Value>) {
        match v {
            Value::Object(o) => {
                if o.get("type").and_then(Value::as_str) == Some("on_surface") {
                    out.push(v.clone());
                }
                o.values().for_each(|x| on_surface_links(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| on_surface_links(x, out)),
            _ => {}
        }
    }
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 50}));
    // On XZ the sketch's y runs along world -Z: this line is x = 0, z 40..60, at y = 40.
    let src = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 40}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[0, -40], [0, -60]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    // SMLib makes projected curves to a millionth of the body's size; a few times that.
    let tol = 4.0 * 70.0 * 1e-6;
    let curves = json!([{"sketch": src, "curve": "l"}]);
    for (past_edge, top) in [(false, 50.0), (true, 60.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 60}));
        let r = run(&mut s, "sketch.project_to_surface", json!({"curves": curves, "face": [0, 20, 20], "past_edge": past_edge}));
        assert!(r.get("cut_at_edge").is_none(), "{r}");
        let sketch = s.active_sketch.unwrap();
        let check = |s: &Session| {
            let st = s.model.state();
            let sk = &st.sketch(sketch).unwrap().sketch;
            assert_eq!(sk.wires.len(), 1, "past_edge {past_edge}");
            let w = &sk.wires[0];
            for p in &w.pts {
                assert!(p.x.abs() < tol && (p.y - 20.0).abs() < tol, "past_edge {past_edge}: {p:?}");
            }
            let mut z = [w.pts.first().unwrap().z, w.pts.last().unwrap().z];
            z.sort_by(f64::total_cmp);
            assert!((z[0] - 40.0).abs() < tol && (z[1] - top).abs() < tol, "past_edge {past_edge}: {z:?}");
        };
        check(&s);
        run(&mut s, "sketch.finish", json!({}));
        let json = s.doc.to_json();
        let saved: Value = serde_json::from_str(&json).unwrap();
        let mut found = Vec::new();
        on_surface_links(&saved, &mut found);
        let last = found.last().unwrap();
        assert_eq!(last.get("past_edge").and_then(Value::as_bool), past_edge.then_some(true), "{last}");
        check(&Session::new(solidcraft_doc::Document::from_json(&json).unwrap()));
    }
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 60}));
    let error = s.execute("sketch.project_to_surface", &json!({"curves": curves, "face": [0, 20, 20], "past_edge": "yes"})).unwrap_err().to_string();
    assert!(error.contains("past_edge"), "{error}");
}

/// Past the face's edge a spline goes on through its fit points beyond it (#34823): the box
/// x -20..20, y -20..20, z 0..50 and, at y = -40, the spline through x, z = (-17.26, 9.668),
/// (19.193, -0.772) and (12.732, -2.261), projected along y onto the wall y = -20. It leaves the
/// wall through its bottom edge, z = 0, before the second point, and all of its last span is
/// past it: the projection still ends at the third point, not cut, and so does the spline drawn
/// the other way.
#[test]
fn project_to_surface_past_the_edge_goes_on_through_a_splines_fit_points() {
    let tol = 4.0 * 70.0 * 1e-6;
    // On XZ the sketch's y runs along world -Z, and an offset along world +Y.
    let points = [[-17.26, -9.668], [19.193, 0.772], [12.732, 2.261]];
    for turned in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 50}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -40}));
        let mut points = points.to_vec();
        if turned {
            points.reverse();
        }
        let curve = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"])[0].clone();
        run(&mut s, "sketch.finish", json!({}));
        let src = s.doc.features.last().unwrap().id;
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -60}));
        let r =
            run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": curve}], "face": [0, -20, 20], "past_edge": true}));
        assert!(r.get("cut_at_edge").is_none(), "turned {turned}: {r}");
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sk.wires.len(), 1, "turned {turned}");
        let w = &sk.wires[0].pts;
        assert!(w.iter().all(|p| (p.y + 20.0).abs() < tol), "turned {turned}: {w:?}");
        let mut ends = [w[0], w[w.len() - 1]];
        ends.sort_by(|p, q| p.x.total_cmp(&q.x));
        for (p, [x, z]) in ends.iter().zip([[-17.26, 9.668], [12.732, -2.261]]) {
            assert!((p.x - x).abs() < tol && (p.z - z).abs() < tol, "turned {turned}: {ends:?}");
        }
        // It turns back past the second point, at x a little over 19.193.
        assert!(w.iter().any(|p| p.x > 19.1), "turned {turned}: {w:?}");
    }
}

/// Past the face's edge a spline goes on to the outline where two of its spans meet past the face
/// and the second leaves the near side there before it comes back onto the face (#34823). The
/// cylinder of radius 20, z 0..50, and at y = -40 the spline through x, z = (27.521, 36.778),
/// (7.84, 37.363), (-0.962, 28.102), (-19.961, -5.244) and (20.631, 44.913), projected along y. Its
/// fourth point lies below the face, 0.04 inside the outline x = -20: the first piece goes on past
/// it to the outline, and the second starts on the outline too. Both end at x = 20 and -20.
#[test]
fn project_to_surface_past_the_edge_goes_on_to_the_outline_past_a_splines_fit_point() {
    let points = [[27.521, -36.778], [7.84, -37.363], [-0.962, -28.102], [-19.961, 5.244], [20.631, -44.913]];
    for turned in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 50}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -40}));
        let mut points = points.to_vec();
        if turned {
            points.reverse();
        }
        let curve = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"])[0].clone();
        run(&mut s, "sketch.finish", json!({}));
        let src = s.doc.features.last().unwrap().id;
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -60}));
        let r =
            run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": curve}], "face": [0, -20, 20], "past_edge": true}));
        assert!(r.get("cut_at_edge").is_none(), "turned {turned}: {r}");
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sk.wires.len(), 2, "turned {turned}");
        for w in &sk.wires {
            let mut ends = [w.pts[0].x, w.pts[w.pts.len() - 1].x];
            ends.sort_by(f64::total_cmp);
            assert!((ends[0] + 20.0).abs() < 1e-3 && (ends[1] - 20.0).abs() < 1e-3, "turned {turned}: {ends:?}");
            assert!(w.pts.iter().all(|p| p.y < 0.1), "turned {turned}: on the near side");
        }
    }
}

/// Past the face's edge, a part of the curve the body itself hides stays hidden (#34823). A wall
/// x 0..30, z 0..10 with its front at y = 10 and a window x 12..18, z 2..8 through it; an arm of
/// the same body stands before it at y 4..7 over x 20..30. The line z = 5, x -5..35 at y = 0,
/// projected along y, meets the wall left of the window (x 0..12) and right of it (x 18..30),
/// where the arm hides it. Its continuation along the wall's plane would run through the hidden
/// part, so the part seen stands alone, x 0..12, and is reported as cut. Without the arm the
/// whole line is given, x -5..35.
#[test]
fn project_to_surface_past_the_edge_keeps_a_hidden_part_hidden() {
    for (arm, want) in [(true, [0.0, 12.0]), (false, [-5.0, 35.0])] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 10, "corner": [0, 10, 0], "body_name": "W"}));
        let mut add = |operation: &str, corner: [f64; 3], size: [f64; 3]| {
            run(
                &mut s,
                "solid.box",
                json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "operation": operation, "targets": ["W"]}),
            );
        };
        add("cut", [12.0, 5.0, 2.0], [6.0, 20.0, 6.0]);
        if arm {
            add("join", [30.0, 4.0, 0.0], [2.0, 16.0, 10.0]);
            add("join", [20.0, 4.0, 0.0], [10.0, 3.0, 10.0]);
        }
        let src = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[-5, -5], [35, -5]], "ids": ["l"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 60}));
        let curves = json!([{"sketch": src, "curve": "l"}]);
        let r = run(&mut s, "sketch.project_to_surface", json!({"curves": curves, "face": [6, 10, 1], "past_edge": true}));
        assert_eq!(r.get("cut_at_edge").is_some(), arm, "{r}");
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sk.wires.len(), 1, "arm {arm}: {:?}", sk.wires.iter().map(|w| &w.pts).collect::<Vec<_>>());
        let w = &sk.wires[0].pts;
        let mut x = [w.first().unwrap().x, w.last().unwrap().x];
        x.sort_by(f64::total_cmp);
        assert!((x[0] - want[0]).abs() < 1e-3 && (x[1] - want[1]).abs() < 1e-3, "arm {arm}: {x:?} vs {want:?}");
    }
}

/// Project to Surface from a sketch inside the body: a circle drawn on the XZ plane through the
/// middle of a vertical cylinder lands on the side of the wall that was picked. The projecting
/// lines cross the wall on both sides; the first hit is counted from the circle, not from outside
/// the body, which used to put the curve on the far side, or drop it when the circle's sketch
/// lay on a face of the body.
#[test]
fn project_to_surface_from_inside_the_body_lands_on_the_picked_side() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40}));
    // On XZ the sketch's y runs along world -Z: this circle is centred at x = 0, z = 20, in y = 0.
    let src = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [0, -20], "radius": 3, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    // SMLib makes projected curves to a millionth of the body's size; a few times that.
    let tol = 4.0 * 60.0 * 1e-6;
    for side in [-1.0, 1.0] {
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        let r = run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": "c"}], "face": [0, 20.0 * side, 20]}));
        assert_eq!(r["links"][0]["wires"].as_array().unwrap().len(), 1, "{r}");
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sk.wires.len(), 1, "{r}");
        // On the picked side of the wall: |y| = √(400 − x²) with |x| ≤ 3, so |y| ≥ √391.
        for p in &sk.wires[0].pts {
            assert!((p.x.det_hypot(p.y) - 20.0).abs() < tol && p.y * side >= 391f64.sqrt() - tol, "side {side}: {p:?}");
        }
        drop(st);
        run(&mut s, "sketch.finish", json!({}));
    }

    // A source just outside the wall (y = 20.001, closer to it than the display tolerance) keeps
    // only the near wall's curve: the line stops at the picked face where it starts, and the far
    // wall's curve stays behind it.
    let near = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 20.001}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [0, -20], "radius": 3, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let r = run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": near, "curve": "c"}], "face": [0, 20, 20]}));
    assert_eq!(r["links"][0]["wires"].as_array().unwrap().len(), 1, "{r}");
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.wires.len(), 1, "{r}");
    for p in &sk.wires[0].pts {
        assert!((p.x.det_hypot(p.y) - 20.0).abs() < tol && p.y >= 391f64.sqrt() - tol, "{p:?}");
    }
}

/// Project to Surface with a rectangle wider than the cylinder it is projected onto: its two
/// upright sides, at x = ±30, run beside the radius-20 wall and miss it, and are left out and
/// named; its two level sides land, each across the whole near half of the wall, from x = -20
/// to 20, and only there. The projection of a level side runs right round the cylinder, which
/// SMLib gives as one circle; the half behind the wall used to be kept with the half in front,
/// so each side came out as a closed ring. Before, the two that miss refused the whole command.
#[test]
fn project_to_surface_leaves_out_curves_that_miss_and_keeps_only_the_near_side() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 40}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 50}));
    // On XZ the sketch's y runs along world -Z: this rectangle is x -30..30, z 10..30, at y = 40.
    let src = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 40}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[-30, -10], [30, -10], [30, -30], [-30, -30]], "closed": true, "ids": ["l0", "l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 60}));
    let curves: Vec<Value> = ["l0", "l1", "l2", "l3"].iter().map(|c| json!({"sketch": src, "curve": c})).collect();
    let r = run(&mut s, "sketch.project_to_surface", json!({"curves": curves, "face": [0, 20, 20]}));
    assert_eq!(r["links"].as_array().unwrap().len(), 2, "{r}");
    let skipped: Vec<&str> = r["skipped"].as_array().unwrap().iter().map(|c| c["curve"].as_str().unwrap()).collect();
    assert_eq!(skipped, ["l1", "l3"], "{r}");
    assert!(r["warning"].as_str().unwrap().contains("2 of 4 curves miss the face"), "{r}");
    // SMLib makes projected curves to a millionth of the body's size; a few times that.
    let tol = 4.0 * 60.0 * 1e-6;
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.wires.len(), 2, "{r}");
    for w in &sk.wires {
        for p in &w.pts {
            assert!((p.x.det_hypot(p.y) - 20.0).abs() < tol && p.y > -tol, "{}: {p:?}", w.id);
            assert!((p.z - 10.0).abs() < tol || (p.z - 30.0).abs() < tol, "{}: {p:?}", w.id);
        }
        let (a, b) = (*w.pts.first().unwrap(), *w.pts.last().unwrap());
        assert!(a.y.abs() < 1e-3 && b.y.abs() < 1e-3 && (a.x * b.x) < 0.0, "{}: from {a:?} to {b:?}, side to side", w.id);
    }
    drop(st);

    // All four missing (the rectangle moved off to x 40..60) is still refused, with the reason.
    run(&mut s, "sketch.finish", json!({}));
    let off = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 40}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[40, -10], [60, -10], [60, -30]], "ids": ["m0", "m1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 60}));
    let curves: Vec<Value> = ["m0", "m1"].iter().map(|c| json!({"sketch": off, "curve": c})).collect();
    let error = s.execute("sketch.project_to_surface", &json!({"curves": curves, "face": [0, 20, 20]})).unwrap_err().to_string();
    assert!(error.contains("no curve on the face"), "{error}");

    // A curve that is not in its sketch is a bad request, not a miss: the command is refused
    // and projects nothing, though the curve beside it would land.
    let before = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.wires.len();
    let curves = json!([{"sketch": src, "curve": "l0"}, {"sketch": src, "curve": "gone"}]);
    let error = s.execute("sketch.project_to_surface", &json!({"curves": curves, "face": [0, 20, 20]})).unwrap_err().to_string();
    assert!(error.contains("unknown curve `gone`"), "{error}");
    assert_eq!(s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.wires.len(), before);
}

/// Project to Surface past the edge of a circle over it: radius 8 about (0, 50) in front of a
/// cylinder of radius 20, and of a box's flat side at y = 20, both 50 high. Without `past_edge` it
/// stops at z = 50; with it the whole circle is one closed curve on the surface continued, z 42
/// to 58, and nothing is said to be cut.
#[test]
fn project_to_surface_past_the_edge_takes_a_circle_right_round() {
    for round in [true, false] {
        for past in [false, true] {
            let mut s = Session::default();
            if round {
                run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 50}));
            } else {
                run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 50, "corner": [-20, -20, 0]}));
            }
            // On XZ the sketch's y runs along world -Z.
            let src = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 40}))["sketch"].as_u64().unwrap();
            run(&mut s, "sketch.circle.center", json!({"center": [0, -50], "radius": 8, "id": "c"}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 60}));
            let r =
                run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": "c"}], "face": [0, 20, 20], "past_edge": past}));
            let what = format!("round {round}, past {past}: {r}");
            assert!(r.get("cut_at_edge").is_none() || !past, "{what}");
            let st = s.model.state();
            let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
            assert_eq!(sk.wires.len(), 1, "{what}");
            let pts = &sk.wires[0].pts;
            let z = pts.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(p.z), hi.max(p.z)]);
            let top = if past { 58.0 } else { 50.0 };
            assert!((z[0] - 42.0).abs() < 0.05 && (z[1] - top).abs() < 0.05, "{what}: {z:?}");
            for p in pts {
                let off = if round { p.x.det_hypot(p.y) - 20.0 } else { p.y - 20.0 };
                assert!(off.abs() < 1e-3 && p.y > 0.0, "{what}: {p:?}");
                assert!(!past || ((p.x.det_hypot(p.z - 50.0)) - 8.0).abs() < 1e-3, "{what}: {p:?}");
            }
            assert_eq!(pts.first().unwrap().dist(*pts.last().unwrap()) < 1e-3, past, "{what}");
        }
    }
}

/// Past the face's edge round a whole cylinder's outline (#34823), radius 20: a level line at
/// y = 40 from x = -30 runs past the wall's side at x = -20 and ends in front of it, at x = 5, so
/// its projection runs round the outline onto the far half. Only the near half is drawn, from
/// the outline, (-20, 0), to the line's end, (5, sqrt 375), and nothing is reported as cut: the
/// wall turns away there. One across the whole wall, x -30..30, is the near half circle, side to
/// side, wherever the cylinder closes on itself. A line beside the wall is still left out by
/// name, as without the option.
#[test]
fn project_to_surface_past_the_edge_keeps_to_the_near_side_of_a_whole_cylinder() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 40}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 50}));
    // SMLib makes projected curves to a millionth of the body's size; a few times that. Near the
    // outline that is sqrt(2 R tol) along the wall.
    let tol: f64 = 4.0 * 60.0 * 1e-6;
    let at_outline = (2.0 * 20.0 * tol).sqrt();
    let cases: [(f64, f64, [f64; 2]); 3] = [(20.0, 5.0, [5.0, 375f64.sqrt()]), (20.0, 30.0, [20.0, 0.0]), (-20.0, 5.0, [5.0, -(375f64.sqrt())])];
    for (face_y, to, end) in cases {
        // On XZ the sketch's y runs along world -Z: the line is at z = 20; the other is beside
        // the wall, x 40..60. The sketch stands in front of the picked side.
        let src = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 2.0 * face_y}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[-30, -20], [to, -20]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[40, -20], [60, -20]], "ids": ["beside"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 60}));
        let curves = json!([{"sketch": src, "curve": "l"}, {"sketch": src, "curve": "beside"}]);
        let r = run(&mut s, "sketch.project_to_surface", json!({"curves": curves, "face": [0, face_y, 20], "past_edge": true}));
        let case = format!("to x = {to}, side {face_y}: {r}");
        assert!(r.get("cut_at_edge").is_none(), "{case}");
        assert_eq!(r["links"].as_array().unwrap().len(), 1, "{case}");
        assert_eq!(r["skipped"][0]["curve"], "beside", "{case}");
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sk.wires.len(), 1, "{case}");
        let pts = &sk.wires[0].pts;
        for p in pts {
            assert!((p.x.det_hypot(p.y) - 20.0).abs() < tol && p.y * face_y.signum() > -at_outline, "{case}: {p:?}");
            assert!((p.z - 20.0).abs() < tol, "{case}: {p:?}");
        }
        let mut ends = [*pts.first().unwrap(), *pts.last().unwrap()];
        ends.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!((ends[0].x + 20.0).abs() < tol && ends[0].y.abs() < at_outline, "{case}: {ends:?}");
        assert!((ends[1].x - end[0]).abs() < tol && (ends[1].y - end[1]).abs() < at_outline, "{case}: {ends:?}");
        drop(st);
        run(&mut s, "sketch.finish", json!({}));
    }
}

/// Past the face's edge on a cylinder of radius 20 and height 50 whose surface closes on itself on
/// the near side, at (16.357, 11.508) (the Cylinder command's), and on an extruded circle, which
/// closes elsewhere (#34823). Seen along y from the front, x and z:
///
/// - the line from (0, 30) to (19, 65) passes the top and then the seam: it goes on to (19, 65);
/// - the circle of radius 21.33 about (8.886, 39.376) and those of radius 7 about (16, 25) and
///   (-16, 25) run from outline to outline, z ± √(r² − (20 − |x|)²) on x = ±20;
/// - so does the circle of radius 2.839 about (-17.261, 49.072), which crosses the outline just
///   under the top: the short piece of its far side on the face is behind the wall, not drawn.
///
/// Each is one curve on the near side and nothing is reported as cut. A tilted sketch's arc over
/// the top, crossing the outline there, has no part on the far side either.
#[test]
fn project_to_surface_past_the_edge_goes_over_the_seam_and_leaves_the_far_side_out() {
    let circle = |x: f64, z: f64, r: f64| {
        let side = 20f64.copysign(x);
        let rise = (r * r - (side - x) * (side - x)).sqrt();
        (("sketch.circle.center", json!({"center": [x, -z], "radius": r, "id": "c"})), [[side, z - rise], [side, z + rise]])
    };
    let cases = [
        (("sketch.line", json!({"points": [[0, -30], [19, -65]], "ids": ["c"]})), [[0.0, 30.0], [19.0, 65.0]]),
        circle(8.886, 39.376, 21.33),
        circle(16.0, 25.0, 7.0),
        circle(-16.0, 25.0, 7.0),
        circle(-17.261, 49.072, 2.839),
    ];
    let drum = |command: bool| {
        let mut s = Session::default();
        if command {
            run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 50}));
        } else {
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 50}));
        }
        s
    };
    // The curves are within 1e-4 of the true ones, so the outline is found to sqrt(2 R 1e-4).
    let graze = 0.07;
    for command in [true, false] {
        for ((make, params), want) in &cases {
            let mut s = drum(command);
            // On XZ the sketch's y runs along world -Z.
            let src = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 40}))["sketch"].as_u64().unwrap();
            run(&mut s, make, params.clone());
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 60}));
            let r =
                run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": "c"}], "face": [0, 20, 20], "past_edge": true}));
            let what = format!("cylinder command {command}, {params}: {r}");
            let st = s.model.state();
            let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
            let ends: Vec<_> = sk.wires.iter().map(|w| (*w.pts.first().unwrap(), *w.pts.last().unwrap())).collect();
            assert_eq!(sk.wires.len(), 1, "{what}: {ends:?}");
            assert!(r.get("cut_at_edge").is_none(), "{what}: {ends:?}");
            for p in &sk.wires[0].pts {
                assert!((p.x.det_hypot(p.y) - 20.0).abs() < 1e-3 && p.y > -graze, "{what}: {p:?}");
            }
            let mut got = [ends[0].0, ends[0].1];
            got.sort_by(|a, b| a.z.total_cmp(&b.z));
            for (g, w) in got.iter().zip(want) {
                assert!((g.x - w[0]).abs() < 1e-3 && (g.z - w[1]).abs() < 0.05, "{what}: {got:?}");
            }
        }
        for tilt in [35f64, -35.0] {
            let mut s = drum(command);
            let (up, back) = (tilt.to_radians().det_cos(), tilt.to_radians().det_sin());
            let plane = |y: f64| json!({"origin": [0, y, 25], "x_dir": [1, 0, 0], "y_dir": [0, back, up]});
            let src = run(&mut s, "sketch.create", json!({"plane": plane(60.0)}))["sketch"].as_u64().unwrap();
            // Seen along the sketch's normal, (0, -up, back), the corner of the outline and the
            // top, (-20, 0, 50), is at 25 up - 60 back in the sketch: a circle round just under it.
            let v = 25.0 * up - 60.0 * back - 1.0;
            run(&mut s, "sketch.circle.center", json!({"center": [-17.3, v], "radius": 2.9, "id": "c"}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.create", json!({"plane": plane(90.0)}));
            let r =
                run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": "c"}], "face": [0, 20, 20], "past_edge": true}));
            let st = s.model.state();
            let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
            for p in sk.wires.iter().flat_map(|w| &w.pts) {
                assert!(p.y > -graze, "cylinder command {command}, tilted {tilt}: {p:?}: {r}");
            }
        }
    }
}

/// Without `past_edge`, circles that cross the outline of a cylinder of radius 20 and height 50 seen
/// along y and stay on its wall: each lands as one curve on the near side, up to the outline,
/// z = 25 ± √(r² − (20 − |x|)²) on x = ±20, whether the wall's surface closes on itself on the way
/// ((16.357, 11.508), the Cylinder command's) or elsewhere (an extruded circle's). The piece past the
/// seam was lost whole, most of it being behind (#36676).
#[test]
fn project_to_surface_takes_a_circle_over_the_seam_to_the_outline() {
    for command in [true, false] {
        for side in [20.0, -20.0] {
            for (x, r) in [(16.0, 7.0), (-16.0, 7.0), (10.0, 14.0), (17.5, 3.0), (-19.0, 12.0), (4.0, 18.0)] {
                let mut s = Session::default();
                if command {
                    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 50}));
                } else {
                    run(&mut s, "sketch.create", json!({"plane": "XY"}));
                    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
                    run(&mut s, "sketch.finish", json!({}));
                    run(&mut s, "solid.extrude", json!({"distance": 50}));
                }
                let plane = |y: f64| json!({"origin": [0, y, 25], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
                let src = run(&mut s, "sketch.create", json!({"plane": plane(2.0 * side)}))["sketch"].as_u64().unwrap();
                run(&mut s, "sketch.circle.center", json!({"center": [x, 0], "radius": r, "id": "c"}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "sketch.create", json!({"plane": plane(3.0 * side)}));
                let made = run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": "c"}], "face": [0, side, 25]}));
                let what = format!("cylinder command {command}, side {side}, x {x}, r {r}: {made}");
                let st = s.model.state();
                let wires = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch.wires;
                let ends: Vec<_> = wires.iter().map(|w| (*w.pts.first().unwrap(), *w.pts.last().unwrap())).collect();
                assert_eq!(wires.len(), 1, "{what}: {ends:?}");
                // Within 1e-4 of the true curve, so the outline is found to sqrt(2 R 1e-4).
                for p in &wires[0].pts {
                    assert!((p.x.det_hypot(p.y) - 20.0).abs() < 1e-3 && p.y * side.signum() > -0.07, "{what}: {p:?}");
                    assert!(((p.x - x).det_hypot(p.z - 25.0) - r).abs() < 1e-3, "{what}: {p:?} is not on the circle");
                }
                let (outline, rise) = (20f64.copysign(x), (r * r - (20.0 - x.abs()) * (20.0 - x.abs())).sqrt());
                let mut got = [ends[0].0, ends[0].1];
                got.sort_by(|a, b| a.z.total_cmp(&b.z));
                for (g, z) in got.iter().zip([25.0 - rise, 25.0 + rise]) {
                    assert!((g.x - outline).abs() < 1e-3 && (g.z - z).abs() < 0.05, "{what}: {got:?} against {z}");
                }
            }
        }
    }
}

/// A drum (radius 20, z 0..50) and, when `hook`, a bar standing out of its wall at z 30..35 that
/// hangs down in front of it to z = 5, 4 thick and 6 wide. A line at z = 10, y = 40, wider than
/// the drum, is projected onto its wall (past its edge when `past_edge`), and a pipe of 2 mm
/// diameter (Rib) runs along what lands.
fn line_projected_onto_a_drum(s: &mut Session, hook: bool, past_edge: bool) {
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 40}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 50, "body_name": "Drum"}));
    if hook {
        run(s, "solid.box", json!({"corner": [-3, 18, 30], "length": 6, "width": 12, "height": 5, "operation": "join"}));
        run(s, "solid.box", json!({"corner": [-3, 26, 5], "length": 6, "width": 4, "height": 27, "operation": "join"}));
    }
    let src = run(s, "sketch.create", json!({"plane": "XZ", "offset": 40}))["sketch"].as_u64().unwrap();
    run(s, "sketch.line", json!({"points": [[-30, -10], [30, -10]], "ids": ["l0"]}));
    run(s, "sketch.finish", json!({}));
    let on = run(s, "sketch.create", json!({"plane": "XZ", "offset": 60}))["sketch"].as_u64().unwrap();
    let r = run(s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": "l0"}], "face": [0, 20, 40], "past_edge": past_edge}));
    assert!(r.get("cut_at_edge").is_none(), "{r}");
    run(s, "sketch.finish", json!({}));
    run(s, "solid.pipe", json!({"path_sketch": on, "path": ["w1"], "diameter": 2, "operation": "new", "body_name": "Rib"}));
}

/// The volume of the pipe `line_projected_onto_a_drum` makes.
fn rib(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    bodies.iter().find(|b| b["name"] == "Rib").unwrap_or_else(|| panic!("no Rib: {m}"))["volume_mm3"].as_f64().unwrap()
}

/// A tube of radius 1 all the way round the drum's wall, by Pappus: `pi 1^2 * 2 pi 20`.
const RING: f64 = std::f64::consts::PI * std::f64::consts::PI * 40.0;

/// Project to Surface of a line across a drum with a hook hanging in front of the wall: the hook
/// hides the middle of the near half, and the far half lies behind the drum, so neither half of
/// the circle is met first at its middle. That refused the line as projecting to nothing (#34822);
/// it is kept whole instead, the closed ring 0.69.0 made of it. With no hook the same line keeps
/// the near half alone. Past the face's edge gives the same: neither line meets one.
#[test]
fn project_to_surface_past_a_hook_in_front_of_the_wall_still_lands() {
    for past_edge in [false, true] {
        for (hook, want) in [(true, RING), (false, RING / 2.0)] {
            let mut s = Session::default();
            line_projected_onto_a_drum(&mut s, hook, past_edge);
            let got = rib(&mut s);
            assert!((got / want - 1.0).abs() < 1e-3, "hook {hook}, past the edge {past_edge}: {got} against {want}");
        }
    }
}

/// `projected-ring-pipe-0.69.0.sc` was saved by SolidCraft 0.69.0 from `line_projected_onto_a_drum`
/// without the hook. 0.69.0 kept the whole circle, so its pipe is a closed ring. The design still
/// opens and rebuilds as that ring, though the same line projected now keeps the near half, and
/// it stays the ring when it is changed, saved by this build and opened again. The projected curve
/// itself is read, not only the pipe: a pipe that came out as a half ring is kept as saved on
/// open, as a saved copy of its body after the pipe, so its volume alone does not tell.
#[test]
fn a_ring_projected_onto_a_drum_saved_by_0_69_0_stays_a_ring() {
    let ring = |s: &mut Session, what: &str| {
        let got = rib(s);
        assert!((got / RING - 1.0).abs() < 1e-3, "{what}: {got} against {RING}");
        let features: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(features, ["Sketch1", "Extrude1", "Sketch2", "Sketch3", "Pipe1"], "{what}: no saved copy stands in for the pipe");
        let st = s.model.state();
        let wires = &st.sketches.iter().find(|k| k.name == "Sketch3").unwrap().sketch.wires;
        assert_eq!(wires.len(), 1, "{what}");
        let (a, b) = (*wires[0].pts.first().unwrap(), *wires[0].pts.last().unwrap());
        assert!(a.dist(b) < 1e-3, "{what}: the projected curve is closed, from {a:?} to {b:?}");
        assert!(wires[0].pts.iter().any(|p| p.y < -19.0), "{what}: it runs round behind the drum");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/projected-ring-pipe-0.69.0.sc");
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    ring(&mut opened, "opened");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "nothing came out differently: {said:?}");
    ring(&mut opened, "rebuilt");
    // The drum made taller projects the line again.
    run(&mut opened, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent": {"distance": "60"}}}));
    ring(&mut opened, "projected again");

    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.sc");
    run(&mut opened, "file.save", json!({"path": again}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": again}));
    run(&mut reopened, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent": {"distance": "55"}}}));
    ring(&mut reopened, "saved by this build");
}

/// `projected-circle-over-seam-0.69.0.sc` was saved by SolidCraft 0.69.0: the circle of radius 7
/// about x = 16, z = 25 on the Cylinder command's wall, whose part past the seam 0.69.0 left out
/// ([`project_to_surface_takes_a_circle_over_the_seam_to_the_outline`]), so it ends at the seam,
/// x = 16.357. Opened, and projected again after its cylinder is made taller, it still does.
#[test]
fn a_circle_projected_over_the_seam_saved_by_0_69_0_stays_as_saved() {
    let ends_at_the_seam = |s: &Session, what: &str| {
        let st = s.model.state();
        let wires = &st.sketches.iter().find(|k| k.name == "Sketch2").unwrap().sketch.wires;
        assert_eq!(wires.len(), 1, "{what}");
        let far = wires[0].pts.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        assert!((far - 16.357).abs() < 2e-3, "{what}: it runs to x = {far}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/projected-circle-over-seam-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    ends_at_the_seam(&s, "opened");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "nothing came out differently: {said:?}");
    ends_at_the_seam(&s, "rebuilt");
    run(&mut s, "timeline.edit", json!({"feature": "Cylinder1", "set": {"height": "60"}}));
    ends_at_the_seam(&s, "projected again");
}

/// `projected-circle-pipe-0.70.0.sc` was saved by SolidCraft 0.70.0: the circle of radius 7 about
/// x = 16, z = 25 projected along y onto the Cylinder command's wall (radius 20, height 50), and a
/// pipe of 2 mm along it. 0.70.0 kept the near side as far as the wall's seam, x = 16.357, so the
/// pipe is 85.234 mm3. Opened, and projected again after its cylinder is made taller, it still is.
#[test]
fn a_circle_projected_by_0_70_0_stays_as_saved() {
    let as_saved = |s: &mut Session, what: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let volumes: Vec<f64> = m["bodies"].as_array().unwrap().iter().filter_map(|b| b["volume_mm3"].as_f64()).collect();
        assert!(volumes.iter().any(|v| (v - 85.234).abs() < 0.02), "{what}: {volumes:?}");
        let st = s.model.state();
        let wires = &st.sketches.iter().find(|k| k.name == "Sketch2").unwrap().sketch.wires;
        assert_eq!(wires.len(), 1, "{what}");
        let far = wires[0].pts.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        assert!((far - 16.357).abs() < 2e-3, "{what}: it runs to x = {far}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/projected-circle-pipe-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    as_saved(&mut s, "opened");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "nothing came out differently: {said:?}");
    as_saved(&mut s, "rebuilt");
    run(&mut s, "timeline.edit", json!({"feature": "Cylinder1", "set": {"height": "60"}}));
    as_saved(&mut s, "projected again");
}

/// The line across a drum ([`line_projected_onto_a_drum`]) as 0.70.0 saved it: marked
/// `fitted_turns` it keeps the near half 0.70.0 made of it, not the ring `whole` gives, and the
/// mark is saved. A projection made now saves neither.
#[test]
fn a_projection_marked_as_0_70_0_made_it_keeps_the_near_half() {
    let mut s = Session::default();
    line_projected_onto_a_drum(&mut s, false, false);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let mut marked = 0;
    for f in saved["features"].as_array_mut().unwrap() {
        for l in f.pointer_mut("/sketch/links").and_then(Value::as_array_mut).into_iter().flatten() {
            if l["source"]["type"] == "on_surface" {
                assert!(l["source"].get("whole").is_none() && l["source"].get("fitted_turns").is_none(), "{l}");
                l["source"]["fitted_turns"] = json!(true);
                marked += 1;
            }
        }
    }
    assert_eq!(marked, 1);
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let got = rib(&mut s);
    assert!((got / (RING / 2.0) - 1.0).abs() < 1e-3, "the near half: {got} against {}", RING / 2.0);
    assert!(s.doc.to_json().contains("fitted_turns"));
}

/// The ends of the one straight line sketch `name` holds, in 3D or on a sketch on XY or XZ
/// (there as (x, y, 0)).
fn linked_line(s: &Session, name: &str) -> (cad_values::Vec3, cad_values::Vec3) {
    let st = s.model.state();
    let sk = &st.sketches.iter().find(|k| k.name == name).unwrap().sketch;
    if let [wire] = sk.wires.as_slice() {
        return (*wire.pts.first().unwrap(), *wire.pts.last().unwrap());
    }
    let curves = sk.link_curves(&sk.links[0].id);
    assert_eq!(curves.len(), 1, "{name}");
    let points = sk.polyline(curves[0]);
    let (a, b) = (*points.first().unwrap(), *points.last().unwrap());
    (cad_values::Vec3::new(a.x, a.y, 0.0), cad_values::Vec3::new(b.x, b.y, 0.0))
}

/// Whether the line `got` joins `a` and `b`, either way round.
fn joins(got: (cad_values::Vec3, cad_values::Vec3), a: cad_values::Vec3, b: cad_values::Vec3) -> bool {
    (got.0.dist(a) < 1e-6 && got.1.dist(b) < 1e-6) || (got.0.dist(b) < 1e-6 && got.1.dist(a) < 1e-6)
}

/// A line from (0, 0) to (100, 0) extruded as a sheet H = 60 high, with the sheet's top edge,
/// (50, 0, 60), included in sketch K. The edge's saved name is its number among the four free
/// edges, sorted along the axis their middles spread most: along X, the top is third. Once
/// H > 100 that axis is Z, and third is the right edge, x = 100. The link stays on the top
/// edge, from (0, 0, H) to (100, 0, H), in this session and in the design saved and opened.
#[test]
fn an_included_sheet_edge_stays_on_it_when_the_sheet_grows_tall() {
    use cad_values::Vec3;
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "60 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["l1"], "distance": "H", "body_name": "S"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    run(&mut s, "sketch.include_3d", json!({"refs": [{"edge": [50, 0, 60], "body": "S"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let top = |s: &mut Session, h: f64| {
        run(s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
        let got = linked_line(s, "K");
        assert!(joins(got, Vec3::new(0.0, 0.0, h), Vec3::new(100.0, 0.0, h)), "H = {h}: {got:?}");
    };
    for h in [99.0, 101.0, 140.0, 60.0] {
        top(&mut s, h);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.sc");
    run(&mut s, "file.save", json!({"path": path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": path}));
    top(&mut reopened, 140.0);
}

/// `included-sheet-top-edge-0.70.0.sc` is the design above as SolidCraft 0.70.0 saved it. It
/// does not say how the sheet lay when its link was read, so the link is read by its number, as
/// there: at H = 140 the four edges' middles sort along Z as bottom (z = 0), left (x = 0,
/// z = 70), right (x = 100, z = 70), top (z = 140), and third is the right edge.
#[test]
fn an_included_sheet_edge_saved_by_0_70_0_is_still_read_by_its_number() {
    use cad_values::Vec3;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/included-sheet-top-edge-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "140 mm"}));
    let got = linked_line(&s, "K");
    assert!(joins(got, Vec3::new(100.0, 0.0, 0.0), Vec3::new(100.0, 0.0, 140.0)), "{got:?}");
}

/// A line from (0, 0) to (38.1, 0) on XY extruded 71.2 as a sheet, its bottom edge (the line
/// itself) linked into sketch K on XY by `command`, then the line's sketch put on YZ, where the
/// line runs along Y and the sheet along X, still in the XY plane. The link stays on the bottom
/// edge, from (0, 0) to (0, 38.1); the left edge, along X as the bottom was, is not it.
fn a_sheet_put_on_another_plane_keeps_its_bottom_edge_linked(command: &str) {
    use cad_values::Vec3;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [38.1, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["l1"], "distance": "71.2 mm", "body_name": "S"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    run(&mut s, command, json!({"refs": [{"edge": [19.05, 0, 0], "body": "S"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.redefine", json!({"sketch": "P", "plane": "YZ"}));
    let got = linked_line(&s, "K");
    assert!(joins(got, Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 38.1, 0.0)), "{command}: {got:?}");
}

#[test]
fn an_included_sheet_edge_stays_on_it_when_the_sheet_is_put_on_another_plane() {
    a_sheet_put_on_another_plane_keeps_its_bottom_edge_linked("sketch.include_3d");
}

#[test]
fn a_projected_sheet_edge_stays_on_it_when_the_sheet_is_put_on_another_plane() {
    a_sheet_put_on_another_plane_keeps_its_bottom_edge_linked("sketch.project");
}

/// A line from (0, 0) to (40, 0) extruded as a sheet H = 95 high and turned 90 degrees about Y,
/// which takes (x, y, z) to (z, y, -x). Its edge from (0, 0, 0) to (95, 0, 0), the sheet's left
/// edge before the turn, is linked, then the Move is deleted: the link is on the left edge's
/// number. Turned, the middles sort along X as bottom (0, 0, -20), (47.5, 0, -40),
/// (47.5, 0, 0), top (95, 0, -20), so the edge picked is third. Unturned they sort along Z as
/// bottom, left, right, top: third is the right edge, x = 40, from z = 0 to 95.
#[test]
fn a_linked_edge_is_read_by_its_number_when_the_move_that_turned_it_is_deleted() {
    use cad_values::Vec3;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["l1"], "distance": "95 mm", "body_name": "S"}));
    run(&mut s, "solid.move", json!({"bodies": ["S"], "axis": [0, 1, 0], "angle": "90 deg"}));
    let turn = s.doc.features.last().unwrap().id;
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "K"}));
    run(&mut s, "sketch.include_3d", json!({"refs": [{"edge": [47.5, 0, 0], "body": "S"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": turn}));
    let got = linked_line(&s, "K");
    assert!(joins(got, Vec3::new(40.0, 0.0, 0.0), Vec3::new(40.0, 0.0, 95.0)), "{got:?}");
}

/// A line from (0, 0) to (40, 0) extruded as a sheet H = 95 high and turned about Y by A = 0, with
/// the sheet's top edge, (20, 0, 95), projected onto sketch K on XZ and included in sketch I on
/// XY. Each height of `heights` is then set, A is set to 90°, and both links are checked to be on
/// the top edge still. A turn of 90° about Y takes (x, y, z) to (z, y, -x), so that edge runs from
/// (H, 0, 0) to (H, 0, -40): on XZ, whose y is world -Z, from (H, 0) to (H, 40). The four free
/// edges' saved numbers follow the turned sheet, while the line each sketch holds is still along X.
fn a_turned_sheet_keeps_its_top_edge_linked(heights: &[u32]) {
    use cad_values::{Vec2, Vec3};
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "95 mm"}));
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "0 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["l1"], "distance": "H", "body_name": "S"}));
    run(&mut s, "solid.move", json!({"bodies": ["S"], "axis": [0, 1, 0], "angle": "A"}));
    for (name, plane, command) in [("K", "XZ", "sketch.project"), ("I", "XY", "sketch.include_3d")] {
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, command, json!({"refs": [{"edge": [20, 0, 95], "body": "S"}]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for h in heights {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
    }
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "90 deg"}));
    let h = f64::from(heights.last().copied().unwrap_or(95));
    let st = s.model.state();
    let sketch = |name: &str| &st.sketches.iter().find(|k| k.name == name).unwrap().sketch;

    let k = sketch("K");
    let curves = k.link_curves(&k.links[0].id);
    assert_eq!(curves.len(), 1);
    let points = k.polyline(curves[0]);
    let (a, b) = (*points.first().unwrap(), *points.last().unwrap());
    let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
    assert!(a.dist(Vec2::new(h, 0.0)) < 1e-6 && b.dist(Vec2::new(h, 40.0)) < 1e-6, "H = {h}: {a:?} to {b:?}");

    let i = sketch("I");
    assert_eq!(i.wires.len(), 1);
    let (a, b) = (*i.wires[0].pts.first().unwrap(), *i.wires[0].pts.last().unwrap());
    let (a, b) = if a.z <= b.z { (a, b) } else { (b, a) };
    assert!(a.dist(Vec3::new(h, 0.0, -40.0)) < 1e-6 && b.dist(Vec3::new(h, 0.0, 0.0)) < 1e-6, "H = {h}: {a:?} to {b:?}");
}

#[test]
fn a_linked_sheet_edge_stays_on_it_when_a_move_turns_the_sheet() {
    a_turned_sheet_keeps_its_top_edge_linked(&[]);
}

#[test]
fn a_linked_sheet_edge_stays_on_it_when_the_sheet_changes_size_and_turns() {
    a_turned_sheet_keeps_its_top_edge_linked(&[60]);
}

/// Project to Surface of a fitted spline across a sphere's top: SMLib gives its projection as a
/// fitted curve of many knot spans, whose part across the projection is fit noise, not the zero
/// an exact circle's is. The search for where it turns back (it never does: it stays on the
/// near half) must not refuse it: it lands, as on main, one link and nothing skipped, the whole
/// curve on the sphere's top from x = -15 to 15.
#[test]
fn project_to_surface_lands_a_fitted_spline_across_a_sphere() {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 50}));
    let points = json!([[-15, -4], [-9, 5], [-3, -3], [3, 4], [9, -5], [15, 2]]);
    let wave = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let src = s.doc.features.last().unwrap().id;
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": wave}], "face": [0, 0, 20]}));
    assert_eq!(r["links"].as_array().unwrap().len(), 1, "{r}");
    assert!(r["skipped"].as_array().is_none_or(Vec::is_empty), "{r}");
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    // SMLib makes projected curves to a millionth of the body's size (the sphere's 40 mm box).
    let tol = 4.0 * 40.0 * 1e-6;
    // The wave stays within 16.5 of the axis (its farthest fit point is 15.5 out), so its
    // projection is on the top, at z above 11.3.
    let low = (400.0f64 - 16.5 * 16.5).sqrt();
    let (mut least, mut most) = (f64::MAX, f64::MIN);
    for w in &sk.wires {
        assert!(!w.exact.is_empty(), "{}", w.id);
        for c in &w.exact {
            let eval = solidcraft_kernel::record_curve(&c.curve).unwrap();
            for k in 0..=64 {
                let p = eval.point(c.interval[0] + (c.interval[1] - c.interval[0]) * f64::from(k) / 64.0).unwrap();
                assert!((p.len() - 20.0).abs() < tol && p.z > low - tol, "{}: {p:?}", w.id);
                (least, most) = (least.min(p.x), most.max(p.x));
            }
        }
    }
    assert!((least + 15.0).abs() < tol && (most - 15.0).abs() < tol, "x from {least} to {most}");
}

/// Project to Surface skips a curve only for a miss: the projection's "no curve on the face", or
/// a link that projects to nothing on the near side. Any other refusal of a curve (a lost face, a
/// projection that failed) refuses the command with its reason, not "misses the face".
#[test]
fn project_to_surface_skips_only_a_miss() {
    use crate::EngineError;
    let said = |m: &str| EngineError::BadParams { cmd: "sketch.project_to_surface".into(), msg: m.into() };
    assert!(super::misses_the_face(&said("sketch curve l1: invalid input: curve projection: no curve on the face")));
    assert!(super::misses_the_face(&said("sketch curve l1: the sketch curve l1 projects to nothing on this sketch plane")));
    for other in [
        "sketch curve l1: the face is no longer there",
        "sketch curve l1: the operation failed: curve projection: SMLib could not trace",
        "sketch curve l1: invalid input: curve projection: no face of the body at the point",
    ] {
        assert!(!super::misses_the_face(&said(other)), "{other}");
    }
}

/// Project to Surface from a sketch on a pocket's floor onto a bore below it: the floor is a face
/// of the body the sketch lies on, not the picked face, so the projecting lines go on through it
/// and the material under it to the top of the bore. The lines meet the bore twice; the curve is
/// on its top, where they meet it first. Before, the floor counted as in front of the bore and
/// the command refused, the projection giving nothing.
#[test]
fn project_to_surface_from_a_pocket_floor_reaches_the_face_beyond_it() {
    let mut s = Session::default();
    // A 40 mm block on z 0..40, a 10 × 10 pocket down to a floor at z = 30, and a bore of
    // radius 8 along X with its axis at y = 0, z = 15: its top at z = 23, 7 mm under the floor.
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 40, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [-5, -5, 30], "length": 10, "width": 10, "height": 10, "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 15], "axis": "X", "radius": 8, "height": 40, "operation": "cut"}));
    let src = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": "c"}], "face": [0, 0, 23]}));
    assert_eq!(r["links"][0]["wires"].as_array().unwrap().len(), 1, "{r}");
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.wires.len(), 1, "{r}");
    // SMLib makes projected curves to a millionth of the body's size; a few times that.
    let tol = 4.0 * 70.0 * 1e-6;
    // On the bore's top: 8 mm from its axis, z = 15 + √(64 − y²) ≥ 15 + √60 with |y| ≤ 2, and
    // within the circle's x.
    for p in &sk.wires[0].pts {
        assert!((p.y.det_hypot(p.z - 15.0) - 8.0).abs() < tol && p.z >= 15.0 + 60f64.sqrt() - tol && p.x.abs() <= 2.0 + tol, "{p:?}");
    }
}

/// `project-to-surface-inside-body-0.65.0.sc` was saved by the SolidCraft 0.65.0 release CLI:
/// a radius-20 cylinder (Drum), a circle of radius 3 drawn on the XZ plane inside it, projected
/// onto the wall picked at (0, 20, 20), and a 2 mm pipe (Rib) along the projected curve. 0.65.0
/// put the curve on the far wall, so the Rib lies at y -21 to -18.77. Opened now, the rebuild says
/// the Rib came out differently and keeps it as saved; Undo shows it rebuilt on the picked wall,
/// y 18.77 to 21.
#[test]
fn a_projection_from_inside_the_body_saved_by_0_65_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/project-to-surface-inside-body-0.65.0.sc");
    // Opened in a window: the rebuild runs beside it and is taken by `settle_recheck`.
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    // The Rib's extent along Y.
    let rib_y = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Rib"]}));
        let b = &m["bodies"][0]["bbox"];
        [b["min"][1].as_f64().unwrap_or(f64::NAN), b["max"][1].as_f64().unwrap_or(f64::NAN)]
    };
    let far = |y: [f64; 2]| y[0] < -20.9 && y[1] < -18.7;
    let saved = rib_y(&mut opened);
    assert!(far(saved), "shown as 0.65.0 saved it at first: {saved:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Rib came out differently"), "{said}");
    let kept = rib_y(&mut opened);
    assert!(far(kept), "kept as saved: {kept:?}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = rib_y(&mut opened);
    assert!(rebuilt[0] > 18.7 && rebuilt[1] > 20.9, "on the picked wall: {rebuilt:?}");
}

#[test]
fn sweeps_and_pipes_follow_3d_sketch_curves() {
    // A line projected onto a sphere: a 3D arc on its top.
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 50}));
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[-12, 0], [12, 0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let src = s.doc.features.last().unwrap().id;
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": src, "curve": l}], "face": [0, 0, 20]}));
    let wid = r["links"][0]["wires"][0].as_str().unwrap().to_string();
    let path_sketch = s.active_sketch.unwrap();
    let pts = {
        let st = s.model.state();
        let sk = &st.sketch(path_sketch).unwrap().sketch;
        sk.wires[sk.wire_index(&wid).unwrap()].pts.clone()
    };
    run(&mut s, "sketch.finish", json!({}));
    let len: f64 = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    // A pipe along it: volume ≈ π r² × length.
    let before = s.model.state().bodies.len();
    run(&mut s, "solid.pipe", json!({"path_sketch": path_sketch, "path": [wid.clone()], "diameter": "2 mm", "operation": "new"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 1);
    let v = st.bodies.last().unwrap().mesh().measure().volume;
    let want = std::f64::consts::PI * len;
    assert!((v - want).abs() < 0.05 * want, "{v} vs {want}");
    drop(st);
    // A sweep of a square profile drawn square to the curve at its start.
    let (a, b) = (pts[0], pts[1]);
    let t = (b - a).normalized().unwrap();
    let x = t.cross(cad_values::Vec3::Z).normalized().unwrap();
    let y = t.cross(x);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [a.x, a.y, a.z], "x_dir": [x.x, x.y, x.z], "y_dir": [y.x, y.y, y.z]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1, -1], "p1": [1, 1]}));
    let prof = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": prof, "path_sketch": path_sketch, "path": [wid], "operation": "new"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 2);
    let v = st.bodies.last().unwrap().mesh().measure().volume;
    assert!((v - 4.0 * len).abs() < 0.05 * 4.0 * len, "{v} vs {}", 4.0 * len);
}

/// #47: references to other bodies: an edge, a face's loops and a silhouette of a second body
/// project into a sketch on the first; they follow an edit of that body (a parameter), and when
/// it goes away the sketch fails, naming the edge it included as lost, not crashed on.
#[test]
fn project_and_include_from_other_bodies() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 5}));
    run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": "w", "width": 10, "height": 20, "operation": "new"}));
    run(&mut s, "solid.cylinder", json!({"base": [80, 5, 0], "radius": 4, "height": 10, "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 5]}, "project_edges": false}));
    // An edge on the second box's top, its top face's loop, the cylinder's silhouette.
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [55, 0, 20]}]}));
    run(&mut s, "sketch.project", json!({"refs": [{"face": [55, 5, 20]}]}));
    run(&mut s, "sketch.include_3d", json!({"refs": [{"edge": [80, 1, 10]}]}));
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Body3"}]}));
    let si = inspect(&mut s);
    let lc = linked_curves(&si);
    // (Geometry already there is not drawn twice: the edge lies on the face's loop, the included
    // circle on the silhouette.)
    assert!(lc.len() >= 6, "{}", lc.len());
    // The projected edge of the second box runs from x 50 to 60 at y 0.
    let xs = |si: &Value| -> Vec<f64> {
        linked_curves(si).iter().flat_map(|c| [c["start_at"][0].as_f64().unwrap_or(0.0), c["end_at"][0].as_f64().unwrap_or(0.0)]).collect()
    };
    assert!(xs(&si).iter().any(|x| (x - 60.0).abs() < 1e-6), "{:?}", xs(&si));
    run(&mut s, "sketch.finish", json!({}));
    // Widen the second box: the projection follows (its far edge is at 70).
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    let id = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    let si = run(&mut s, "sketch.inspect", json!({"sketch": id}));
    assert!(xs(&si).iter().any(|x| (x - 70.0).abs() < 1e-6), "{:?}", xs(&si));
    // Remove the cylinder: the edge included from it is gone, and the sketch says it is lost.
    let cyl = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Cylinder { .. })).unwrap().id;
    run(&mut s, "timeline.delete", json!({"feature": cyl}));
    let t = run(&mut s, "document.inspect", json!({}));
    let row = t["timeline"].as_array().unwrap().iter().find(|r| r["id"] == json!(id)).cloned().unwrap();
    let error = row["error"].as_str().unwrap_or_default();
    let read = solidcraft_doc::lost_projection_parts(error).map(|t| (t.feature.to_string(), t.count, t.listed.to_string()));
    let (feature, count, listed) = read.unwrap_or_else(|| panic!("{row}"));
    assert_eq!((json!(feature), count), (row["name"].clone(), 1), "{row}");
    // Its circle lies on the silhouette's, so it has no curve of its own to name.
    assert_eq!(listed, "included edge of Body3", "the cylinder's included edge");
    assert!(!error.contains(&format!("F{cyl}:")), "{row}");
}

/// A cylinder's wall and the torus of a rounded rim are drawn as one face but stored in halves
/// joined by hidden seams; projecting one projects the whole face, not an open half.
#[test]
fn faces_split_by_hidden_seams_project_whole() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10}));
    run(&mut s, "sketch.create", json!({"plane":"XZ"}));
    run(&mut s, "sketch.project", json!({"refs":[{"face":[20,0,5]}]}));
    let wall = run(&mut s, "sketch.inspect", json!({}));
    let heights: Vec<f64> =
        wall["curves"].as_array().unwrap().iter().flat_map(|c| [c["start_at"][1].as_f64().unwrap(), c["end_at"][1].as_f64().unwrap()]).collect();
    assert!(heights.iter().any(|y| y.abs() < 1e-6) && heights.iter().any(|y| (y.abs() - 10.).abs() < 1e-6), "{wall}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.fillet", json!({"edges":[[20,0,10]],"radius":3}));
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    let t = 0.5f64.sqrt() * 3.;
    run(&mut s, "sketch.project", json!({"refs":[{"face":[17. + t, 0, 7. + t]}]}));
    let round = run(&mut s, "sketch.inspect", json!({}));
    let mut radii: Vec<f64> = round["curves"].as_array().unwrap().iter().map(|c| c["radius"].as_f64().unwrap()).collect();
    radii.sort_by(f64::total_cmp);
    // Its two rims, each one closed circular edge: one circle each.
    assert_eq!(radii.len(), 2, "{round}");
    assert!((radii[0] - 17.).abs() < 1e-6 && (radii[1] - 20.).abs() < 1e-6, "{round}");
}

/// #635: a rectangle whose corner is made coincident with a projected edge of the solid under
/// the sketch, so that its bottom side lies on that edge, is still one closed profile (the
/// projected line stays, and names the shared edge as it was there first), and it extrudes to
/// its own volume, also when the design is opened again.
#[test]
fn a_rectangle_put_onto_a_projected_edge_stays_a_closed_profile() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    let block = s.model.state().bodies[0].name.clone();
    let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    // The solid's bottom edge along X, from (0, 0) to (40, 0).
    let r = run(&mut s, "sketch.project", json!({"refs": [{"edge": [20, 0, 0]}]}));
    let projected = r["links"][0]["curves"][0].as_str().unwrap().to_string();
    // A 20 x 15 rectangle clear of it is a closed profile of its own.
    let sides = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 10], "p1": [25, 25]}))["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities": [sides[0]], "value": 20}));
    run(&mut s, "sketch.dimension", json!({"entities": [sides[1]], "value": 15}));
    let mut own = sides.clone();
    own.sort();
    let profile_curves = |si: &Value| -> Vec<Vec<String>> {
        si["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let mut c = ids(&p["curves"]);
                c.sort();
                c
            })
            .collect()
    };
    assert_eq!(profile_curves(&inspect(&mut s)), vec![own.clone()]);
    // Its bottom-left corner onto the projected line: the bottom side lies on it.
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", sides[0]), "b": projected}));
    let si = inspect(&mut s);
    assert_eq!(si["status"], "solved", "{si}");
    let curve = |id: &str| si["curves"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    let bottom = curve(&sides[0]);
    for end in ["start_at", "end_at"] {
        assert!(bottom[end][1].as_f64().unwrap().abs() < 1e-9, "{bottom}");
    }
    assert!(curve(&projected).get("link").is_some(), "the projected line stays");
    let mut on_line = vec![projected.clone(), sides[1].clone(), sides[2].clone(), sides[3].clone()];
    on_line.sort();
    assert_eq!(profile_curves(&si), vec![on_line], "{si}");
    assert!((si["profiles"][0]["area_mm2"].as_f64().unwrap() - 300.0).abs() < 1e-6, "{si}");
    // Picked by a point inside, it extrudes to a 20 x 15 x 10 block of its own.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": id, "profiles": [{"point": [15, 7.5]}], "distance": 10, "operation": "new", "body_name": "Pad"}));
    let volume = |s: &Session, name: &str| {
        s.model.state().body(name).unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume
    };
    assert!((volume(&s, "Pad") - 3000.0).abs() < 1e-6, "{}", volume(&s, "Pad"));
    assert!((volume(&s, &block) - 24000.0).abs() < 1e-6, "{}", volume(&s, &block));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&reopened, "Pad") - 3000.0).abs() < 1e-6, "{}", volume(&reopened, "Pad"));
}

/// A face with letters cut into it, extruded as a cut: its edges come into the face's sketch
/// as the letters' exact curves (a font's quadratics and cubics), not fitted to the mesh, so the
/// tool's walls lie on the letters' walls and the cut takes what the same region picked in the
/// sketch takes (#1360). Fitted to the mesh (684 lines, 31 arcs and 18 splines here), they lay
/// a few hundredths off the letters' walls, and the boolean found no result.
#[test]
fn a_face_engraved_with_text_projects_its_letters_exactly_and_extrudes() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let engraved = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[105,26]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":40}));
        run(&mut s, "sketch.create", json!({"plane":{"face":[50,13,40]}}));
        run(&mut s, "sketch.text", json!({"text":"textvraiment tres long","at":[3,9],"height":6.5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":-1,"operation":"cut"}));
        s
    };
    // The face round the letters, drawn in a sketch in its plane.
    let mut drawn = engraved();
    let before = volume(&mut drawn);
    run(&mut drawn, "sketch.create", json!({"plane":"XY","offset":40}));
    run(&mut drawn, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[105,26]}));
    run(&mut drawn, "sketch.text", json!({"text":"textvraiment tres long","at":[3,9],"height":6.5}));
    run(&mut drawn, "sketch.finish", json!({}));
    run(&mut drawn, "solid.extrude", json!({"distance":-3.5,"operation":"cut","profiles":[{"point":[1,1]}]}));
    let taken = before - volume(&mut drawn);
    assert!(taken > 0.0, "{taken}");
    // The engraved face itself, extruded as a cut.
    let mut s = engraved();
    let id = run(&mut s, "solid.extrude", json!({"distance":-3.5,"operation":"cut","face":[1,1,40]}))["feature"].as_u64().unwrap();
    let r = s.model.result(id).unwrap();
    assert!(r.error.is_none(), "{r:?}");
    let face = before - volume(&mut s);
    assert!((face - taken).abs() < 1e-6 * before, "{face} {taken}");
    // Its sketch got the letters as their exact pieces: the outline's quadratic Béziers, which are
    // parabolic arcs, come in as conics (or as control-point splines).
    let st = s.model.state();
    let sketch = &st.sketches.last().unwrap().sketch;
    let pieces = sketch
        .curves
        .iter()
        .filter(|c| {
            c.link.is_some()
                && matches!(c.kind, solidcraft_sketch::CurveKind::Spline { control: true, .. } | solidcraft_sketch::CurveKind::Conic { .. })
        })
        .count();
    assert!(pieces > 100, "{pieces}");
}

/// A design saved before free-form edges came in exactly, by the build before it: an "S" cut
/// 1 mm into a 30 × 20 × 10 block, then a sketch on that face (its edges projected, the letter's
/// fitted to the mesh as 72 lines, 9 arcs and 2 splines) with a circle cut 3 mm. On reopening, the
/// face's link is laid out again with the letter's exact pieces, and the part builds the same.
#[test]
fn a_face_sketch_saved_with_fitted_letters_reopens_and_builds_the_same() {
    let text = include_str!("../../../../tests/projection/before-1508/engraved_face_sketched.json");
    let mut s = Session::new(solidcraft_doc::Document::from_json(text).unwrap());
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for name in ["Extrude2", "Sketch3", "Extrude3"] {
        let id = s.doc.find_feature(name).unwrap().id;
        let r = s.model.result(id).unwrap();
        assert!(r.error.is_none(), "{name}: {:?}", r.error);
    }
    // The 30 x 20 x 10 block less the "S" 1 deep (its profile's exact area, Sketch2's smaller
    // region) and the r 2 circle 3 deep, clear of the letter: 5916.010767. (The build that saved
    // it measured 5916.018831, 8e-3 off; SMLib's integral is within 1e-8 of the closed form.)
    let letter = s.model.state().sketches.iter().find(|k| k.name == "Sketch2").unwrap().profiles.iter().map(|p| p.area).fold(f64::INFINITY, f64::min);
    let want = 6000.0 - letter - 3.0 * std::f64::consts::PI * 4.0;
    assert!((volume - want).abs() < 1e-8 * 6000.0, "{volume} vs {want}");
    // The letter's exact pieces in the face's link: its quadratic Béziers, as conics (or splines).
    let st = s.model.state();
    let sketch = &st.sketches.last().unwrap().sketch;
    let pieces = sketch
        .curves
        .iter()
        .filter(|c| {
            c.link.is_some()
                && matches!(c.kind, solidcraft_sketch::CurveKind::Spline { control: true, .. } | solidcraft_sketch::CurveKind::Conic { .. })
        })
        .count();
    assert!(pieces > 0, "{pieces}");
}

#[test]
fn a_face_seen_edge_on_projects_as_its_silhouette_and_follows_edits() {
    let mut s = Session::default();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30}));
    // The +x wall of the 40 x 30 x 20 box, seen from above: one line from (40, 0) to (40, 30).
    let r = run(&mut s, "sketch.project", json!({"refs": [{"face": [40, 15, 10]}]}));
    let link = r["links"][0]["link"].as_str().unwrap().to_string();
    assert_eq!(ids(&r["links"][0]["curves"]).len(), 1, "{r}");
    let si = inspect(&mut s);
    let c = linked_curves(&si).into_iter().find(|c| c["link"] == link.as_str()).unwrap();
    let xs: Vec<f64> = [&c["start_at"][0], &c["end_at"][0]].iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(xs.iter().all(|x| (x - 40.0).abs() < 1e-6), "{c}");
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.features.last().unwrap().id;
    let lost = |s: &Session| s.model.state().sketch(sketch).unwrap().sketch.link(&link).unwrap().lost;
    assert!(!lost(&s), "the silhouette is current after the sketch is evaluated");
    assert!(
        s.model.results.iter().all(|r| r.warning.is_none()),
        "{:?}",
        s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>()
    );
    // The wall follows the width.
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    assert!(!lost(&s), "{:?}", s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>());
    let st = s.model.state();
    let sk = &st.sketch(sketch).unwrap().sketch;
    let ci = sk.link_curves(&link)[0];
    let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[ci].kind else { panic!("not a line") };
    assert!((sk.point(a).unwrap().x - 50.0).abs() < 1e-6 && (sk.point(b).unwrap().x - 50.0).abs() < 1e-6);
}

/// A sketch put on a face already shows the face's border. Projecting that face, or one of the
/// border's edges, again laid a second copy over it (extra points and lines on a rounded
/// corner); those are skipped now, and a pick of nothing new is refused, so it adds no step.
#[test]
fn projecting_what_the_face_sketch_already_shows_adds_no_second_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10}));
    run(&mut s, "solid.fillet", json!({"edges":[[0,0,5],[40,0,5],[40,30,5],[0,30,5]],"radius":5}));
    let created = run(&mut s, "sketch.create", json!({"plane":{"face":[20,15,10]}}));
    let border_link = created["projected"].as_str().unwrap().to_string();
    let shown = |s: &mut Session| {
        let si = inspect(s);
        (si["curves"].as_array().unwrap().len(), si["points"].as_array().unwrap().len())
    };
    let border = shown(&mut s);
    assert_eq!(border.0, 8, "four sides and four rounded corners");
    let corner = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    // These references name no body, so the refusal names the kind alone: it must not say
    // "face of " with nothing after the "of" (#4929). It names the projected reference the new
    // sketch made of its face, which already holds the outline, so the user finds it there and
    // sees no fault (#34593).
    let cases = [(json!([{"face":[20,15,10]}]), "face"), (json!([{"edge":[20,0,10]}]), "edge"), (json!([{"edge":[corner,corner,10]}]), "edge")];
    for (refs, what) in cases {
        let e = s.execute("sketch.project", &json!({"refs": refs})).unwrap_err().to_string();
        assert!(e.contains("already projected"), "{refs}: {e}");
        let shown_as = format!("already projected into this sketch: {what} (in this sketch as projected reference {border_link} from face");
        assert!(e.contains(&shown_as), "{refs}: {e}");
        assert!(e.ends_with(')') && !e.contains("of (") && !e.contains("of )"), "{refs}: {e}");
        assert_eq!(shown(&mut s), border, "{refs}");
    }
    // Something new still projects, and alongside it a reference already shown is skipped.
    let r = run(&mut s, "sketch.project", json!({"refs":[{"edge":[20,0,10]},{"axis":"X"}]}));
    assert_eq!(r["links"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["already_projected"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(shown(&mut s).0, border.0 + 1);
}

#[test]
fn intersecting_a_semicircle_keeps_both_endpoints_fixed_and_linked() {
    for through_y in [-10., 10.] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Source"}));
        let arc = run(&mut s, "sketch.arc.three_point", json!({"start":[-10,0],"end":[10,0],"through":[0,through_y]}));
        let curve = ids(&arc["curves"])[0].clone();
        run(&mut s, "sketch.finish", json!({}));
        let section = run(&mut s, "sketch.create", json!({"plane":"XZ"}))["sketch"].as_u64().unwrap();
        let result = run(&mut s, "sketch.intersect", json!({"refs":[{"sketch":"Source","curve":curve}]}));
        assert_eq!(result["created"]["points"].as_array().unwrap().len(), 2, "through {through_y}: {result}");
        let si = inspect(&mut s);
        let points: Vec<_> = si["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).collect();
        assert_eq!(points.len(), 2, "{si}");
        assert!(points.iter().all(|p| p["fixed"] == true && p["link"] == "j1"), "{si}");
        assert_eq!(si["dof"], 0, "{si}");
        for x in [-10., 10.] {
            assert!(points.iter().any(|p| (p["at"][0].as_f64().unwrap() - x).abs() < 1e-9 && p["at"][1].as_f64().unwrap().abs() < 1e-9), "{si}");
        }
        run(&mut s, "sketch.finish", json!({}));
        let verify = |session: &Session| {
            let state = session.model.state();
            let sketch = &state.sketch(section).unwrap().sketch;
            assert_eq!(sketch.links.len(), 1);
            assert!(!sketch.links[0].lost);
            let points: Vec<_> = sketch.points.iter().filter(|p| p.link.as_deref() == Some("j1")).collect();
            assert_eq!(points.len(), 2);
            assert!(points.iter().all(|p| p.fixed));
        };
        verify(&s);
        verify(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    }
}

#[test]
fn intersecting_a_spline_uses_the_curve_instead_of_its_chords() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    // This cubic has x = 9t and y = 27t³, so it crosses y = 1 at x = 3.
    let spline = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [3, 0], [6, 0], [9, 27]]}));
    let curve = ids(&spline["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 1, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.intersect", json!({"refs": [{"sketch": "Source", "curve": curve}]}));

    let info = inspect(&mut s);
    let points: Vec<_> = info["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).collect();
    assert_eq!(points.len(), 1, "{info}");
    assert!((points[0]["at"][0].as_f64().unwrap() - 3.0).abs() < 1e-6, "{info}");
}

/// Intersecting what was intersected before laid another point on the first each time (one spot
/// held 11 points): the same curve or edge again is refused, as Project refuses what the sketch
/// already shows, and something new alongside it still goes in.
#[test]
fn intersecting_the_same_curve_or_edge_again_adds_no_second_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Post"}));
    let rectangle = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,-10],"p1":[40,-5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"YZ","offset":20}));
    let points = |s: &mut Session| inspect(s)["points"].as_array().unwrap().len();
    for refs in [json!([{"sketch":rectangle,"curve":"l1"}]), json!([{"edge":[20,0,20],"body":"Post"}])] {
        run(&mut s, "sketch.intersect", json!({"refs": refs}));
        let once = points(&mut s);
        let e = s.execute("sketch.intersect", &json!({"refs": refs})).unwrap_err().to_string();
        assert!(e.contains("already intersected into this sketch"), "{refs}: {e}");
        assert_eq!(points(&mut s), once, "{refs}");
    }
    let r = run(&mut s, "sketch.intersect", json!({"refs":[{"sketch":rectangle,"curve":"l1"},{"edge":[20,30,20],"body":"Post"}]}));
    assert_eq!(r["links"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["already_projected"].as_array().unwrap().len(), 1, "{r}");
}

/// A sketch on a face shows the face's border. An edge of another body that crosses the sketch
/// plane at one of the face's corners lands on the end of a border line, which is not a point an
/// earlier Intersect left: the cut goes in once, and only a second cut of the same edge is refused.
#[test]
fn intersecting_an_edge_at_a_face_corner_adds_its_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":20,"corner":[40,30,0],"body_name":"Post","operation":"new"}));
    run(&mut s, "sketch.create", json!({"plane":{"face":[20,15,10]}}));
    let points = |s: &mut Session| inspect(s)["points"].as_array().unwrap().len();
    let border = points(&mut s);
    let refs = json!([{"edge":[40,30,15],"body":"Post"}]);
    let r = s.execute("sketch.intersect", &json!({"refs": refs})).map_err(|e| e.to_string());
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(points(&mut s), border + 1);
    let e = s.execute("sketch.intersect", &json!({"refs": refs})).unwrap_err().to_string();
    assert!(e.contains("already intersected into this sketch"), "{e}");
    assert_eq!(points(&mut s), border + 1);
}

/// Two bodies have edges that cross the sketch plane at the same spot. Intersecting the second
/// body's edge after the first's was refused as already intersected, as if a linked point were the
/// same reference wherever it came from: the second edge goes in with its own link and follows its
/// body, and the same edge of the same body again is still refused.
#[test]
fn intersecting_another_bodys_edge_at_the_same_spot_links_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"right_x","expression":"10 mm"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":20,"body_name":"Left"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":20,"corner":["right_x",0,0],"body_name":"Right","operation":"new"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}))["sketch"].as_u64().unwrap();
    let left = json!([{"edge":[10,0,15],"body":"Left"}]);
    let right = json!([{"edge":[10,0,15],"body":"Right"}]);
    run(&mut s, "sketch.intersect", json!({"refs": left}));
    let r = s.execute("sketch.intersect", &json!({"refs": right})).map_err(|e| e.to_string());
    assert!(r.is_ok(), "{r:?}");
    let points = |s: &mut Session| inspect(s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).cloned().collect::<Vec<_>>();
    assert_eq!(points(&mut s).len(), 2);
    for refs in [left, right] {
        let e = s.execute("sketch.intersect", &json!({"refs": refs})).unwrap_err().to_string();
        assert!(e.contains("already intersected into this sketch"), "{refs}: {e}");
    }
    assert_eq!(points(&mut s).len(), 2);
    run(&mut s, "sketch.finish", json!({}));
    // Right moves 5 mm along X: its point follows, Left's stays.
    run(&mut s, "parameters.change", json!({"name":"right_x","expression":"15 mm"}));
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let mut xs: Vec<f64> = points(&mut s).iter().map(|p| p["at"][0].as_f64().unwrap()).collect();
    xs.sort_by(f64::total_cmp);
    assert!((xs[0] - 10.0).abs() < 1e-6 && (xs[1] - 15.0).abs() < 1e-6, "{xs:?}");
}

/// The same for two placements of one part side by side: both copies' bodies have one name, so
/// the placement tells their edges' points apart, and the same edge of the same copy again is
/// refused. The touching faces' lines lie on one another, and a line already in the sketch counts
/// wherever it came from: the second is refused.
#[test]
fn intersecting_two_placements_links_each_edge_and_refuses_the_touching_face() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[20,0,0]}));
    let first = s.doc.occurrences[0].id;
    let copy = s.doc.occurrences.iter().map(|o| o.id).find(|id| *id != first).unwrap();
    let pick = |path: u64, key: &str, at: [f64; 3]| json!({"refs":[{"body":"Block","path":[path],key:at}],"strict_occurrence_references":true});
    // The edges at (20, 0) cross the plane at one spot: a point each, and the same edge again is
    // refused.
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}));
    let points = |s: &mut Session| inspect(s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    for path in [first, copy] {
        let r = s.execute("sketch.intersect", &pick(path, "edge", [20.0, 0.0, 5.0])).map_err(|e| e.to_string());
        assert!(r.is_ok(), "copy {path}: {r:?}");
    }
    assert_eq!(points(&mut s), 2);
    for path in [first, copy] {
        let e = s.execute("sketch.intersect", &pick(path, "edge", [20.0, 0.0, 5.0])).unwrap_err().to_string();
        assert!(e.contains("already intersected into this sketch"), "copy {path}: {e}");
    }
    assert_eq!(points(&mut s), 2);
    run(&mut s, "sketch.finish", json!({}));
    // The faces at x = 20 touch on the sketch plane: their lines lie on one another, and a line
    // already in the sketch counts wherever it came from.
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}));
    run(&mut s, "sketch.intersect", pick(first, "face", [20.0, 10.0, 5.0]));
    let e = s.execute("sketch.intersect", &pick(copy, "face", [20.0, 10.0, 5.0])).unwrap_err().to_string();
    assert!(e.contains("already intersected into this sketch"), "{e}");
    let si = inspect(&mut s);
    assert_eq!(linked_curves(&si).len(), 1, "{si}");
}

/// Two placements of one part, side by side with a gap.
fn part_placed_twice() -> (Session, u64, u64) {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[40,0,0]}));
    let first = s.doc.occurrences[0].id;
    let copy = s.doc.occurrences.iter().map(|o| o.id).find(|id| *id != first).unwrap();
    (s, first, copy)
}

/// A sketch line of a part placed twice, both copies crossing the sketch plane at one spot: read
/// through each placement, each gives its own point.
#[test]
fn intersecting_a_sketch_line_through_each_placement_gives_two_points() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    let source = run(&mut s, "sketch.create", json!({"plane":"XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points":[[20,-20],[20,20]],"ids":["post"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[0,0,10]}));
    let first = s.doc.occurrences[0].id;
    let copy = s.doc.occurrences.iter().map(|o| o.id).find(|id| *id != first).unwrap();
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}));
    for path in [first, copy] {
        let r = s
            .execute("sketch.intersect", &json!({"refs":[{"sketch":source,"curve":"post","path":[path]}],"strict_occurrence_references":true}))
            .map_err(|e| e.to_string());
        assert!(r.is_ok(), "copy {path}: {r:?}");
    }
    let points = inspect(&mut s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    assert_eq!(points, 2);
}

/// An edge linked while its part was placed once names no placement. Copied so the copy's edge
/// sits on the same spot, the copy's edge picked through its placement is another reference: it
/// gets its own point.
#[test]
fn intersecting_a_copys_edge_where_the_part_was_linked_before_it_was_copied() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Block","edge":[20,0,5]}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[20,0,0]}));
    let first = s.doc.occurrences[0].id;
    let copy = s.doc.occurrences.iter().map(|o| o.id).find(|id| *id != first).unwrap();
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let r = s
        .execute("sketch.intersect", &json!({"refs":[{"body":"Block","path":[copy],"edge":[20,0,5]}],"strict_occurrence_references":true}))
        .map_err(|e| e.to_string());
    assert!(r.is_ok(), "{r:?}");
    let points = inspect(&mut s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    assert_eq!(points, 2);
}

/// A root body's edge intersected first, then a sketch line of a part placed twice, read through
/// one placement, crossing the plane at the same spot: another reference, its own point.
#[test]
fn intersecting_a_placed_sketch_line_where_a_root_edge_was_intersected() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    let source = run(&mut s, "sketch.create", json!({"plane":"XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points":[[20,-20],[20,20]],"ids":["post"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[0,0,10]}));
    let first = s.doc.occurrences[0].id;
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":20,"corner":[10,-10,0],"body_name":"Post","operation":"new"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}));
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Post","edge":[20,0,5]}]}));
    let r = s
        .execute("sketch.intersect", &json!({"refs":[{"sketch":source,"curve":"post","path":[first]}],"strict_occurrence_references":true}))
        .map_err(|e| e.to_string());
    assert!(r.is_ok(), "{r:?}");
    let points = inspect(&mut s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    assert_eq!(points, 2);
}

/// Two sketch lines of a part placed twice, crossing the sketch plane at one spot, both read
/// through the same placement: a sketch curve names no body, so on a pick through a placement it
/// is another reference than any linked point, and each line gives its own point.
#[test]
fn intersecting_two_sketch_lines_through_one_placement_gives_two_points() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    let source = run(&mut s, "sketch.create", json!({"plane":"XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points":[[20,-20],[20,20]],"ids":["post"]}));
    run(&mut s, "sketch.line", json!({"points":[[10,-10],[30,10]],"ids":["brace"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[50,0,0]}));
    let first = s.doc.occurrences[0].id;
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    for curve in ["post", "brace"] {
        let r = s
            .execute("sketch.intersect", &json!({"refs":[{"sketch":source,"curve":curve,"path":[first]}],"strict_occurrence_references":true}))
            .map_err(|e| e.to_string());
        assert!(r.is_ok(), "{curve}: {r:?}");
    }
    let points = inspect(&mut s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    assert_eq!(points, 2);
}

/// The same sketch line of a part placed twice, picked twice through one placement: the same
/// reference, so the second is refused and no second point goes in.
#[test]
fn intersecting_a_sketch_line_twice_through_one_placement_is_refused() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    let source = run(&mut s, "sketch.create", json!({"plane":"XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points":[[20,-20],[20,20]],"ids":["post"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[50,0,0]}));
    let first = s.doc.occurrences[0].id;
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    let refs = json!({"refs":[{"sketch":source,"curve":"post","path":[first]}],"strict_occurrence_references":true});
    run(&mut s, "sketch.intersect", refs.clone());
    let points = |s: &mut Session| inspect(s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    assert_eq!(points(&mut s), 1);
    let e = s.execute("sketch.intersect", &refs).map_err(|e| e.to_string());
    assert!(e.as_ref().is_err_and(|e| e.contains("already intersected into this sketch")), "{e:?}");
    assert_eq!(points(&mut s), 1);
}

/// Two edges of one body of a part placed twice meet at a corner on the sketch plane, which holds
/// no other edge of the corner. Read through one placement, each edge is a reference of its own and
/// gives its own point.
#[test]
fn intersecting_two_edges_meeting_at_a_corner_through_one_placement_gives_two_points() {
    let (mut s, first, _) = part_placed_twice();
    // Through the corner (20, 0, 10), square to (1, 1, 1): it meets the corner's three edges only
    // there.
    run(&mut s, "sketch.create", json!({"plane":{"origin":[20,0,10],"x_dir":[1,-1,0],"y_dir":[1,1,-2]}}));
    for at in [[20.0, 0.0, 5.0], [10.0, 0.0, 10.0]] {
        let r = s
            .execute("sketch.intersect", &json!({"refs":[{"body":"Block","path":[first],"edge":at}],"strict_occurrence_references":true}))
            .map_err(|e| e.to_string());
        assert!(r.is_ok(), "{at:?}: {r:?}");
    }
    let points = inspect(&mut s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    assert_eq!(points, 2);
}

/// The border of the face a sketch sits on names no placement, and still counts for a pick of the
/// same copy's body through its placement: Intersect of that body there is refused, with no lines
/// over the border.
#[test]
fn intersecting_the_copy_a_sketch_sits_on_is_refused() {
    let (mut s, _, copy) = part_placed_twice();
    run(&mut s, "sketch.create", json!({"plane":{"face":[50,10,10]}}));
    let border = linked_curves(&inspect(&mut s)).len();
    assert_eq!(border, 4);
    let e = s.execute("sketch.intersect", &json!({"refs":[{"body":"Block","path":[copy]}],"strict_occurrence_references":true}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("already intersected into this sketch")), "{e:?}");
    assert_eq!(linked_curves(&inspect(&mut s)).len(), border);
}

/// An edge linked through its placement, then picked again without one after the part's other
/// placement is deleted: the same edge, so no second point.
#[test]
fn intersecting_an_edge_again_after_its_part_is_placed_once_is_refused() {
    let (mut s, first, copy) = part_placed_twice();
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Block","path":[first],"edge":[20,0,5]}],"strict_occurrence_references":true}));
    let points = |s: &mut Session| inspect(s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    assert_eq!(points(&mut s), 1);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "selection.delete", json!({"occurrences":[copy]}));
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let e = s.execute("sketch.intersect", &json!({"refs":[{"body":"Block","edge":[20,0,5]}]}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("already intersected into this sketch")), "{e:?}");
    assert_eq!(points(&mut s), 1);
}

/// A reference with no body, picked with no placement, counts what is at that spot: an origin
/// plane intersected under two of its names gives one line (the line rule), and the Z axis cut
/// where the origin was projected gives no second point (the point rule for a source with no
/// body).
#[test]
fn intersecting_an_origin_plane_under_another_name_is_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}));
    run(&mut s, "sketch.intersect", json!({"refs":[{"plane":"XZ"}]}));
    let lines = linked_curves(&inspect(&mut s)).len();
    assert_eq!(lines, 1);
    let e = s.execute("sketch.intersect", &json!({"refs":[{"plane":"front"}]})).map_err(|e| e.to_string());
    assert!(e.as_ref().is_err_and(|e| e.contains("already intersected into this sketch")), "{e:?}");
    assert_eq!(linked_curves(&inspect(&mut s)).len(), lines);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":5}));
    run(&mut s, "sketch.project", json!({"refs":[{"origin":true}]}));
    let points = |s: &mut Session| inspect(s)["points"].as_array().unwrap().iter().filter(|p| !p["link"].is_null()).count();
    assert_eq!(points(&mut s), 1);
    let e = s.execute("sketch.intersect", &json!({"refs":[{"axis":"Z"}]})).map_err(|e| e.to_string());
    assert!(e.as_ref().is_err_and(|e| e.contains("already intersected into this sketch")), "{e:?}");
    assert_eq!(points(&mut s), 1);
}

/// A body stacked flush on the face a sketch sits on: its section at the sketch plane lies on the
/// face's border, which the sketch shows from the face. A line already in the sketch counts
/// wherever it came from, so the call is refused and the profiles stay as they
/// were.
#[test]
fn intersecting_a_body_stacked_on_the_sketchs_face_keeps_its_profiles() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"corner":[0,0,10],"body_name":"Block","operation":"new"}));
    let state = s.model.state();
    let faces = state.body("Plate").unwrap().body.faces(0.01).unwrap();
    let top = faces.into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap().index;
    run(&mut s, "sketch.create", json!({"plane":{"face":[20,15,10],"body":"Plate","index":top}}));
    let before = inspect(&mut s);
    assert_eq!(linked_curves(&before).len(), 4, "{before}");
    let e = s.execute("sketch.intersect", &json!({"refs":[{"body":"Block"}]})).map_err(|e| e.to_string());
    assert!(e.as_ref().is_err_and(|e| e.contains("already intersected into this sketch")), "{e:?}");
    let after = inspect(&mut s);
    assert_eq!(linked_curves(&after).len(), 4, "{after}");
    assert_eq!(after["profiles"], before["profiles"]);
}

/// The curves sketch Intersect makes, on `plane`, of the first body `steps` build: each line's ends,
/// each circle's centre and radius.
fn intersect_curves(steps: &[(&str, Value)], plane: Value) -> std::result::Result<Vec<Value>, String> {
    let mut s = Session::default();
    for (cmd, p) in steps {
        run(&mut s, cmd, p.clone());
    }
    run(&mut s, "sketch.create", plane);
    let body = s.model.state().bodies[0].name.clone();
    s.execute("sketch.intersect", &json!({"refs": [{"body": body}]})).map_err(|e| e.to_string())?;
    Ok(linked_curves(&inspect(&mut s)))
}

/// The lines among `curves` as an outline: each line's ends rounded and the lower first, the lines
/// sorted. A section's chains are walked from either end (the mesh's triangle order picks which),
/// so a line's direction says nothing about the cut.
fn outline(curves: &[Value]) -> Vec<[f64; 4]> {
    let mut ends: Vec<[f64; 4]> = line_ends(curves)
        .into_iter()
        .map(|e| {
            let e = e.map(f64::round);
            if [e[2], e[3]] < [e[0], e[1]] { [e[2], e[3], e[0], e[1]] } else { e }
        })
        .collect();
    ends.sort_by(|a, b| a.partial_cmp(b).unwrap());
    ends
}

fn line_ends(curves: &[Value]) -> Vec<[f64; 4]> {
    let at = |c: &Value, k: &str, i: usize| c[k][i].as_f64().unwrap_or(f64::NAN);
    curves
        .iter()
        .filter(|c| c["type"] == "line")
        .map(|c| [at(c, "start_at", 0), at(c, "start_at", 1), at(c, "end_at", 0), at(c, "end_at", 1)])
        .collect()
}

/// The curves sketch Intersect makes of the face at `face` of the body `profile` (lines and arcs
/// on XZ) revolved whole about X builds, on a sketch on XZ turned `angle` degrees about X (on XZ
/// itself for none), or Intersect's refusal.
fn intersect_revolved_face(profile: &[(&str, Value)], angle: Option<f64>, face: [f64; 3]) -> std::result::Result<Vec<Value>, String> {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "profile"}));
    for (cmd, p) in profile {
        run(&mut s, cmd, p.clone());
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "profile", "axis": "x", "angle": "360 deg", "body_name": "turned"}));
    if let Some(angle) = angle {
        run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "X", "angle": format!("{angle} deg"), "name": "cut"}));
        run(&mut s, "sketch.create", json!({"plane": "cut", "name": "section"}));
    } else {
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "section"}));
    }
    s.execute("sketch.intersect", &json!({"refs": [{"face": face, "body": "turned"}]})).map_err(|e| e.to_string())?;
    Ok(linked_curves(&inspect(&mut s)))
}

/// That a plane through the axis cuts a turned face in two of `kind` ("line" or "arc", of
/// `radius` about (`centre`, ±its y)), one each side of the axis, from (`a`, ±its y) to (`b`, ±its
/// y): on the face's edges exactly, within the model's tolerance, whichever way the sketch's y
/// points and each runs.
fn assert_axial(curves: &[Value], kind: &str, a: [f64; 2], b: [f64; 2], arc: Option<([f64; 2], f64)>) {
    const EXACT: f64 = 1e-9;
    assert!(curves.len() == 2 && curves.iter().all(|c| c["type"] == kind), "{curves:?}");
    let at = |c: &Value, k: &str| [c[k][0].as_f64().unwrap_or(f64::NAN), c[k][1].as_f64().unwrap_or(f64::NAN)];
    let mut sides = Vec::new();
    for c in curves {
        let (start, end) = (at(c, "start_at"), at(c, "end_at"));
        let side = (start[1] + end[1]).signum();
        let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).det_hypot(p[1] - side * q[1]) < EXACT;
        assert!((near(start, a) && near(end, b)) || (near(start, b) && near(end, a)), "{c}");
        if let Some((centre, radius)) = arc {
            assert!(near(at(c, "center_at"), centre) && (c["radius"].as_f64().unwrap_or(f64::NAN) - radius).abs() < EXACT, "{c}");
        }
        sides.push(side);
    }
    sides.sort_by(f64::total_cmp);
    assert_eq!(sides, [-1.0, 1.0], "{curves:?}");
}

/// A plane through a cone's axis cuts it in two of its lines, from one circular edge to the
/// other: at 15 degrees they ran 0.0227 mm past the radius-10 edge and stopped 0.0067 mm short
/// of the radius-20 one (#17496).
#[test]
fn intersect_through_a_cones_axis_gives_its_lines_edge_to_edge() {
    let frustum = [("sketch.line", json!({"points": [[0, 10], [10, 20], [10, 25], [0, 25]], "closed": true}))];
    let curves = intersect_revolved_face(&frustum, Some(15.0), [0.521423, -6.633141, -8.167116]).unwrap();
    assert_axial(&curves, "line", [0.0, 10.0], [10.0, 20.0], None);
}

/// A plane through a torus's axis cuts a 10 degree band of it in the profile's arc, not its chord
/// (#17498).
#[test]
fn intersect_through_a_torus_axis_gives_its_arc_not_the_chord() {
    let ring = [
        ("sketch.arc.center_point", json!({"center": [0, 20], "start": [0, 30], "sweep": -10})),
        ("sketch.line", json!({"points": ["a1.end", [0, 10], [0, 30]], "infer": false})),
    ];
    let curves = intersect_revolved_face(&ring, None, [0.645545, 19.391767, -22.862815]).unwrap();
    let (s, c) = 10f64.to_radians().det_sin_cos();
    assert_axial(&curves, "arc", [0.0, 30.0], [10.0 * s, 20.0 + 10.0 * c], Some(([0.0, 20.0], 10.0)));
}

/// A plane through the axis cuts a small round (0.2 mm through 15 degrees) in its arcs, where it
/// said the face projected to nothing (#17499).
#[test]
fn intersect_through_the_axis_cuts_a_small_round() {
    let shaft = [
        ("sketch.line", json!({"points": [[0, 0], [0, 10], [9.8, 10]]})),
        ("sketch.arc.center_point", json!({"center": [9.8, 9.8], "start": [9.8, 10], "sweep": -15})),
        ("sketch.line", json!({"points": ["a1.end", [10, 0], [0, 0]], "infer": false})),
    ];
    let curves = intersect_revolved_face(&shaft, Some(15.0), [9.824871, -7.087480, 7.052417]).unwrap();
    let (s, c) = 15f64.to_radians().det_sin_cos();
    assert_axial(&curves, "arc", [9.8, 10.0], [9.8 + 0.2 * s, 9.8 + 0.2 * c], Some(([9.8, 9.8], 0.2)));
}

/// A plane through a torus's axis at 15 degrees cuts it in the same circle as the profile's
/// plane does: centre 20 from the axis, radius 10 (it was 20.073 and 9.926, #17500).
#[test]
fn intersect_through_a_torus_axis_at_an_angle_gives_the_profile_circle() {
    let ring = [
        ("sketch.arc.center_point", json!({"center": [0, 20], "start": [0, 30], "sweep": -45})),
        ("sketch.line", json!({"points": ["a1.end", [0, 10], [0, 30]], "infer": false})),
    ];
    let half = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    for angle in [Some(15.0), None] {
        let curves = intersect_revolved_face(&ring, angle, [4.473090, 20.954251, 19.966538]).unwrap();
        assert_axial(&curves, "arc", [0.0, 30.0], [half, 20.0 + half], Some(([0.0, 20.0], 10.0)));
    }
}

/// A plane 1e-7 off a cylinder's axis, the cylinder reaching a million from the axis's origin
/// (z 0 to 1000001), misses the cylinder's walls by 0.005 there: the exact section leaves
/// it (`None`) and Intersect cuts the face as it did, which finds the wall (#17496).
#[test]
fn intersect_leaves_a_plane_near_the_axis_far_from_its_origin_to_the_section() {
    use cad_values::{Plane, Vec3};
    let mut s = Session::default();
    // Standing on z = 0 and a million tall, so the stored axis origin is at the base and the face
    // the point below picks lies a million from it.
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 1, "height": 1000001, "body_name": "Far"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [-1e-7, 0, 1]}}));
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(-1e-7, 0.0, 1.0) };
    let st = s.model.state();
    let far = &st.body("Far").unwrap().body;
    // The test only proves the section guard if the cylinder's stored axis origin lies far from
    // the face the point below picks (z = 1,000,000.5): were it stored near that, the old guard
    // would reject this plane too. So the origin must be near z = 0.
    let mut origins = Vec::new();
    for face in 0..far.face_count() {
        if let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, .. }) = solidcraft_kernel::face_surface(far, face) {
            origins.push(origin.z);
        }
    }
    assert!(!origins.is_empty() && origins.iter().all(|z| z.abs() < 1.0), "cylinder axis origin z {origins:?}");
    for face in 0..far.face_count() {
        assert!(solidcraft_kernel::axial_face_section(far, face, &plane).unwrap().is_none(), "face {face}");
    }
    drop(st);
    s.execute("sketch.intersect", &json!({"refs": [{"face": [1, 0, 1000000.5], "body": "Far"}]})).unwrap();
    assert!(!linked_curves(&inspect(&mut s)).is_empty());
}

/// A body-wide Intersect through a turned part's axis cuts its exact faces, not its display mesh:
/// the mesh's chords lie inside a round face, so the lines fitted to them sat inside the bore and
/// the rim by up to 1e-5 and leaned off the axis, and a sketch tied to them made a sliver the next
/// join refused as not a closed solid. A ring 4 to 9 about Z, 20 long, cut 7° off XZ (between
/// two of the mesh's meridians): each of its two sections is the rectangle 0..20 along the axis
/// by 4..9 out, to the model's precision. With the ring's side past y = 0.8 cut away flat, the
/// plane crosses that flat face at a slant, along the axis 0.8 / sin 7° out, and one rectangle
/// ends there.
#[test]
fn intersect_through_a_turned_bodys_axis_lands_on_its_faces() {
    let ring = vec![
        ("sketch.create", json!({"plane": "XZ", "name": "profile"})),
        ("sketch.line", json!({"points": [[4, 0], [9, 0], [9, 20], [4, 20], [4, 0]]})),
        ("sketch.finish", json!({})),
        ("solid.revolve", json!({"sketch": "profile", "axis": "Z"})),
    ];
    let mut flat = ring.clone();
    flat.extend([
        ("sketch.create", json!({"plane": "XY", "offset": -25, "name": "cutter"})),
        ("sketch.rectangle.center", json!({"center": [0, 5.4], "corner": [10, 10]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "cutter", "distance": "30 mm", "operation": "cut"})),
    ]);
    let a = 7f64.to_radians();
    for (steps, outs) in [(ring, vec![4.0, 9.0]), (flat, vec![4.0, 9.0, 0.8 / a.det_sin()])] {
        let plane = json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [a.det_cos(), a.det_sin(), 0]}});
        let curves = intersect_curves(&steps, plane).unwrap();
        let ends = line_ends(&curves);
        assert!(ends.len() == 8 && curves.len() == 8, "{curves:?}");
        let on = |x: f64, levels: &[f64]| levels.iter().any(|l| (x - l).abs() < 1e-9);
        for e in &ends {
            for [u, v] in [[e[0], e[1]], [e[2], e[3]]] {
                assert!(on(u.abs(), &[0.0, 20.0]) && on(v.abs(), &outs), "end ({u}, {v}) off the ring's section: {ends:?}");
            }
        }
    }
}

/// A body-wide Intersect through a face with no closed form in the plane (a cross hole whose
/// axis leaves it) is never refused: the faces that have one are cut exactly and only the hole
/// comes from the display mesh (#29763). The ring 4 to 9 about Z, 20 long, with a hole of
/// radius 1 along Y at x = 6.5, z = 10, cut 7° off XZ (between two of the mesh's meridians): the
/// hole adds its own chords, and every rim and bore line end lies on radius 4 or 9 within 1e-9,
/// where a mesh section's would sit inside by a chord's sag (more than 1e-9, less than 1e-3).
#[test]
fn intersect_through_a_face_with_no_closed_form_cuts_the_other_faces_exactly() {
    let steps = vec![
        ("sketch.create", json!({"plane": "XZ", "name": "profile"})),
        ("sketch.line", json!({"points": [[4, 0], [9, 0], [9, 20], [4, 20], [4, 0]]})),
        ("sketch.finish", json!({})),
        ("solid.revolve", json!({"sketch": "profile", "axis": "Z"})),
        ("sketch.create", json!({"plane": "XZ", "name": "hole"})),
        ("sketch.circle.center", json!({"center": [6.5, 10], "radius": 1})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "hole", "distance": 30, "direction": "symmetric", "operation": "cut"})),
    ];
    let a = 7f64.to_radians();
    let plane = json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [a.det_cos(), a.det_sin(), 0]}});
    let curves = intersect_curves(&steps, plane).unwrap();
    assert!(curves.len() > 8, "{curves:?}");
    let sagged = |v: f64| [4.0, 9.0].iter().any(|r| (1e-9..1e-3).contains(&(v.abs() - r).abs()));
    let ends = line_ends(&curves);
    assert!(!ends.is_empty(), "{curves:?}");
    assert!(!ends.iter().any(|e| sagged(e[1]) || sagged(e[3])), "a rim or bore end from the mesh: {ends:?}");
}

/// Points along a control-point spline without weights, both ends and five in every knot span,
/// by de Boor's algorithm.
fn control_spline_points(curve: &Value) -> Vec<[f64; 2]> {
    let numbers = |v: &Value| v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>();
    assert!(curve["weights"].as_array().is_none_or(|w| w.iter().all(|w| w.as_f64() == Some(1.0))), "{curve:?}");
    let degree = curve["degree"].as_u64().unwrap() as usize;
    let knots = numbers(&curve["knots"]);
    let control: Vec<Vec<f64>> = curve["points_at"].as_array().unwrap().iter().map(numbers).collect();
    assert_eq!(knots.len(), control.len() + degree + 1, "{curve:?}");
    let mut out = Vec::new();
    for span in degree..control.len() {
        let (a, b) = (knots[span], knots[span + 1]);
        if a == b {
            continue;
        }
        for k in 0..=5 {
            let t = a + (b - a) * f64::from(k) / 5.0;
            let mut d: Vec<[f64; 2]> = control[span - degree..=span].iter().map(|p| [p[0], p[1]]).collect();
            for r in 1..=degree {
                for j in (r..=degree).rev() {
                    let (lo, hi) = (knots[j + span - degree], knots[j + 1 + span - r]);
                    let s = (t - lo) / (hi - lo);
                    d[j] = [0, 1].map(|i| (1.0 - s) * d[j - 1][i] + s * d[j][i]);
                }
            }
            out.push(d[degree]);
        }
    }
    out
}

/// Where Intersect's cut is already exact it stays as it is: a box's outline (through it and on
/// its bottom face), a cylinder's and a sphere's circle, a tilted cylinder's 21 segments.
#[test]
fn intersect_keeps_its_exact_cuts() {
    let block = [("solid.box", json!({"length": 40, "width": 30, "height": 20}))];
    for offset in [10, 0] {
        let ends = outline(&intersect_curves(&block, json!({"plane": "XY", "offset": offset})).unwrap());
        assert_eq!(ends, vec![[0.0, 0.0, 0.0, 30.0], [0.0, 0.0, 40.0, 0.0], [0.0, 30.0, 40.0, 30.0], [40.0, 0.0, 40.0, 30.0]], "offset {offset}");
    }
    for (steps, plane, radius) in [
        (vec![("solid.cylinder", json!({"base": [0, 0, 0], "radius": 7, "height": 30}))], json!({"plane": "XY", "offset": 12}), 7.0),
        (vec![("solid.sphere", json!({"center": [0, 0, 0], "radius": 10}))], json!({"plane": "XY", "offset": 4}), 84f64.sqrt()),
    ] {
        let c = intersect_curves(&steps, plane).unwrap();
        assert!(c.len() == 1 && c[0]["type"] == "circle" && (c[0]["radius"].as_f64().unwrap() - radius).abs() < 1e-4, "{c:?}");
    }
    // For axis (1,0,1)/√2, squared distance to the axis on z = 10 is
    // (x - 10)²/2 + y² = 25: an ellipse centred at (10,0), semiaxes 5√2 and 5.
    // Cut from the surface, it comes back as one curve or a few, with no line pieces from a mesh.
    let tilted = [("solid.cylinder", json!({"base": [0, 0, 0], "radius": 5, "height": 40, "axis": [1, 0, 1]}))];
    let curves = intersect_curves(&tilted, json!({"plane": "XY", "offset": 10})).unwrap();
    assert!(!curves.is_empty(), "{curves:?}");
    assert!(curves.iter().all(|c| matches!(c["type"].as_str(), Some("spline" | "ellipse" | "conic"))), "{curves:?}");
    // r = 5 and a = pi/4: semi-axes r and r/cos(a) = 5 and 5 sqrt(2).
    let on_ellipse = |point: &Value| {
        let point = point.as_array().unwrap();
        let (x, y) = (point[0].as_f64().unwrap(), point[1].as_f64().unwrap());
        assert!(((x - 10.0) * (x - 10.0) / 2.0 + y * y - 25.0).abs() < 1e-3, "off the ellipse: {point:?}");
    };
    for curve in &curves {
        match curve["type"].as_str().unwrap() {
            "ellipse" => {
                let center = curve["center_at"].as_array().unwrap();
                assert!((center[0].as_f64().unwrap() - 10.0).abs() < 1e-4);
                assert!(center[1].as_f64().unwrap().abs() < 1e-4);
                assert!((curve["minor_radius"].as_f64().unwrap() - 5.0).abs() < 1e-4);
                let major = curve["major_at"].as_array().unwrap();
                let dx = major[0].as_f64().unwrap() - 10.0;
                let dy = major[1].as_f64().unwrap();
                assert!((dx.det_hypot(dy) - 5.0 * 2f64.sqrt()).abs() < 1e-4);
                on_ellipse(&curve["major_at"]);
            }
            "spline" => {
                let points = curve["points_at"].as_array().unwrap();
                assert!(!points.is_empty(), "{curve:?}");
                if curve["control"] == true {
                    // Control points stand off the curve: the curve itself is on the ellipse.
                    for point in control_spline_points(curve) {
                        on_ellipse(&json!(point));
                    }
                } else {
                    for point in points {
                        on_ellipse(point);
                    }
                }
            }
            "conic" => {
                on_ellipse(&curve["start_at"]);
                on_ellipse(&curve["end_at"]);
            }
            kind => panic!("unexpected section type {kind}"),
        }
    }
}

/// A plane crossing a curved face's rim cuts it on the surface, not on the mesh's chord: a
/// cylinder's sides lie √40 from its axis, a hole's walls its radius from its centre (they were
/// 6.3159 and 6.3085, 25.0122 and 34.9878).
#[test]
fn intersect_crosses_a_curved_face_on_the_surface() {
    let side = (40f64).sqrt();
    let rod = [("solid.cylinder", json!({"base": [0, 0, 0], "radius": 7, "height": 30}))];
    let xs: Vec<f64> = line_ends(&intersect_curves(&rod, json!({"plane": "XZ", "offset": 3})).unwrap()).iter().flat_map(|e| [e[0], e[2]]).collect();
    assert!(xs.iter().all(|x| (x.abs() - side).abs() < 1e-4 || x.abs() < 1e-9), "{xs:?}");
    assert!(xs.iter().any(|x| (x + side).abs() < 1e-4) && xs.iter().any(|x| (x - side).abs() < 1e-4), "{xs:?}");
    let plate = [("solid.box", json!({"length": 60, "width": 40, "height": 5})), ("solid.hole", json!({"position": [30, 20, 5], "diameter": 10}))];
    let xs: Vec<f64> =
        line_ends(&intersect_curves(&plate, json!({"plane": "XZ", "offset": 20})).unwrap()).iter().flat_map(|e| [e[0], e[2]]).collect();
    for wall in [25.0, 35.0] {
        assert!(xs.iter().any(|x| (x - wall).abs() < 1e-4), "{wall}: {xs:?}");
    }
    assert!(xs.iter().all(|x| [0.0, 25.0, 35.0, 60.0].iter().any(|w| (x - w).abs() < 1e-4)), "{xs:?}");
}

/// A plane on a body's top face cuts it there, as one on its bottom face does (it found nothing:
/// "projects to nothing on this sketch plane").
#[test]
fn intersect_on_a_top_face_gives_its_outline() {
    let block = [("solid.box", json!({"length": 40, "width": 30, "height": 20}))];
    let ends = outline(&intersect_curves(&block, json!({"plane": "XY", "offset": 20})).unwrap());
    assert_eq!(ends, vec![[0.0, 0.0, 0.0, 30.0], [0.0, 0.0, 40.0, 0.0], [0.0, 30.0, 40.0, 30.0], [40.0, 0.0, 40.0, 30.0]]);
}

/// A cut far from the sketch plane leaves a whole-body Intersect where it was. A wall turned
/// about Z: on XZ (sketch u = x, v = -z) a lower cone from (29, 14) meets an outer cone at the
/// junction circle (25, 10), r = z + 35 runs up to a radius-35 band from v = 0 to -1, and the inner
/// cone r = z + 32.5 runs from (33.5, -1) down to (18.5, 14). A slot on the plane z = -10, bounded
/// inside by the junction circle between polar angles 60 and 75 degrees, is cut up To the inner
/// cone. The plane y = 0 meets none of it, so its section is the profile and its mirror: every
/// curve ends at one of the profile's six corners, (±u, v). The section was read off the display
/// mesh: the cut re-tessellates the junction circle, no mesh vertex stays at 180 degrees, and the
/// -x junction came out on a chord, off along the lower cone's line.
#[test]
fn intersect_keeps_a_turned_bodys_corners_after_a_cut_far_from_the_plane() {
    let corners = [[18.5, 14.0], [29.0, 14.0], [25.0, 10.0], [35.0, 0.0], [35.0, -1.0], [33.5, -1.0]];
    let polar = |r: f64, deg: f64| [r * deg.to_radians().det_cos(), r * deg.to_radians().det_sin()];
    for cut in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Wall"}));
        for (i, a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % corners.len()];
            run(&mut s, "sketch.line", json!({"points": [a, b], "connect": false}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Wall", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Turned"}));
        if cut {
            run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "-10 mm", "name": "Junction"}));
            run(&mut s, "sketch.create", json!({"plane": "Junction", "name": "Slot"}));
            run(&mut s, "sketch.project", json!({"refs": [{"edge": [25.0, 0.0, -10.0]}]}));
            let chain = [polar(25.0, 60.0), polar(29.0, 60.0), polar(29.0, 75.0), polar(25.0, 75.0)];
            for pair in chain.windows(2) {
                run(&mut s, "sketch.line", json!({"points": [pair[0], pair[1]], "connect": false}));
            }
            run(&mut s, "sketch.finish", json!({}));
            // A point of the inner cone r = z + 32.5 over the slot: r = 27 at z = -5.5.
            let [x, y] = polar(27.0, 67.5);
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "Slot", "profiles": [{"point": polar(27.0, 67.5)}], "operation": "cut", "direction": "positive", "to": [x, y, -5.5]}),
            );
        }
        let curves = intersect_curves_on(&mut s, json!({"plane": "XZ"}));
        let ends: Vec<[f64; 2]> = line_ends(&curves).iter().flat_map(|e| [[e[0], e[1]], [e[2], e[3]]]).collect();
        assert!(!ends.is_empty() && ends.len() == 2 * curves.len(), "cut {cut}: {curves:?}");
        for p in &ends {
            let off = corners.iter().map(|c| (p[0].abs() - c[0]).det_hypot(p[1] - c[1])).fold(f64::INFINITY, f64::min);
            assert!(off < 1e-9, "cut {cut}: section end {p:?} is {off} mm from the profile's corners");
        }
        for c in corners {
            for u in [-c[0], c[0]] {
                assert!(ends.iter().any(|p| (p[0] - u).det_hypot(p[1] - c[1]) < 1e-9), "cut {cut}: no section end at ({u}, {})", c[1]);
            }
        }
    }
}

/// Where two faces of a body meet on the sketch plane, a whole-body Intersect leaves their two
/// pieces one shared end, and keeps the section's ids through a parameter flex. A tube about Z
/// (bore 4, outer radius `r` = 14, 20 long) has a sloped groove cut by turning the quadrilateral
/// (-22, 10), (-12, 10), (-12, 15), (-22, 20) on XZ by 36 degrees one way and 72 the other; the
/// plane 18 degrees off XZ about Z crosses the groove, so the groove's cone line r = 12 + 2 (z - 15)
/// meets the outer wall's line r at height 15 + (r - 12) / 2. The edge the two faces share there
/// is held as a spline near their circle, so each face's foot of its crossing landed elsewhere:
/// 2e-8 apart at r = 14, which the sketch welds, and 1.8e-6 apart after the flex to r = 15, which
/// it does not, so the wall's line lost its shared corner and was built again under a new id.
#[test]
fn intersect_leaves_two_faces_one_shared_end_through_a_flex() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "14 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[4, 0], [4, 20], ["r", 20], ["r", 0]], "closed": true, "connect": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Z", "angle": "360 deg", "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Groove"}));
    run(&mut s, "sketch.line", json!({"points": [[-22, 10], [-12, 10], [-12, 15], [-22, 20]], "closed": true, "connect": false}));
    run(&mut s, "sketch.finish", json!({}));
    for angle in ["36 deg", "-72 deg"] {
        run(&mut s, "solid.revolve", json!({"sketch": "Groove", "axis": "Z", "angle": angle, "operation": "cut"}));
    }
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "-18 deg", "name": "Across"}));
    let section = run(&mut s, "sketch.create", json!({"plane": "Across", "name": "Section"}))["sketch"].as_u64().unwrap();
    let body = s.model.state().bodies[0].name.clone();
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": body}]}));
    run(&mut s, "sketch.finish", json!({}));
    // The outer wall's upper line (on x = -r, the higher of the two) and its lower end: one point
    // the groove's cone line shares, at the corner.
    let wall = |s: &Session, r: f64| {
        let sk = evaluated(s, section);
        let lines: Vec<(String, usize, usize)> = sk
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                solidcraft_sketch::CurveKind::Line { a, b } => Some((c.id.clone(), a, b)),
                _ => None,
            })
            .collect();
        let at = |i: usize| sk.point(i).unwrap();
        let on_wall = |i: usize| (at(i).x + r).abs() < 1e-6;
        let (id, a, b) = lines
            .iter()
            .filter(|(_, a, b)| on_wall(*a) && on_wall(*b) && (at(*a).y - at(*b).y).abs() > 1.0)
            .max_by(|p, q| at(p.1).y.max(at(p.2).y).total_cmp(&at(q.1).y.max(at(q.2).y)))
            .cloned()
            .unwrap_or_else(|| panic!("no outer-wall line at r {r}: {:?}", sk.curves));
        let low = if at(a).y < at(b).y { a } else { b };
        let corner = cad_values::Vec2::new(-r, 15.0 + (r - 12.0) / 2.0);
        assert!(at(low).dist(corner) < 1e-9, "r {r}: the wall's corner {:?} is off {corner:?}", at(low));
        let cone = lines.iter().filter(|(c, a, b)| *c != id && (*a == low || *b == low)).count();
        assert_eq!(cone, 1, "r {r}: the cone line does not share the wall's corner {:?}: {:?}", at(low), sk.curves);
        id
    };
    let before = wall(&s, 14.0);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "15 mm"}));
    let after = wall(&s, 15.0);
    assert_eq!(before, after, "the outer wall's line changed id through the flex");
}

/// The linked curves sketch Intersect makes of the first body of `s` on a new sketch on `plane`.
fn intersect_curves_on(s: &mut Session, plane: Value) -> Vec<Value> {
    run(s, "sketch.create", plane);
    let body = s.model.state().bodies[0].name.clone();
    run(s, "sketch.intersect", json!({"refs": [{"body": body}]}));
    linked_curves(&inspect(s))
}

/// A free-form edge projects as the one exact spline it is, its knots and weights its own: the
/// bottom face of a 40 x 20 x 10 box whose upright edges have G2 rounds (each round's bottom
/// edge a B-spline of several spans) comes into its sketch as four lines and four splines, one a
/// corner, each meeting the lines at their ends (#3604, where each span was a curve of its own).
/// The profile they bound, extruded the box's height, is the box: its sides are upright.
#[test]
fn a_free_form_edge_projects_as_one_spline_with_its_own_knots() {
    use solidcraft_sketch::CurveKind;
    let volume = |s: &Session, body: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap().volume;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":40,"width":20,"height":10,"body_name":"B"}));
    run(&mut s, "solid.fillet", json!({"body":"B","edges":[[0,0,5],[40,0,5],[40,20,5],[0,20,5]],"radius":5,"type":"g2"}));
    let id = run(&mut s, "sketch.create", json!({"plane":{"face":[20,10,0]},"project_edges":true,"name":"Bottom"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let st = s.model.state();
    let sketch = &st.sketch(id).unwrap().sketch;
    let lines = sketch.curves.iter().filter(|c| matches!(c.kind, CurveKind::Line { .. })).count();
    let splines: Vec<_> = sketch.curves.iter().filter(|c| matches!(c.kind, CurveKind::Spline { .. })).collect();
    assert_eq!((lines, splines.len(), sketch.curves.len()), (4, 4, 8), "{:?}", sketch.curves);
    for c in &splines {
        let CurveKind::Spline { pts, control: true, nurbs: Some(nurbs), .. } = &c.kind else { panic!("{:?}", c.kind) };
        assert_eq!(nurbs.knots.len(), pts.len() + 4, "a cubic's knots");
        let (a, b) = c.kind.ends().unwrap();
        for end in [a, b] {
            let meets = sketch.curves.iter().filter(|o| matches!(o.kind, CurveKind::Line { a, b } if a == end || b == end)).count();
            assert_eq!(meets, 1, "{} end {end}", c.id);
        }
    }
    drop(st);
    let rounded = volume(&s, "B");
    run(&mut s, "solid.extrude", json!({"sketch":"Bottom","distance":10,"operation":"new","body_name":"P"}));
    let prism = volume(&s, "P");
    assert!((prism - rounded).abs() < rounded * 1e-6, "{prism} vs {rounded}");
}

/// An imported rational cubic keeps its degree, weights and shape on both sides of a cut.
#[test]
fn break_and_trim_preserve_the_intervals_of_a_weighted_cubic() {
    use cad_values::Vec2;
    use solidcraft_sketch::{CurveKind, Nurbs};

    let controls = [Vec2::new(0., 0.), Vec2::new(4., 8.), Vec2::new(8., 8.), Vec2::new(12., 0.)];
    let nurbs = Nurbs { knots: vec![3., 3., 3., 3., 9., 9., 9., 9.], weights: vec![1., 2., 2., 1.] };
    let evaluate = |t| nurbs.point(&controls, 3, t).unwrap();
    for command in ["sketch.break", "sketch.trim"] {
        let mut s = Session::default();
        let sid = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        // Projected splines use the imported degree, control points, knots and weights.
        let sketch = s.doc_mut().sketch_mut(sid).unwrap();
        let pts = controls.iter().map(|&p| sketch.add_point(p, None).unwrap()).collect();
        let kind = CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs.clone()), handles: Vec::new() };
        sketch.add_curve(kind, Some("weighted")).unwrap();
        let mark = evaluate(0.223);
        let snap = run(&mut s, "sketch.point", json!({"point":format!("on:weighted:{},{}",mark.x,mark.y)}));
        let x = evaluate(0.75).x;
        run(&mut s, "sketch.line", json!({"points":[[x,-10],[x,10]], "infer":false, "connect":false}));
        let pick = evaluate(0.5);
        let before = s.doc.sketch(sid).unwrap().clone();
        let preview = crate::cmd::trim_piece(&before, "weighted", pick).unwrap();
        assert!(preview.first().unwrap().dist(mark) < 1e-5 && preview.last().unwrap().dist(evaluate(0.75)) < 1e-5);
        run(&mut s, command, json!({"curve":"weighted", "at":[pick.x,pick.y]}));
        let sk = s.doc.sketch(sid).unwrap();
        let point = sk.resolve_point(snap["point"].as_str().unwrap()).unwrap();
        assert!(
            sk.curves.iter().any(|c| c.kind.is_freeform() && c.kind.ends().is_some_and(|(a, b)| a == point || b == point)),
            "the constrained point becomes an endpoint"
        );
        let mut pieces: Vec<_> = sk
            .curves
            .iter()
            .filter_map(|c| match &c.kind {
                CurveKind::Spline { pts, degree: 3, nurbs: Some(n), .. } => Some((pts.iter().map(|&p| sk.point(p).unwrap()).collect::<Vec<_>>(), n)),
                _ => None,
            })
            .collect();
        pieces.sort_by(|(a, _), (b, _)| a[0].x.total_cmp(&b[0].x));
        let intervals = if command == "sketch.break" { vec![(0., 0.223), (0.223, 0.75), (0.75, 1.)] } else { vec![(0., 0.223), (0.75, 1.)] };
        assert_eq!(pieces.len(), intervals.len(), "{command}");
        for ((points, piece), (a, b)) in pieces.iter().zip(intervals) {
            assert!(piece.weights.windows(2).any(|pair| pair[0] != pair[1]));
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let actual = piece.point(points, 3, t).unwrap();
                let expected = evaluate(a + (b - a) * t);
                assert!(actual.dist(expected) < 1e-5, "{command} [{a}, {b}] at {t}: {actual:?} vs {expected:?}");
            }
        }
    }
}

/// A piece straddling the old seam of a closed, weighted spline is still a single spline.
#[test]
fn break_keeps_a_weighted_spline_piece_that_wraps_across_its_seam() {
    use cad_values::Vec2;
    use solidcraft_sketch::{CurveKind, Nurbs};

    let mut s = Session::default();
    let sid = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    let sk = s.doc_mut().sketch_mut(sid).unwrap();
    let controls = [Vec2::new(1., 1.), Vec2::new(9., 1.), Vec2::new(1., 9.), Vec2::new(1., 1.)];
    let pts = controls.iter().map(|&p| sk.add_point(p, None).unwrap()).collect();
    let nurbs = Nurbs { knots: vec![0., 0., 0., 0., 1., 1., 1., 1.], weights: vec![1., 2., 2., 1.] };
    let evaluate = |t| nurbs.point(&controls, 3, t).unwrap();
    sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs.clone()), handles: Vec::new() }, Some("loop"))
        .unwrap();
    for t in [0.25, 0.75] {
        let q = evaluate(t);
        run(&mut s, "sketch.point", json!({"point": format!("on:loop:{},{}",q.x,q.y)}));
    }
    let pick = evaluate(0.125);
    let preview = crate::cmd::trim_piece(s.doc.sketch(sid).unwrap(), "loop", pick).unwrap();
    assert!(preview.first().unwrap().dist(evaluate(0.75)) < 1e-5 && preview.last().unwrap().dist(evaluate(0.25)) < 1e-5);
    run(&mut s, "sketch.break", json!({"curve":"loop","at":[pick.x,pick.y]}));
    let sk = s.doc.sketch(sid).unwrap();
    assert_eq!(sk.curves.len(), 2);
    let wrapped = sk.curves.iter().find(|c| c.kind.ends().is_some_and(|(a, _)| sk.point(a).unwrap().dist(evaluate(0.75)) < 1e-5)).unwrap();
    let CurveKind::Spline { pts, degree: 3, nurbs: Some(w), .. } = &wrapped.kind else { panic!("expected one rational cubic") };
    let points: Vec<_> = pts.iter().map(|&p| sk.point(p).unwrap()).collect();
    for (t, source) in [(0., 0.75), (0.25, 0.875), (0.5, 0.), (0.75, 0.125), (1., 0.25)] {
        assert!(w.point(&points, 3, t).unwrap().dist(evaluate(source)) < 1e-5);
    }
}

#[test]
fn intersect_whole_body_can_create_unlinked_section_geometry() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Post"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));

    let result = run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Post"}], "projection_link": false}));
    assert_eq!(result["links"][0]["link"], Value::Null, "{result}");
    assert_eq!(result["links"][0]["curves"].as_array().unwrap().len(), 4, "{result}");

    let sketch = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    assert!(sketch.links.is_empty(), "projection links were disabled");
    assert_eq!(sketch.curves.len(), 4, "the whole body's section remains as normal sketch geometry");
    assert!(s.execute("sketch.intersect", &json!({"refs": [{"body": "Post"}], "projection_link": "false"})).is_err());
}

#[test]
fn whole_body_project_preserves_the_arc_of_a_chamfered_round_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 10]], "radius": 5}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Plate"}]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    run(&mut s, "solid.chamfer", json!({"edges": [[40, 15, 20]], "distance": 1}));
    run(&mut s, "timeline.roll_to", json!({}));

    let result = s.model.result(sketch).unwrap();
    let state = s.model.state();
    let solved = state.sketch(sketch).unwrap();
    let sketch = &solved.sketch;
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(result.warning.is_none(), "a rebuilt projection nothing depends on needs no warning: {:?}", result.warning);
    assert!((solved.plane.origin.z - 20.).abs() < 1e-6);
    assert!(
        sketch.curves.iter().any(|curve| matches!(curve.kind, solidcraft_sketch::CurveKind::Arc { .. })),
        "the rounded chamfer silhouette should contain an arc, not only line segments: {:?}",
        sketch.curves
    );
}

#[test]
fn whole_body_project_stays_on_the_body_outline_after_a_late_chamfer() {
    use solidcraft_sketch::CurveKind;
    let planes: [([i32; 3], &str); 3] = [([20, 15, 20], "top"), ([20, 0, 10], "front"), ([40, 15, 10], "side")];
    let chamfers: [[i32; 3]; 4] = [[40, 15, 20], [20, 0, 20], [40, 0, 10], [38, 2, 20]];
    for (face, plane) in planes {
        for chamfer in chamfers {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Plate"}));
            run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 10]], "radius": 5}));
            let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": face}, "project_edges": false}))["sketch"].as_u64().unwrap();
            run(&mut s, "sketch.project", json!({"refs": [{"body": "Plate"}]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "timeline.roll_to", json!({"position": 2}));
            if s.execute("solid.chamfer", &json!({"edges": [chamfer], "distance": 1})).is_err() {
                continue;
            }
            run(&mut s, "timeline.roll_to", json!({}));
            let state = s.model.state();
            let solved = state.sketch(sketch).unwrap();
            let sk = &solved.sketch;
            let pts: Vec<_> = sk.points.iter().map(|p| p.pos).collect();
            let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.x), a.1.max(p.x)));
            let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.y), a.1.max(p.y)));
            let mut worst = 0.0_f64;
            for curve in &sk.curves {
                if let CurveKind::Arc { c, a, b } = curve.kind {
                    let (c, a, b) = (pts[c], pts[a], pts[b]);
                    let r = c.dist(a);
                    let (t0, mut sweep) = ((a - c).angle(), (b - c).angle() - (a - c).angle());
                    while sweep < 0.0 {
                        sweep += std::f64::consts::TAU;
                    }
                    for i in 0..=16 {
                        let t = t0 + sweep * f64::from(i) / 16.0;
                        let q = cad_values::Vec2::new(c.x + r * t.det_cos(), c.y + r * t.det_sin());
                        worst = worst.max((x0 - q.x).max(q.x - x1).max(y0 - q.y).max(q.y - y1));
                    }
                    assert!(sweep < std::f64::consts::PI + 0.01, "{plane} {chamfer:?}: arc sweeps {sweep} rad, not a rounded corner");
                }
            }
            assert!(worst < 0.01, "{plane} {chamfer:?}: an arc leaves the body outline by {worst}");
        }
    }
}

#[test]
fn whole_body_project_of_a_filleted_plate_keeps_exact_lines_and_arcs() {
    use solidcraft_sketch::CurveKind;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 4], [80, 0, 4], [80, 50, 4], [0, 50, 4]], "radius": 6}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 36, "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Plate"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    let top = [[40., 0.], [1.7574, 1.7574], [78.2426, 1.7574], [80., 25.], [78.2426, 48.2426], [40., 50.], [1.7574, 48.2426], [0., 25.]];
    let edges: Vec<_> = top.iter().map(|p| json!([p[0], p[1], 8])).collect();
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 2}));
    run(&mut s, "timeline.roll_to", json!({}));

    let state = s.model.state();
    let sk = &state.sketch(sketch).unwrap().sketch;
    let pos = |i: usize| sk.points[i].pos;
    let mut arcs = Vec::new();
    for curve in &sk.curves {
        match curve.kind {
            CurveKind::Line { a, b } => {
                let d = pos(b) - pos(a);
                assert!(d.x.abs() < 1e-3 || d.y.abs() < 1e-3, "slanted line {:?} -> {:?}", pos(a), pos(b));
            }
            CurveKind::Arc { c, a, .. } => arcs.push(pos(c).dist(pos(a))),
            _ => {}
        }
    }
    assert_eq!(arcs.len(), 2, "{arcs:?}");
    assert!(arcs.iter().all(|r| (r - 2.).abs() < 5e-3), "{arcs:?}");
    // Every arc end is exactly the end of a straight edge, and meets it tangentially.
    for curve in &sk.curves {
        let CurveKind::Arc { c, a, b } = curve.kind else { continue };
        for end in [a, b] {
            let touching = sk
                .curves
                .iter()
                .filter(|o| matches!(o.kind, CurveKind::Line { a: p, b: q } if pos(p).dist(pos(end)) < 1e-6 || pos(q).dist(pos(end)) < 1e-6))
                .count();
            assert!(touching >= 1, "arc end {:?} meets no line end", pos(end));
            let radial = pos(end) - pos(c);
            assert!((radial.len() - 2.).abs() < 5e-3);
        }
    }
}

/// Literal saved projection geometry for #20280. Generated once from the issue's
/// three-point cap and the 2 mm inward shell: intersect the inward side lines with
/// the circle of radius R-2. Coordinates are in the rim sketch's (-X,+Z) frame.
/// The 0.45.0 form uses a single clamped rational spline for that same inner edge;
/// its literal quadratic spans cover precisely the old arc's complete extent.
fn saved_shelled_cap_projection(through: f64, spline: bool) -> (Session, u64, solidcraft_sketch::Sketch, Vec<solidcraft_sketch::LinkGeom>) {
    use cad_values::{Plane, Vec2, Vec3};
    use solidcraft_sketch::{LinkGeom, LinkKind, Nurbs, Sketch};

    let (center, right, left, points, weights, knots) = if through == 55. {
        (
            [0., -31.094594594594593],
            [-18.23954351753727, -18.963401815356903],
            [18.23954351753727, -18.963401815356903],
            vec![
                [-18.23954351753727, -18.963401815356903],
                [-28.86309564158218, -34.93617092417646],
                [-14.431547820791089, -47.57419451302054],
                [0., -60.212218101864615],
                [14.431547820791087, -47.574194513020544],
                [28.86309564158218, -34.936170924176466],
                [18.23954351753727, -18.963401815356903],
            ],
            vec![1., 0.7523074608041455, 1., 0.7523074608041455, 1., 0.7523074608041455, 1.],
            vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 3.],
        )
    } else {
        assert_eq!(through, 25.);
        (
            [0., 7.071428571428571],
            [-17.528321641606148, -17.363152594511888],
            [17.528321641606148, -17.363152594511888],
            vec![[-17.528321641606148, -17.363152594511888], [0., -29.93721954843477], [17.528321641606148, -17.363152594511888]],
            vec![1., 0.8125513926916067, 1.],
            vec![0., 0., 0., 1., 1., 1.],
        )
    };
    let (center, right, left) = (Vec2::from(center), Vec2::from(right), Vec2::from(left));
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XZ"}));
    run(&mut s, "sketch.line", json!({"points":[[20,18],[12,0],[-12,0],[-20,18]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start":[-20,18],"end":[20,18],"through":[0,through]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Sketch1","distance":30}));
    run(&mut s, "solid.shell", json!({"faces":["F2:top"],"thickness":2}));
    let id = run(&mut s, "sketch.create", json!({"plane":{"face":[0,30,-1]}}))["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(id).unwrap().plane;
    let want = Plane { origin: Vec3::new(0., 30., 0.), x: Vec3::new(-1., 0., 0.), y: Vec3::new(0., 0., 1.) };
    // The rim face's plane, to rounding: the fixed coordinates below are written in it.
    assert!(plane.origin.dist(want.origin) < 1e-9 && plane.x.dist(want.x) < 1e-9 && plane.y.dist(want.y) < 1e-9, "{plane:?}");
    let mut boundary = vec![
        LinkGeom::Arc { c: center, a: Vec2::new(-20., -18.), b: Vec2::new(20., -18.) },
        LinkGeom::Line(Vec2::new(20., -18.), Vec2::new(12., 0.)),
        LinkGeom::Line(Vec2::new(12., 0.), Vec2::new(-12., 0.)),
        LinkGeom::Line(Vec2::new(-12., 0.), Vec2::new(-20., -18.)),
        LinkGeom::Arc { c: center, a: right, b: left },
        LinkGeom::Line(left, Vec2::new(10.70025382182309, -2.)),
        LinkGeom::Line(Vec2::new(10.70025382182309, -2.), Vec2::new(-10.70025382182309, -2.)),
        LinkGeom::Line(Vec2::new(-10.70025382182309, -2.), right),
    ];
    let inner = boundary[4..].to_vec();
    if spline {
        boundary[4] = LinkGeom::Spline {
            pts: points.into_iter().map(Vec2::from).collect(),
            control: true,
            degree: 2,
            periodic: false,
            nurbs: Some(Nurbs { knots, weights }),
        };
    }
    let template = s.doc.sketch(id).unwrap().links[0].clone();
    let mut legacy = Sketch::new();
    let link = legacy.add_link(LinkKind::Project, template.source.clone(), &boundary).unwrap();
    assert_eq!(link, template.id);
    legacy.links[0] = template;
    if !spline {
        legacy.links[0].curve_edges.clear(); // absent in 0.44.1 and rc.4
    } else {
        assert_eq!(legacy.links[0].curve_edges.len(), 8, "0.45.0 stores the source edge of each projection curve");
        assert!(!legacy.links[0].curve_edges[4].is_empty(), "the inner rim has an exact edge identity");
    }
    (s, id, legacy, inner)
}

#[test]
fn a_saved_offset_of_a_shelled_major_arc_reopens_with_its_sources() {
    use solidcraft_doc::{Document, FeatureKind, ProfileSel, WholeProfileBoundary};
    use solidcraft_sketch::{CurveKind, LinkKind, LinkSource, OffsetChain};

    // Both a shelled arc of less than half a turn (through 25) and one of more (through 55, whose
    // inner rim the kernel gives back as a spline on reopen: #21018).
    for through in [25.0_f64, 55.0] {
        for spline in [false, true] {
            let (mut s, id, mut legacy, inner) = saved_shelled_cap_projection(through, spline);
            let source_ids = [if spline { "s1" } else { "a2" }, "l4", "l5", "l6"];
            let order = source_ids.iter().map(|id| (legacy.curve_index(id).unwrap(), true)).collect::<Vec<_>>();
            let outputs = if spline {
                // The 0.45.0 command records a trimmed free-form chain offset.
                let made = legacy.offset_freeform_chain(&order, 0.8).unwrap();
                legacy.record_freeform_chain_offset(&order, &made, 0.8).unwrap();
                made.iter().map(|i| legacy.curves[*i].id.clone()).collect::<Vec<_>>()
            } else {
                let output = legacy.add_link(LinkKind::Project, LinkSource::Origin, &inner).unwrap();
                let outputs = legacy.link_curves(&output).iter().map(|&i| legacy.curves[i].id.clone()).collect::<Vec<_>>();
                legacy.break_link(&output).unwrap();
                legacy.offsets.push(OffsetChain {
                    sources: source_ids.iter().map(|id| (id.to_string(), true)).collect(),
                    outputs: outputs.clone(),
                    distance: 0.8,
                    closed: true,
                    free_ends: false,
                    topology: None,
                });
                outputs
            };
            legacy.refresh_offsets().unwrap();
            let expected = source_ids.iter().map(|id| (id.to_string(), true)).collect::<Vec<_>>();
            // A separate saved consumer names both complete projected boundaries,
            // including the inner rim; the offset lies inside that profile's hole.
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch":"Sketch2","profiles":[{"curves":["a1","l1","l2","l3"]}],"distance":2}));
            let mut saved = (*s.doc).clone();
            *saved.sketch_mut(id).unwrap() = legacy;
            let FeatureKind::Extrude { profiles, .. } = &mut saved.features.last_mut().unwrap().kind else { panic!("missing extrude") };
            let mut hole = source_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
            hole.sort();
            *profiles = ProfileSel::WholeBoundaries {
                profiles: vec![WholeProfileBoundary { outer: vec!["a1".into(), "l1".into(), "l2".into(), "l3".into()], holes: vec![hole] }],
            };
            let opened = Session::new(Document::from_json(&saved.to_json()).unwrap());
            assert!(
                opened.model.results.iter().all(|r| r.error.is_none()),
                "through={through}, spline={spline}: {:?}",
                opened.model.results.iter().filter_map(|r| r.error.as_ref()).collect::<Vec<_>>()
            );
            let rebuilt = opened.model.state();
            let sk = &rebuilt.sketch(id).unwrap().sketch;
            let sources = if spline { &sk.freeform_chain_offsets[0].sources } else { &sk.offsets[0].sources };
            assert_eq!(sources, &expected);
            // The inner rim reopens as an arc, except where it was saved as the spline a fresh
            // projection of the major arc also gives.
            let rim = &sk.curves[sk.curve_index(source_ids[0]).unwrap()].kind;
            if spline && through == 55. {
                assert!(matches!(rim, CurveKind::Spline { .. }), "{rim:?}");
            } else {
                assert!(matches!(rim, CurveKind::Arc { .. }), "through={through}, spline={spline}: {rim:?}");
            }
            assert!(outputs.iter().all(|id| sk.curve_index(id).is_some()));
            assert!(
                rebuilt.sketch(id).unwrap().profiles.iter().any(|p| {
                    std::iter::once(&p.outer_curves).chain(&p.hole_curves).any(|boundary| outputs.iter().all(|id| boundary.contains(id)))
                }),
                "Sketch2's offset outputs form a profile boundary"
            );
            // A fresh design still offsets its own projection of the inner rim (a spline when the
            // shelled arc is more than half a turn).
            let fresh = if through == 55. { "s1" } else { "a2" };
            run(&mut s, "sketch.edit", json!({"sketch":"Sketch2"}));
            run(&mut s, "sketch.offset", json!({"curves":[fresh],"distance":0.8}));
            run(&mut s, "sketch.finish", json!({}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()));
        }
    }
}

/// A U-slot cut into a plate's edge with its top rim rounded: the round meets the top face on a
/// circle of radius 6.5 + 1 about the slot's axis, but the kernel makes that edge a spline that
/// only follows the circle (within 2e-6 mm), and it projected as twenty spline pieces. The
/// edge is a circle (the selection readout says so): it projects as an arc of that circle.
#[test]
fn a_rounded_slot_rim_projects_as_an_arc_of_its_circle() {
    use solidcraft_sketch::CurveKind;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6.5, "height": 20, "base": [20, 2, -5], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 8.5, 10]], "radius": 1}));
    let edge = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Plate", "edge": [20, 9.5, 10]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let face = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Plate", "face": [5, 25, 10]}]}));
    run(&mut s, "sketch.finish", json!({}));

    let state = s.model.state();
    let center = cad_values::Vec2::new(20., 2.);
    for id in [edge, face] {
        let sk = &state.sketch(id).unwrap().sketch;
        let pos = |i: usize| sk.points[i].pos;
        let mut arcs = 0;
        for curve in &sk.curves {
            match curve.kind {
                CurveKind::Line { .. } => {}
                CurveKind::Arc { c, a, b } => {
                    arcs += 1;
                    assert!(pos(c).dist(center) < 1e-5, "arc centre {:?}", pos(c));
                    for end in [a, b] {
                        assert!((pos(end).dist(pos(c)) - 7.5).abs() < 1e-5, "arc end {:?} off the circle", pos(end));
                    }
                }
                ref other => panic!("sketch {id}: the rim projects as {other:?}, not as lines and arcs"),
            }
        }
        assert!(arcs >= 1, "sketch {id}: no arc in {:?}", sk.curves);
    }
    // The face's outline still closes: the plate's top less the slot's disc of radius 7.5 (its
    // part above the front face, whose chord lies 2 below the centre).
    let (r, d) = (7.5f64, 2f64);
    let below = r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    let area = 40. * 30. - (std::f64::consts::PI * r * r - below);
    let profiles = &state.sketch(face).unwrap().profiles;
    assert!(profiles.iter().any(|p| (p.area - area).abs() < 1e-3), "{:?} vs {area}", profiles.iter().map(|p| p.area).collect::<Vec<_>>());
}

/// #12920: a hole of radius 1.7 drilled along X through a round bar, its rim on the bar's wall an
/// intersection curve SMLib holds only approximately. Projected along the hole's axis the rim
/// comes in as the hole's circle exactly; fitted to the rim's points it came in 1.3e-6 small and
/// off centre, and an annulus cut round the hole from it left a wall 1.3e-6 off the hole's,
/// which SMLib's check refused ("Face Near missing Seam").
#[test]
fn a_hole_rim_on_a_round_wall_projects_along_the_hole_as_its_circle() {
    use solidcraft_sketch::CurveKind;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 11, "height": 20, "body_name": "Bar"}));
    run(&mut s, "solid.cylinder", json!({"radius": 1.7, "height": 30, "base": [-15, 0, 10], "axis": "X", "operation": "cut", "targets": ["Bar"]}));
    let id = run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": -20, "project_edges": false}))["sketch"].as_u64().unwrap();
    let rim_x = -(121f64 - 1.7 * 1.7).sqrt();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Bar", "edge": [rim_x, 1.7, 10]}]}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 10], "radius": 2.15}));
    run(&mut s, "sketch.finish", json!({}));
    {
        let state = s.model.state();
        let sk = &state.sketch(id).unwrap().sketch;
        let center = cad_values::Vec2::new(0., 10.);
        // One circle, as the rim fitted came in, so the sketch's curves and profiles keep their order.
        let rims: Vec<(cad_values::Vec2, f64)> = sk
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                CurveKind::Circle { c, r } if r < 2.0 => Some((sk.points[c].pos, r)),
                _ => None,
            })
            .collect();
        assert_eq!((rims.len(), sk.curves.len()), (1, 2), "the rim projects as {:?}", sk.curves);
        for (c, r) in rims {
            assert!(c.dist(center) < 1e-9 && (r - 1.7).abs() < 1e-9, "the rim projects as centre {c:?}, radius {r}");
        }
    }
    // The annulus between the rim and a circle of radius 2.15, cut 10 into the bar from x = -20.
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": id, "distance": 10, "operation": "cut", "exact_regions": true, "profiles": [{"point": [0, 11.9]}]}),
    );
    let state = s.model.state();
    let bar = state.body("Bar").unwrap();
    assert_eq!(bar.body.validity(), Vec::<String>::new());
}

#[cfg(feature = "solidcore")]
/// #12920, the open rim: the hole of radius 1.7 drilled along X at z = 19 breaks through the
/// bar's top (z = 20), so its rim on the bar's round wall is open: no edge of it closes on itself.
/// Projected along the hole's axis, an edge of that rim is one arc of the hole's circle, centre
/// (0, 19), from the edge's first vertex to its last, the way it runs, through as much of the
/// circle as the edge covers.
#[test]
fn an_open_hole_rim_on_a_round_wall_projects_along_the_hole_as_an_arc_of_its_circle() {
    use cad_values::{Seg2, Vec2, Vec3};
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 11, "height": 20, "body_name": "Bar"}));
    run(&mut s, "solid.cylinder", json!({"radius": 1.7, "height": 30, "base": [-15, 0, 19], "axis": "X", "operation": "cut", "targets": ["Bar"]}));
    let state = s.model.state();
    let body = &state.body("Bar").unwrap().body;
    let at = Vec3::new(-11., 0., 19. - 1.7);
    let edges = body.edges(1e-3).unwrap();
    let rim = edges
        .iter()
        .min_by(|a, b| {
            let d = |e: &solidcraft_kernel::EdgeInfo| e.points.iter().map(|p| p.dist(at)).fold(f64::INFINITY, f64::min);
            d(a).total_cmp(&d(b))
        })
        .unwrap();
    let record = body.record();
    let vertex = |v: u32| Vec3::from(record.vertices[v as usize].point);
    let [v0, v1] = record.edges[rim.index].vertices;
    assert!(v0 != v1, "the rim edge closes on itself");
    let plane = cad_values::Plane { origin: Vec3::new(-20., 0., 0.), x: Vec3::Y, y: Vec3::Z };
    let pieces = body.planar_edges(&plane, &[rim.index]).remove(0);
    let Some([solidcraft_kernel::PlanarPiece::Seg(Seg2::Arc { center, radius, start, sweep })]) = pieces.as_deref() else {
        panic!("the open rim projects as {pieces:?}")
    };
    let (center, radius, start, sweep) = (*center, *radius, *start, *sweep);
    assert!(center.dist(Vec2::new(0., 19.)) < 1e-9 && (radius - 1.7).abs() < 1e-9, "centre {center:?}, radius {radius}");
    let on_arc = |angle: f64| center + Vec2::new(angle.det_cos(), angle.det_sin()) * radius;
    // The arc's ends are the edge's vertices, in the order the edge runs.
    for (angle, v) in [(start, v0), (start + sweep, v1)] {
        let want = plane.to_local(vertex(v));
        assert!(on_arc(angle).dist(want) < 1e-9, "the arc ends at {:?}, the edge at {want:?}", on_arc(angle));
    }
    // And it goes the edge's way round: as long as the edge (its polyline a chord's sag shorter).
    assert!((sweep.abs() * radius - rim.length).abs() < 1e-2 * rim.length, "sweep {sweep}, edge length {}", rim.length);
    assert!(sweep.abs() < std::f64::consts::TAU - 1e-6, "sweep {sweep}");
}

/// #12920, a full turn: a modelled thread's helical edges each wind once round the shaft's axis
/// (the kernel splits them at the cylinder's seam), from a vertex to one a pitch along the axis
/// at the same angle. An edge that comes in as one arc must be as long as that arc and wind no
/// more than once: an arc of the remainder between the end vertices (none, or a sliver) would
/// be short of the edge by a whole turn.
#[test]
fn an_edge_winding_a_full_turn_projects_as_no_arc_of_its_remainder() {
    use cad_values::{Seg2, Vec3};
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "Shaft"}));
    run(&mut s, "solid.thread", json!({"face": [4, 0, 10], "designation": "M8", "modeled": true}));
    let state = s.model.state();
    let body = &state.body("Shaft").unwrap().body;
    let plane = cad_values::Plane { origin: Vec3::new(0., 0., -5.), x: Vec3::X, y: Vec3::Y };
    // how far round the z axis an edge's polyline winds
    let winding = |e: &solidcraft_kernel::EdgeInfo| {
        e.points
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0].y.det_atan2(w[0].x), w[1].y.det_atan2(w[1].x));
                (b - a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI
            })
            .sum::<f64>()
    };
    let edges = body.edges(1e-3).unwrap();
    let mut helices = 0;
    for e in &edges {
        let pieces = body.planar_edges(&plane, &[e.index]).remove(0);
        let turns = winding(e).abs() / std::f64::consts::TAU;
        if let Some([solidcraft_kernel::PlanarPiece::Seg(Seg2::Arc { radius, sweep, .. })]) = pieces.as_deref() {
            assert!(turns < 1.01, "edge {} winds {turns} turns and projects as an arc of sweep {sweep}", e.index);
            assert!(
                (sweep.abs() * radius - e.length).abs() < 0.05 * e.length.max(1.0),
                "edge {} of length {} projects as an arc of sweep {sweep}, radius {radius}",
                e.index,
                e.length
            );
        }
        if turns > 0.99 {
            helices += 1;
        }
    }
    assert!(helices > 0, "no edge of the thread winds a full turn");
}

/// A hook: a J of lines and two arcs about (-15, 0), of radii 7.5 and 15, extruded 20 with its
/// top edges chamfered. Seen along the extrusion its outline is the J again. The walls are seen
/// edge-on, but the triangles of a round wall join its two rims at slightly different angles
/// and each leans a hair towards the sketch or away: the outline ran zig-zag along the walls
/// and came in as 74 short lines. Faces that lie edge-on are edge-on in every triangle.
#[test]
fn whole_body_project_of_a_chamfered_hook_keeps_its_arcs() {
    use solidcraft_sketch::CurveKind;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 60], [0, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-15, 0], "start": [-30, 0], "end": [0, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [-30, 10], [-22.5, 10], [-22.5, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-15, 0], "start": [-22.5, 0], "end": [-7.5, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[-7.5, 0], [-7.5, 60], [0, 60]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "body_name": "Hook"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[-15, -15, 20], [-15, -7.5, 20], [0, 30, 20], [-7.5, 30, 20]], "distance": 0.25}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 40, "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Hook"}]}));
    run(&mut s, "sketch.finish", json!({}));

    let state = s.model.state();
    let solved = state.sketch(sketch).unwrap();
    let sk = &solved.sketch;
    let pos = |i: usize| sk.points[i].pos;
    let mut radii = Vec::new();
    for curve in &sk.curves {
        match curve.kind {
            CurveKind::Line { .. } => {}
            CurveKind::Arc { c, a, b } => {
                assert!(pos(c).dist(cad_values::Vec2::new(-15., 0.)) < 1e-3, "arc centre {:?}", pos(c));
                assert!((pos(a).dist(pos(c)) - pos(b).dist(pos(c))).abs() < 1e-6);
                radii.push(pos(a).dist(pos(c)));
            }
            ref other => panic!("the outline projects as {other:?}, not as lines and arcs"),
        }
    }
    radii.sort_by(f64::total_cmp);
    assert_eq!(radii.len(), 2, "{} curves, arcs of radii {radii:?}", sk.curves.len());
    assert!((radii[0] - 7.5).abs() < 1e-3 && (radii[1] - 15.).abs() < 1e-3, "{radii:?}");
    assert_eq!(sk.curves.len(), 8, "{:?}", sk.curves);
    // One closed profile: the J's area, a rectangle 7.5 x 60 and a half ring 7.5 to 15 with its
    // 7.5 x 10 tip.
    let area = 7.5 * 60. + std::f64::consts::PI * (15. * 15. - 7.5 * 7.5) / 2. + 7.5 * 10.;
    assert!(
        solved.profiles.iter().any(|p| (p.area - area).abs() < 0.05),
        "{:?} vs {area}",
        solved.profiles.iter().map(|p| p.area).collect::<Vec<_>>()
    );
}

#[test]
fn whole_body_intersect_of_a_filleted_plate_keeps_exact_lines_and_arcs() {
    use solidcraft_sketch::CurveKind;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 8, "body_name": "Plate"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 36, "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Plate"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    let top = [[40., 0.], [80., 25.], [40., 50.], [0., 25.]];
    let edges: Vec<_> = top.iter().map(|p| json!([p[0], p[1], 8])).collect();
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 2}));
    run(&mut s, "timeline.roll_to", json!({}));

    let result = s.model.result(sketch).unwrap().warning.clone();
    assert!(result.is_none(), "{result:?}");
    let state = s.model.state();
    let sk = &state.sketch(sketch).unwrap().sketch;
    let pos = |i: usize| sk.points[i].pos;
    let mut arcs = Vec::new();
    for curve in &sk.curves {
        match curve.kind {
            CurveKind::Line { a, b } => {
                let d = pos(b) - pos(a);
                assert!(d.x.abs() < 1e-3 || d.y.abs() < 1e-3, "slanted line {:?} -> {:?}", pos(a), pos(b));
            }
            CurveKind::Arc { c, a, .. } => arcs.push(pos(c).dist(pos(a))),
            _ => {}
        }
    }
    assert_eq!(sk.curves.len(), 6, "{} curves", sk.curves.len());
    assert_eq!(arcs.len(), 2, "{arcs:?}");
    assert!(arcs.iter().all(|r| (r - 2.).abs() < 5e-3), "{arcs:?}");
}
#[test]
fn whole_body_intersect_keeps_a_small_round_between_short_walls() {
    use solidcraft_sketch::CurveKind;
    // A tapered groove on each side stops 2 mm short of the R2 corner rounds: walls of 2 mm, a
    // round, walls of 2 mm, which a loose fit takes for one larger arc that misses the walls.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 150, "width": 55, "height": 150, "corner": [-75, 0, -75], "body_name": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[75, 27.5, 75], [-75, 27.5, 75], [75, 27.5, -75], [-75, 27.5, -75]], "radius": 2}));
    for (plane, offset, direction, rect) in [
        ("YZ", 75, "negative", [[7, -71], [48, 71]]),
        ("YZ", -75, "positive", [[7, -71], [48, 71]]),
        ("XY", 75, "negative", [[-71, 7], [71, 48]]),
        ("XY", -75, "positive", [[-71, 7], [71, 48]]),
    ] {
        run(&mut s, "sketch.create", json!({"plane": plane, "offset": offset}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": rect[0], "p1": rect[1]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 6, "direction": direction, "taper": "-56.31 deg", "operation": "cut", "targets": ["Part"]}));
    }
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 20, "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Part"}]}));
    let inspect = run(&mut s, "sketch.inspect", json!({}));
    let state = s.model.state();
    let sk = &state.sketch(sketch).unwrap().sketch;
    let pos = |i: usize| sk.points[i].pos;
    let arcs: Vec<f64> = sk
        .curves
        .iter()
        .filter_map(|c| match c.kind {
            CurveKind::Arc { c, a, .. } => Some(pos(c).dist(pos(a))),
            _ => None,
        })
        .collect();
    assert_eq!(arcs.len(), 4, "{arcs:?}");
    assert!(arcs.iter().all(|r| (r - 2.).abs() < 5e-3), "{arcs:?}");
    // Square less the corners' (4 - pi) r^2 and four trapezoid grooves (142 + 124) / 2 * 6.
    assert_eq!(inspect["profiles"].as_array().map(Vec::len), Some(1), "one closed outline");
    let area = inspect["profiles"][0]["area_mm2"].as_f64().unwrap();
    let expected = 150. * 150. - (4. - std::f64::consts::PI) * 4. - 4. * 798.;
    assert!((area - expected).abs() < 0.5, "{area} vs {expected}");
}
#[test]
fn a_rebuilt_projection_keeps_user_constraints_without_a_warning() {
    for dimensioned in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Plate"}));
        run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 10]], "radius": 5}));
        let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}, "project_edges": false}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Plate"}]}));
        if dimensioned {
            // A line of the user's, pinned to the projected corner.
            let line = ids(&run(&mut s, "sketch.line", json!({"points": [[5, 5], [10, 5]]}))["curves"]);
            run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", line[0]), "b": "p4"}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "timeline.roll_to", json!({"position": 2}));
        run(&mut s, "solid.chamfer", json!({"edges": [[40, 15, 20]], "distance": 1}));
        run(&mut s, "timeline.roll_to", json!({}));
        let warning = s.model.result(sketch).unwrap().warning.clone();
        let st = s.model.state();
        let k = &st.sketch(sketch).unwrap().sketch;
        // The user's constraint survives the rebuild, so there is nothing to warn about.
        assert_eq!(k.constraints.len(), usize::from(dimensioned));
        assert!(warning.is_none(), "{warning:?}");
    }
}

/// #9001: an angle (an L profile, wall thickness `d1`, legs `d2`) with a sketch on its face and
/// a hole dimensioned to the inner wall's projected edge. Making the wall thicker moves the
/// inner corner by more than a tenth of the face; the projection follows it (it was kept as it
/// was, "boundary identity is ambiguous"), and the hole with it, as it already did for `d2`.
#[test]
fn a_thicker_angle_moves_the_projected_face_of_the_sketch_on_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "d1", "expression": "20 mm"}));
    run(&mut s, "parameters.change", json!({"name": "d2", "expression": "80 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [80, 0], [80, 20], [20, 20], [20, 80], [0, 80]], "closed": true}))["curves"]);
    for (i, line) in l.iter().enumerate() {
        let mode = if i % 2 == 0 { "horizontal" } else { "vertical" };
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": mode}));
    }
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", l[0]), "b": "origin"}));
    for (k, value) in [(0, "d2"), (1, "d1"), (4, "d1"), (5, "d2")] {
        run(&mut s, "sketch.dimension", json!({"entities": [l[k]], "value": value}));
    }
    assert_eq!(inspect(&mut s)["dof"], 0);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 30]}}))["sketch"].as_u64().unwrap();
    let si = inspect(&mut s);
    // The inner wall's edge, from (20, 20) to (20, 80) on the face.
    let wall = linked_curves(&si)
        .into_iter()
        .find(|c| {
            ["start_at", "end_at"].iter().all(|e| (c[e][0].as_f64().unwrap().abs() - 20.).abs() < 1e-6 && c[e][1].as_f64().unwrap().abs() > 19.)
        })
        .unwrap_or_else(|| panic!("{si}"));
    let hole = ids(&run(&mut s, "sketch.circle.center", json!({"center": [10, 50], "radius": 3}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [format!("{hole}.center"), wall["id"]], "value": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "d1", "expression": "30 mm"}));
    let check = |s: &Session| {
        let warning = s.model.result(sketch).and_then(|r| r.warning.clone());
        assert!(warning.is_none(), "{warning:?}");
        let st = s.model.state();
        let ss = st.sketch(sketch).unwrap();
        assert!(ss.sketch.links.iter().all(|l| !l.lost));
        let world = |p: cad_values::Vec2| ss.plane.to_world(p);
        let at = |x: f64, y: f64| ss.sketch.points.iter().any(|p| world(p.pos).dist(cad_values::Vec3::new(x, y, 30.)) < 1e-6);
        // The inner corner is at (30, 30) now, and the hole 10 from the wall that moved.
        assert!(at(30., 30.) && !at(20., 20.));
        let center = ss.sketch.points.iter().find(|p| p.id == format!("{hole}.center")).unwrap();
        assert!((world(center.pos).x - 20.).abs() < 1e-6, "{:?}", world(center.pos));
        assert_eq!(ss.sketch.constraints.len(), 1);
    };
    check(&s);
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
}

/// #18711: a panel leaning at the angle `A` (an 18 wide foot at the origin, sides 300 long),
/// extruded 118, with a sketch on its top face and a circle on the projected top corner away
/// from the origin. Returns the sketch and the circle.
fn leaning_panel(s: &mut Session) -> (u64, String) {
    run(s, "parameters.change", json!({"name": "A", "expression": "95 deg"}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [18, 0], [-8, 299], [-26, 299]], "closed": true, "ids": ["m1", "m2", "m3", "m4"]}));
    run(s, "sketch.constraint.coincident", json!({"a": "m1.start", "b": "origin"}));
    for (line, mode) in [("m1", "horizontal"), ("m3", "horizontal")] {
        run(s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": mode}));
    }
    run(s, "sketch.constraint.parallel", json!({"a": "m2", "b": "m4"}));
    run(s, "sketch.dimension", json!({"entities": ["m1"], "value": 18}));
    run(s, "sketch.dimension", json!({"entities": ["m4"], "value": 300}));
    run(s, "sketch.dimension", json!({"entities": ["m1", "m4"], "value": "A"}));
    assert_eq!(inspect(s)["dof"], 0);
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 118, "body_name": "Panel"}));
    let sketch = run(s, "sketch.create", json!({"plane": {"face": [-4, 149, 118]}}))["sketch"].as_u64().unwrap();
    let st = s.model.state();
    let ss = st.sketch(sketch).unwrap();
    let on_corner = ss.sketch.points.iter().find(|p| p.link.is_some() && ss.plane.to_world(p.pos).dist(panel_corner(95.)) < 1e-6).unwrap().id.clone();
    let circle = ids(&run(s, "sketch.circle.center", json!({"center": [-6, 290], "radius": 5}))["curves"])[0].clone();
    run(s, "sketch.constraint.coincident", json!({"a": format!("{circle}.center"), "b": on_corner}));
    run(s, "sketch.dimension", json!({"entities": [circle], "value": 10}));
    assert_eq!(inspect(s)["dof"], 0);
    run(s, "sketch.finish", json!({}));
    (sketch, circle)
}

/// The top corner of [`leaning_panel`]'s side away from the origin: the foot's end and a side of
/// 300 at `degrees`.
fn panel_corner(degrees: f64) -> cad_values::Vec3 {
    let a = degrees.to_radians();
    cad_values::Vec3::new(18. + 300. * a.det_cos(), 300. * a.det_sin(), 118.)
}

/// #18711: turning [`leaning_panel`] from 95 to 92, 90 or 85 degrees moves its corner past the
/// foot: the face's edges, read in the order of where they lie, come back in another order, and
/// the projection was rebuilt without the circle's constraint. The link's curves keep the names
/// of the edges they stand for, which find them again: the circle stays on the corner.
#[test]
fn a_leaning_panel_turned_keeps_what_is_on_its_projected_face() {
    let mut s = Session::default();
    let (sketch, circle) = leaning_panel(&mut s);
    for degrees in [92., 90., 85., 95.] {
        run(&mut s, "parameters.change", json!({"name": "A", "expression": format!("{degrees} deg")}));
        let warning = s.model.result(sketch).and_then(|r| r.warning.clone());
        assert!(warning.is_none(), "{degrees}: {warning:?}");
        let st = s.model.state();
        let ss = st.sketch(sketch).unwrap();
        assert!(ss.sketch.links.iter().all(|l| !l.lost), "{degrees}");
        assert_eq!(ss.sketch.constraints.len(), 2, "{degrees}: the circle keeps its place and its size");
        let center = ss.sketch.points.iter().find(|p| p.id == format!("{circle}.center")).unwrap();
        assert!(ss.plane.to_world(center.pos).dist(panel_corner(degrees)) < 1e-6, "{degrees}: {:?}", ss.plane.to_world(center.pos));
    }
}

/// #18711: the face's link saves the name of each of its curves' edges, one per curve, and a
/// design saved with them reads them back. A design saved before them (the field taken out) opens
/// and builds as it did: the same curves where they were, the circle on its corner.
#[test]
fn a_projected_face_saves_its_edge_names_and_a_design_without_them_builds_as_before() {
    let mut s = Session::default();
    let (sketch, circle) = leaning_panel(&mut s);
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let link = s.doc.sketch(sketch).unwrap().links.iter().find(|l| l.auto_face).unwrap().clone();
    assert_eq!(link.curve_edges.len(), 4, "{link:?}");
    assert!(link.curve_edges.iter().all(|n| n.contains('|')), "{:?}", link.curve_edges);
    let reopened = solidcraft_doc::Document::from_json(&saved.to_string()).unwrap();
    assert_eq!(reopened.sketch(sketch).unwrap().links.iter().find(|l| l.auto_face).unwrap().curve_edges, link.curve_edges);
    fn strip(v: &mut Value) -> usize {
        match v {
            Value::Object(map) => usize::from(map.remove("curve_edges").is_some()) + map.values_mut().map(strip).sum::<usize>(),
            Value::Array(items) => items.iter_mut().map(strip).sum(),
            _ => 0,
        }
    }
    let mut older = saved.clone();
    assert_eq!(strip(&mut older), 1);
    let older = Session::new(solidcraft_doc::Document::from_json(&older.to_string()).unwrap());
    let (st, old_st) = (s.model.state(), older.model.state());
    let (now, before) = (st.sketch(sketch).unwrap(), old_st.sketch(sketch).unwrap());
    assert!(older.model.result(sketch).and_then(|r| r.warning.clone()).is_none());
    let placed = |ss: &solidcraft_doc::SolvedSketch| ss.sketch.points.iter().map(|p| (p.id.clone(), ss.plane.to_world(p.pos))).collect::<Vec<_>>();
    let (a, b) = (placed(now), placed(before));
    assert_eq!(a.len(), b.len());
    assert!(a.iter().zip(&b).all(|((i, p), (j, q))| i == j && p.dist(*q) < 1e-9), "{a:?} {b:?}");
    assert_eq!(before.sketch.constraints.len(), 2);
    let center = before.sketch.points.iter().find(|p| p.id == format!("{circle}.center")).unwrap();
    assert!(before.plane.to_world(center.pos).dist(panel_corner(95.)) < 1e-6);
}

/// The named-edge correspondence of #18711 also belongs to a picked occurrence. Freezing
/// holds that reading, resuming follows the parameter, and repair records the new source's
/// names without losing the circle's corner constraint.
#[test]
fn a_picked_panels_named_edges_survive_parameter_moves_freeze_and_repair() {
    let mut s = Session::default();
    let a = run(&mut s, "component.create", json!({"name":"A","grounded":false}));
    let a1 = a["occurrence"].as_u64().unwrap();
    leaning_panel(&mut s);
    let a2 = run(&mut s, "occurrence.copy", json!({"occurrence":a1}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":a2,"translate":[1000,0,0]}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "component.create", json!({"name":"B"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","offset":200,"project_edges":false}))["sketch"].as_u64().unwrap();
    let link = run(&mut s, "sketch.project", json!({"refs":[{"body":"Panel","face":[996,149,118],"path":[a2]}]}))["links"][0]["link"]
        .as_str()
        .unwrap()
        .to_string();
    let sk = s.doc.sketch(sketch).unwrap();
    let names = sk.link(&link).unwrap().curve_edges.clone();
    assert_eq!(names.len(), 4);
    assert!(names.iter().all(|n| !n.is_empty()));
    let curve_ids: Vec<_> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let corner = panel_corner(95.) + cad_values::Vec3::new(1000., 0., 0.);
    let corner = sk
        .points
        .iter()
        .find(|p| p.link.as_deref() == Some(&link) && p.pos.dist(cad_values::Vec2::new(corner.x, corner.y)) < 1e-6)
        .unwrap()
        .id
        .clone();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center":[990,290],"radius":5}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a":format!("{circle}.center"),"b":corner}));
    run(&mut s, "sketch.dimension", json!({"entities":[circle],"value":10}));

    let check = |s: &Session, degrees: f64, x: f64, source: u64| {
        let st = s.model.state();
        let ss = st.sketch(sketch).unwrap();
        let sk = &ss.sketch;
        let l = sk.link(&link).unwrap();
        assert!(!l.lost);
        assert_eq!(l.placement.as_ref().unwrap().source, vec![source]);
        assert_eq!(l.curve_edges, names);
        assert_eq!(sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>(), curve_ids);
        assert_eq!(sk.constraints.len(), 2);
        let center = sk.points.iter().find(|p| p.id == format!("{circle}.center")).unwrap();
        let expected = panel_corner(degrees) + cad_values::Vec3::new(x, 0., 0.);
        let actual = ss.plane.to_world(center.pos);
        assert!((actual.x - expected.x).abs() < 1e-6 && (actual.y - expected.y).abs() < 1e-6, "{actual:?} != {expected:?}");
        assert!(s.model.result(sketch).and_then(|r| r.warning.clone()).is_none());
    };
    check(&s, 95., 1000., a2);
    run(&mut s, "sketch.freeze_link", json!({"link":link}));
    run(&mut s, "parameters.change", json!({"name":"A","expression":"85 deg"}));
    check(&s, 95., 1000., a2);
    run(&mut s, "sketch.resume_link", json!({"link":link}));
    check(&s, 85., 1000., a2);
    run(&mut s, "occurrence.move", json!({"occurrence":a1,"translate":[50,0,0]}));
    check(&s, 85., 1000., a2);
    run(&mut s, "occurrence.move", json!({"occurrence":a2,"translate":[20,0,0]}));
    run(&mut s, "sketch.update_references", json!({}));
    check(&s, 85., 1020., a2);
    // Repair onto the other copy while both still exist. The new reading must retain names
    // in the old curves' resulting order, so a subsequent parameter move keeps the corner.
    run(&mut s, "sketch.edit", json!({"sketch":sketch}));
    let repaired = run(&mut s, "sketch.repair_link", json!({"link":link,"ref":{"body":"Panel","face":[65,149,118],"path":[a1]}}));
    assert_eq!(repaired["rebuilt"], false);
    check(&s, 85., 50., a1);
    run(&mut s, "parameters.change", json!({"name":"A","expression":"92 deg"}));
    check(&s, 92., 50., a1);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, 92., 50., a1);
}

/// A sphere's outline from above is its equator: one circle and one profile. Flat triangles beside
/// the equator can tip the other way from the sphere, and their edges must not join the outline.
#[test]
fn a_spheres_silhouette_is_one_circle() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 8, "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": -10, "name": "Below"}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"body": "Ball"}]}));
    let curves = r["links"][0]["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "{r}");
    let inspected = run(&mut s, "sketch.inspect", json!({}));
    let circle = inspected["curves"].as_array().unwrap().iter().find(|c| c["id"] == curves[0]).unwrap();
    assert_eq!(circle["type"], "circle", "{circle}");
    assert!((circle["radius"].as_f64().unwrap() - 8.0).abs() < 1e-6, "{circle}");
    let done = run(&mut s, "sketch.finish", json!({}));
    assert_eq!(done["profiles"], 1, "{done}");
}

/// The plate of a design whose whole-body projection on a tilted sketch went wrong: 80 x 50 x 8
/// with its upright edges rounded at 6, a 4 mm hole, and a boss of 12 standing 14 on top with a
/// 6 mm bore right through.
fn bossed_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 4], [80, 0, 4], [80, 50, 4], [0, 50, 4]], "radius": 6}));
    run(&mut s, "solid.cylinder", json!({"base": [12, 25, 0], "radius": 4, "height": 8, "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [40, 25, 8], "radius": 12, "height": 14, "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"base": [40, 25, 0], "radius": 6, "height": 22, "operation": "cut"}));
    s
}

#[cfg(feature = "solidcore")]
/// How the whole-body projection on `sketch` compares with the true outline: the farthest a point
/// of it lies from the true projection, and the most it falls short of the body's extent in any of
/// 16 directions (a missing stretch of outline falls short somewhere). The truth is every edge of
/// the body but a round wall's seam, sampled finely on its exact curve, and each round wall's two
/// outline lines (where the view runs along the wall) between the wall's own ends, in the sketch's
/// coordinates.
fn against_true_outline(s: &Session, sketch: u64) -> (f64, f64) {
    let state = s.model.state();
    let solved = state.sketch(sketch).unwrap();
    let plane = solved.plane;
    let body = state.body("Plate").unwrap();
    let record = body.body.record();
    let q = solidcraft_kernel::query::Query::new(record);
    let mut truth: Vec<(cad_values::Vec2, cad_values::Vec2)> = Vec::new();
    // Each face's edge points, for the axial reach of its round wall.
    let mut on_face: Vec<Vec<cad_values::Vec3>> = vec![Vec::new(); record.faces.len()];
    for e in 0..record.edges.len() {
        let [t0, t1] = q.edge_interval(e).unwrap();
        let world: Vec<_> = (0..=4000).map(|k| q.edge_at(e, t0 + (t1 - t0) * f64::from(k) / 4000.0).unwrap().0).collect();
        let uses = q.edge_faces(e);
        for f in &uses {
            on_face[*f].extend(world.iter().copied());
        }
        // A round wall's seam is an edge but no outline: one face lies on both its sides.
        if uses.len() == 2 && uses[0] == uses[1] {
            continue;
        }
        let pts: Vec<_> = world.iter().map(|p| plane.to_local(*p)).collect();
        truth.extend(pts.windows(2).map(|w| (w[0], w[1])));
    }
    let n = plane.normal();
    for (f, edge_points) in on_face.iter().enumerate() {
        if let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius }) = solidcraft_kernel::face_surface(&body.body, f) {
            let a = axis.vec();
            let m = a.cross(n).normalized().unwrap();
            let (lo, hi) = edge_points.iter().map(|p| (*p - origin).dot(a)).fold((f64::MAX, f64::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
            for side in [1.0, -1.0] {
                let p = origin + m * (radius * side);
                truth.push((plane.to_local(p + a * lo), plane.to_local(p + a * hi)));
            }
        }
    }
    let to_segment = |p: cad_values::Vec2, (a, b): (cad_values::Vec2, cad_values::Vec2)| {
        let d = b - a;
        let t = ((p - a).dot(d) / d.len2().max(1e-300)).clamp(0.0, 1.0);
        p.dist(a + d * t)
    };
    let sk = &solved.sketch;
    let link = &sk.links[0].id;
    let got: Vec<_> = sk.link_curves(link).into_iter().flat_map(|ci| sk.polyline(ci)).collect();
    let off = got.iter().map(|p| truth.iter().map(|seg| to_segment(*p, *seg)).fold(f64::MAX, f64::min)).fold(0.0, f64::max);
    let short = (0..16)
        .map(|k| {
            let u =
                cad_values::Vec2::new((f64::from(k) * std::f64::consts::PI / 8.0).det_cos(), (f64::from(k) * std::f64::consts::PI / 8.0).det_sin());
            let reach = |pts: &mut dyn Iterator<Item = cad_values::Vec2>| pts.map(|p| p.dot(u)).fold(f64::MIN, f64::max);
            reach(&mut truth.iter().flat_map(|(a, b)| [*a, *b])) - reach(&mut got.iter().copied())
        })
        .fold(0.0, f64::max);
    (off, short)
}

#[cfg(feature = "solidcore")]
/// A whole body projected on a sketch tilted to it (the 45 degree plane of the design it came from,
/// and the plane square to the Home view) is its exact outline: every round of the plate is a
/// circle about the vertical, which a slant shows as an ellipse, so the outline holds elliptical
/// arcs and no circular one, and each curve lies on the true outline. The mesh's outline was
/// fitted with lines and circular arcs instead: 164 lines and 2 arcs at 45 degrees, up to 0.056 mm
/// off, some bulging the wrong way.
#[test]
fn a_tilted_whole_body_projection_is_the_exact_outline() {
    use solidcraft_sketch::CurveKind;
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let planes = [
        ("45 degrees", json!({"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, c, c]})),
        ("Home view", json!({"origin": [40, 25, 0], "x_dir": [c, c, 0], "y_dir": [-0.5, 0.5, c]})),
    ];
    for (name, plane) in planes {
        let mut s = bossed_plate();
        let sketch = run(&mut s, "sketch.create", json!({"plane": plane, "project_edges": false}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Plate"}]}));
        run(&mut s, "sketch.finish", json!({}));
        let state = s.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        let curves: Vec<_> = sk.link_curves(&sk.links[0].id).into_iter().map(|ci| &sk.curves[ci].kind).collect();
        assert!(
            !curves.iter().any(|k| matches!(k, CurveKind::Arc { .. } | CurveKind::Circle { .. })),
            "{name}: a circular arc at a slant: {curves:?}"
        );
        assert!(curves.iter().any(|k| matches!(k, CurveKind::Conic { .. })), "{name}: no elliptical arc: {curves:?}");
        // Exact curves only: a conic per span of a round edge's stretch, and a line per stretch
        // of a straight edge or outline line of a round wall. A circle's spline has four quarter
        // spans, and a stretch over its seam is two stretches: at most five conics per round
        // edge; at most one line per straight edge and two per round wall.
        let record = state.body("Plate").unwrap().body.record();
        let rounds = record.edges.iter().filter(|e| matches!(e.curve, solidcraft_kernel::api::record::brep::Curve::Circle { .. })).count();
        let straight = record.edges.iter().filter(|e| matches!(e.curve, solidcraft_kernel::api::record::brep::Curve::Line { .. })).count();
        let walls = (0..record.faces.len())
            .filter(|f| {
                matches!(
                    solidcraft_kernel::face_surface(&state.body("Plate").unwrap().body, *f),
                    Some(solidcraft_kernel::FaceSurface::Cylinder { .. })
                )
            })
            .count();
        let conics = curves.iter().filter(|k| matches!(k, CurveKind::Conic { .. })).count();
        let lines = curves.iter().filter(|k| matches!(k, CurveKind::Line { .. })).count();
        assert_eq!(conics + lines, curves.len(), "{name}: only conics and lines: {curves:?}");
        assert!(conics <= 5 * rounds, "{name}: {conics} conics for {rounds} round edges");
        assert!(lines <= straight + 2 * walls, "{name}: {lines} lines for {straight} straight edges and {walls} round walls");
        let (off, short) = against_true_outline(&s, sketch);
        // The truth's chords stand within 12 * (pi / 4000)^2 / 8 < 1e-5 mm of its curves. The
        // sketch's points lie on its curves but its chords cut inside a round's extreme, so the
        // reach is checked to 2e-3 mm: a missing stretch of outline falls short by millimetres.
        assert!(off < 2e-5, "{name}: {off} mm off the true outline");
        assert!(short < 2e-3, "{name}: the outline falls {short} mm short of the body's extent");
    }
}

/// Synthetic saved trace for #20298: a diameter-20, height-30 cylinder projected onto the
/// tilted plane from the report. Its outline is two half ellipses joined by two straight
/// sides. Older builds stored a dense line trace, whose IDs the extrude saved as its profile.
fn saved_traced_cylinder_projection() -> (Value, u64, f64) {
    use solidcraft_sketch::{LinkGeom, LinkKind, LinkSource, Sketch};

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "body_name": "Cylinder"}));
    let sketch = run(
        &mut s,
        "sketch.create",
        json!({"name": "Outline", "plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 0.866, 0.5]}, "project_edges": false}),
    )["sketch"]
        .as_u64()
        .unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Cylinder"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"profiles": [0], "distance": 2, "name": "Pad", "body_name": "ProjectionPad"}));
    assert!(s.doc.sketch(sketch).unwrap().links.iter().all(|link| link.profile_boundary.is_empty()), "new projections keep ordinary picks");

    // Fixed old-style trace, generated once from the cylinder and input plane above.
    // Its 130 segments include both straight sides; the repeated first point closes it.
    let points = [
        [10.000000000000, -5.000110003630],
        [9.987954562052, -4.575174595273],
        [9.951847266722, -4.151262893534],
        [9.891765099648, -3.729396138834],
        [9.807852804032, -3.310590645136],
        [9.700312531945, -2.895855351556],
        [9.569403357322, -2.486189391745],
        [9.415440651830, -2.082579686880],
        [9.238795325113, -1.685998568095],
        [9.039892931234, -1.297401434039],
        [8.819212643484, -0.917724449247],
        [8.577286100003, -0.547882288830],
        [8.314696123025, -0.188765934946],
        [8.032075314806, 0.158759469651],
        [7.730104533627, 0.493856705824],
        [7.409511253550, 0.815718494979],
        [7.071067811865, 1.123569443875],
        [6.715589548470, 1.416667912611],
        [6.343932841636, 1.694307801303],
        [5.956993044924, 1.955820251141],
        [5.555702330196, 2.200575255728],
        [5.141027441932, 2.427983178820],
        [4.713967368260, 2.637496174811],
        [4.275550934303, 2.828609508543],
        [3.826834323651, 3.000862771255],
        [3.368898533922, 3.153840989750],
        [2.902846772545, 3.287175626100],
        [2.429801799033, 3.400545465488],
        [1.950903220161, 3.493677390040],
        [1.467304744554, 3.566347036793],
        [0.980171403296, 3.618379338202],
        [0.490676743274, 3.649648943897],
        [0.000000000000, 3.660080522657],
        [-0.490676743274, 3.649648943897],
        [-0.980171403296, 3.618379338202],
        [-1.467304744554, 3.566347036793],
        [-1.950903220161, 3.493677390040],
        [-2.429801799033, 3.400545465488],
        [-2.902846772545, 3.287175626100],
        [-3.368898533922, 3.153840989750],
        [-3.826834323651, 3.000862771255],
        [-4.275550934303, 2.828609508543],
        [-4.713967368260, 2.637496174811],
        [-5.141027441932, 2.427983178820],
        [-5.555702330196, 2.200575255728],
        [-5.956993044924, 1.955820251141],
        [-6.343932841636, 1.694307801303],
        [-6.715589548470, 1.416667912611],
        [-7.071067811865, 1.123569443875],
        [-7.409511253550, 0.815718494979],
        [-7.730104533627, 0.493856705824],
        [-8.032075314806, 0.158759469651],
        [-8.314696123025, -0.188765934946],
        [-8.577286100003, -0.547882288830],
        [-8.819212643484, -0.917724449247],
        [-9.039892931234, -1.297401434039],
        [-9.238795325113, -1.685998568095],
        [-9.415440651830, -2.082579686880],
        [-9.569403357322, -2.486189391745],
        [-9.700312531945, -2.895855351556],
        [-9.807852804032, -3.310590645136],
        [-9.891765099648, -3.729396138834],
        [-9.951847266722, -4.151262893534],
        [-9.987954562052, -4.575174595273],
        [-10.000000000000, -5.000110003630],
        [-10.000000000000, -20.000440014521],
        [-9.987954562052, -20.425375422878],
        [-9.951847266722, -20.849287124616],
        [-9.891765099648, -21.271153879317],
        [-9.807852804032, -21.689959373015],
        [-9.700312531945, -22.104694666594],
        [-9.569403357322, -22.514360626406],
        [-9.415440651830, -22.917970331270],
        [-9.238795325113, -23.314551450056],
        [-9.039892931234, -23.703148584111],
        [-8.819212643484, -24.082825568904],
        [-8.577286100003, -24.452667729321],
        [-8.314696123025, -24.811784083204],
        [-8.032075314806, -25.159309487802],
        [-7.730104533627, -25.494406723975],
        [-7.409511253550, -25.816268513130],
        [-7.071067811865, -26.124119462026],
        [-6.715589548470, -26.417217930762],
        [-6.343932841636, -26.694857819454],
        [-5.956993044924, -26.956370269292],
        [-5.555702330196, -27.201125273879],
        [-5.141027441932, -27.428533196971],
        [-4.713967368260, -27.638046192962],
        [-4.275550934303, -27.829159526693],
        [-3.826834323651, -28.001412789406],
        [-3.368898533922, -28.154391007901],
        [-2.902846772545, -28.287725644251],
        [-2.429801799033, -28.401095483639],
        [-1.950903220161, -28.494227408191],
        [-1.467304744554, -28.566897054944],
        [-0.980171403296, -28.618929356353],
        [-0.490676743274, -28.650198962047],
        [0.000000000000, -28.660630540808],
        [0.490676743274, -28.650198962047],
        [0.980171403296, -28.618929356353],
        [1.467304744554, -28.566897054944],
        [1.950903220161, -28.494227408191],
        [2.429801799033, -28.401095483639],
        [2.902846772545, -28.287725644251],
        [3.368898533922, -28.154391007901],
        [3.826834323651, -28.001412789406],
        [4.275550934303, -27.829159526693],
        [4.713967368260, -27.638046192962],
        [5.141027441932, -27.428533196971],
        [5.555702330196, -27.201125273879],
        [5.956993044924, -26.956370269292],
        [6.343932841636, -26.694857819454],
        [6.715589548470, -26.417217930762],
        [7.071067811865, -26.124119462026],
        [7.409511253550, -25.816268513130],
        [7.730104533627, -25.494406723975],
        [8.032075314806, -25.159309487802],
        [8.314696123025, -24.811784083204],
        [8.577286100003, -24.452667729321],
        [8.819212643484, -24.082825568904],
        [9.039892931234, -23.703148584111],
        [9.238795325113, -23.314551450056],
        [9.415440651830, -22.917970331270],
        [9.569403357322, -22.514360626406],
        [9.700312531945, -22.104694666594],
        [9.807852804032, -21.689959373015],
        [9.891765099648, -21.271153879317],
        [9.951847266722, -20.849287124616],
        [9.987954562052, -20.425375422878],
        [10.000000000000, -20.000440014521],
        [10.000000000000, -5.000110003630],
    ]
    .map(|[x, y]| cad_values::Vec2::new(x, y));
    let geometry: Vec<_> = points.windows(2).map(|pair| LinkGeom::Line(pair[0], pair[1])).collect();
    let mut traced = Sketch::new();
    let link = traced.add_link(LinkKind::Project, LinkSource::Body { body: "Cylinder".into() }, &geometry).unwrap();
    let old_ids: Vec<_> = traced.link_curves(&link).iter().map(|i| traced.curves[*i].id.clone()).collect();
    assert_eq!(old_ids.len(), 130);
    assert!(old_ids.iter().all(|id| id.starts_with('l')));
    assert_eq!(solidcraft_sketch::find_profiles(&traced).len(), 1);

    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for feature in saved["features"].as_array_mut().unwrap() {
        if feature["id"] == sketch {
            feature["sketch"] = serde_json::to_value(&traced).unwrap();
        } else if feature["name"] == "Pad" {
            feature["profiles"] = json!({"type": "curves", "loops": [old_ids]});
        }
    }
    // A released format, so this remains a pre-migration file after the pending step is folded.
    saved["format"] = json!("solidcraft/63");
    saved.as_object_mut().unwrap().remove("format_pending");
    // Let q = sqrt(0.866^2 + 0.5^2) normalize the specified plane's y direction.
    // Projected area = ellipse pi*10^2*(0.866/q) + axial rectangle 20*30*(0.5/q).
    // Extruding 2 mm gives 2*(pi*100*0.866 + 600*0.5)/q = 1144.149019157064 mm^3.
    (saved, sketch, 1144.149019157064)
}

#[test]
fn a_saved_traced_whole_body_profile_rebuilds_with_the_exact_projection() {
    let (saved, sketch, expected) = saved_traced_cylinder_projection();
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let assert_rebuilt = |s: &Session| {
        for feature in &s.doc.features {
            let result = s.model.result(feature.id).unwrap();
            assert!(result.error.is_none(), "{}: {:?}", feature.name, result.error);
        }
        let state = s.model.state();
        let ss = state.sketch(sketch).unwrap();
        assert!(!ss.sketch.links[0].profile_boundary.is_empty());
        assert!(ss.sketch.curves.iter().any(|curve| matches!(curve.kind, solidcraft_sketch::CurveKind::Conic { .. })));
        let solidcraft_doc::FeatureKind::Extrude { profiles, .. } = &s.doc.find_feature("Pad").unwrap().kind else {
            panic!("Pad must remain an extrude");
        };
        let solidcraft_doc::ProfileSel::Curves { loops, .. } = profiles else { panic!("Pad must retain its saved curve IDs") };
        assert_eq!(loops.len(), 1);
        // The rebuilt sketch cannot resolve the saved IDs directly: the migrated reference
        // must identify the exact outline, rather than extruding the unchanged old trace.
        assert_eq!(solidcraft_sketch::profile_by_curves(&ss.profiles, &loops[0]), Err(solidcraft_sketch::CurvePick::Missing));
        assert_eq!(solidcraft_doc::profile_selection_indices(ss, profiles).unwrap(), vec![0]);
        let pad = state.body("ProjectionPad").unwrap();
        let actual = solidcraft_kernel::measure(&pad.body).unwrap().volume;
        assert!((actual - expected).abs() < 1e-6 * expected, "{actual} vs {expected}");
    };
    assert_rebuilt(&s);
    // Evaluation refreshes a copy in model state. A no-op edit/finish does not write that
    // copy into the document; check the rebuilt outline where evaluation keeps it.
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    run(&mut s, "sketch.finish", json!({}));
    assert_rebuilt(&s);
    // Opening the migrated save cold must preserve the reference and rebuild the exact outline.
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_rebuilt(&reopened);
}

/// #29588: a refreshed projection can have points the saved sketch has never had.
#[test]
fn copy_takes_the_points_and_curves_of_the_rebuilt_projection() {
    let (saved, sketch, _) = saved_traced_cylinder_projection();
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    let state = s.model.state();
    let shown = &state.sketch(sketch).unwrap().sketch;
    let stored = s.doc.sketch(sketch).unwrap();
    let i = shown.points.iter().position(|p| p.link.is_some() && stored.resolve_point(&p.id).is_none()).unwrap();
    let point = &shown.points[i].id;
    // Pick a separate curve so the point has to be copied in its own right.
    let curve = shown.curves.iter().find(|c| !c.kind.point_ids().contains(&i)).unwrap();
    let before = s.doc.to_json();
    let copied = run(&mut s, "sketch.copy", json!({"entities": [point, curve.id]}));
    assert_eq!(copied["points"], 1);
    assert_eq!(copied["curves"], 1);
    assert_eq!(s.doc.to_json(), before);
    let error = s.execute("sketch.copy", &json!({"entities": [point, "p999999"]})).unwrap_err();
    assert!(error.to_string().contains("unknown sketch entity `p999999`"), "{error}");

    // A refused selection leaves the previous copy intact. Paste into another sketch at the
    // original coordinates, with the projected geometry now independent of the source.
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let pasted = run(&mut s, "sketch.paste", json!({}));
    let result = s.doc.sketch(target).unwrap();
    let j = result.resolve_point(pasted["points"][0].as_str().unwrap()).unwrap();
    assert_eq!(result.point(j), shown.point(i));
    assert_eq!(result.curves.len(), 1);
    assert!(result.links.is_empty());
}

#[test]
fn a_saved_projection_profile_that_is_split_is_not_guessed() {
    let (saved, sketch, _) = saved_traced_cylinder_projection();
    let mut doc = solidcraft_doc::Document::from_json(&saved.to_string()).unwrap();
    // Both halves use curves of the same source. Neither covers its complete boundary, so
    // neither can stand for the old outline (nor may lenient curve matching choose their union).
    let sk = doc.sketch_mut(sketch).unwrap();
    assert!(!sk.links[0].profile_boundary.is_empty());
    sk.add_line(cad_values::Vec2::new(-20., -12.5), cad_values::Vec2::new(20., -12.5), None, None, None).unwrap();
    let s = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    assert_eq!(s.model.state().sketch(sketch).unwrap().profiles.len(), 2);
    let pad = s.doc.find_feature("Pad").unwrap();
    let error = s.model.result(pad.id).unwrap().error.as_deref().unwrap();
    assert!(error.contains("no profile of Outline is bounded by exactly the curves"), "{error}");
    assert!(s.model.state().body("ProjectionPad").is_none());
}

/// The silhouette of a square with a conic round at each corner (rho 0.19, 0.4, 0.5 and 0.7) is
/// one closed outline of the square's true area. Fitted arcs along a conic were snapped onto lines
/// that ended further along the outline, which left gaps of up to 3.6 mm: no profile.
#[test]
fn the_silhouette_of_conic_rounds_closes() {
    let mut s = Session::default();
    let corners = [
        ([-75., 65.], [-75., 75.], [-65., 75.], 0.19),
        ([65., 75.], [75., 75.], [75., 65.], 0.4),
        ([75., -65.], [75., -75.], [65., -75.], 0.5),
        ([-65., -75.], [-75., -75.], [-75., -65.], 0.7),
    ];
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    for (i, (start, apex, end, rho)) in corners.iter().enumerate() {
        run(&mut s, "sketch.conic", json!({"start": start, "apex": apex, "end": end, "rho": rho}));
        let next = corners[(i + 1) % 4].0;
        run(&mut s, "sketch.line", json!({"points": [end, next]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 55, "body_name": "Part"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -10}));
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Part"}]}));
    // The true area: the outline through the four rational quadratic Béziers (apex weight
    // rho / (1 - rho)), finely sampled, and the straight sides between them.
    let mut outline: Vec<[f64; 2]> = Vec::new();
    for (start, apex, end, rho) in corners {
        let w = rho / (1. - rho);
        for k in 0..=2000 {
            let t = f64::from(k) / 2000.;
            let (b0, b1, b2) = ((1. - t) * (1. - t), 2. * t * (1. - t) * w, t * t);
            let sum = b0 + b1 + b2;
            outline.push([(b0 * start[0] + b1 * apex[0] + b2 * end[0]) / sum, (b0 * start[1] + b1 * apex[1] + b2 * end[1]) / sum]);
        }
    }
    let n = outline.len();
    let exact = (0..n).map(|i| outline[i][0] * outline[(i + 1) % n][1] - outline[(i + 1) % n][0] * outline[i][1]).sum::<f64>().abs() / 2.;
    let si = inspect(&mut s);
    let profiles = si["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 1, "{}", si["profiles"]);
    let area = profiles[0]["area_mm2"].as_f64().unwrap();
    assert!((area - exact).abs() < exact * 2e-4, "area {area}, exact {exact}");
}

/// The silhouette of a letter-sized outline with small conic rounds, far from the origin, is one
/// closed outline (#14987). A round projected as two fitted arcs (or a line and an arc) left
/// their shared end 0.0003 to 0.001 mm apart, wider than profiles and Offset join ends, so the
/// projected outline of an extruded letter made no profile and could not be offset.
#[test]
fn the_silhouette_of_small_conic_rounds_far_out_closes() {
    for (rho, r, (cx, cz)) in [(0.5, 0.7, (-60., 250.)), (0.5, 0.4, (-140., 240.)), (0.45, 0.9, (90., -270.)), (0.5, 0.25, (200., 180.))] {
        let mut s = Session::default();
        let h = 6.0;
        // A square of side 2h round (cx, cz), each corner a conic round of size r.
        let corners = [
            ([cx - h, cz + h - r], [cx - h, cz + h], [cx - h + r, cz + h]),
            ([cx + h - r, cz + h], [cx + h, cz + h], [cx + h, cz + h - r]),
            ([cx + h, cz - h + r], [cx + h, cz - h], [cx + h - r, cz - h]),
            ([cx - h + r, cz - h], [cx - h, cz - h], [cx - h, cz - h + r]),
        ];
        run(&mut s, "sketch.create", json!({"plane": "YZ"}));
        for (i, (start, apex, end)) in corners.iter().enumerate() {
            run(&mut s, "sketch.conic", json!({"start": start, "apex": apex, "end": end, "rho": rho}));
            let next = corners[(i + 1) % 4].0;
            run(&mut s, "sketch.line", json!({"points": [end, next]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 100, "body_name": "Letter"}));
        run(&mut s, "sketch.create", json!({"plane": "YZ"}));
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Letter"}], "construction": false}));
        let si = inspect(&mut s);
        let profiles = si["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 1, "rho {rho}, round {r} at ({cx}, {cz}): {}", si["profiles"]);
    }
}

/// A second placement's body is projected where that placement puts it (#9957): a sketch sees
/// "Block (Part:2)" as the browser shows it, not only the first placement's "Block", on a plane
/// and on a face alike.
#[test]
fn a_second_placements_face_and_edge_project_where_it_is_placed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":40,"height":5,"body_name":"Plate"}));
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[50,0,5]}));
    let mut sketches = Vec::new();
    let picks = [
        (json!({"plane":"XY","offset":15}), json!({"body":"Block (Part:2)","face":[60,10,15]})),
        (json!({"plane":"XY","offset":15}), json!({"body":"Block (Part:2)","edge":[60,20,15]})),
        (json!({"plane":{"face":[90,35,5]},"project_edges":false}), json!({"body":"Block (Part:2)","face":[60,10,15]})),
    ];
    for (plane, pick) in picks {
        let id = run(&mut s, "sketch.create", plane)["sketch"].as_u64().unwrap();
        let projected = run(&mut s, "sketch.project", json!({"refs":[pick]}));
        assert_eq!(projected["links"].as_array().map(Vec::len), Some(1), "{projected}");
        run(&mut s, "sketch.finish", json!({}));
        sketches.push(id);
    }
    // Every projected point is on the copy (x 50..70, y from `y`), none on the original.
    let check = |s: &Session, y: f64| {
        let state = s.model.state();
        for id in &sketches {
            let ss = state.sketch(*id).unwrap();
            let sk = &ss.sketch;
            assert!(sk.links.iter().all(|l| !l.lost), "{:?}", sk.links);
            let points: Vec<_> =
                sk.links.iter().flat_map(|l| sk.link_points(&l.id)).filter_map(|p| sk.points.get(p)).map(|p| ss.plane.to_world(p.pos)).collect();
            assert!(!points.is_empty());
            assert!(points.iter().all(|p| p.x > 49.9 && p.x < 70.1 && p.y > y - 0.1 && p.y < y + 20.1), "sketch {id}, y {y}: {points:?}");
        }
    };
    check(&s, 0.0);
    // A design opened again, so rebuilt from its features, finds the copy as well.
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), 0.0);
    // Moving the copy moves what was projected from it.
    let first = s.doc.occurrences[0].id;
    let copy = s.doc.occurrences.iter().map(|o| o.id).find(|id| *id != first).unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":copy,"translate":[0,15,0],"capture":true}));
    check(&s, 15.0);
    // Renaming the part or the body: the links follow it. A link keeps the copy by its placement,
    // so it names the body by its own name and the copy by its occurrence.
    run(&mut s, "component.rename", json!({"component":part["component"],"name":"Housing"}));
    run(&mut s, "body.rename", json!({"body":"Block","name":"Base"}));
    let state = s.model.state();
    for l in &state.sketch(sketches[0]).unwrap().sketch.links {
        assert_eq!(l.source.bodies(), ["Base"], "{l:?}");
        assert_eq!(l.placement.as_ref().map(|p| p.source.clone()), Some(vec![copy]), "{l:?}");
    }
    check(&s, 15.0);
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), 15.0);
}

/// #13142: projected references can start as construction geometry, asked for per call or for
/// the whole session (a preference, kept for designs started and opened like `auto_project`).
#[test]
fn projected_references_can_start_as_construction() {
    let flags = |s: &mut Session| linked_curves(&inspect(s)).iter().map(|c| c["construction"] == true).collect::<Vec<_>>();
    let mut s = Session::default();
    box_part(&mut s);
    // Off (the default): the face loop is normal geometry and closes a profile.
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}}));
    let on_face = flags(&mut s);
    assert!(on_face.len() == 4 && on_face.iter().all(|c| !c), "{on_face:?}");
    assert_eq!(inspect(&mut s)["profiles"].as_array().map(Vec::len), Some(1));
    run(&mut s, "sketch.finish", json!({}));
    // Asked for in the call, and not.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [20, 0, 20]}], "construction": true}));
    assert_eq!(flags(&mut s), vec![true]);
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [40, 15, 20]}]}));
    assert_eq!(flags(&mut s), vec![true, false]);
    run(&mut s, "sketch.intersect", json!({"refs": [{"edge": [0, 0, 10]}], "construction": true}));
    let e = s.execute("sketch.project", &json!({"refs": [{"edge": [20, 30, 20]}], "construction": 1}));
    assert!(e.is_err(), "construction must be a boolean");
    run(&mut s, "sketch.finish", json!({}));
    // The session's preference: a sketch on a face starts with a construction loop and no
    // profile, and it holds for the next design; `construction: false` still asks for normal.
    s.project_construction = true;
    run(&mut s, "file.new", json!({}));
    assert!(s.project_construction, "file.new");
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 20]}}));
    let on_face = flags(&mut s);
    assert!(on_face.len() == 4 && on_face.iter().all(|c| *c), "{on_face:?}");
    assert_eq!(inspect(&mut s)["profiles"].as_array().map(Vec::len), Some(0));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [20, 0, 20]}]}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [40, 15, 20]}], "construction": false}));
    assert_eq!(flags(&mut s), vec![true, false]);
}

/// #13464: an imported mesh is one face with no edges, so Project on one of its faces projected
/// nothing. The pick now means the flat patch of triangles there: a box's top projects as its
/// rectangle, its side seen edge-on as a line, and the link keeps the pick's point (a mesh's face
/// name says nothing of the patch), so the sketch still builds once finished.
#[test]
fn a_face_of_an_imported_mesh_projects_its_flat_patch() {
    let dir = std::env::temp_dir().join(format!("solidcraft-project-mesh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("box.stl");
    let mut src = Session::default();
    run(&mut src, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
    run(&mut src, "file.export_stl", json!({"path": stl.to_string_lossy()}));

    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let body = s.model.state().bodies[0].name.clone();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20}));
    run(&mut s, "sketch.project", json!({"refs": [{"body": body, "face": [10, 5, 5]}]}));
    let si = inspect(&mut s);
    let lines = linked_curves(&si);
    assert_eq!(lines.len(), 4, "{si}");
    let mut corners: Vec<(i64, i64)> = lines
        .iter()
        .flat_map(|c| [&c["start_at"], &c["end_at"]])
        .map(|p| ((p[0].as_f64().unwrap() * 1e6).round() as i64, (p[1].as_f64().unwrap() * 1e6).round() as i64))
        .collect();
    corners.sort_unstable();
    corners.dedup();
    assert_eq!(corners, [(0, 0), (0, 10_000_000), (20_000_000, 0), (20_000_000, 10_000_000)], "{si}");
    assert!(s.active_sketch.is_some());
    run(&mut s, "sketch.finish", json!({}));
    let failing: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failing.is_empty(), "{failing:?}");

    // A side seen edge-on: the line it makes.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20}));
    run(&mut s, "sketch.project", json!({"refs": [{"body": body, "face": [10, 0, 2.5]}]}));
    assert_eq!(linked_curves(&inspect(&mut s)).len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

/// #13464: on a sketch plane at a slant to the face, a flat patch's polygon keeps its straight
/// sides. A rectangle's four corners and a triangle's three always lie on one circle, so they must
/// not be taken for a circle seen at a slant (an ellipse); a tessellated circle still is one.
#[test]
fn a_mesh_face_keeps_its_straight_sides_on_a_slanted_plane() {
    let dir = std::env::temp_dir().join(format!("solidcraft-project-mesh-slant-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut src = Session::default();
    run(&mut src, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "box"}));
    run(&mut src, "sketch.create", json!({"plane": "XY"}));
    run(&mut src, "sketch.line", json!({"points": [[30, 0], [42, 0], [34, 9], [30, 0]]}));
    run(&mut src, "sketch.finish", json!({}));
    let sketch = src.doc.features.last().unwrap().id;
    run(&mut src, "solid.extrude", json!({"sketch": sketch, "distance": 5, "body_name": "tri"}));
    run(&mut src, "solid.cylinder", json!({"base": [60, 0, 0], "radius": 7, "height": 5}));
    let mut stls = Vec::new();
    for body in src.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>() {
        let path = dir.join(format!("{body}.stl"));
        run(&mut src, "file.export_stl", json!({"path": path.to_string_lossy(), "bodies": [body]}));
        stls.push(path);
    }

    let mut s = Session::default();
    for stl in &stls {
        run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    }
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "30 deg", "name": "Tilt"}));
    let kinds = |s: &mut Session, body: &str, at: [f64; 3]| -> Vec<String> {
        run(s, "sketch.create", json!({"plane": "Tilt"}));
        run(s, "sketch.project", json!({"refs": [{"body": body, "face": at}]}));
        let kinds = linked_curves(&inspect(s)).iter().map(|c| c["type"].as_str().unwrap_or("").to_string()).collect();
        run(s, "sketch.finish", json!({}));
        kinds
    };
    assert_eq!(kinds(&mut s, &names[0], [10., 5., 5.]), ["line"; 4], "the box's top is a rectangle");
    assert_eq!(kinds(&mut s, &names[1], [35., 3., 5.]), ["line"; 3], "the prism's top is a triangle");
    let round = kinds(&mut s, &names[2], [60., 0., 5.]);
    assert_eq!(round.len(), 1, "the cylinder's top is one curve: {round:?}");
    assert_eq!(round[0], "ellipse", "the cylinder's round top, seen at a slant: {round:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A component's origin axis, as the Browser names it (`o:<id>/origin/Z`), projects into a sketch of
/// another component as its line, where that component now stands (#15086).
#[test]
fn a_component_origin_axis_projects_where_the_component_stands() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Anchor"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.create", json!({"name": "Part", "parent": 0}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "operation": "new"}));
    let anchor_component = s.doc.find_component("Anchor").unwrap();
    let anchor = s.doc.occurrence_of(anchor_component).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": anchor, "translate": [100, 0, 0], "move_grounded": true}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"axis": format!("o:{anchor}/origin/Z")}]}));
    let line = r["links"][0]["curves"][0].clone();
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == line).cloned().unwrap();
    let n = |v: &Value| v.as_f64().unwrap();
    let (x0, x1, length) = (n(&c["start_at"][0]), n(&c["end_at"][0]), (n(&c["end_at"][1]) - n(&c["start_at"][1])).abs());
    assert!((x0 - 100.0).abs() < 1e-6 && (x1 - 100.0).abs() < 1e-6 && length > 10.0, "{x0} {x1} {length}");
    // A sketch made after the component moved again reads where it stands now.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": anchor, "translate": [150, 0, 0], "move_grounded": true}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"axis": format!("o:{anchor}/origin/Z")}]}));
    let line = r["links"][0]["curves"][0].clone();
    let si = inspect(&mut s);
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == line).cloned().unwrap();
    assert!((n(&c["start_at"][0]) - 250.0).abs() < 1e-6, "a new projection reads the current placement: {}", n(&c["start_at"][0]));
    // A key that names no component origin is still refused, with the existing message.
    let err = s.execute("sketch.project", &json!({"refs": [{"axis": "o:9999/origin/Z"}]})).unwrap_err().to_string();
    assert!(err.contains("unknown axis"), "{err}");
}

/// A part (not grounded) holding 40 x 20 x 10 block `Block` extruded from rectangle `Base` (`l1`
/// its front side, y = 0) and a second block `Block2` at x = 60, a construction plane Guide 30
/// off XZ, sketch Outline on it projecting both blocks' front faces beside a circle of its own,
/// and Peg extruded from that circle. Returns (session, Outline, Block's link, Block2's link).
fn part_with_outline() -> (Session, u64, String, String) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Base","distance":10,"body_name":"Block"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base2"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[60,0],"p1":[100,20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Base2","distance":10,"body_name":"Block2"}));
    run(&mut s, "construct.plane.offset", json!({"base":"XZ","offset":30,"name":"Guide"}));
    let outline = run(&mut s, "sketch.create", json!({"plane":"Guide","name":"Outline"}))["sketch"].as_u64().unwrap();
    let link = |r: Value| r["links"][0]["link"].as_str().unwrap().to_string();
    let front = link(run(&mut s, "sketch.project", json!({"refs":[{"face":[20,0,5],"body":"Block"}]})));
    let other = link(run(&mut s, "sketch.project", json!({"refs":[{"face":[80,0,5],"body":"Block2"}]})));
    let circle = run(&mut s, "sketch.circle.center", json!({"center":[50,5],"radius":3}))["created"]["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Outline","profiles":[{"curves":[circle]}],"distance":5,"name":"Peg"}));
    run(&mut s, "component.activate", json!({"component":0}));
    assert_eq!(s.model.result(outline).unwrap().error, None);
    assert!(s.doc.sketch(outline).unwrap().link(&front).unwrap().face_name.is_some(), "kept by the face's name");
    (s, outline, front, other)
}

/// The block's front side drawn again: its face takes a new name, so Outline's projection of it
/// finds nothing. Returns the name it was kept by.
fn redraw_front(s: &mut Session, outline: u64, front: &str) -> String {
    let name = s.doc.sketch(outline).unwrap().link(front).unwrap().face_name.clone().unwrap();
    run(s, "sketch.edit", json!({"sketch":"Base"}));
    run(s, "sketch.delete", json!({"entities":["l1"]}));
    run(s, "sketch.line", json!({"points":[[0,0],[40,0]]}));
    run(s, "sketch.finish", json!({}));
    name
}

/// The curves of link `link` in `sketch` as the design stores them: `curves l1, l2, l3, l4`.
fn curves_named(s: &Session, sketch: u64, link: &str) -> String {
    let sk = s.doc.sketch(sketch).unwrap();
    let ids: Vec<&str> = sk.link_curves(link).into_iter().map(|c| sk.curves[c].id.as_str()).collect();
    format!("curves {}", ids.join(", "))
}

/// The error of the feature with this name.
fn error_of(s: &Session, name: &str) -> Option<String> {
    s.model.result(s.doc.find_feature(name).unwrap().id).and_then(|r| r.error.clone())
}

#[test]
fn a_sketch_whose_projected_face_lost_its_name_says_which_projection_and_how_to_fix_it() {
    let (mut s, outline, front, _) = part_with_outline();
    let name = redraw_front(&mut s, outline, &front);
    let curves = curves_named(&s, outline, &front);
    // The extrude after Base made the face: the message names it as where to look.
    let block = s.doc.features.iter().position(|f| f.name == "Base").and_then(|i| s.doc.features.get(i + 1)).map(|f| f.name.clone()).unwrap();
    assert_eq!(
        error_of(&s, "Outline").as_deref(),
        Some(format!("Outline: projected face of Block ({curves}; made by {block}) is lost; delete the projection or project it again").as_str())
    );
    assert!(!error_of(&s, "Outline").unwrap().contains(&name), "the persistent name is not shown");
    let lost = s.model.result(outline).and_then(|r| r.lost_projections.clone()).unwrap();
    assert_eq!(lost.iter().map(|l| (l.link.as_str(), l.name.as_str())).collect::<Vec<_>>(), [(front.as_str(), name.as_str())]);
    assert!(error_of(&s, "Peg").is_some_and(|e| e.contains("Outline")), "{:?}", error_of(&s, "Peg"));
    assert!(s.model.result(s.doc.find_feature("Peg").unwrap().id).unwrap().lost_projections.is_none(), "only the sketch lost them");
    // As the message says: the lost projection deleted, the sketch and the peg build again.
    let projected: Vec<String> = curves.trim_start_matches("curves ").split(", ").map(str::to_string).collect();
    run(&mut s, "sketch.edit", json!({"sketch":outline}));
    run(&mut s, "sketch.delete", json!({"entities":projected}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(error_of(&s, "Outline"), None);
    assert_eq!(error_of(&s, "Peg"), None);
}

/// Redefine Sketch Plane on a sketch that fails only for lost projections changes the plane; the
/// sketch then fails as before, for the same projection, and so does the feature built on it.
#[test]
fn a_sketch_failing_for_lost_projections_takes_a_new_plane_and_still_fails_for_them() {
    let (mut s, outline, front, _) = part_with_outline();
    redraw_front(&mut s, outline, &front);
    let failed = error_of(&s, "Outline").unwrap();
    let plane = |s: &Session| {
        let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(outline).unwrap().kind else { panic!("not a sketch") };
        serde_json::to_value(plane).unwrap()
    };
    let before = plane(&s);
    run(&mut s, "sketch.redefine", json!({"sketch":outline,"plane":"XZ"}));
    assert_ne!(plane(&s), before, "the plane changed");
    assert_eq!(error_of(&s, "Outline"), Some(failed.clone()), "the same projection is lost");
    assert!(error_of(&s, "Peg").is_some());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(plane(&s), before);
    assert_eq!(error_of(&s, "Outline"), Some(failed.clone()));
    // With the timeline rolled back to before the sketch: the plane is checked as at the sketch.
    let index = s.doc.feature_index(outline).unwrap();
    run(&mut s, "timeline.roll_to", json!({"position": index}));
    assert_eq!(error_of(&s, "Outline"), None, "rolled back");
    run(&mut s, "sketch.redefine", json!({"sketch":outline,"plane":"XZ"}));
    assert_ne!(plane(&s), before);
    run(&mut s, "timeline.roll_to", json!({}));
    assert_eq!(error_of(&s, "Outline"), Some(failed));
}

/// A plane is refused when the sketch would fail on it for a projection it did not lose on its
/// old one: the projections it loses on the new plane must be among the old plane's.
#[test]
fn a_new_plane_is_judged_by_the_projections_the_old_one_lost() {
    let (mut s, outline, front, _) = part_with_outline();
    redraw_front(&mut s, outline, &front);
    assert!(crate::cmd::browser::only_lost_before(&s.model.clone(), &s, outline), "the same projection lost");
    let mut before = s.model.clone();
    let index = before.results.iter().position(|r| r.id == outline).unwrap();
    before.results[index].lost_projections = Some(std::sync::Arc::new(Vec::new()));
    assert!(!crate::cmd::browser::only_lost_before(&before, &s, outline), "the front face's projection was not lost before");
    before.results[index].error = None;
    before.results[index].lost_projections = None;
    assert!(!crate::cmd::browser::only_lost_before(&before, &s, outline), "the sketch built before");
}

/// A sketch that fails for a lost projection and, past its projections, for a dimension of its
/// own is refused a new plane: on it, it would still fail for more than the lost projection.
#[test]
fn a_new_plane_is_refused_when_the_sketch_fails_for_more_than_lost_projections() {
    let (mut s, outline, front, _) = part_with_outline();
    run(&mut s, "parameters.add", json!({"name":"rim","expression":"3 mm"}));
    let part = s.doc.occurrences.iter().find(|o| o.name.starts_with("Part")).unwrap().clone();
    run(&mut s, "component.activate", json!({"component":part.component,"occurrence":part.id,"path":[part.id]}));
    run(&mut s, "sketch.edit", json!({"sketch":outline}));
    let circle = s.doc.sketch(outline).unwrap().curves.iter().find(|c| c.link.is_none()).unwrap().id.clone();
    run(&mut s, "sketch.dimension", json!({"entities":[circle],"type":"radius","value":"rim"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));
    redraw_front(&mut s, outline, &front);
    run(&mut s, "parameters.change", json!({"name":"rim","expression":"-3 mm"}));
    let failed = error_of(&s, "Outline").unwrap();
    assert!(failed.contains("projected face of Block"), "the lost projection is what it says: {failed}");
    assert!(s.model.failed_sketch_shown(&s.doc, outline).is_none(), "it fails past its projections too");
    let before = s.doc.to_json();
    let e = s.execute("sketch.redefine", &json!({"sketch":outline,"plane":"XZ"})).unwrap_err().to_string();
    assert!(e.contains("projected face of Block"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A sketch whose own plane, a face, was made again with the face it projects: it fails on its
/// plane before it reaches the projection. A new plane is taken, and the sketch then fails for
/// the projection (a name is looked up on its body, never on the plane).
#[test]
fn a_sketch_whose_plane_and_projection_were_lost_takes_a_new_plane() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"Original"}));
    let top = s
        .model
        .state()
        .body("Base")
        .unwrap()
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99))
        .unwrap()
        .index;
    let id = run(&mut s, "sketch.create", json!({"plane":{"face":[5,5,10],"body":"Base","index":top},"project_edges":false,"name":"Cap"}))["sketch"]
        .as_u64()
        .unwrap();
    run(&mut s, "sketch.project", json!({"refs":[{"face":[5,0,5],"body":"Base"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.suppress", json!({"feature":"Original","suppressed":true}));
    run(&mut s, "timeline.rollback", json!({"position":1}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":30,"body_name":"Base","name":"Replacement"}));
    run(&mut s, "timeline.rollback", json!({}));
    let failed = s.model.result(id).unwrap();
    assert!(failed.error.is_some() && failed.lost_projections.is_none(), "its plane fails first: {:?}", failed.error);
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":"XZ"}));
    let lost = s.model.result(id).and_then(|r| r.lost_projections.clone()).expect("now it fails for its projection");
    assert_eq!(lost.len(), 1);
    assert!(s.model.failed_sketch_shown(&s.doc, id).is_some());
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.result(id).unwrap().lost_projections.is_none(), "undone, its plane fails again");
}

/// A sketch failing only for lost projections is shown placed where its component puts it, its
/// lost projection marked, from a list no command reads: neither the model nor the world has it,
/// and a new feature can't use its profiles.
#[test]
fn a_sketch_failing_for_lost_projections_is_shown_where_it_is_and_never_used() {
    let (mut s, outline, front, other) = part_with_outline();
    redraw_front(&mut s, outline, &front);
    let part = s.doc.occurrences.iter().find(|o| o.name.starts_with("Part")).unwrap().id;
    let shown = |s: &Session| s.sketches_placed(s.model.failed_sketch_shown(&s.doc, outline).into_iter().collect()).unwrap();
    let first = shown(&s);
    let [ss] = first.as_slice() else { panic!("{} shown", first.len()) };
    assert!(ss.sketch.link(&front).unwrap().lost);
    assert!(!ss.sketch.link(&other).unwrap().lost);
    assert!(ss.sketch.curves.len() > ss.sketch.link_curves(&front).len(), "the rest of the sketch is there too");
    assert!((ss.plane.origin.y.abs() - 30.0).abs() < 1e-6, "on Guide: {:?}", ss.plane.origin);
    run(&mut s, "occurrence.move", json!({"occurrence":part,"translate":[0,0,15]}));
    let moved = shown(&s);
    assert!((moved[0].plane.origin.z - ss.plane.origin.z - 15.0).abs() < 1e-6, "{:?} {:?}", moved[0].plane.origin, ss.plane.origin);
    assert!(s.model.state().sketch(outline).is_none());
    assert!(s.world_state().unwrap().sketch(outline).is_none());
    let features = s.doc.features.len();
    assert!(s.execute("solid.extrude", &json!({"sketch":"Outline","distance":3,"name":"More"})).is_err());
    assert_eq!(s.doc.features.len(), features);
    // Built again (its lost projection deleted), it is the model's own and nothing to place.
    let sk = s.doc.sketch(outline).unwrap();
    let projected: Vec<String> = sk.link_curves(&front).into_iter().map(|c| sk.curves[c].id.clone()).collect();
    run(&mut s, "sketch.edit", json!({"sketch":outline}));
    run(&mut s, "sketch.delete", json!({"entities":projected}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(error_of(&s, "Outline"), None);
    assert!(shown(&s).is_empty());
    assert!(s.model.state().sketch(outline).is_some());
}

/// The active sketch holds at least two linked arcs or circles, each of `radius` about `center`
/// (sketch coordinates): the projected rim of a round hole.
fn assert_rim(s: &mut Session, radius: f64, center: [f64; 2]) {
    let si = inspect(s);
    let arcs: Vec<Value> = linked_curves(&si).into_iter().filter(|c| c["type"] == "arc" || c["type"] == "circle").collect();
    assert_eq!(arcs.len(), 1, "the opening is one full circle, got {si}");
    for c in &arcs {
        let r = c["radius"].as_f64().unwrap_or(f64::NAN);
        assert!((r - radius).abs() < 1e-4, "{c}");
        let at = &c["center_at"];
        assert!((at[0].as_f64().unwrap_or(f64::NAN) - center[0]).abs() < 1e-4, "{c}");
        assert!((at[1].as_f64().unwrap_or(f64::NAN) - center[1]).abs() < 1e-4, "{c}");
        assert!(c["link"].as_str().is_some(), "{c}");
    }
}

/// A click in a hole hits no face. The ray through the opening still names the rim, and
/// projecting those edges draws the circle. A large hole is too far from every face for a
/// point dropped in the opening to resolve, which is why the rim has to be found as a loop.
#[test]
fn a_ray_through_a_hole_opening_projects_its_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 10, "depth": 20}));
    let st = s.model.state();
    let down = cad_values::Vec3::new(0.0, 0.0, -1.0);
    let rim = solidcraft_doc::project::hole_rim_along_ray(&st, cad_values::Vec3::new(20.0, 15.0, 80.0), down, |_| true)
        .expect("the ray through the opening names the rim");
    // SMLib holds a full round rim as one edge; a kernel that splits it holds two halves.
    assert!(matches!(rim.edges.len(), 1 | 2), "{rim:?}");
    assert!(rim.at.dist(cad_values::Vec3::new(20.0, 15.0, 20.0)) < 1e-4, "{rim:?}");
    let angled = cad_values::Vec3::new(0.0, 45.0, -30.0);
    let from_side = solidcraft_doc::project::hole_rim_along_ray(&st, cad_values::Vec3::new(20.0, -30.0, 50.0), angled, |_| true);
    assert!(from_side.as_ref().is_some_and(|r| matches!(r.edges.len(), 1 | 2)), "{from_side:?}");
    assert!(solidcraft_doc::project::hole_rim_along_ray(&st, cad_values::Vec3::new(5.0, 5.0, 80.0), down, |_| true).is_none());
    assert!(
        solidcraft_doc::project::hole_rim_along_ray(&st, cad_values::Vec3::new(20.0, 15.0, 80.0), cad_values::Vec3::new(0.0, 0.0, 1.0), |_| { true })
            .is_none()
    );
    assert!(solidcraft_doc::project::hole_rim_along_ray(&st, cad_values::Vec3::new(20.0, 15.0, 80.0), down, |_| false).is_none());
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30}));
    let refs: Vec<Value> = rim.edges.iter().map(|p| json!({"edge": [p.x, p.y, p.z], "body": rim.body})).collect();
    let projected = run(&mut s, "sketch.project", json!({"refs": refs}));
    assert_eq!(projected["links"].as_array().map(|a| a.len()), Some(rim.edges.len()), "{projected}");
    assert_rim(&mut s, 5.0, [20.0, 15.0]);

    // Diameter 80 in a 100 plate: the opening's centre is farther from every face than
    // sketch.project will travel to find one, so a point dropped there is not a face.
    let mut wide = Session::default();
    run(&mut wide, "solid.box", json!({"length": 100, "width": 100, "height": 10}));
    run(&mut wide, "solid.hole", json!({"position": [50, 50, 10], "diameter": 80, "depth": 10}));
    let st = wide.model.state();
    run(&mut wide, "sketch.create", json!({"plane": "XY", "offset": 20}));
    let err = wide.execute("sketch.project", &json!({"refs": [{"face": [50.0, 50.0, 10.0]}]})).expect_err("a point in a large opening is not a face");
    let msg = err.to_string();
    assert!(msg.contains("the face no longer exists"), "{msg}");
    assert!(!msg.contains("no sketch is being edited"), "{msg}");
    let rim = solidcraft_doc::project::hole_rim_along_ray(&st, cad_values::Vec3::new(50.0, 50.0, 40.0), down, |_| true).expect("large opening");
    // SMLib holds a full round rim as one edge; a kernel that splits it holds two halves.
    assert!(matches!(rim.edges.len(), 1 | 2), "{rim:?}");
    let refs: Vec<Value> = rim.edges.iter().map(|p| json!({"edge": [p.x, p.y, p.z], "body": rim.body})).collect();
    run(&mut wide, "sketch.project", json!({"refs": refs}));
    assert_rim(&mut wide, 40.0, [50.0, 50.0]);

    // A displayed occurrence can share its definition's mesh. The exact B-rep it places is the
    // one the ray meets, in the displayed body's world position, not back at the definition.
    let mut placed = Session::default();
    run(&mut placed, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut placed, "solid.hole", json!({"position": [20, 15, 20], "diameter": 10, "depth": 20}));
    let part = run(&mut placed, "component.create", json!({"name": "Part", "parent": 0, "grounded": false}));
    let occurrence = part["occurrence"].as_u64().unwrap();
    assert_eq!(placed.world_state().unwrap().bodies.len(), 1);
    // Put all features in the part before placing it, retaining its geometry in world coordinates.
    let features: Vec<u64> = placed.doc.features.iter().map(|f| f.id).collect();
    run(&mut placed, "component.move_features", json!({"features": features, "component": part["component"]}));
    assert_eq!(placed.world_state().unwrap().bodies.len(), 1);
    run(
        &mut placed,
        "occurrence.move",
        json!({"occurrence": occurrence, "translate": [100, 250, 40], "axis": [0, 0, 1], "angle": "90 deg", "space": "world"}),
    );
    let st = placed.world_state().unwrap();
    let body = st.bodies.first().expect("the placed part");
    let rim = solidcraft_doc::project::hole_rim_along_ray(&st, cad_values::Vec3::new(85.0, 270.0, 180.0), down, |_| true);
    let rim = rim.expect("a ray through the moved opening names its rim");
    assert_eq!(rim.body, body.name);
    assert!(rim.at.dist(cad_values::Vec3::new(85.0, 270.0, 60.0)) < 1e-4, "{rim:?}");
    assert!(rim.edges.iter().all(|p| (p.z - 60.0).abs() < 1e-4 && (p.z - 60.0).abs() + rim.at.dist(*p) > 0.0), "{rim:?}");
}

/// Moving a sketch onto a parallel plane lifts it along the planes' normal: every point keeps
/// its world x and y, and only z changes. A sketch on XY holding the projected outline of a
/// 60 x 80 x 15 block's top face and a spline whose ends lie on two of those projected lines,
/// redefined onto the midplane between the block's top and bottom: today the spline keeps its
/// sketch coordinates on the midplane's own origin (the face centre), so it shifts by (30, 40)
/// and its ends slide along the lines ([T-181](https://tickets.solidcraft.io/t/181), #18260).
#[test]
fn redefining_a_sketch_onto_a_parallel_plane_keeps_its_points_where_they_were() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 80, "height": 15, "body_name": "Tray"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Wave"}));
    run(&mut s, "sketch.project", json!({"refs": [{"face": [30, 40, 15], "body": "Tray"}]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 30], [20, 45], [40, 25], [60, 50]]}));
    // The spline's ends on the projected sides x = 0 and x = 60.
    let created = run(&mut s, "sketch.inspect", json!({"sketch": "Wave"}));
    let spline = created["curves"].as_array().unwrap().iter().find(|c| c["type"] == "spline").unwrap().clone();
    let ends = spline["points"].as_array().unwrap();
    let side = |x: f64| {
        created["curves"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["type"] == "line" && c["start_at"][0].as_f64() == Some(x) && c["end_at"][0].as_f64() == Some(x))
            .unwrap()["id"]
            .clone()
    };
    run(&mut s, "sketch.constraint.coincident", json!({"a": ends[0], "b": side(0.0)}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": ends[ends.len() - 1], "b": side(60.0)}));
    run(&mut s, "sketch.finish", json!({}));
    let world = |s: &mut Session| -> std::collections::BTreeMap<String, [f64; 3]> {
        run(s, "sketch.inspect", json!({"sketch": "Wave"}))["points"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["id"] != "origin")
            .map(|p| (p["id"].as_str().unwrap().to_string(), [0, 1, 2].map(|i| p["world"][i].as_f64().unwrap())))
            .collect()
    };
    let before = world(&mut s);
    run(&mut s, "construct.plane.midplane", json!({"a": {"face": [30, 40, 15]}, "b": {"face": [30, 40, 0]}, "name": "Mid"}));
    run(&mut s, "sketch.redefine", json!({"sketch": "Wave", "plane": "Mid"}));
    let after = world(&mut s);
    assert_eq!(before.keys().collect::<Vec<_>>(), after.keys().collect::<Vec<_>>());
    for (id, [x, y, z]) in &before {
        let [x2, y2, z2] = after[id];
        assert!(z.abs() < 1e-9 && (z2 - 7.5).abs() < 1e-9, "{id}: z {z} -> {z2}");
        assert!((x2 - x).abs() < 1e-6 && (y2 - y).abs() < 1e-6, "{id}: ({x}, {y}) -> ({x2}, {y2})");
    }
}

#[test]
fn an_edge_point_on_edges_of_two_bodies_is_refused_unless_a_body_is_named() {
    // #20504: A and B share the edge line x = 0, z = 10; a point on it named no body and the
    // sketch silently followed A's 20 mm edge.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20, "width":20, "height":10, "corner":[0,0,0], "name":"BoxA", "operation":"new", "body_name":"A"}));
    run(&mut s, "solid.box", json!({"length":30, "width":10, "height":10, "corner":[0,0,0], "name":"BoxB", "operation":"new", "body_name":"B"}));
    run(&mut s, "sketch.create", json!({"plane":{"face":[25,5,10]}, "project_edges":false, "name":"OnB"}));
    let e = s.execute("sketch.project", &json!({"refs":[{"edge":[0,5,10]}]})).expect_err("a point on edges of A and B is ambiguous").to_string();
    assert!(e.contains("lies on edges of 2 bodies") && e.contains('A') && e.contains('B') && e.contains("project"), "{e}");
    run(&mut s, "sketch.project", json!({"refs":[{"edge":[0,5,10], "body":"B"}]}));
    // An edge only one body has is still found without a name.
    run(&mut s, "sketch.project", json!({"refs":[{"edge":[30,5,10]}]}));
    let links = linked_curves(&inspect(&mut s));
    assert_eq!(links.len(), 2, "{links:?}");
}

#[test]
fn an_edge_point_is_owned_by_the_body_placed_there_not_one_with_the_same_local_edge() {
    // #20504 review: two parts with the same box at their own origins, the second placed 30 mm
    // along x. Only the first has an edge at [0, 5, 10] where they are placed, so the point is
    // its edge, not one on edges of two bodies.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "PartA", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "component.create", json!({"name": "PartB", "parent": "root", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "PartB", "translate": [30, 0, 0], "capture": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [0, 5, 10]}]}));
    let links = linked_curves(&inspect(&mut s));
    assert_eq!(links.len(), 1, "{links:?}");
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    assert!(matches!(&sk.links[0].source, solidcraft_sketch::LinkSource::Edge { body, .. } if body.contains('A')), "{:?}", sk.links[0].source);
}

#[test]
fn an_edge_point_without_a_body_keeps_the_one_body_whose_edge_it_is() {
    // #20504 review: [0, 5, 10] lies on an edge of A and inside B's top face. B comes first and
    // its face is as near as A's, so looking the body up by the nearest face took B and projected
    // B's edge 5 mm away. The one body with an edge there is A.
    let mut s = Session::default();
    run(
        &mut s,
        "solid.box",
        json!({"length": 30, "width": 20, "height": 10, "corner": [-10, 0, 0], "name": "BoxB", "operation": "new", "body_name": "B"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "name": "BoxA", "operation": "new", "body_name": "A"}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [0, 5, 10]}]}));
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    assert!(matches!(&sk.links[0].source, solidcraft_sketch::LinkSource::Edge { body, .. } if body == "A"), "{:?}", sk.links[0].source);
}

/// #20503: on a face sketch, a rectangle with sides on the face's projected outline is picked by
/// its own four curves. Each piece where a drawn side lies on a projected edge was named after the
/// projected curve only, so the drawn curves bounded no profile.
#[test]
fn a_rectangle_with_sides_on_the_projected_face_outline_is_picked_by_its_own_curves() {
    for (corner, far, sides_on_outline) in [([2.0, 2.0], [10.0, 18.0], 0), ([0.0, 2.0], [10.0, 18.0], 1), ([0.0, 0.0], [10.0, 20.0], 3)] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "name": "Box1", "operation": "new", "body_name": "Plate"}),
        );
        run(&mut s, "sketch.create", json!({"plane": {"face": [20, 10, 10]}, "name": "Top"}));
        let curves = run(&mut s, "sketch.rectangle.two_point", json!({"p0": corner, "p1": far}))["curves"].clone();
        run(&mut s, "sketch.finish", json!({}));
        s.execute(
            "solid.extrude",
            &json!({"sketch": "Top", "profiles": [{"curves": curves}], "distance": 5, "operation": "new", "name": "Boss", "body_name": "Boss"}),
        )
        .unwrap_or_else(|e| panic!("{sides_on_outline} sides on the outline: {e}"));
        let boss = s.model.state().body("Boss").unwrap().body.clone();
        let volume = solidcraft_kernel::measure(&boss).unwrap().volume;
        let want = (far[0] - corner[0]) * (far[1] - corner[1]) * 5.0;
        assert!((volume - want).abs() < 1e-6 * want, "{sides_on_outline} sides on the outline: {volume} vs {want}");
    }
}

/// A 40 × 30 × 10 box and a sketch on its top face with the face projected. Returns the
/// session, the sketch, the projected top edge along y = 0 and the projected corner (40, 0).
fn projected_top() -> (Session, u64, String, String) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"B"}));
    let id = run(&mut s, "sketch.create", json!({"plane":"XY","offset":10}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs":[{"body":"B","face":[5,5,10]}]}));
    let sk = s.doc.sketch(id).unwrap();
    let edge = sk
        .curves
        .iter()
        .enumerate()
        .find(|(i, c)| {
            c.link.is_some()
                && matches!(sk.curve_link_geom(*i), Some(solidcraft_sketch::LinkGeom::Line(a, b)) if a.y.abs() < 1e-9 && b.y.abs() < 1e-9)
        })
        .unwrap()
        .1
        .id
        .clone();
    let corner = sk.points.iter().find(|p| p.link.is_some() && (p.pos.x - 40.0).abs() < 1e-9 && p.pos.y.abs() < 1e-9).unwrap().id.clone();
    (s, id, edge, corner)
}

#[test]
fn constraints_on_a_projection_survive_a_rebuild_of_its_source() {
    let (mut s, id, edge, corner) = projected_top();
    run(&mut s, "sketch.point", json!({"point":[12,3],"id":"on_edge"}));
    run(&mut s, "sketch.point", json!({"point":[38,2],"id":"at_corner"}));
    let kept = run(&mut s, "sketch.constraint.coincident", json!({"a":"on_edge","b":edge}))["constraint"].as_str().unwrap().to_string();
    let lost = run(&mut s, "sketch.constraint.coincident", json!({"a":"at_corner","b":corner}))["constraint"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    // A chamfer on the corner's vertical edge, moved before the sketch: the face changes shape.
    let chamfer = run(&mut s, "solid.chamfer", json!({"edges":[[40,0,5]],"distance":2}))["feature"].as_u64().unwrap();
    let at = s.doc.features.iter().position(|f| f.id == id).unwrap();
    run(&mut s, "timeline.reorder", json!({"feature":chamfer,"position":at}));
    let state = s.model.state();
    let sk = &state.sketch(id).unwrap().sketch;
    assert!(sk.constraints.iter().any(|c| c.id == kept), "the point stays on the shortened edge");
    assert!(!sk.constraints.iter().any(|c| c.id == lost), "the corner is gone");
    let p = sk.point(sk.point_index("on_edge").unwrap()).unwrap();
    assert!(p.y.abs() < 1e-6, "{p:?}");
    let warning = s.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warning.contains(&lost) && warning.contains("removed 1 constraint"), "{warning}");
}

#[test]
fn consistent_projection_constraints_keep_main_default_and_allow_explicit_refusal() {
    for coincident in [false, true] {
        for policy in [None, Some("keep"), Some("refuse")] {
            let (mut s, id, edge, corner) = projected_top();
            let mut params = if coincident { json!({"a":corner,"b":edge}) } else { json!({"line":edge,"mode":"horizontal"}) };
            if let Some(policy) = policy {
                params["if_redundant"] = json!(policy);
            }
            let cmd = if coincident { "sketch.constraint.coincident" } else { "sketch.constraint.horizontal_vertical" };
            let before = serde_json::to_value(s.doc.sketch(id).unwrap()).unwrap();
            let count = s.doc.sketch(id).unwrap().constraints.len();
            let result = s.execute(cmd, &params);
            if policy == Some("refuse") {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("only between projections"), "{cmd}: {error}");
                assert_eq!(serde_json::to_value(s.doc.sketch(id).unwrap()).unwrap(), before, "refusal leaves the sketch unchanged");
            } else {
                let result = result.unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
                assert_eq!(result["redundant"], true, "{cmd}: {result}");
                assert_eq!(s.doc.sketch(id).unwrap().constraints.len(), count + 1);
                assert!(s.doc.sketch(id).unwrap().constraints.iter().any(|c| c.id == result["constraint"].as_str().unwrap()));
                let after = serde_json::to_value(s.doc.sketch(id).unwrap()).unwrap();
                assert_eq!(after["points"], before["points"], "redundancy does not move projected points");
                assert_eq!(after["curves"], before["curves"], "redundancy does not alter projected curves");
                assert_eq!(after["links"], before["links"]);
            }
        }
    }
}

#[test]
fn conflicting_projection_constraints_are_refused_with_default_keep_and_explicit_refuse() {
    for coincident in [false, true] {
        for policy in [None, Some("keep"), Some("refuse")] {
            let (mut s, id, edge, corner) = projected_top();
            let other = s
                .doc
                .sketch(id)
                .unwrap()
                .points
                .iter()
                .find(|p| p.link.is_some() && p.pos.x.abs() < 1e-9 && (p.pos.y - 30.0).abs() < 1e-9)
                .unwrap()
                .id
                .clone();
            let mut params = if coincident { json!({"a":corner,"b":other}) } else { json!({"line":edge,"mode":"vertical"}) };
            if let Some(policy) = policy {
                params["if_redundant"] = json!(policy);
            }
            let cmd = if coincident { "sketch.constraint.coincident" } else { "sketch.constraint.horizontal_vertical" };
            let before = serde_json::to_value(s.doc.sketch(id).unwrap()).unwrap();
            let error = s.execute(cmd, &params).unwrap_err().to_string();
            if policy == Some("refuse") {
                assert!(error.contains("only between projections"), "{cmd}: {error}");
            } else {
                assert!(error.contains("conflict"), "{cmd}: {error}");
            }
            assert_eq!(serde_json::to_value(s.doc.sketch(id).unwrap()).unwrap(), before, "conflict leaves geometry, links and constraints unchanged");
        }
    }
}

#[test]
fn projection_and_fixed_point_coincidence_preserves_default_keep_but_refuses_conflicts() {
    for conflict in [false, true] {
        for refuse in [false, true] {
            let (mut s, id, _, corner) = projected_top();
            run(&mut s, "sketch.point", json!({"point":if conflict { [5,5] } else { [40,0] },"id":"fixed","connect":false}));
            run(&mut s, "sketch.constraint.fix", json!({"entity":"fixed"}));
            let before = serde_json::to_value(s.doc.sketch(id).unwrap()).unwrap();
            let count = s.doc.sketch(id).unwrap().constraints.len();
            let mut params = json!({"a":corner,"b":"fixed"});
            if refuse {
                params["if_redundant"] = json!("refuse");
            }
            let result = s.execute("sketch.constraint.coincident", &params);
            if conflict || refuse {
                let error = result.unwrap_err().to_string();
                assert!(error.contains(if refuse { "only between projections" } else { "conflict" }), "{error}");
                assert_eq!(serde_json::to_value(s.doc.sketch(id).unwrap()).unwrap(), before);
            } else {
                let result = result.unwrap();
                assert_eq!(result["redundant"], true, "{result}");
                assert_eq!(s.doc.sketch(id).unwrap().constraints.len(), count + 1);
                assert!(s.doc.sketch(id).unwrap().constraints.iter().any(|c| c.id == result["constraint"].as_str().unwrap()));
                let after = serde_json::to_value(s.doc.sketch(id).unwrap()).unwrap();
                assert_eq!(after["points"], before["points"]);
                assert_eq!(after["curves"], before["curves"]);
                assert_eq!(after["links"], before["links"]);
            }
        }
    }
}

#[test]
fn constraints_only_between_projections_are_explained_when_refusal_is_requested() {
    let (mut s, id, edge, corner) = projected_top();
    let count = s.doc.sketch(id).unwrap().constraints.len();
    // The opposite corner: no line joins it to `corner`.
    let other = s
        .doc
        .sketch(id)
        .unwrap()
        .points
        .iter()
        .find(|p| p.link.is_some() && p.pos.x.abs() < 1e-9 && (p.pos.y - 30.0).abs() < 1e-9)
        .unwrap()
        .id
        .clone();
    let e = s.execute("sketch.constraint.coincident", &json!({"a":corner,"b":other,"if_redundant":"refuse"})).unwrap_err().to_string();
    assert!(e.contains("only between projections"), "{e}");
    let r = run(&mut s, "sketch.constraint.fix", json!({"entity":edge}));
    assert!(r["result"]["note"].as_str().is_some_and(|n| n.contains("always fixed")), "{r}");
    let e = s.execute("sketch.dimension", &json!({"entities":[edge]})).unwrap_err().to_string();
    assert!(e.contains("only projected geometry") && !e.contains("conflicts with k"), "{e}");
    assert_eq!(s.doc.sketch(id).unwrap().constraints.len(), count);
    let r = run(&mut s, "sketch.dimension", json!({"entities":[edge],"if_redundant":"driven"}));
    assert_eq!(r["driven"], true, "{r}");
    assert!((r["measured"].as_f64().unwrap() - 40.0).abs() < 1e-6, "{r}");
}

/// A cylinder's side face projected along a direction across its axis is the rectangle its rims
/// and silhouettes bound: the rims seen edge-on gave two lines with nothing between them, and the
/// link was marked lost for crossing boundaries (#21295).
#[test]
fn a_cylinders_side_face_projected_across_its_axis_is_its_outline() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "30 mm", "operation": "new_body"}));
    run(&mut s, "component.create", json!({"activate": true}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"body": "Body1", "face": [15, 0, 15]}], "projection_link": true}));
    assert_eq!(r["links"][0]["curves"].as_array().map(Vec::len), Some(4), "the rims and the sides, at once: {r}");
    let si = inspect(&mut s);
    let links = si["links"].as_array().unwrap();
    assert!(links.iter().all(|l| l["lost"] != json!(true)), "{r} {si}");
    assert_eq!(si["profiles"].as_array().unwrap().len(), 1, "{si}");
    // Its corners, at x = ±15 and z 0 and 30 (the sketch's y may run either way along Z).
    let mut corners: Vec<[f64; 2]> = si["points"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["link"].is_string())
        .map(|p| [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap().abs()])
        .collect();
    corners.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    corners.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    assert_eq!(corners.len(), 4, "{corners:?}");
    for (p, want) in corners.iter().zip([[-15.0, 0.0], [-15.0, 30.0], [15.0, 0.0], [15.0, 30.0]]) {
        assert!((p[0] - want[0]).abs() < 1e-9 && (p[1] - want[1]).abs() < 1e-9, "{corners:?}");
    }
    run(&mut s, "sketch.finish", json!({}));
    let timeline = run(&mut s, "document.inspect", json!({}))["timeline"].clone();
    assert!(timeline.as_array().unwrap().iter().all(|e| e.get("warning").is_none_or(Value::is_null)), "{timeline}");
}

/// A 130° sector of a radius-40 cylinder, extruded `height` mm. The arc runs from −30° through
/// 0° to 100°, so seen along Y the wall's outline reaches x = 40 in the middle of the arc, not
/// at either cut. The nearer cut (x = 20√3) used to be kept as a line across that outline, and
/// the link was marked lost (#32007).
#[test]
fn a_partial_cylinders_side_seen_across_its_axis_keeps_following_the_face() {
    let deg = |d: f64| d * std::f64::consts::PI / 180.0;
    let polar = |d: f64| {
        let a = deg(d);
        [40.0 * a.det_cos(), 40.0 * a.det_sin()]
    };
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "height", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let start = polar(-30.0);
    let end = polar(100.0);
    run(&mut s, "sketch.arc.center_point", json!({"center": [0.0, 0.0], "start": start, "sweep": 130.0}));
    run(&mut s, "sketch.line", json!({"points": [end, [0.0, 0.0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], start]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "height", "operation": "new_body"}));
    // Sector volume ½ R² θ h, with θ the 130° sweep. The long way round would be the rest of the disk.
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let want = 0.5 * 40.0 * 40.0 * deg(130.0) * 10.0;
    assert!((volume - want).abs() < 1e-8 * want.abs().max(1.0), "{volume} vs {want}");
    run(&mut s, "component.create", json!({"activate": true}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    // 35° is on the arc, and z = 5 is mid-height: the curved wall, not either flat cut.
    let face = polar(35.0);
    let r = run(&mut s, "sketch.project", json!({"refs": [{"body": "Body1", "face": [face[0], face[1], 5.0]}], "projection_link": true}));
    assert_eq!(r["links"][0]["curves"].as_array().map(Vec::len), Some(4), "{r}");
    let expect = |si: &Value, height: f64| {
        assert!(si["links"].as_array().unwrap().iter().all(|l| l["lost"] != json!(true)), "{si}");
        assert_eq!(si["profiles"].as_array().unwrap().len(), 1, "{si}");
        let mut corners: Vec<[f64; 2]> = si["points"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["link"].is_string())
            .map(|p| [p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap().abs()])
            .collect();
        corners.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        corners.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
        assert_eq!(corners.len(), 4, "{corners:?}");
        // Far cut at 100° (x = 40 cos 100°). The other side is the silhouette x = 40, not the nearer cut.
        let x_far = 40.0 * deg(100.0).det_cos();
        let want = [[x_far, 0.0], [x_far, height], [40.0, 0.0], [40.0, height]];
        for (p, want) in corners.iter().zip(want) {
            assert!((p[0] - want[0]).abs() < 1e-8 && (p[1] - want[1]).abs() < 1e-8, "{corners:?} vs {want:?}");
        }
    };
    expect(&inspect(&mut s), 10.0);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "height", "expression": "16 mm"}));
    let lost = |s: &Session| s.model.state().sketch(sketch).unwrap().sketch.links.iter().any(|l| l.lost);
    assert!(!lost(&s), "{:?}", s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>());
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    expect(&inspect(&mut s), 16.0);
}

/// A design saved before that interior line was dropped (#32007) kept the projection marked lost.
/// Opening it keeps results only up to the first feature whose sketch number is not this build's
/// (what the rebuild beside the window does), then solves the sketch again, and the outline
/// follows the face. A save from this build keeps the sketch it stored.
#[test]
fn a_partial_cylinder_saved_before_the_interior_line_was_dropped_follows_the_face_on_open() {
    let deg = |d: f64| d * std::f64::consts::PI / 180.0;
    let polar = |d: f64| {
        let a = deg(d);
        [40.0 * a.det_cos(), 40.0 * a.det_sin()]
    };
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let start = polar(-30.0);
    let end = polar(100.0);
    run(&mut s, "sketch.arc.center_point", json!({"center": [0.0, 0.0], "start": start, "sweep": 130.0}));
    run(&mut s, "sketch.line", json!({"points": [end, [0.0, 0.0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], start]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "operation": "new_body"}));
    run(&mut s, "component.create", json!({"activate": true}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    let face = polar(35.0);
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Body1", "face": [face[0], face[1], 5.0]}], "projection_link": true}));
    run(&mut s, "sketch.finish", json!({}));
    let link = s.doc.sketch(sketch).unwrap().links.iter().find(|l| !l.lost).unwrap();
    // A silhouette was added and the interior line removed, so the piece count can match while
    // the pieces are not the edges that were named. Those names are not kept.
    assert!(link.curve_edges.is_empty(), "{:?}", link.curve_edges);
    let saved = s.model.saved(&s.doc).expect("the model saves");
    let sketch_now = solidcraft_kernel::result_versions::version(solidcraft_kernel::result_versions::Family::Sketch);
    let mut as_saved_before = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    let features = as_saved_before.records["features"].as_array_mut().unwrap();
    let at = features.iter().position(|f| f["id"] == json!(sketch)).expect("the projection sketch");
    assert_eq!(features[at]["results"]["sketch"], json!(sketch_now));
    features[at]["results"]["sketch"] = json!(sketch_now - 1);
    for record in as_saved_before.records["sketches"].as_array_mut().unwrap() {
        if record["feature"] != json!(sketch) {
            continue;
        }
        let mut held: solidcraft_sketch::Sketch = serde_json::from_value(record["sketch"].clone()).unwrap();
        assert!(!held.links.is_empty());
        for link in &mut held.links {
            link.lost = true;
        }
        held.points.iter_mut().find(|p| p.link.is_some()).expect("a projected point").pos.x += 3.0;
        record["sketch"] = serde_json::to_value(&held).unwrap();
    }
    let doc = (*s.doc).clone();
    assert_eq!(doc.features[at].id, sketch);
    // The number is not this build's, so the projection sketch and everything after it are solved
    // again. The features before it stay as saved.
    let kept = as_saved_before.up_to_first_changed(&doc).expect("kept up to the projection sketch");
    assert!(kept.records["features"][at].get("state").is_none(), "the older sketch number is solved again");
    if at > 0 {
        assert!(kept.records["features"][at - 1].get("state").is_some(), "features before the sketch stay");
    }
    let opened = Session::opened(doc, Some(&kept));
    assert!(opened.model.last_recomputed >= 1, "the older sketch number solves the sketch again");
    let st = opened.model.state();
    let ss = st.sketch(sketch).unwrap();
    assert!(ss.sketch.links.iter().all(|l| !l.lost), "the projection follows the face");
    let mut corners: Vec<[f64; 2]> = ss.sketch.points.iter().filter(|p| p.link.is_some()).map(|p| [p.pos.x, p.pos.y.abs()]).collect();
    corners.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    corners.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    assert_eq!(corners.len(), 4, "{corners:?}");
    let x_far = 40.0 * deg(100.0).det_cos();
    let want = [[x_far, 0.0], [x_far, 10.0], [40.0, 0.0], [40.0, 10.0]];
    for (p, want) in corners.iter().zip(want) {
        assert!((p[0] - want[0]).abs() < 1e-8 && (p[1] - want[1]).abs() < 1e-8, "{corners:?} vs {want:?}");
    }
    // This build's own number keeps the stored sketch, including one marked lost on purpose.
    let mut current = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    for record in current.records["sketches"].as_array_mut().unwrap() {
        if record["feature"] != json!(sketch) {
            continue;
        }
        let mut held: solidcraft_sketch::Sketch = serde_json::from_value(record["sketch"].clone()).unwrap();
        held.links.iter_mut().for_each(|l| l.lost = true);
        record["sketch"] = serde_json::to_value(&held).unwrap();
    }
    let kept_now = current.up_to_first_changed(&s.doc).expect("this build's number keeps every feature");
    assert!(kept_now.records["features"][at].get("state").is_some(), "this build's number keeps the sketch");
    let kept = Session::opened((*s.doc).clone(), Some(&kept_now));
    assert_eq!(kept.model.last_recomputed, 0, "this build's number keeps the stored sketch");
    assert!(kept.model.state().sketch(sketch).unwrap().sketch.links.iter().any(|l| l.lost));
}

/// A filleted spline blob: a closed fit spline through seven points, extruded 10 mm, its top rim
/// rounded with a 2 mm fillet. The top face's boundary is the round's rail, a cubic Hermite piece
/// per station of the fillet (every interior knot three times, 536 control points).
fn filleted_spline_blob(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY"}));
    let blob = [[30, 0], [20, 18], [0, 22], [-22, 12], [-28, -6], [-10, -20], [12, -16]];
    run(s, "sketch.spline.fit_point", json!({"points": blob, "periodic": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 10, "operation": "new_body", "body_name": "Blob"}));
    run(s, "solid.fillet", json!({"edges": [[30, 0, 10]], "radius": 2}));
}

#[cfg(feature = "solidcore")]
/// A sketch on the top face of the filleted blob got the rail as two splines of 499 and 37
/// control points (the 500-point budget split it). It gets one spline now, the rail read without
/// the knot copies it loses exactly (its pieces meet with one tangent and one speed): no knot
/// three times, and on the rim edge everywhere, so a wall from it joins the face it was drawn on.
#[test]
fn a_sketch_on_a_filleted_spline_walls_top_face_gets_the_rim_as_one_spline() {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let mut s = Session::default();
    filleted_spline_blob(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 10]}, "name": "Top"}));
    let si = inspect(&mut s);
    let lc = linked_curves(&si);
    assert_eq!(lc.len(), 1, "one curve for the one rim edge: {lc:?}");
    let knots: Vec<f64> = lc[0]["knots"].as_array().unwrap().iter().map(|k| k.as_f64().unwrap()).collect();
    // (its pieces meet with at least one tangent: no interior knot as many times as the degree)
    let p = knots.len() - lc[0]["points"].as_array().unwrap().len() - 1;
    let inner = &knots[p + 1..knots.len() - p - 1];
    let joints = inner.windows(p).filter(|w| w.iter().all(|k| *k == w[0])).count();
    assert_eq!(joints, 0, "no interior knot {p} times: {knots:?}");
    // On the rim: every point of the projection against the rim edge's own curve drawn as
    // 200000 chords, each bulging from it by a few nanometres (spans 0.02 to 1.3 mm long on a
    // rim curving no tighter than about 2 mm), at 16 points a span.
    let st = s.model.state();
    let ss = st.sketches.last().unwrap();
    let body = st.bodies.iter().find(|b| b.name == "Blob").unwrap();
    let record = body.body.record();
    let on_top =
        |e: &solidcraft_kernel::api::record::brep::Edge| e.vertices.iter().all(|v| (record.vertices[*v as usize].point[2] - 10.0).abs() < 1e-6);
    let rim = record.edges.iter().find(|e| on_top(e) && !matches!(e.curve, solidcraft_kernel::api::record::brep::Curve::Line { .. })).unwrap();
    let curve = solidcraft_kernel::record_curve(rim.parameters()).unwrap();
    let [t0, t1] = rim.interval;
    let line: Vec<_> = (0..=200_000).map(|i| curve.point(t0 + (t1 - t0) * f64::from(i) / 200_000.0).unwrap()).collect();
    let ci = ss.sketch.curve_index(lc[0]["id"].as_str().unwrap()).unwrap();
    let mut worst = 0.0_f64;
    for seg in ss.sketch.exact_segs(ci).unwrap() {
        for k in 0..=16 {
            let at = ss.plane.to_world(seg.point_at(f64::from(k) / 16.0));
            let d = line
                .windows(2)
                .map(|w| {
                    let (a, ab) = (w[0], w[1] - w[0]);
                    let t = ((at - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0);
                    at.dist(a + ab * t)
                })
                .fold(f64::INFINITY, f64::min);
            worst = worst.max(d);
        }
    }
    assert!(worst <= 1e-7, "the projection is {worst} mm from the rim");
    assert_eq!(si["profiles"].as_array().unwrap().len(), 1, "{}", si["profiles"]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 3, "operation": "join", "targets": ["Blob"]}));
}

#[cfg(feature = "solidcore")]
/// The owner's case (12-06): a filleted closed spline wall. The round between a wall pushed
/// straight out of a plane and that plane is built on the profile itself (solidcore's
/// `fillet_section::wall_plane`), so its rim on the top face is the profile's offset by the
/// radius as one compact spline, where the traced build made it one cubic Hermite piece per
/// station (536 control points, every interior knot three times, before #23883 merged the
/// copies), and a sketch on the top face reads it as one spline of the same size. The rim is
/// the offset: every point of it lies the radius from the profile (the wall's bottom edge, the
/// sketch's spline, drawn as 200000 chords) to within a tenth of the round's tolerance.
#[test]
fn a_filleted_spline_walls_rim_is_the_profiles_offset_as_one_compact_spline() {
    use solidcraft_kernel::api::eval::CurveEval as _;
    use solidcraft_kernel::api::record::brep::Curve as RecCurve;
    let mut s = Session::default();
    filleted_spline_blob(&mut s);
    let st = s.model.state();
    let body = st.bodies.iter().find(|b| b.name == "Blob").unwrap();
    let record = body.body.record();
    let at_height =
        |e: &solidcraft_kernel::api::record::brep::Edge, z: f64| e.vertices.iter().all(|v| (record.vertices[*v as usize].point[2] - z).abs() < 1e-6);
    let spline_points = |e: &solidcraft_kernel::api::record::brep::Edge| match &e.curve {
        RecCurve::Spline { points, .. } => Some(points.len()),
        RecCurve::RationalSpline { homogeneous, .. } => Some(homogeneous.len()),
        _ => None,
    };
    let rim = record.edges.iter().find(|e| at_height(e, 10.0) && spline_points(e).is_some()).unwrap();
    let base = record.edges.iter().find(|e| at_height(e, 0.0) && spline_points(e).is_some()).unwrap();
    let rim_points = spline_points(rim).unwrap();
    // at least three times fewer than the traced rail's 536
    assert!(rim_points < 536 / 3, "the rim holds {rim_points} control points");
    let eval = |e: &solidcraft_kernel::api::record::brep::Edge| solidcraft_kernel::record_curve(e.parameters()).unwrap();
    let (rim_curve, base_curve) = (eval(rim), eval(base));
    let [b0, b1] = base.interval;
    let line: Vec<_> = (0..=200_000).map(|i| base_curve.point(b0 + (b1 - b0) * f64::from(i) / 200_000.0).unwrap()).collect();
    let [r0, r1] = rim.interval;
    let mut worst = 0.0_f64;
    for i in 0..=400 {
        let p = rim_curve.point(r0 + (r1 - r0) * f64::from(i) / 400.0).unwrap();
        let mut flat = p;
        flat.z = 0.0;
        let d = line
            .windows(2)
            .map(|w| {
                let (a, ab) = (w[0], w[1] - w[0]);
                let t = ((flat - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0);
                flat.dist(a + ab * t)
            })
            .fold(f64::INFINITY, f64::min);
        worst = worst.max((d - 2.0).abs());
    }
    // a tenth of the round's tolerance (4e-5), plus the chords' bulge (under 1e-7)
    assert!(worst <= 4e-6, "the rim is {worst} mm off the profile's offset");
    // The sketch on the top face reads it as one spline of that size.
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 10]}, "name": "Top"}));
    let si = inspect(&mut s);
    let lc = linked_curves(&si);
    assert_eq!(lc.len(), 1, "one curve for the one rim edge: {lc:?}");
    let n = lc[0]["points"].as_array().unwrap().len();
    assert!(n <= rim_points, "the projection holds {n} points, the rim {rim_points}");
}

#[cfg(feature = "solidcore")]
/// An open spline edge: a D (an open fit spline closed by a line) extruded 10, the spline's top
/// edge rounded r 2. Its traced rails run past the edge's vertices; the round is built on the run
/// of the profile they cover, so its rim on the top face is one compact spline (the traced build
/// gave 193 and 199 control points to the two edges along the spline), the offset of the profile
/// by the radius, and a sketch on the top face finds the one region inside it.
#[test]
fn a_filleted_open_spline_edges_rim_is_the_profiles_offset_as_one_compact_spline() {
    use solidcraft_kernel::api::record::brep::Curve as RecCurve;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 14], [30, 20], [50, 12], [60, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[60, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "new_body", "body_name": "D"}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 20, 10]], "radius": 2}));
    let st = s.model.state();
    let body = st.bodies.iter().find(|b| b.name == "D").unwrap();
    let record = body.body.record();
    let spline_points = |e: &solidcraft_kernel::api::record::brep::Edge| match &e.curve {
        RecCurve::Spline { points, .. } => Some(points.len()),
        RecCurve::RationalSpline { homogeneous, .. } => Some(homogeneous.len()),
        _ => None,
    };
    let on_top =
        |e: &solidcraft_kernel::api::record::brep::Edge| e.vertices.iter().all(|v| (record.vertices[*v as usize].point[2] - 10.0).abs() < 1e-6);
    let rim = record.edges.iter().find(|e| on_top(e) && spline_points(e).is_some()).unwrap();
    let rim_points = spline_points(rim).unwrap();
    assert!(rim_points < 193 / 2, "the rim holds {rim_points} control points");
    run(&mut s, "sketch.create", json!({"plane": {"face": [30, 5, 10]}, "name": "Top"}));
    let si = inspect(&mut s);
    assert_eq!(si["profiles"].as_array().unwrap().len(), 1, "{}", si["profiles"]);
}

/// `fillet-rim-sketch-0.51.2.sc`, saved by the released SolidCraft 0.51.2: the filleted blob, a
/// sketch Top on its top face holding the rim as the two splines s1 and s2 (the budget split the
/// rail), and Extrude2, a 3 mm boss on the profile named by exactly those curves. The rim is read
/// as one spline now; the saved sketch keeps it in its two pieces, cut where they met, so the
/// boss still finds its profile. Its volume is the profile's area times 3 mm.
#[test]
fn a_design_saved_with_the_rim_in_two_pieces_keeps_them() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-rim-sketch-0.51.2.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{:?}", s.model.results);
    let st = s.model.state();
    let top = st.sketches.iter().find(|ss| ss.sketch.links.len() == 1).unwrap();
    assert!(!top.sketch.links[0].lost, "the rim is read afresh, not kept from the file");
    let linked: Vec<&solidcraft_sketch::Curve> = top.sketch.curves.iter().filter(|c| c.link.is_some()).collect();
    assert_eq!(linked.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["s1", "s2"]);
    // The fresh reading, cut where the saved pieces met: no knot of either as many times as its
    // degree (its pieces meet with at least one tangent).
    for c in &linked {
        let solidcraft_sketch::CurveKind::Spline { nurbs: Some(n), degree, .. } = &c.kind else { panic!("{:?}", c.kind) };
        let p = usize::from(*degree);
        assert!(n.knots[p + 1..n.knots.len() - p - 1].windows(p).all(|w| !w.iter().all(|k| *k == w[0])), "{}: {:?}", c.id, n.knots);
    }
    let [area] = top.profiles.iter().map(|p| p.area).collect::<Vec<_>>()[..] else { panic!("one profile: {}", top.profiles.len()) };
    let boss = st.bodies.iter().find(|b| b.name == "Boss").unwrap();
    let volume = solidcraft_kernel::measure(&boss.body).unwrap().volume;
    assert!((volume - 3.0 * area).abs() <= 1e-6 * volume, "{volume} against {}", 3.0 * area);
}

/// `fillet-rim-one-spline-0.51.2.sc`, saved by 0.51.2: a smaller filleted blob whose rim fits one
/// sketch spline (451 control points), a sketch Top on its top face with a line from the origin,
/// held horizontal, whose end is on the rim (a coincidence with the projected s1), and a boss on
/// the profile named by s1. The rim is read with fewer control points now: the link is rebuilt,
/// and s1, its constraint and the boss stay.
#[test]
fn a_design_saved_with_the_rim_as_one_spline_keeps_its_constraints() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-rim-one-spline-0.51.2.sc");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let held = saved["features"].as_array().unwrap().iter().find(|f| f["name"] == "Top").unwrap()["sketch"]["constraints"].as_array().unwrap().len();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let st = s.model.state();
    let top = st.sketches.iter().find(|ss| ss.sketch.links.len() == 1).unwrap();
    assert!(!top.sketch.links[0].lost);
    assert_eq!(top.sketch.constraints.len(), held, "{:?}", top.sketch.constraints);
    let linked: Vec<&str> = top.sketch.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.as_str()).collect();
    assert_eq!(linked, ["s1"]);
    assert!(top.report.failing.is_empty() && top.report.max_residual < 1e-9, "{:?}", top.report);
    assert!(st.bodies.iter().any(|b| b.name == "Boss"));
}

/// `coil-cap-rims-0.51.2.sc`, saved by 0.51.2: a 13 mm rod 90 mm long cut by two coils half a
/// turn apart (24 mm across, 80 mm pitch, a 21 mm round section), a sketch Cap on its bottom end
/// holding the end face (lines, arcs and two helical rims s1 and s2, each a whole edge with no
/// edge name) and a 6.315 mm circle, and two pads picked by their curves: Extrude2 on the profile
/// inside the circle, whose loop names each rim once a knot span, and Extrude3 on the one bounded
/// by l1, a1, s2 and the circle. The rims are read with fewer knot copies now (#23883); the
/// sketch keeps each as it was saved, so its curves keep their ids, both pads find their profiles
/// and the rod is the one body 0.51.2 made.
#[test]
fn a_design_saved_with_two_projected_coil_rims_keeps_its_picked_profiles() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/coil-cap-rims-0.51.2.sc");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let held = saved["features"].as_array().unwrap().iter().find(|f| f["name"] == "Cap").unwrap()["sketch"]["curves"].clone();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let st = s.model.state();
    let cap = st.sketches.iter().find(|ss| ss.name == "Cap").unwrap();
    assert!(!cap.sketch.links[0].lost);
    let linked: Vec<&str> = cap.sketch.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.as_str()).collect();
    assert_eq!(linked, ["l1", "a1", "a2", "s1", "s2", "l2"]);
    for id in ["s1", "s2"] {
        let c = cap.sketch.curves.iter().find(|c| c.id == id).unwrap();
        let solidcraft_sketch::CurveKind::Spline { nurbs: Some(n), .. } = &c.kind else { panic!("{:?}", c.kind) };
        let saved_knots = held.as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()["nurbs"]["knots"].clone();
        assert_eq!(json!(n.knots), saved_knots, "{id} keeps the knots it was saved with");
    }
    assert_eq!(st.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Body1"]);
}

/// #25219: a hollow parametric box (fixed 2 mm wall, outer corners filleted by 2 mm so the outer
/// arc centres sit on the inner loop's corners) has a sketch on its end face with an offset loop
/// extruded into a second body. Jumping W and B together from 25 mm directly to 60 mm or 150 mm
/// shifts the inner hole's relative size by more than 0.1, but the projected face link holds every
/// edge's persistent name and must update cleanly without losing its projection.
#[test]
fn multi_loop_projected_face_follows_large_batch_parameter_jump() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "25 mm"}));
    run(&mut s, "parameters.add", json!({"name": "B", "expression": "25 mm"}));

    // Sketch1 on XY: outer rectangle (W + 4) x (B + 4) and inner rectangle W x B centred at origin.
    let sk1 = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let outer = ids(&run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [14.5, 14.5]}))["curves"]);
    let inner = ids(&run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [12.5, 12.5]}))["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities": [outer[0]], "value": "B + 4 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": [outer[1]], "value": "W + 4 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": [inner[0]], "value": "B"}));
    run(&mut s, "sketch.dimension", json!({"entities": [inner[1]], "value": "W"}));
    run(&mut s, "sketch.finish", json!({}));

    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": sk1, "profiles": [{"point": [13.5, 0]}], "distance": 30, "operation": "new", "body_name": "Body1"}),
    );

    // Sketch2 on the top face (z = 30) auto-projects both loops (outer + inner hole).
    let sk2 = run(&mut s, "sketch.create", json!({"plane": {"face": [13.5, 0, 30]}}))["sketch"].as_u64().unwrap();
    let link = s.doc.sketch(sk2).unwrap().links.iter().find(|l| l.auto_face).unwrap().clone();
    assert_eq!(link.curve_edges.len(), 8, "{link:?}");
    let outer_ids: Vec<String> = s
        .doc
        .sketch(sk2)
        .unwrap()
        .link_curves(&link.id)
        .into_iter()
        .filter_map(|ci| {
            let sk = s.doc.sketch(sk2).unwrap();
            let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[ci].kind else { return None };
            let (pa, pb) = (sk.points[a].pos, sk.points[b].pos);
            (pa.x.abs().max(pa.y.abs()) > 13.0 && pb.x.abs().max(pb.y.abs()) > 13.0).then(|| sk.curves[ci].id.clone())
        })
        .collect();
    assert_eq!(outer_ids.len(), 4);
    run(&mut s, "sketch.offset", json!({"curves": outer_ids, "distance": 2.0, "side": [20, 0]}));
    run(&mut s, "sketch.finish", json!({}));

    let ext2 = run(
        &mut s,
        "solid.extrude",
        json!({"sketch": sk2, "profiles": [{"point": [15.5, 0]}], "distance": 10, "operation": "new", "body_name": "Body2"}),
    )["feature"]
        .as_u64()
        .unwrap();

    // Jump W and B together from 25 -> 60 -> 150 -> 25 in single batch updates.
    for size in [60.0_f64, 150.0, 25.0] {
        run(&mut s, "parameters.change", json!({"changes": {"W": format!("{size} mm"), "B": format!("{size} mm")}}));
        for fid in [sk2, ext2] {
            let res = s.model.result(fid).unwrap();
            assert!(res.error.is_none() && res.warning.is_none(), "size={size} feature {fid}: {res:?}");
        }
        let st = s.model.state();
        let ss = st.sketch(sk2).unwrap();
        assert!(ss.sketch.links.iter().all(|l| !l.lost), "size={size}");
        let measured = run(&mut s, "inspect.measure", json!({}));
        let body2 = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Body2").unwrap();
        let max = body2["bbox"]["max"].as_array().unwrap();
        let (mx, my) = (max[0].as_f64().unwrap(), max[1].as_f64().unwrap());
        let expected = size * 0.5 + 4.0;
        assert!((mx - expected).abs() < 1e-3 && (my - expected).abs() < 1e-3, "size={size}: max={max:?}");
    }
}

/// Include 3D Geometry keeps off-plane faces, body vertices, and other sketches' points in 3D
/// space rather than flattening them onto the sketch plane, while coplanar references stay on the
/// plane (#25287). Rebuilding after a parametric resize and breaking a 3D point link both keep
/// valid 3D geometry.
#[test]
fn include_3d_keeps_off_plane_faces_vertices_and_sketch_points_in_3d_space() {
    use solidcraft_kernel::api::Vec3;
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "100 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": "h"}));

    // A source sketch on XY (z = 0) with a standalone point.
    let src_sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let src_pt = run(&mut s, "sketch.point", json!({"point": [25, 35]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));

    // Target sketch on XY offset 150 mm: Include 3D Geometry on the +X face, a corner vertex, and
    // the source sketch's point must keep all three at their true 3D coordinates, not z = 150.
    let dst_sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 150}))["sketch"].as_u64().unwrap();
    let face_link = run(&mut s, "sketch.include_3d", json!({"refs": [{"face": [100, 50, 50], "body": "Body1"}]}))["links"][0]["link"]
        .as_str()
        .unwrap()
        .to_string();
    let vertex_link = run(&mut s, "sketch.include_3d", json!({"refs": [{"vertex": [0, 100, 100], "body": "Body1"}]}))["links"][0]["link"]
        .as_str()
        .unwrap()
        .to_string();
    let sk_pt_link = run(&mut s, "sketch.include_3d", json!({"refs": [{"sketch": src_sketch, "point": src_pt}]}))["links"][0]["link"]
        .as_str()
        .unwrap()
        .to_string();

    {
        let st = s.model.state();
        let sk = &st.sketch(dst_sketch).unwrap().sketch;
        // None of the three off-plane references was flattened onto the z = 150 sketch plane.
        assert!(sk.curves.is_empty(), "off-plane face must not flatten into planar curves: {:?}", sk.curves);
        assert_eq!(sk.points.len(), 1, "only origin in 2D points: {:?}", sk.points);

        // The +X face has 4 boundary edges spanning z = 0..100 at x = 100, with exact curves.
        let face_wires = sk.link_wires(&face_link);
        assert_eq!(face_wires.len(), 4, "expected 4 3D wires for the +X face");
        let z_min = face_wires.iter().flat_map(|i| &sk.wires[*i].pts).map(|p| p.z).fold(f64::INFINITY, f64::min);
        let z_max = face_wires.iter().flat_map(|i| &sk.wires[*i].pts).map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!((z_min - 0.0).abs() < 1e-6 && (z_max - 100.0).abs() < 1e-6, "face wires z range [{z_min}, {z_max}]");
        assert!(face_wires.iter().all(|i| !sk.wires[*i].exact.is_empty()), "included face wires keep exact curves");

        // The body vertex stays at (0, 100, 100) as a 1-point linked wire.
        let v_wires = sk.link_wires(&vertex_link);
        assert_eq!(v_wires.len(), 1);
        assert_eq!(sk.wires[v_wires[0]].pts.len(), 1);
        assert!(sk.wires[v_wires[0]].pts[0].dist(Vec3::new(0.0, 100.0, 100.0)) < 1e-6, "{:?}", sk.wires[v_wires[0]].pts);

        // The other sketch's point stays at (25, 35, 0) as a 1-point linked wire.
        let p_wires = sk.link_wires(&sk_pt_link);
        assert_eq!(p_wires.len(), 1);
        assert_eq!(sk.wires[p_wires[0]].pts.len(), 1);
        assert!(sk.wires[p_wires[0]].pts[0].dist(Vec3::new(25.0, 35.0, 0.0)) < 1e-6, "{:?}", sk.wires[p_wires[0]].pts);
        sk.validate_wires().unwrap();
    }
    run(&mut s, "sketch.finish", json!({}));

    // Reopen from JSON and resize the box: named face and named vertex refreshes must stay in 3D
    // space and track the new height h = 120 mm.
    let saved = s.doc.to_json();
    let mut reopened = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), ..Default::default() };
    reopened.refresh();
    run(&mut reopened, "parameters.change", json!({"changes": {"h": "120 mm"}}));
    {
        let st = reopened.model.state();
        let sk = &st.sketch(dst_sketch).unwrap().sketch;
        assert!(sk.curves.is_empty(), "named face refresh must stay 3D");
        let face_wires = sk.link_wires(&face_link);
        assert_eq!(face_wires.len(), 4);
        let z_max = face_wires.iter().flat_map(|i| &sk.wires[*i].pts).map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!((z_max - 120.0).abs() < 1e-6, "refreshed face z_max = {z_max}");
        let v_wires = sk.link_wires(&vertex_link);
        assert_eq!(v_wires.len(), 1);
        assert!(sk.wires[v_wires[0]].pts[0].dist(Vec3::new(0.0, 100.0, 120.0)) < 1e-6, "{:?}", sk.wires[v_wires[0]].pts);
    }

    // Breaking the link on a 1-point linked wire turns it into a valid free 3D point.
    run(&mut reopened, "sketch.edit", json!({"sketch": dst_sketch}));
    run(&mut reopened, "sketch.break_link", json!({"link": vertex_link}));
    {
        let st = reopened.model.state();
        let sk = &st.sketch(dst_sketch).unwrap().sketch;
        sk.validate_wires().unwrap();
        assert!(
            sk.wires.iter().any(|w| w.link.is_none() && w.pts.len() == 1 && w.fit.len() == 1 && w.pts[0].dist(Vec3::new(0.0, 100.0, 120.0)) < 1e-6),
            "broken 3D vertex link should become a free 3D point: {:?}",
            sk.wires
        );
    }
    run(&mut reopened, "sketch.finish", json!({}));

    // Coplanar face and in-plane vertex stay 2D planar on the sketch plane.
    let coplanar = run(&mut reopened, "sketch.create", json!({"plane": "XY", "offset": 120}))["sketch"].as_u64().unwrap();
    run(&mut reopened, "sketch.include_3d", json!({"refs": [{"face": [50, 50, 120], "body": "Body1"}]}));
    let st = reopened.model.state();
    let sk = &st.sketch(coplanar).unwrap().sketch;
    assert_eq!(sk.curves.len(), 4, "coplanar face stays 2D planar");
    assert!(sk.wires.is_empty(), "coplanar face needs no 3D wires");
}

/// A body turned a whole turn from one spline span is one free-form face, closed around its
/// axis by its seam alone. Seen in a sketch on the plane of its profile, its outline is the
/// profile and its mirror image: the body projects them as two splines meeting at its poles, not
/// as lines fitted to its mesh, and its face projects the same two, where it projected nothing
/// ("projects to nothing on this sketch plane", #27331).
#[test]
fn a_revolved_spline_projects_its_outline_as_two_splines() {
    use solidcraft_sketch::CurveKind;
    // The profile, a Bézier through (0, 0), (20, 15), (40, 15), (60, 0): x = 60 t, r = 45 t (1 - t).
    let radius = |x: f64| 45. * (x / 60.) * (1. - x / 60.);
    for refs in [json!([{"body": "Lemon"}]), json!([{"face": [30, 0, 11], "body": "Lemon"}])] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
        run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [20, 15], [40, 15], [60, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[60, 0], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "P", "axis": "x", "angle": "360 deg", "body_name": "Lemon"}));
        let id = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Outline"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": refs}));
        run(&mut s, "sketch.finish", json!({}));
        let st = s.model.state();
        let sketch = &st.sketch(id).unwrap().sketch;
        assert_eq!(sketch.curves.len(), 2, "{refs}: {:?}", sketch.curves);
        for (i, c) in sketch.curves.iter().enumerate() {
            assert!(matches!(c.kind, CurveKind::Spline { .. }), "{refs}: {:?}", c.kind);
            let (a, b) = c.kind.ends().unwrap();
            let (a, b) = (sketch.points[a].pos, sketch.points[b].pos);
            let mut ends = [a.x, b.x];
            ends.sort_by(f64::total_cmp);
            assert!(ends[0].abs() < 1e-6 && (ends[1] - 60.).abs() < 1e-6 && a.y.abs() < 1e-6 && b.y.abs() < 1e-6, "{refs}: {a:?} {b:?}");
            for p in sketch.polyline(i) {
                assert!((p.y.abs() - radius(p.x)).abs() < 1e-9, "{refs}: {p:?}");
            }
            // The profile itself, turned onto the outline: its own four control points, not a
            // spline fitted through samples of it.
            let CurveKind::Spline { pts, control, .. } = &c.kind else { panic!("not a spline") };
            assert!(*control, "{refs}: {:?}", c.kind);
            let mut got: Vec<cad_values::Vec2> = pts.iter().map(|k| sketch.points[*k].pos).collect();
            if got[0].x > got[got.len() - 1].x {
                got.reverse();
            }
            let want = [(0., 0.), (20., 15.), (40., 15.), (60., 0.)];
            assert_eq!(got.len(), want.len(), "{refs}: {got:?}");
            for (g, w) in got.iter().zip(want) {
                assert!((g.x - w.0).abs() < 1e-9 && (g.y.abs() - w.1).abs() < 1e-9, "{refs}: {got:?}");
            }
        }
    }
}

/// #27440: an Include 3D link made while its source was off the sketch plane stays a 3D wire
/// with its id when a joint later carries that source onto the plane. The kind of an included
/// point used to be read again from where the source is now, so at exactly that pose the wire was
/// dropped, the constraints naming it stopped solving and every feature built on the sketch failed.
#[test]
fn an_included_3d_point_keeps_its_wire_when_a_joint_carries_it_onto_the_sketch_plane() {
    use solidcraft_kernel::api::Vec3;
    let mut s = Session::default();
    // A grounded Base and an Arm on a revolute hinge about Y through the origin.
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "corner": [-30, -30, -40], "operation": "new", "body_name": "BaseBox"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -25, -5], "operation": "new", "body_name": "ArmBox"}));
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true, "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["BaseBox"], "component": "Base"}));
    run(&mut s, "component.create", json!({"name": "Arm", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["ArmBox"], "component": "Arm"}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "revolute",
            "name": "Hinge",
            "flip": true,
            "limits": [[-10, 100]],
            "a": {"occurrence": "Base:1", "point": [0, 0, 0], "z": [0, 1, 0]},
            "b": {"occurrence": "Arm:1", "point": [0, 0, 0], "z": [0, 1, 0]}
        }),
    );
    // A 3D sketch of marker points in each part.
    run(&mut s, "component.activate", json!({"component": "Arm"}));
    run(&mut s, "sketch.create3d", json!({"name": "Mk_arm"}));
    run(&mut s, "sketch.point3d", json!({"point": [0, 0, -10]}));
    run(&mut s, "sketch.point3d", json!({"point": [0, 0, -20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "Base"}));
    run(&mut s, "sketch.create3d", json!({"name": "Mk_base"}));
    run(&mut s, "sketch.point3d", json!({"point": [20, 0, -10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    // The root route includes one marker of each part and pins a 3D line to both.
    let route = run(&mut s, "sketch.create3d", json!({"name": "A_route"}))["sketch"].as_u64().unwrap();
    let included = run(&mut s, "sketch.include_3d", json!({"refs": [{"point": "q1", "sketch": "Mk_arm"}, {"point": "q1", "sketch": "Mk_base"}]}));
    let arm_link = included["links"][0]["link"].as_str().unwrap().to_string();
    let base_link = included["links"][1]["link"].as_str().unwrap().to_string();
    let wire_of = |s: &Session, link: &str| {
        let st = s.model.state();
        let sk = &st.sketch(route).unwrap().sketch;
        let wires = sk.link_wires(link);
        assert_eq!(wires.len(), 1, "link {link} owns one wire: {:?}", sk.wires);
        (sk.wires[wires[0]].id.clone(), sk.wires[wires[0]].pts.clone())
    };
    let (arm_wire, arm_pts) = wire_of(&s, &arm_link);
    let (base_wire, base_pts) = wire_of(&s, &base_link);
    assert_eq!(arm_pts.len(), 1, "an included point is a one-point 3D wire");
    assert!(arm_pts[0].dist(Vec3::new(0.0, 0.0, -10.0)) < 1e-6, "{arm_pts:?}");
    assert!(base_pts[0].dist(Vec3::new(20.0, 0.0, -10.0)) < 1e-6, "{base_pts:?}");

    let line = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, -10], [20, 0, -10]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{line}.start"), "b": arm_wire}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{line}.end"), "b": base_wire}));
    run(&mut s, "sketch.finish", json!({}));
    let cable =
        run(&mut s, "solid.pipe", json!({"path_sketch": route, "path": [line], "diameter": 2, "operation": "new", "body_name": "Cable"}))["feature"]
            .as_u64()
            .unwrap();

    // What the route and the feature built on it hold at a pose: no error, the included wire still
    // there under its id at the source's new place, and the cable still a body. `height` is how
    // far the arm's marker is above the route's plane at that pose.
    let holds = |s: &Session, degrees: f64, height: f64| {
        for feature in [route, cable] {
            let result = s.model.result(feature).unwrap();
            assert!(result.error.is_none(), "at {degrees} deg feature {feature} ({:?}): {:?}", result.name, result.error);
        }
        let st = s.model.state();
        let sk = &st.sketch(route).unwrap().sketch;
        let wires = sk.link_wires(&arm_link);
        assert_eq!(wires.len(), 1, "at {degrees} deg the included point keeps its wire: {:?}", sk.wires);
        let wire = &sk.wires[wires[0]];
        assert_eq!(wire.id, arm_wire, "at {degrees} deg the wire keeps its id");
        assert_eq!(wire.pts.len(), 1, "at {degrees} deg the wire is still a one-point wire");
        // It follows its source round the hinge rather than staying where it was read.
        let p = wire.pts[0];
        assert!((p.x.det_hypot(p.z) - 10.0).abs() < 1e-6, "at {degrees} deg the wire is still on its source's circle: {p:?}");
        assert!((p.z.abs() - height).abs() < 1e-6, "at {degrees} deg the wire is {height} above the plane: {p:?}");
        assert!(st.body("Cable").is_some(), "at {degrees} deg the cable built on the route still exists");
    };

    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 89}));
    holds(&s, 89.0, 10.0 * 89f64.to_radians().det_cos());
    // The pose the reporter's cable vanished at: the arm's marker is exactly on the route's plane.
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    holds(&s, 90.0, 0.0);
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 0}));
    holds(&s, 0.0, 10.0);
}

/// Projecting a 3D equation curve (a helix) onto another sketch plane flattens it into linked
/// planar curves, supports construction and unlinked projections, and follows edits to the source
/// equation curve (#27494).
#[test]
fn projecting_a_3d_equation_curve_flattens_it_and_follows_edits() {
    let mut s = Session::default();
    let src = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let eq = run(
        &mut s,
        "sketch.equation_curve",
        json!({
            "x": "18 * cos(t)",
            "y": "18 * sin(t)",
            "z": "1 + 3.25 * (t / 360)",
            "start": "0",
            "end": "360",
            "tolerance": 0.01,
            "variable_unit": "number"
        }),
    );
    let wire = eq["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));

    let dst = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    let projected = run(&mut s, "sketch.project", json!({"refs": [{"sketch": src, "curve": &wire}], "projection_link": true}));
    assert!(!projected["links"][0]["curves"].as_array().unwrap().is_empty(), "expected projected curves: {projected}");
    run(&mut s, "sketch.finish", json!({}));

    let projected_bounds = |s: &Session, id: u64| {
        let st = s.model.state();
        let ss = st.sketch(id).unwrap();
        assert!(!ss.sketch.curves.is_empty(), "expected planar curves");
        assert!(ss.sketch.wires.is_empty(), "Project must flatten 3D wires onto the sketch plane");
        let pts: Vec<solidcraft_kernel::api::Vec3> =
            (0..ss.sketch.curves.len()).flat_map(|ci| ss.sketch.polyline(ci)).map(|p| ss.plane.to_world(p)).collect();
        let x_min = pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let x_max = pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let y_max = pts.iter().map(|p| p.y.abs()).fold(0.0_f64, f64::max);
        let z_min = pts.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let z_max = pts.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        (x_min, x_max, y_max, z_min, z_max)
    };

    let (x_min, x_max, y_max, z_min, z_max) = projected_bounds(&s, dst);
    assert!((x_min + 18.0).abs() < 0.05 && (x_max - 18.0).abs() < 0.05, "x range [{x_min}, {x_max}]");
    assert!(y_max < 1e-6, "projected curve must lie on XZ (y = 0), max |y| = {y_max}");
    assert!((z_min - 1.0).abs() < 0.05 && (z_max - 4.25).abs() < 0.05, "z range [{z_min}, {z_max}]");

    // Construction and unlinked projections also succeed on the 3D wire.
    let detached = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    let r = run(&mut s, "sketch.project", json!({"refs": [{"sketch": src, "curve": &wire}], "construction": true, "projection_link": false}));
    assert!(r["links"][0]["link"].is_null(), "unlinked projection must drop link: {r}");
    run(&mut s, "sketch.finish", json!({}));
    {
        let st = s.model.state();
        let sk = &st.sketch(detached).unwrap().sketch;
        assert!(!sk.curves.is_empty() && sk.curves.iter().all(|c| c.construction), "expected construction curves");
        assert!(sk.links.is_empty(), "unlinked projection must keep no links");
    }

    // Editing the source 3D equation curve updates the linked projection in `dst`.
    run(&mut s, "sketch.edit", json!({"sketch": src}));
    run(
        &mut s,
        "sketch.equation_curve.edit",
        json!({
            "curve": &wire,
            "x": "24 * cos(t)",
            "y": "24 * sin(t)",
            "z": "2 + 4 * (t / 360)",
            "start": "0",
            "end": "360",
            "tolerance": 0.01,
            "variable_unit": "number"
        }),
    );
    run(&mut s, "sketch.finish", json!({}));
    let (x_min, x_max, y_max, z_min, z_max) = projected_bounds(&s, dst);
    assert!((x_min + 24.0).abs() < 0.05 && (x_max - 24.0).abs() < 0.05, "updated x range [{x_min}, {x_max}]");
    assert!(y_max < 1e-6, "updated projection must stay on XZ, max |y| = {y_max}");
    assert!((z_min - 2.0).abs() < 0.05 && (z_max - 6.0).abs() < 0.05, "updated z range [{z_min}, {z_max}]");
}

/// 3D sketch wires (lines, arcs, control splines, and equation curves) resolve in Project,
/// Include 3D, and Intersect, while missing wire ids still report that the curve no longer exists
/// (#27494).
#[test]
fn including_projecting_and_intersecting_3d_sketch_wires_keeps_exact_geometry() {
    let mut s = Session::default();
    let src = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let helix = run(
        &mut s,
        "sketch.equation_curve",
        json!({
            "x": "18 * cos(t)",
            "y": "18 * sin(t)",
            "z": "1 + 3.25 * (t / 360)",
            "start": "0",
            "end": "360",
            "tolerance": 0.01,
            "variable_unit": "number"
        }),
    )["curve"]
        .as_str()
        .unwrap()
        .to_string();
    let xz_line = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 5], [10, 0, 15]]}))["curves"][0].as_str().unwrap().to_string();
    let d = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let arc =
        run(&mut s, "sketch.arc3d", json!({"start": [10, 0, 5], "through": [d, d, 5], "end": [0, 10, 5]}))["curves"][0].as_str().unwrap().to_string();
    let ctrl = run(&mut s, "sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [5, 10, 5], [10, 0, 10]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));

    // Include 3D keeps an off-plane 3D curve as a 3D wire with exact geometry, and flattens a
    // coplanar 3D line onto the target sketch plane.
    let inc = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    let inc_helix =
        run(&mut s, "sketch.include_3d", json!({"refs": [{"sketch": src, "curve": &helix}]}))["links"][0]["link"].as_str().unwrap().to_string();
    run(&mut s, "sketch.include_3d", json!({"refs": [{"sketch": src, "curve": &xz_line}]}));
    run(&mut s, "sketch.finish", json!({}));
    {
        let st = s.model.state();
        let sk = &st.sketch(inc).unwrap().sketch;
        let hw = sk.link_wires(&inc_helix);
        assert_eq!(hw.len(), 1, "expected 1 off-plane wire for included helix");
        assert!(!sk.wires[hw[0]].exact.is_empty(), "included 3D helix should carry its exact curve");
        let y_max = sk.wires[hw[0]].pts.iter().map(|p| p.y.abs()).fold(0.0_f64, f64::max);
        assert!((y_max - 18.0).abs() < 0.05, "included 3D helix must keep its 3D Y extent: {y_max}");
        assert_eq!(sk.curves.len(), 1, "coplanar 3D line should flatten to 1 planar curve");
    }

    // Intersecting the 3D helix with XZ (y = 0) yields its three crossing points at t = 0, 180, 360.
    let ix = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs": [{"sketch": src, "curve": &helix}]}));
    run(&mut s, "sketch.finish", json!({}));
    {
        use solidcraft_kernel::api::Vec3;
        let st = s.model.state();
        let ss = st.sketch(ix).unwrap();
        let hits: Vec<Vec3> = ss.sketch.points.iter().filter(|p| p.link.is_some()).map(|p| ss.plane.to_world(p.pos)).collect();
        assert_eq!(hits.len(), 3, "helix crosses y = 0 at t = 0, 180, 360: {hits:?}");
        for expected in [Vec3::new(18.0, 0.0, 1.0), Vec3::new(-18.0, 0.0, 2.625), Vec3::new(18.0, 0.0, 4.25)] {
            assert!(hits.iter().any(|h| h.dist(expected) < 0.05), "missing crossing near {expected:?} in {hits:?}");
        }
    }

    // Projecting a 3D arc parallel to XY gives an exact Arc, and projecting a 3D control spline
    // succeeds; a missing curve id is still refused as no longer existing.
    let xy = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": src, "curve": &arc}, {"sketch": src, "curve": &ctrl}]}));
    let missing = s.execute("sketch.project", &json!({"refs": [{"sketch": src, "curve": "w999"}]})).unwrap_err().to_string();
    assert!(missing.contains("no longer exists"), "missing 3D wire should still fail cleanly: {missing}");
    run(&mut s, "sketch.finish", json!({}));
    {
        let st = s.model.state();
        let sk = &st.sketch(xy).unwrap().sketch;
        assert!(
            sk.curves.iter().any(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Arc { .. })),
            "3D arc on parallel plane projects as an Arc: {:?}",
            sk.curves
        );
        assert!(
            sk.curves.iter().any(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Spline { .. })),
            "3D control spline projects as a Spline: {:?}",
            sk.curves
        );
    }
}

/// Where a spline's extrusion meets a sphere, the intersection curve's pieces come from the kernel
/// as cubic spans joined at knots held three times. They meet with one derivative there, so each
/// joint keeps two copies: about two control points a span instead of three (a 21-span piece holds
/// 44, not 64), the same curve within rounding of the bodies' size.
#[test]
fn intersection_curve_pieces_keep_no_joint_they_run_through_smoothly() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 30, "center": [20, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, -3], [30, 4], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.intersection_curve", json!({"a": {"sketch": 2, "curve": "s1"}, "b": {"body": "Body1"}}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let mut pieces = 0;
    for w in &sk.wires {
        for piece in &w.exact {
            let solidcraft_kernel::api::record::brep::Curve::Spline { knots, points } = &piece.curve else { continue };
            pieces += 1;
            let (lo, hi) = (knots[0], knots[knots.len() - 1]);
            let mut inner: Vec<f64> = knots.iter().copied().filter(|k| *k > lo && *k < hi).collect();
            inner.dedup();
            let spans = inner.len() + 1;
            // A cubic on single or double inner knots holds at most 2 spans + 2 points; the Bezier
            // form held 3 spans + 1.
            assert!(points.len() <= 2 * spans + 2, "{} points over {spans} spans", points.len());
            assert!(
                knots.windows(3).all(|w| !(w[0] == w[1] && w[1] == w[2] && w[0] > lo && w[2] < hi)),
                "a joint is still held three times: {knots:?}"
            );
        }
    }
    assert!(pieces > 0, "the intersection curve has spline pieces");
}

/// A fit point spline through n points reaches the kernel as n - 1 Bézier pieces, and a revolve
/// turns each into a face of its own. The body's outline is the profile turned onto it, one exact
/// piece per face; projected, those pieces are one spline per side again, with the n + 2 control
/// points of the natural spline through the points, not 3 per span (3n - 2).
#[test]
fn a_revolved_fit_spline_projects_its_outline_as_one_lean_spline_per_side() {
    use solidcraft_sketch::CurveKind;
    let fit = [[0., 0.], [10., 6.], [25., 9.], [40., 8.], [52., 4.], [60., 0.]];
    let mut s = Session::default();
    let src = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.spline.fit_point", json!({"points": fit}));
    run(&mut s, "sketch.line", json!({"points": [[60, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "P", "axis": "x", "angle": "360 deg", "body_name": "Pod"}));
    let id = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Outline"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Pod"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let st = s.model.state();
    let profile = st.sketch(src).unwrap().sketch.polyline(0);
    let sketch = &st.sketch(id).unwrap().sketch;
    let splines: Vec<_> = sketch.curves.iter().enumerate().filter(|(_, c)| matches!(c.kind, CurveKind::Spline { .. })).collect();
    assert_eq!(splines.len(), 2, "{:?}", sketch.curves);
    for (i, c) in splines {
        let CurveKind::Spline { pts, control, .. } = &c.kind else { panic!("not a spline") };
        assert!(*control, "{:?}", c.kind);
        assert_eq!(pts.len(), fit.len() + 2, "{:?}", c.kind);
        let (a, b) = c.kind.ends().unwrap();
        let mut ends = [sketch.points[a].pos.x, sketch.points[b].pos.x];
        ends.sort_by(f64::total_cmp);
        assert!(ends[0].abs() < 1e-6 && (ends[1] - 60.).abs() < 1e-6, "{ends:?}");
        // On the profile (its polyline, so within that polyline's chords) or its mirror image.
        for p in sketch.polyline(i) {
            let (qx, qy) = (p.x, p.y.abs());
            let to_segment = |a: cad_values::Vec2, b: cad_values::Vec2| {
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 0. { (((qx - a.x) * dx + (qy - a.y) * dy) / l2).clamp(0., 1.) } else { 0. };
                (a.x + t * dx - qx).det_hypot(a.y + t * dy - qy)
            };
            let gap = profile.windows(2).map(|w| to_segment(w[0], w[1])).fold(f64::INFINITY, f64::min);
            assert!(gap < 1e-2, "{p:?} is {gap} mm off the profile");
        }
    }
}

/// A projected spline is fixed to its source, so its control points (off the curve) are neither
/// shown nor picked, as other CAD platforms show a projected spline: the curve and its ends.
#[test]
fn a_projected_spline_shows_its_ends_but_not_its_control_points() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0., 0.], [10., 6.], [25., 9.], [40., 8.], [52., 4.], [60., 0.]]}));
    run(&mut s, "sketch.line", json!({"points": [[60, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "P", "axis": "x", "angle": "360 deg", "body_name": "Pod"}));
    let id = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Outline"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Pod"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let st = s.model.state();
    let sketch = &st.sketch(id).unwrap().sketch;
    let mut splines = 0;
    for c in &sketch.curves {
        let solidcraft_sketch::CurveKind::Spline { pts, control: true, .. } = &c.kind else { continue };
        splines += 1;
        let (a, b) = c.kind.ends().unwrap();
        for &i in pts {
            assert_eq!(crate::view::sketch_point_visible(sketch, i), i == a || i == b, "point {i} of {:?}", c.kind);
        }
    }
    assert_eq!(splines, 2, "{:?}", sketch.curves);
    // A drawn control point spline keeps its points.
    let own = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Own"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let st = s.model.state();
    let sketch = &st.sketch(own).unwrap().sketch;
    assert!((0..sketch.points.len()).all(|i| crate::view::sketch_point_visible(sketch, i)));
}

/// A fit spline projected onto a sphere comes from the kernel as rational pieces in Bézier form
/// (every inner knot held as many times as the degree). Where a piece runs through a joint with
/// one derivative a copy of its knot comes out, so no inner knot is held that many times and the
/// piece holds fewer control points than its spans in Bézier form would, the same curve within
/// rounding of the body's size (the rational bound, `curve_knots::remove_knot`).
#[test]
fn projected_curve_pieces_keep_no_joint_they_run_through_smoothly() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 30, "center": [20, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, -3], [30, 4], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": 2, "curve": "s1"}], "face": [20, 0, 30]}));
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let (mut pieces, mut total) = (0, 0);
    for w in &sk.wires {
        for piece in &w.exact {
            let solidcraft_kernel::api::record::brep::Curve::RationalSpline { knots, homogeneous } = &piece.curve else { continue };
            pieces += 1;
            total += homogeneous.len();
            let degree = knots.len() - homogeneous.len() - 1;
            let (lo, hi) = (knots[0], knots[knots.len() - 1]);
            let mut inner: Vec<f64> = knots.iter().copied().filter(|k| *k > lo && *k < hi).collect();
            inner.dedup();
            let spans = inner.len() + 1;
            assert!(homogeneous.len() < degree * spans + 1 || spans == 1, "{} points over {spans} spans: Bézier form", homogeneous.len());
            for t in inner {
                let held = knots.iter().filter(|k| **k == t).count();
                assert!(held < degree, "the joint at {t} is still held {held} times: {knots:?}");
            }
        }
    }
    assert!(pieces > 0, "the projected curve has rational pieces");
    eprintln!("projected onto the sphere: {pieces} rational pieces, {total} control points");
}

/// A 60 x 40 x 10 plate with a radius-4 hole at (`hx`, 20) and a radius-3 hole at (40, 20),
/// intersected by a sketch half way up. Returns the sketch's feature id.
fn intersected_two_hole_plate(s: &mut Session) -> u64 {
    run(s, "parameters.add", json!({"name":"hx","expression":"10"}));
    run(s, "solid.box", json!({"length":60,"width":40,"height":10,"operation":"new","body_name":"Plate"}));
    run(s, "solid.cylinder", json!({"radius":4,"height":10,"base":["hx",20,0],"operation":"cut","targets":["Plate"]}));
    run(s, "solid.cylinder", json!({"radius":3,"height":10,"base":[40,20,0],"operation":"cut","targets":["Plate"]}));
    let id = run(s, "sketch.create", json!({"plane":"XY","offset":"5"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.intersect", json!({"refs":[{"body":"Plate"}]}));
    run(s, "sketch.finish", json!({}));
    id
}

/// The circles of sketch `id` by curve id: radius and centre.
fn intersect_circles(s: &Session, id: u64) -> Vec<(String, f64, [f64; 2])> {
    let state = s.model.state();
    let sk = &state.sketch(id).unwrap().sketch;
    sk.curves
        .iter()
        .filter_map(|c| match c.kind {
            solidcraft_sketch::CurveKind::Circle { c: p, r } => Some((c.id.clone(), r, [sk.points[p].pos.x, sk.points[p].pos.y])),
            _ => None,
        })
        .collect()
}

fn intersect_curve_ids(s: &Session, id: u64) -> Vec<String> {
    s.model.state().sketch(id).unwrap().sketch.curves.iter().map(|c| c.id.clone()).collect()
}

/// The extent of body `name` along x and y, and its volume.
fn pin_extent(s: &mut Session) -> ([f64; 2], [f64; 2], f64) {
    let b = s.model.state().body("Pin").unwrap().mesh().bounds();
    let v = run(s, "inspect.measure", json!({"bodies":["Pin"]}));
    let volume = v["bodies"][0]["volume_mm3"].as_f64().unwrap();
    ([b.min.x, b.max.x], [b.min.y, b.max.y], volume)
}

#[test]
fn intersect_curves_keep_their_ids_when_a_hole_moves() {
    let mut s = Session::default();
    let id = intersected_two_hole_plate(&mut s);
    let ids = intersect_curve_ids(&s, id);
    assert_eq!(ids, ["l1", "l2", "l3", "l4", "c1", "c2"]);
    run(&mut s, "solid.extrude", json!({"sketch":"Sketch1","profiles":[{"curves":["c1"]}],"distance":"8","operation":"new","body_name":"Pin"}));
    // The radius-4 hole: a cylinder 4 mm in radius and 8 mm tall, centred at (10, 20).
    let volume = std::f64::consts::PI * 16.0 * 8.0;
    let ([x0, x1], [y0, y1], v) = pin_extent(&mut s);
    assert!(
        (v / volume - 1.0).abs() < 1e-6
            && (x0 - 6.0).abs() < 1e-3
            && (x1 - 14.0).abs() < 1e-3
            && (y0 - 16.0).abs() < 1e-3
            && (y1 - 24.0).abs() < 1e-3
    );
    // An unchanged recompute keeps every id.
    run(&mut s, "parameters.change", json!({"name":"hx","expression":"10"}));
    assert_eq!(intersect_curve_ids(&s, id), ids);
    // The first hole moves to x = 55, past the second hole in the section's order: `c1` stays it.
    run(&mut s, "parameters.change", json!({"name":"hx","expression":"55"}));
    assert_eq!(intersect_curve_ids(&s, id), ids);
    let circles = intersect_circles(&s, id);
    let c1 = circles.iter().find(|c| c.0 == "c1").unwrap();
    assert!((c1.1 - 4.0).abs() < 1e-6 && (c1.2[0] - 55.0).abs() < 1e-6 && (c1.2[1] - 20.0).abs() < 1e-6, "{circles:?}");
    let ([x0, x1], [y0, y1], v) = pin_extent(&mut s);
    assert!((v / volume - 1.0).abs() < 1e-6, "volume {v}");
    assert!((x0 - 51.0).abs() < 1e-3 && (x1 - 59.0).abs() < 1e-3 && (y0 - 16.0).abs() < 1e-3 && (y1 - 24.0).abs() < 1e-3, "{x0} {x1} {y0} {y1}");
    // Saved and opened again, the link still names its curves: the first hole moves back.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(intersect_curve_ids(&reopened, id), ids);
    let held = reopened.model.state().sketch(id).unwrap().sketch.links[0].curve_edges.clone();
    assert_eq!(held.len(), ids.len());
    assert!(held.iter().all(|n| !n.is_empty()), "{held:?}");
    run(&mut reopened, "parameters.change", json!({"name":"hx","expression":"20"}));
    assert_eq!(intersect_curve_ids(&reopened, id), ids);
    let ([x0, x1], _, v) = pin_extent(&mut reopened);
    assert!((v / volume - 1.0).abs() < 1e-6 && (x0 - 16.0).abs() < 1e-3 && (x1 - 24.0).abs() < 1e-3, "{x0} {x1} {v}");
}

#[test]
fn intersect_curve_that_is_gone_is_reported_not_renumbered() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"hx","expression":"20"}));
    run(&mut s, "solid.box", json!({"length":40,"width":40,"height":10,"operation":"new","body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius":6,"height":10,"base":["hx",20,0],"operation":"cut","targets":["Plate"]}));
    let id = run(&mut s, "sketch.create", json!({"plane":"XY","offset":"5"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Plate"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Sketch1","profiles":[{"curves":["c1"]}],"distance":"8","operation":"new","body_name":"Pin"}));
    let circles = intersect_circles(&s, id);
    assert_eq!(circles.len(), 1);
    assert_eq!(circles[0].0, "c1");
    // The hole (radius 6, centre x = 3) breaks through the left edge: no circle is left.
    let r = run(&mut s, "parameters.change", json!({"name":"hx","expression":"3"}));
    assert!(intersect_circles(&s, id).is_empty(), "no curve may take over the circle's id");
    // The plate's other sides keep their ids; the hole's id is not reused by any curve.
    let ids = intersect_curve_ids(&s, id);
    assert!(!ids.iter().any(|i| i == "c1"), "{ids:?}");
    assert!(["l2", "l3", "l4"].iter().all(|k| ids.iter().any(|i| i == k)), "{ids:?}");
    let errors = r["errors"].as_array().unwrap();
    assert!(errors.iter().any(|e| e["feature"] == "Extrude1"), "the extrude of the lost circle is reported: {r}");
}

/// The x extent of each curve of sketch `id` that is a line, by curve id.
fn intersect_line_spans(s: &Session, id: u64) -> Vec<(String, f64, f64)> {
    let state = s.model.state();
    let sk = &state.sketch(id).unwrap().sketch;
    sk.curves
        .iter()
        .filter_map(|c| match c.kind {
            solidcraft_sketch::CurveKind::Line { a, b } => {
                let (x, y) = (sk.points[a].pos.x, sk.points[b].pos.x);
                Some((c.id.clone(), x.min(y), x.max(y)))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn intersect_curves_follow_their_faces_when_other_faces_hold_two_pieces() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"bx","expression":"20"}));
    run(&mut s, "parameters.add", json!({"name":"sx","expression":"60"}));
    run(&mut s, "solid.box", json!({"length":100,"width":40,"height":10,"operation":"new","body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius":5,"height":15,"base":["bx",20,10],"operation":"join","targets":["Plate"]}));
    run(&mut s, "solid.box", json!({"corner":["sx",0,5],"length":6,"width":40,"height":5,"operation":"cut","targets":["Plate"]}));
    let id = run(&mut s, "sketch.create", json!({"plane":"XZ","offset":"20"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Plate"}]}));
    run(&mut s, "sketch.finish", json!({}));
    // The plate's top face holds two pieces (either side of the boss), so names alone cannot
    // match it; the boss's side and top faces and the slot's three faces hold one piece each.
    let inside = |spans: &[(String, f64, f64)], lo: f64, hi: f64| -> Vec<String> {
        spans.iter().filter(|(_, a, b)| *a >= lo && *b <= hi).map(|(i, ..)| i.clone()).collect()
    };
    let spans = intersect_line_spans(&s, id);
    let boss = inside(&spans, 14.9, 25.1);
    let slot = inside(&spans, 59.9, 66.1);
    assert_eq!((boss.len(), slot.len()), (3, 3), "{spans:?}");
    // They trade places along the section: the boss goes past the slot and the slot before it.
    run(&mut s, "parameters.change", json!({"name":"bx","expression":"80"}));
    run(&mut s, "parameters.change", json!({"name":"sx","expression":"30"}));
    let spans = intersect_line_spans(&s, id);
    let mut now_boss = inside(&spans, 74.9, 85.1);
    let mut now_slot = inside(&spans, 29.9, 36.1);
    let (mut boss, mut slot) = (boss, slot);
    boss.sort();
    slot.sort();
    now_boss.sort();
    now_slot.sort();
    assert_eq!(now_boss, boss, "the boss's curves keep their ids: {spans:?}");
    assert_eq!(now_slot, slot, "the slot's curves keep their ids: {spans:?}");
}

#[test]
fn intersect_curves_follow_a_face_that_holds_two_pieces() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"hx","expression":"10"}));
    run(&mut s, "solid.box", json!({"length":60,"width":40,"height":10,"operation":"new","body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":10,"base":["hx",20,0],"operation":"cut","targets":["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"radius":3,"height":10,"base":[40,20,0],"operation":"cut","targets":["Plate"]}));
    let id = run(&mut s, "sketch.create", json!({"plane":"XZ","offset":"18"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Plate"}]}));
    run(&mut s, "sketch.finish", json!({}));
    // Each hole's face gives two lines (one either side of it) that share the face's name.
    let by_x = |s: &Session, lo: f64, hi: f64| -> Vec<String> {
        let mut v: Vec<(f64, String)> =
            intersect_line_spans(s, id).into_iter().filter(|(_, a, b)| *a >= lo && *b <= hi).map(|(i, a, _)| (a, i)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|(_, i)| i).collect()
    };
    let (first, second) = (by_x(&s, 6.4, 13.6), by_x(&s, 37.6, 42.4));
    assert_eq!((first.len(), second.len()), (2, 2));
    // The first hole moves past the second in the section's order.
    run(&mut s, "parameters.change", json!({"name":"hx","expression":"55"}));
    assert_eq!(by_x(&s, 51.4, 58.6), first, "the first hole's lines keep their ids, left to right");
    assert_eq!(by_x(&s, 37.6, 42.4), second, "the second hole's lines keep their ids");
}

#[test]
fn intersect_curves_follow_their_faces_when_two_holes_swap_by_a_small_move() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"hx","expression":"10"}));
    run(&mut s, "parameters.add", json!({"name":"hy","expression":"50-hx"}));
    run(&mut s, "solid.box", json!({"length":60,"width":40,"height":10,"operation":"new","body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":10,"base":["hx",20,0],"operation":"cut","targets":["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"radius":3,"height":10,"base":["hy",20,0],"operation":"cut","targets":["Plate"]}));
    let id = run(&mut s, "sketch.create", json!({"plane":"XZ","offset":"18"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Plate"}]}));
    let by_x = |s: &Session, lo: f64, hi: f64| -> Vec<String> {
        let mut v: Vec<(f64, String)> =
            intersect_line_spans(s, id).into_iter().filter(|(_, a, b)| *a >= lo && *b <= hi).map(|(i, a, _)| (a, i)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|(_, i)| i).collect()
    };
    // The r4 hole's walls at 6.54 and 13.46, the r3 hole's at 37.76 and 42.24.
    let (big, small) = (by_x(&s, 6.4, 13.6), by_x(&s, 37.6, 42.4));
    assert_eq!((big.len(), small.len()), (2, 2));
    // A point of the sketch's own held at the middle of the r4 hole's left wall.
    run(&mut s, "sketch.point", json!({"point":[5,-3],"id":"m","connect":false}));
    run(&mut s, "sketch.constraint.midpoint", json!({"point":"m","line":big[0]}));
    run(&mut s, "sketch.finish", json!({}));
    // The holes trade places: each wall ends up about 1.2 from where the other hole's was, well
    // within a tenth of the section, so the nearest place would hand each id to the other hole.
    run(&mut s, "parameters.change", json!({"name":"hx","expression":"40"}));
    assert_eq!(by_x(&s, 36.4, 43.6), big, "the r4 hole's lines keep their ids, left to right");
    assert_eq!(by_x(&s, 7.6, 12.4), small, "the r3 hole's lines keep their ids, left to right");
    let state = s.model.state();
    let sk = &state.sketch(id).unwrap().sketch;
    let m = sk.points.iter().find(|p| p.id == "m").unwrap().pos;
    assert!((m.x - 36.536).abs() < 0.01, "the point stays on the r4 hole's left wall, now at 36.54: {m:?}");
}

#[test]
fn intersect_line_ends_follow_their_faces_when_two_holes_swap_and_their_walls_turn() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"hx","expression":"10"}));
    run(&mut s, "parameters.add", json!({"name":"hy","expression":"50-hx"}));
    run(&mut s, "parameters.add", json!({"name":"r","expression":"hx/5+2"}));
    run(&mut s, "solid.box", json!({"length":60,"width":40,"height":10,"operation":"new","body_name":"Plate"}));
    // Two blind conical holes from below, their tips inside the plate at z 7: in a section through
    // their axes each is two slanted lines of one face that meet only each other, at the tip.
    run(&mut s, "solid.cone", json!({"radius":"r","height":8,"base":["hx",20,-1],"operation":"cut","targets":["Plate"]}));
    run(&mut s, "solid.cone", json!({"radius":3,"height":8,"base":["hy",20,-1],"operation":"cut","targets":["Plate"]}));
    let id = run(&mut s, "sketch.create", json!({"plane":"XZ","offset":"20"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Plate"}]}));
    let by_x = |s: &Session, lo: f64, hi: f64| -> Vec<String> {
        let mut v: Vec<(f64, String)> =
            intersect_line_spans(s, id).into_iter().filter(|(_, a, b)| *a >= lo && *b <= hi).map(|(i, a, _)| (a, i)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|(_, i)| i).collect()
    };
    // The id of a line's end at the tip, the end further from the plate's bottom (z 0).
    let tip = |s: &Session, line: &str| -> String {
        let state = s.model.state();
        let sk = &state.sketch(id).unwrap().sketch;
        let c = sk.curves.iter().find(|c| c.id == line).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, b } = c.kind else { panic!("{line} is a line") };
        let (a, b) = (&sk.points[a], &sk.points[b]);
        if a.pos.y.abs() > b.pos.y.abs() { a.id.clone() } else { b.id.clone() }
    };
    // The wider hole's walls run from 6.5 to 10 and from 10 to 13.5, the narrower one's from
    // 37.4 to 40 and from 40 to 42.6.
    let (big, small) = (by_x(&s, 5.0, 15.0), by_x(&s, 36.0, 44.0));
    assert_eq!((big.len(), small.len()), (2, 2));
    let big_tip = tip(&s, &big[0]);
    // A point of the sketch's own held on the wider hole's tip.
    run(&mut s, "sketch.point", json!({"point":[3,-3],"id":"e","connect":false}));
    run(&mut s, "sketch.constraint.coincident", json!({"a":"e","b":big_tip}));
    run(&mut s, "sketch.finish", json!({}));
    // The holes trade places and the wider one widens (r 4 to 10): its walls turn by about 25
    // degrees (from 26.6 to 51.3 off upright), and its tip moves to (40, 7), where the narrower
    // hole's tip was: by place alone the narrower hole's tip, now at (10, 7), is where it was.
    run(&mut s, "parameters.change", json!({"name":"hx","expression":"40"}));
    assert_eq!(by_x(&s, 30.0, 50.0), big, "the wider hole's lines keep their ids, left to right");
    assert_eq!(by_x(&s, 6.0, 14.0), small, "the narrower hole's lines keep their ids, left to right");
    assert_eq!((tip(&s, &big[0]), tip(&s, &big[1])), (big_tip.clone(), big_tip), "the turned walls' tip keeps its id");
    let state = s.model.state();
    let sk = &state.sketch(id).unwrap().sketch;
    let e = sk.points.iter().find(|p| p.id == "e").unwrap().pos;
    assert!((e.x - 40.0).abs() < 0.01 && (e.y.abs() - 7.0).abs() < 0.01, "the point stays on the wider hole's tip, now at x 40: {e:?}");
}

#[test]
fn intersect_lines_of_one_face_keep_their_places_when_the_section_starts_elsewhere() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"r","expression":"14 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XZ","name":"Wall"}));
    run(&mut s, "sketch.line", json!({"points":[[4,0],[4,20],["r",20],["r",0]],"closed":true,"construction":false,"connect":false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Wall","axis":"Z","angle":"360 deg","operation":"new","name":"Tube"}));
    run(&mut s, "sketch.create", json!({"plane":"XZ","name":"Groove"}));
    run(&mut s, "sketch.line", json!({"points":[[-22,10],[-12,10],[-12,15],[-22,20]],"closed":true,"construction":false,"connect":false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Groove","axis":"Z","angle":"144 deg","operation":"cut","name":"Cut1"}));
    run(&mut s, "solid.revolve", json!({"sketch":"Groove","axis":"Z","angle":"-72 deg","operation":"cut","name":"Cut2"}));
    run(&mut s, "construct.plane.at_angle", json!({"base":"XZ","axis":"Z","angle":"-18 deg","name":"Across"}));
    let id = run(&mut s, "sketch.create", json!({"plane":"Across","name":"Section"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.intersect", json!({"refs":[{"body":"Body1"}],"construction":true}));
    run(&mut s, "sketch.finish", json!({}));
    // The groove cuts the outer wall in two on one side: a line above it and a line below it,
    // both on the wall's one face.
    let wall = |s: &Session, x: f64| -> Vec<(String, f64)> {
        let state = s.model.state();
        let sk = &state.sketch(id).unwrap().sketch;
        let mut v: Vec<(String, f64)> = sk
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                solidcraft_sketch::CurveKind::Line { a, b } => {
                    let (p, q) = (sk.points[a].pos, sk.points[b].pos);
                    ((p.x - x).abs() < 1e-3 && (q.x - x).abs() < 1e-3).then(|| (c.id.clone(), p.y.min(q.y)))
                }
                _ => None,
            })
            .collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        v
    };
    let before = wall(&s, -14.0);
    assert_eq!(before.len(), 2, "{before:?}");
    run(&mut s, "parameters.change", json!({"name":"r","expression":"15 mm"}));
    let after = wall(&s, -15.0);
    let ids = |v: &[(String, f64)]| v.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&after), ids(&before), "the lower and upper wall lines keep their ids: {before:?} -> {after:?}");
}

/// In a 3D sketch, Coincident between a point of another sketch and a 3D spline's point holds
/// the spline point on that point projected onto the sketch's plane, as projecting it first does
/// (#30282). The projected point keeps the constraint when the source point moves.
#[test]
fn a_3d_point_is_made_coincident_with_another_sketchs_point() {
    let mut s = Session::default();
    let flat = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 20]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let id = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.spline3d", json!({"points": [[0, 0, 0], [20, 10, 10], [50, 0, 20], [80, 5, 30]]}));
    let out = run(&mut s, "sketch.constraint.coincident", json!({"a": {"point": format!("{line}.end"), "sketch": flat}, "b": "w1.3"}));
    assert!(out["constraint"].is_string(), "{out}");
    let last = |s: &Session| {
        let st = s.model.state();
        let sk = &st.sketch(id).unwrap().sketch;
        let projected: Vec<_> = sk.points.iter().filter(|p| p.id != "origin").map(|p| p.pos).collect();
        assert_eq!(projected.len(), 1, "one projected point");
        let spline = sk.wires.iter().find(|w| w.id == "w1").unwrap();
        (*spline.fit.last().unwrap(), projected[0], sk.constraints.len() + sk.wire_constraints.len())
    };
    // The line's end, (50, 20, 0) in the design, is (50, 0) on the XZ plane.
    let (end, point, count) = last(&s);
    assert!((point.x - 50.0).abs() < 1e-9 && point.y.abs() < 1e-9, "{point:?}");
    assert!((end.x - 50.0).abs() < 1e-6 && end.y.abs() < 1e-6 && end.z.abs() < 1e-6, "{end:?}");
    run(&mut s, "sketch.finish", json!({}));
    // The source point moves: the spline point follows, its constraint kept.
    run(&mut s, "sketch.edit", json!({"sketch": flat}));
    run(&mut s, "sketch.move_point", json!({"point": format!("{line}.end"), "to": [60, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let (end, point, after) = last(&s);
    assert_eq!(after, count, "the constraint is kept");
    assert!((point.x - 60.0).abs() < 1e-6 && (end.x - 60.0).abs() < 1e-6, "{point:?} {end:?}");
}

#[cfg(feature = "solidcore")]
/// Offset Curve from an imported ellipse rim (#31155). The edge picked, its nearest point (where
/// the link finds the edge again) and the side come from the curve closest-point query on the
/// edge's parameter curve, which #31155 answers with the certified ellipse method for an ellipse
/// record. An imported ELLIPSE edge keeps its ellipse as its curve but is parameterised on its
/// NURBS form, and that form is what the query gets, so this offset is unchanged by it (checked
/// bit for bit against main). `elliptic_segment.step`: the part of a 10 x 6 elliptic cylinder
/// (about the z axis, 5 high) past x = 5. Offset 1 mm into its top from the elliptic rim: on a
/// plane the offset is the ordinary one, so every point of it lies 1 from the rim (Eberly's
/// distance) within the fit's tolerance, and the edge point is the rim point picked. The run
/// prints the result bit for bit (`OFFSET-RESULT`), so main and a branch can be compared.
#[test]
fn offset_curve_from_an_imported_ellipse_rim_lies_its_distance_away() {
    use cad_geom::ellipse_distance::Ellipse;
    use solidcraft_kernel::curves::{CurveAt, CurveOrder, curve_at};
    use solidcraft_sketch::LinkSource;
    let dir = std::env::temp_dir().join(format!("solidcraft-offset-ellipse-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("elliptic_segment.step");
    std::fs::write(&path, include_str!("../../../../tests/step-regressions/elliptic_segment.step")).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let st = s.model.state();
    let body = st.bodies.iter().find(|b| !b.body.is_mesh()).expect("the part");
    let kind = |c: &solidcraft_kernel::api::record::brep::Curve| serde_json::to_value(c).ok().and_then(|v| v["kind"].as_str().map(str::to_owned));
    let rims: Vec<_> = body.body.record().edges.iter().filter(|e| kind(&e.curve).as_deref() == Some("ellipse")).collect();
    let forms: Vec<_> = rims.iter().filter_map(|e| kind(e.parameters())).collect();
    eprintln!("OFFSET-KINDS rims {} parameterised on {forms:?}", rims.len());
    assert!(rims.len() == 2 && forms.iter().all(|k| k == "rational_spline"), "two ellipse rims on their NURBS forms: {forms:?}");
    let rim =
        Ellipse { center: cad_values::Vec3::new(0.0, 0.0, 5.0), u: cad_values::Vec3::new(10.0, 0.0, 0.0), v: cad_values::Vec3::new(0.0, 6.0, 0.0) };
    let on_rim = cad_values::Vec3::new(10.0 * 30f64.to_radians().det_cos(), 6.0 * 30f64.to_radians().det_sin(), 5.0);
    let from = LinkSource::Edge { body: String::new(), at: on_rim };
    let src = LinkSource::FaceOffset {
        body: String::new(),
        at: cad_values::Vec3::new(7.0, 0.0, 5.0),
        from: Box::new(from),
        distance: 1.0,
        tolerance: None,
        flip: false,
        side: None,
    };
    let (found, _, r) = solidcraft_doc::project::face_offset(&st, &src).unwrap_or_else(|e| panic!("{e}"));
    let mut far = 0.0f64;
    for (c, [lo, hi]) in &r.curves {
        for k in 0..=64 {
            let t = lo + (hi - lo) * f64::from(k) / 64.0;
            let p = match curve_at(c, t, CurveOrder::Point).unwrap() {
                Some(CurveAt::Point(p)) => p,
                other => panic!("{other:?}"),
            };
            far = far.max((rim.nearest(p).dist(p) - 1.0).abs());
        }
    }
    assert!(!r.curves.is_empty() && far <= solidcraft_sketch::FACE_OFFSET_TOLERANCE, "off by {far}: {r:?}");
    let e = r.edge_at.expect("the edge point");
    assert!(rim.nearest(e).dist(e) < 1e-9 && e.dist(on_rim) < 1e-9, "the edge point {e:?} is the rim point picked");
    eprintln!(
        "OFFSET-RESULT {}",
        serde_json::json!({"found": found, "curves": r.curves, "edge_at": [e.x, e.y, e.z], "deviation": r.deviation, "clipped": r.clipped})
    );
}

/// The three fit-point sections supplied by @thocsmith. Endpoint expectations come from
/// crossing the source profiles with z = 15, independently of the loft's section curves.
#[test]
fn intersect_freeform_hull_by_face_and_body_reaches_its_source_profiles() {
    for face_pick in [false, true] {
        let mut s = Session::default();
        let mut profiles = Vec::new();
        for (name, x, points) in [
            ("S0", 0, [[-20, 30], [-15, 8], [0, 0], [15, 8], [20, 30]]),
            ("S1", 60, [[-30, 30], [-26, 6], [0, -4], [26, 6], [30, 30]]),
            ("S2", 120, [[-18, 30], [-12, 12], [0, 6], [12, 12], [18, 30]]),
        ] {
            let id = run(&mut s, "sketch.create", json!({"plane":"YZ", "name":name, "offset":x}))["sketch"].as_u64().unwrap();
            run(&mut s, "sketch.spline.fit_point", json!({"points":points}));
            run(&mut s, "sketch.finish", json!({}));
            profiles.push(id);
        }
        run(
            &mut s,
            "surface.loft",
            json!({"sections":[
            {"sketch":"S0","curves":["s1"]}, {"sketch":"S1","curves":["s1"]}, {"sketch":"S2","curves":["s1"]}
        ], "name":"Hull", "body_name":"Hull"}),
        );
        let id = run(&mut s, "sketch.create", json!({"plane":"XY", "name":"WL", "offset":15}))["sketch"].as_u64().unwrap();
        let reference = if face_pick { json!({"face":[60,27.2,15], "body":"Hull"}) } else { json!({"body":"Hull"}) };
        run(&mut s, "sketch.intersect", json!({"refs":[reference]}));
        run(&mut s, "sketch.finish", json!({}));
        let state = s.model.state();
        let section = &state.sketch(id).unwrap().sketch;
        assert_eq!(section.curves.len(), 2);
        assert!(section.links.iter().all(|l| !l.lost));
        for (profile, x) in [(profiles[0], 0.), (profiles[2], 120.)] {
            let source = state.sketch(profile).unwrap();
            // Linear interpolation on the source's display polyline bounds this independent
            // endpoint check to its chord accuracy; no measured section values are fixtures.
            let polyline = source.sketch.polyline(0);
            let crossings: Vec<_> = polyline
                .windows(2)
                .filter_map(|w| {
                    let (a, b) = (w[0], w[1]);
                    if (a.y - 15.) * (b.y - 15.) > 0. || a.y == b.y {
                        return None;
                    }
                    Some(a.x + (b.x - a.x) * (15. - a.y) / (b.y - a.y))
                })
                .collect();
            assert_eq!(crossings.len(), 2);
            for y in crossings {
                let found = section
                    .curves
                    .iter()
                    .filter_map(|c| c.kind.ends())
                    .flat_map(|(a, b)| [section.points[a].pos, section.points[b].pos])
                    .any(|p| (p.x - x).abs() < 1e-5 && (p.y - y).abs() < 0.02);
                assert!(found, "missing endpoint at x={x}, y={y}");
            }
        }
    }
}

/// The volumes of `Lid` and `Plug` in a design of `src/tests/fixtures`, computed again.
fn lid_and_plug(file: &str) -> [f64; 2] {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    s.execute("timeline.compute_all", &json!({})).unwrap();
    let failed: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect();
    assert_eq!(failed, Vec::<String>::new());
    let measured = s.execute("inspect.measure", &json!({})).unwrap();
    ["Lid", "Plug"].map(|name| {
        let bodies = measured["bodies"].as_array().unwrap();
        bodies.iter().find(|b| b["name"] == name).unwrap()["volume_mm3"].as_f64().unwrap()
    })
}

/// The area of a circle of radius `r` less a 6 mm slot from its middle out.
fn slotted_circle(r: f64) -> f64 {
    r * r * (std::f64::consts::PI - (3.0 / r).det_asin()) - 3.0 * (r * r - 9.0).sqrt()
}

fn assert_volumes(got: [f64; 2], want: [f64; 2]) {
    assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() < 1e-6 * want), "{got:?} mm³, not {want:?}");
}

/// #37119: `slotted-ring-outline-0.18.2.sc` holds a ring (radii 30 and 20) with a 6 mm slot through
/// one side, its top outline projected into a sketch with a circle drawn on the inner edge, and two
/// 4 mm lids made there: `Lid` on the ring, `Plug` on the hole. 0.18.2 cut both edges in three
/// where the circles' halves met; they are one arc each now, and both lids failed on open with "no
/// profile of K is bounded by exactly the curves".
#[test]
fn lids_on_a_slotted_rings_projected_outline_build_in_a_0_18_2_design() {
    let ring = slotted_circle(30.0) - slotted_circle(20.0);
    assert_volumes(lid_and_plug("slotted-ring-outline-0.18.2.sc"), [4.0 * ring, 1600.0 * std::f64::consts::PI]);
}

/// #38882: the same ring with a round hole of radius 2 through it, away from the slot. 0.18.2 saved
/// the hole as two halves, which are kept, and then the slotted edges' pieces were not looked for.
#[test]
fn lids_on_a_slotted_ring_with_a_round_hole_build_in_a_0_18_2_design() {
    let ring = slotted_circle(30.0) - slotted_circle(20.0) - 4.0 * std::f64::consts::PI;
    assert_volumes(lid_and_plug("slotted-ring-hole-outline-0.18.2.sc"), [4.0 * ring, 1600.0 * std::f64::consts::PI]);
}

/// A spline from (-30, 0) over (0, 14) to (30, 0) in the sketch `Station` on XY.
fn station(s: &mut Session) -> u64 {
    let id = run(s, "sketch.create", json!({"plane": "XY", "name": "Station"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.spline.fit_point", json!({"points": [[-30, 0], [0, 14], [30, 0]]}));
    run(s, "sketch.finish", json!({}));
    id
}

/// Gives the station's spline one more fit point, near (-15, 9), and moves all of it by `by`.
fn refine_and_move(s: &mut Session, station: u64, by: [f64; 2]) {
    run(s, "sketch.edit", json!({"sketch": station}));
    run(s, "sketch.spline.insert_point", json!({"curve": "s1", "at": [-15, 9]}));
    run(s, "sketch.move", json!({"entities": ["s1"], "translate": by}));
    run(s, "sketch.finish", json!({}));
}

/// A feature that names a projected spline keeps it when the spline it came from gains a point.
/// The loft failed with "unknown curve `s1`" before: the projection had a new curve id. The loft's
/// first section starts at the station's start, 5 mm further out than (-30, 0), its second at
/// (-30, 0, 20), so the sheet reaches from x = -35 to x = 30.
#[test]
fn a_loft_on_a_projected_spline_follows_a_refined_source() {
    let mut s = Session::default();
    let source = station(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lower"}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": source, "curve": "s1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Upper"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-30, 0], [0, 14], [30, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "Lower", "curves": ["s1"]}, {"sketch": "Upper", "curves": ["s1"]}]);
    run(&mut s, "surface.loft", json!({"sections": sections}));
    refine_and_move(&mut s, source, [-5.0, 0.0]);
    let said: Vec<String> = s.model.results.iter().flat_map(|r| [r.error.as_ref().map(|e| e.to_string()), r.warning.clone()]).flatten().collect();
    assert_eq!(said, Vec::<String>::new());
    let bounds = s.model.state().bodies[0].body.exact_bounds().unwrap();
    assert!((bounds.min.x + 35.0).abs() < 1e-6 && (bounds.max.x - 30.0).abs() < 1e-6, "{bounds:?}");
}

/// `projected-spline-refined-0.72.0.sc`, saved by the 0.72.0 release with its model: the station
/// spline of the tests above projected into `Post Sketch`, a circle of radius 5 whose centre is on
/// the projection and on x = 0, and a post 10 high on it. The station then gained a point and
/// moved up by 20. 0.72.0 dropped the constraint on the projection, so the post stayed at (0, 14).
/// The spline passes through its fit points, so the post belongs at (0, 34). The open keeps the
/// saved post and says that it came out differently; Undo shows it at its place.
#[test]
fn a_post_on_a_refined_projected_spline_saved_by_0_72_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/projected-spline-refined-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let post_at = |s: &Session, y: f64, what: &str| {
        let b = s.model.state().bodies[0].body.exact_bounds().unwrap();
        assert!((b.min.y - (y - 5.0)).abs() < 1e-6 && (b.max.y - (y + 5.0)).abs() < 1e-6 && (b.max.z - 10.0).abs() < 1e-6, "{what}: {b:?}");
    };
    post_at(&opened, 14.0, "shown as saved at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    post_at(&opened, 14.0, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    post_at(&opened, 34.0, "rebuilt");
}

/// `refined-projection-used-0.72.0.sc`, saved by the 0.72.0 release: a closed spline in `Ring`
/// projected into `Lower`, then given a point more, and only then used. 0.72.0 gave the projection
/// the id `s2` at each evaluation while the saved `Lower` has `s1`, so `s2` is what the design
/// names: a loft to `Upper`, the projection into `Third` (extruded as a sheet), and the fillet of
/// the extruded `Lower`, by the edge `F3:side:s2|F3:top`. All of it builds as it did, after another
/// refinement, undo, redo and a reopen, and after `Lower` is edited, which saves its new curve. The
/// areas are the release's, for this design and for one with both points there from the start.
#[test]
fn features_on_a_refined_projection_saved_by_0_72_0_still_build() {
    const SAVED: [f64; 3] = [1661.723396, 961.105156, 3835.844154];
    const REFINED: [f64; 3] = [1680.611421, 967.195022, 3843.896774];
    let builds = |s: &Session, areas: [f64; 3], what: &str| {
        let said: Vec<String> = s.model.results.iter().flat_map(|r| [r.error.as_ref().map(|e| e.to_string()), r.warning.clone()]).flatten().collect();
        assert_eq!(said, Vec::<String>::new(), "{what}");
        let got: Vec<f64> = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure_mass(&b.body).unwrap().area).collect();
        assert!(got.len() == 3 && got.iter().zip(areas).all(|(a, b)| (a - b).abs() < 1e-3), "{what}: {got:?}, not {areas:?}");
    };
    let reopened = |s: &Session| Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let refine = |s: &mut Session| {
        run(s, "sketch.edit", json!({"sketch": "Ring"}));
        run(s, "sketch.spline.insert_point", json!({"curve": "s1", "at": [-14, -7]}));
        run(s, "sketch.finish", json!({}));
    };
    let edit_lower = |s: &mut Session| {
        run(s, "sketch.edit", json!({"sketch": "Lower"}));
        run(s, "sketch.point", json!({"point": [0, 0]}));
        run(s, "sketch.finish", json!({}));
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/refined-projection-used-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    builds(&s, SAVED, "opened");
    builds(&reopened(&s), SAVED, "saved and opened");

    refine(&mut s);
    builds(&s, REFINED, "refined again");
    builds(&reopened(&s), REFINED, "refined again, saved and opened");
    run(&mut s, "edit.undo", json!({}));
    builds(&s, SAVED, "undone");
    run(&mut s, "edit.redo", json!({}));
    builds(&s, REFINED, "redone");
    run(&mut s, "edit.undo", json!({}));

    edit_lower(&mut s);
    builds(&s, SAVED, "`Lower` edited");
    let mut other = reopened(&s);
    refine(&mut s);
    builds(&s, REFINED, "`Lower` edited, then refined");
    refine(&mut other);
    builds(&other, REFINED, "`Lower` edited, saved, opened, then refined");
}

/// The S curve `y = x - x³/900` from (-30, 0) to (30, 0), 0 to 20 higher.
fn on_s(x: f64, up: f64) -> cad_values::Vec2 {
    cad_values::Vec2::new(x, x - x * x * x / 900.0 + up)
}

/// The point of that curve at `x`, as a command takes it.
fn at_s(x: f64) -> [f64; 2] {
    let p = on_s(x, 0.0);
    [p.x, p.y]
}

/// `Station` on XY with that curve as a control point spline `s1` of degree 3 with a knot at its
/// middle: its control points are the cubic's polar form at three neighbouring knots of -30 (four
/// times), 0 and 30 (four times), `x` their mean and `y` that mean less their product over 900.
/// Then `Target`, open for editing, with the curve projected as `s1`. Returns both sketches.
fn s_station_projected(s: &mut Session) -> (u64, u64) {
    let station = run(s, "sketch.create", json!({"plane": "XY", "name": "Station"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.spline.control_point", json!({"points": [[-30, 0], [-20, -20], [0, 0], [20, 20], [30, 0]]}));
    run(s, "sketch.finish", json!({}));
    let target = run(s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.project", json!({"refs": [{"sketch": station, "curve": "s1"}]}));
    (station, target)
}

/// A fixed line x = `x` with the id `id` in the open sketch.
fn rail(s: &mut Session, id: &str, x: f64) {
    run(s, "sketch.line", json!({"points": [[x, -60], [x, 60]], "ids": [id], "connect": false, "infer": false}));
    run(s, "sketch.constraint.fix", json!({"entity": id, "fixed": true}));
}

/// Moves all of the station's curve and goes back to the sketch `then`.
fn move_station(s: &mut Session, station: u64, by: [f64; 2], then: u64) {
    if s.active_sketch.is_some() {
        run(s, "sketch.finish", json!({}));
    }
    run(s, "sketch.edit", json!({"sketch": station}));
    run(s, "sketch.move", json!({"entities": ["s1"], "translate": by}));
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.edit", json!({"sketch": then}));
}

/// The ids of the two end points of curve `id`, start first.
fn end_ids(sk: &solidcraft_sketch::Sketch, id: &str) -> [String; 2] {
    let (a, b) = sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap();
    [sk.points[a].id.clone(), sk.points[b].id.clone()]
}

/// Thirty-three points of the control spline `id`, evenly spaced in its own parameter.
fn along_piece(sk: &solidcraft_sketch::Sketch, id: &str) -> Vec<cad_values::Vec2> {
    let solidcraft_sketch::CurveKind::Spline { pts, degree, nurbs: Some(nurbs), .. } = &sk.curves[sk.curve_index(id).unwrap()].kind else {
        panic!("{id} is no spline with knots")
    };
    let at: Vec<cad_values::Vec2> = pts.iter().map(|p| sk.points[*p].pos).collect();
    (0..=32).map(|i| nurbs.point(&at, *degree, f64::from(i) / 32.0).unwrap()).collect()
}

/// `id` is a live piece of the S curve `up` higher, from x = `from` to x = `to`: every point of it
/// fulfils the curve's equation.
fn assert_on_s(sk: &solidcraft_sketch::Sketch, id: &str, [from, to]: [f64; 2], up: f64, what: &str) {
    let curve = &sk.curves[sk.curve_index(id).unwrap()];
    assert_eq!(curve.cut_from.as_deref(), Some("s1"), "{what}: {id} is live");
    let at = along_piece(sk, id);
    assert!(at[0].dist(on_s(from, up)) < 1e-5 && at[32].dist(on_s(to, up)) < 1e-5, "{what}: {id} from {:?} to {:?}", at[0], at[32]);
    let miss = at.iter().map(|p| p.dist(on_s(p.x, up))).fold(0.0, f64::max);
    assert!(miss < 1e-6, "{what}: {id} is {miss} off the curve");
}

/// #40069: Trim takes the middle out of a projected spline between two lines, and both pieces stay
/// on the spline: after it moved by 20 they end on the same lines, where the spline crosses them
/// now, and at its own ends. The spline stays in its link, hidden, and only the ends of a piece
/// show as points. One undo step; saved and opened again, the sketch solves to the same bits. An
/// end that was never cut is free along the spline: one freedom each.
#[test]
fn trimming_a_projected_spline_leaves_pieces_that_follow_it() {
    let mut s = Session::default();
    let (station, target) = s_station_projected(&mut s);
    rail(&mut s, "left", -10.0);
    rail(&mut s, "right", 12.0);
    let (before, undo) = (s.doc.to_json(), s.undo.len());
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": [0, 0]}));
    let pieces = ids(&r["result"]["pieces"]);
    assert_eq!(pieces.len(), 2, "{r}");
    assert_eq!(r["result"]["follows"], json!("s1"), "{r}");
    let held: Vec<Value> = r["result"]["ends"].as_array().unwrap().iter().map(|e| e["held_on"].clone()).collect();
    assert_eq!(held, [json!([]), json!(["left"]), json!(["right"]), json!([])], "{r}");
    assert_eq!(r["sketch"]["dof"], json!(2), "{r}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    let sk = s.doc.sketch(target).unwrap();
    let source = sk.curve_index("s1").unwrap();
    assert!(sk.curves[source].link.is_some() && sk.cut_source_of(source) && !crate::view::sketch_curve_visible(sk, source));
    for id in &pieces {
        let points = sk.curves[sk.curve_index(id).unwrap()].kind.point_ids();
        let shown: Vec<bool> = points.iter().map(|p| crate::view::sketch_point_visible(sk, *p)).collect();
        assert_eq!(shown, (0..points.len()).map(|i| i == 0 || i + 1 == points.len()).collect::<Vec<_>>(), "{id}");
    }
    let check = |sk: &solidcraft_sketch::Sketch, up: f64, what: &str| {
        assert_on_s(sk, &pieces[0], [-30.0, -10.0], up, what);
        assert_on_s(sk, &pieces[1], [12.0, 30.0], up, what);
    };
    check(sk, 0.0, "cut");
    move_station(&mut s, station, [0.0, 20.0], target);
    check(&evaluated(&s, target), 20.0, "moved");
    // Saved and opened again: the same.
    let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(evaluated(&opened, target), evaluated(&s, target));
    while s.doc.to_json() != before {
        assert!(s.undo.len() > undo, "Undo puts the spline back whole");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// Break makes two pieces with one point between them, free along the spline: with the two outer
/// ends that is three freedoms. The point is dragged from x = 10 to x = -10, over the spline's
/// knot at x = 0, and then the outer end of the second piece from x = 30 to x = 20: the pointer
/// is on the spline, so both reach it. Both pieces follow at every step with the ids and the
/// number of points they had. A drag past the other end stops before it. In a live drag (its frames
/// solve nothing but the sketch) and in a scripted one the same.
#[test]
fn the_ends_of_the_pieces_of_a_broken_projected_spline_drag_along_it() {
    for live in [true, false] {
        let mut s = Session::default();
        let (_, target) = s_station_projected(&mut s);
        let at = on_s(10.0, 0.0);
        let r = run(&mut s, "sketch.break", json!({"curve": "s1", "points": [[at.x, at.y]]}));
        let pieces = ids(&r["curves"]);
        assert_eq!((pieces.len(), &r["follows"], &r["sketch"]["dof"]), (2, &json!("s1"), &json!(3)), "{r}");
        let shape = |s: &Session| -> Vec<Vec<String>> {
            let sk = s.doc.sketch(target).unwrap();
            pieces
                .iter()
                .map(|id| sk.curves[sk.curve_index(id).unwrap()].kind.point_ids().iter().map(|p| sk.points[*p].id.clone()).collect())
                .collect()
        };
        let points = shape(&s);
        let [first, second] = [&pieces[0], &pieces[1]].map(|id| end_ids(s.doc.sketch(target).unwrap(), id));
        assert_eq!(first[1], second[0], "one point between the two");
        let drag = |s: &mut Session, point: &str, from: f64, to: f64| {
            let (from, to) = (on_s(from, 0.0), on_s(to, 0.0));
            let r = run(s, "sketch.drag", json!({"entity": point, "from": [from.x, from.y], "to": [to.x, to.y], "live": live}));
            assert_eq!(shape(s), points, "live {live}: {point}");
            cad_values::Vec2::new(r["at"][0].as_f64().unwrap(), r["at"][1].as_f64().unwrap())
        };
        for (from, to) in [(10.0, 4.0), (4.0, -4.0), (-4.0, -10.0)] {
            let got = drag(&mut s, &first[1], from, to);
            assert!(got.dist(on_s(to, 0.0)) < 1e-5, "live {live}: {got:?}, not at x = {to}");
            assert_on_s(s.doc.sketch(target).unwrap(), &pieces[0], [-30.0, to], 0.0, "the first piece");
            assert_on_s(s.doc.sketch(target).unwrap(), &pieces[1], [to, 30.0], 0.0, "the second piece");
        }
        let got = drag(&mut s, &second[1], 30.0, 20.0);
        assert!(got.dist(on_s(20.0, 0.0)) < 1e-5, "live {live}: {got:?}");
        assert_on_s(s.doc.sketch(target).unwrap(), &pieces[1], [-10.0, 20.0], 0.0, "shortened");
        let got = drag(&mut s, &second[1], 20.0, -25.0);
        assert!(got.x > -10.0, "live {live}: the end stops before the other one: {got:?}");
        assert_on_s(s.doc.sketch(target).unwrap(), &pieces[1], [-10.0, got.x], 0.0, "stopped");
        // A piece is the projected curve: grabbed in its middle, it stays.
        let before = s.doc.sketch(target).unwrap().clone();
        run(&mut s, "sketch.drag", json!({"entity": pieces[0], "from": [-20, -11.1], "to": [-20, 10], "live": live}));
        assert_eq!(s.doc.sketch(target).unwrap().points, before.points);
        if live {
            let r = run(&mut s, "sketch.drag_end", json!({}));
            assert_eq!(r["sketch"]["solved"], json!(true), "{r}");
        }
    }
}

/// The left half of a projected ellipse with half axes 20 and 10, cut by x = 0, and then without
/// the line that cut it: its ends stay on the ellipse and drag along it. A quarter of an ellipse
/// is a quarter of its length, so the piece is 1/2 of it, with its start (0, 10) dragged on to
/// (20, 0) 3/4, back again 1/2, and at (-20, 0) 1/4. Every point fulfils `(x/20)² + (y/10)² = 1`.
/// The start is never dragged past the end at (0, -10).
#[test]
fn the_end_of_a_piece_of_a_projected_ellipse_drags_over_its_start_and_back() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "e1"}]}));
    rail(&mut s, "cut", 0.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "e1", "at": [20, 0]}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    run(&mut s, "sketch.delete", json!({"entities": ["cut"]}));
    let length = |s: &Session| {
        let sk = s.doc.sketch(target).unwrap();
        for p in along_piece(sk, &piece) {
            assert!(((p.x / 20.0) * (p.x / 20.0) + (p.y / 10.0) * (p.y / 10.0) - 1.0).abs() < 1e-7, "{p:?}");
        }
        let [a, b] = sk.curves[sk.curve_index(&piece).unwrap()].cut_span.expect("a live piece");
        (b - a).abs()
    };
    assert!((length(&s) - 0.5).abs() < 1e-6);
    let sk = s.doc.sketch(target).unwrap();
    let start = end_ids(sk, &piece).into_iter().find(|p| sk.points[sk.point_index(p).unwrap()].pos.y > 0.0).unwrap();
    let d = 0.5_f64.sqrt();
    let mut at = [0.0, 10.0];
    for (to, share) in [
        ([20.0 * d, 10.0 * d], None),
        ([20.0, 0.0], Some(0.75)),
        ([20.0 * d, 10.0 * d], None),
        ([0.0, 10.0], Some(0.5)),
        ([-20.0 * d, 10.0 * d], None),
        ([-20.0, 0.0], Some(0.25)),
    ] {
        run(&mut s, "sketch.drag", json!({"entity": start, "from": at, "to": to, "live": true}));
        at = to;
        let got = length(&s);
        assert!(share.is_none_or(|share: f64| (got - share).abs() < 1e-5), "{to:?}: {got} of the ellipse");
    }
    for to in [[-20.0 * d, -10.0 * d], [0.0, -10.0], [20.0 * d, -10.0 * d]] {
        run(&mut s, "sketch.drag", json!({"entity": start, "from": at, "to": to, "live": true}));
        at = to;
        assert!(length(&s) < 0.25 + 1e-5, "not past the end and round again");
    }
    run(&mut s, "sketch.drag_end", json!({}));
}

/// The line that cuts a projected spline is itself projected, from `Rails`, and moves: the piece's
/// end goes along, from x = -10 to x = -15. Moved to x = 100 it no longer meets the spline: the sketch
/// says so, and the whole piece is as last solved. Moved to the line at x = 12 that holds the
/// other end, it leaves the piece no length: a warning, and its last shape, ends and all. The rest
/// of the sketch can still be drawn, constrained and dragged. Back at x = -10 all is as it was, with
/// the same ids.
#[test]
fn a_piece_keeps_its_last_shape_while_its_cutters_give_it_none() {
    let mut s = Session::default();
    let rails = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[-10, -60], [-10, 60]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let (_, target) = s_station_projected(&mut s);
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Rails", "curve": "l1"}]}));
    rail(&mut s, "right", 12.0);
    run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}));
    let piece = pieces_of(s.doc.sketch(target).unwrap(), "s1")[0].clone();
    let r = run(&mut s, "sketch.trim", json!({"curve": piece, "at": at_s(20.0)}));
    let piece = r["result"]["trimmed"].as_str().unwrap().to_string();
    assert_eq!(ids(&r["result"]["pieces"]), std::slice::from_ref(&piece), "a piece cut again keeps its id: {r}");
    let whole = evaluated(&s, target);
    assert_on_s(&whole, &piece, [-10.0, 12.0], 0.0, "cut twice");
    run(&mut s, "sketch.finish", json!({}));
    let mut x = -10.0;
    let mut move_rail = |s: &mut Session, to: f64| {
        run(s, "sketch.edit", json!({"sketch": rails}));
        run(s, "sketch.move", json!({"entities": ["l1"], "translate": [to - x, 0.0]}));
        run(s, "sketch.finish", json!({}));
        x = to;
        let result = s.model.result(target).unwrap();
        (evaluated(s, target), result.warning.clone().or(result.error.as_ref().map(|e| e.to_string())).unwrap_or_default())
    };
    let (sk, said) = move_rail(&mut s, -15.0);
    assert_on_s(&sk, &piece, [-15.0, 12.0], 0.0, "moved");
    assert_eq!(said, "");
    let (sk, said) = move_rail(&mut s, 100.0);
    // Where it last solved: as stored, or as shown before.
    let from = if along_piece(&sk, &piece)[0].x < -12.0 { -15.0 } else { -10.0 };
    assert_on_s(&sk, &piece, [from, 12.0], 0.0, "ends and inside of one state");
    assert!(!said.is_empty(), "the sketch does not solve");
    let (sk, said) = move_rail(&mut s, 12.0);
    assert!(said.contains(&format!("the ends of {piece} met on the projected curve")), "{said}");
    let from = if along_piece(&sk, &piece)[0].x < -12.0 { -15.0 } else { -10.0 };
    assert_on_s(&sk, &piece, [from, 12.0], 0.0, "ends and inside of one state, met");
    let undo = s.undo.len();
    run(&mut s, "sketch.edit", json!({"sketch": target}));
    run(&mut s, "sketch.line", json!({"points": [[50, 50], [60, 51]], "ids": ["aside"], "connect": false, "infer": false}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "aside"}));
    let shape = along_piece(s.doc.sketch(target).unwrap(), &piece);
    for live in [true, false] {
        let [start, _] = end_ids(s.doc.sketch(target).unwrap(), "aside");
        let from = evaluated(&s, target).points.iter().find(|p| p.id == start).unwrap().pos;
        run(&mut s, "sketch.drag", json!({"entity": start, "from": [from.x, from.y], "to": [from.x, from.y + 5.0], "live": live}));
        if live {
            run(&mut s, "sketch.drag_end", json!({}));
        }
        let sk = s.doc.sketch(target).unwrap();
        let ends = end_ids(sk, "aside").map(|id| sk.points[sk.point_index(&id).unwrap()].pos);
        assert!(ends.iter().all(|p| (p.y - from.y - 5.0).abs() < 1e-6), "live {live}: {ends:?}, from {from:?}");
        let miss = along_piece(sk, &piece).iter().zip(&shape).map(|(a, b)| a.dist(*b)).fold(0.0, f64::max);
        assert!(miss < 1e-9, "live {live}: {piece} moved by {miss}");
    }
    while s.undo.len() > undo {
        run(&mut s, "edit.undo", json!({}));
    }
    if s.active_sketch.is_some() {
        run(&mut s, "sketch.finish", json!({}));
    }
    let (sk, said) = move_rail(&mut s, -10.0);
    assert_on_s(&sk, &piece, [-10.0, 12.0], 0.0, "back");
    assert_eq!(said, "");
    assert_eq!(sk.points.iter().map(|p| &p.id).collect::<Vec<_>>(), whole.points.iter().map(|p| &p.id).collect::<Vec<_>>());
}

/// Deleting each constraint of a piece in turn, and the line that cut it. Without the cutter's
/// constraint, or the line, the end stays on the spline and drags along it. Without what holds an
/// end on the spline, the piece is an ordinary spline, which the reply names. An end is never off
/// the spline with the piece still live. After the station moves by 20 the end that is held
/// nowhere else is at its share of the length.
#[test]
fn deleting_what_holds_a_piece_leaves_it_live_or_releases_it_and_says_so() {
    let mut s = Session::default();
    let (station, target) = s_station_projected(&mut s);
    rail(&mut s, "left", -10.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    let sk = s.doc.sketch(target).unwrap();
    let source = sk.curve_index("s1").unwrap();
    let mut held: Vec<(String, bool)> = sk
        .constraints
        .iter()
        .map(|k| (k.id.clone(), matches!(k.kind, solidcraft_sketch::ConstraintKind::PointOnCurve { c, .. } if c == source)))
        .collect();
    assert_eq!(held.iter().filter(|(_, tie)| *tie).count(), 2, "each end is held on the spline: {held:?}");
    assert_eq!(held.len(), 3, "and one on the line: {held:?}");
    held.push(("left".into(), false));
    for (id, tie) in held {
        let r = run(&mut s, "sketch.delete", json!({"entities": [id]}));
        let sk = s.doc.sketch(target).unwrap();
        if tie {
            assert_eq!(r["sketch"]["released"], json!([piece]), "{r}");
            let curve = &sk.curves[sk.curve_index(&piece).unwrap()];
            assert!(curve.cut_from.is_none() && curve.kind.point_ids().iter().all(|p| !sk.points[*p].fixed));
        } else {
            assert!(r["sketch"].get("released").is_none(), "{r}");
            assert_eq!(r["sketch"]["dof"], json!(2), "both ends are free along the spline: {r}");
            assert_on_s(sk, &piece, [-10.0, 30.0], 0.0, &id);
            move_station(&mut s, station, [0.0, 20.0], target);
            assert_on_s(&evaluated(&s, target), &piece, [-10.0, 30.0], 20.0, &id);
        }
        while s.doc.sketch(target).unwrap().curve_index("left").is_none()
            || s.doc.sketch(target).unwrap().constraints.len() < 3
            || evaluated(&s, station).points[1].pos.y != 0.0
        {
            run(&mut s, "edit.undo", json!({}));
        }
        if s.active_sketch != Some(target) {
            run(&mut s, "sketch.edit", json!({"sketch": target}));
        }
    }
}

/// What a piece of a projected spline refuses, and with what reason: whatever would shape it
/// another way than its source does, hold one of the points computed from it, or measure its length.
/// Each refusal leaves the design as it was.
#[test]
fn a_piece_of_a_projected_spline_refuses_what_its_source_decides() {
    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    rail(&mut s, "left", -10.0);
    run(&mut s, "sketch.point", json!({"point": [50, 50]}));
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    let sk = s.doc.sketch(target).unwrap();
    let inner = sk.points[sk.curves[sk.curve_index(&piece).unwrap()].kind.point_ids()[1]].id.clone();
    let free = sk.points.iter().find(|p| p.pos == cad_values::Vec2::new(50.0, 50.0)).unwrap().id.clone();
    let follows = "follows a projected curve";
    let before = s.doc.to_json();
    for (cmd, params, why) in [
        ("sketch.extend", json!({"curve": piece, "at": [29, 2]}), "drag its end along the projected curve instead"),
        ("sketch.extend", json!({"curves": [piece, "left"]}), "drag its end along the projected curve instead"),
        ("sketch.fillet", json!({"a": piece, "b": "left", "radius": 1}), follows),
        ("sketch.chamfer.equal_distance", json!({"a": piece, "b": "left", "distance": 1}), follows),
        ("sketch.mirror", json!({"entities": [piece], "line": "left"}), follows),
        ("sketch.pattern.rectangular", json!({"entities": [piece], "count": 2, "spacing": 80}), follows),
        ("sketch.spline.control_polygon", json!({"curve": piece}), follows),
        ("sketch.spline.reverse", json!({"curve": piece}), follows),
        ("sketch.spline.handles", json!({"curve": piece}), follows),
        ("sketch.spline.insert_point", json!({"curve": piece, "at": [0, 0]}), follows),
        ("sketch.spline.remove_point", json!({"curve": piece, "point": inner}), follows),
        ("sketch.point.divide", json!({"curve": piece, "segments": 3}), follows),
        ("sketch.constraint.coincident", json!({"a": free, "b": inner}), "is inside"),
        ("sketch.constraint.fix", json!({"entity": inner, "fixed": false}), "is inside"),
        ("sketch.delete", json!({"entities": [inner]}), "is inside"),
        ("sketch.line", json!({"points": [inner, [20, 50]], "infer": false}), "is inside"),
        ("sketch.move", json!({"entities": [inner], "translate": [1, 1]}), "is inside"),
        ("sketch.group.make", json!({"curves": [piece]}), "break the link"),
        ("sketch.trim", json!({"curve": "s1", "at": [0, 0]}), "already cut into"),
    ] {
        let e = s.execute(cmd, &params).expect_err(cmd).to_string();
        assert!(e.contains(why), "{cmd} {params}: {e}");
        assert_eq!(s.doc.to_json(), before, "{cmd}: a refusal changes nothing");
    }
}

/// A copy of a piece is an ordinary spline with free points, moved it is one too, and Break Link
/// makes the piece one in place and takes the hidden source away. Deleting the last piece takes the
/// source as well.
#[test]
fn a_copied_moved_or_unlinked_piece_is_an_ordinary_spline() {
    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    rail(&mut s, "left", -10.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    let shape = along_piece(s.doc.sketch(target).unwrap(), &piece);
    let ordinary = |s: &Session, id: &str, up: f64| {
        let sk = s.doc.sketch(target).unwrap();
        let curve = &sk.curves[sk.curve_index(id).unwrap()];
        assert!(curve.cut_from.is_none() && curve.cut_span.is_none() && curve.link.is_none(), "{curve:?}");
        assert!(curve.kind.point_ids().iter().all(|p| !sk.points[*p].fixed));
        for (p, q) in along_piece(sk, id).iter().zip(&shape) {
            assert!(p.dist(*q + cad_values::Vec2::new(0.0, up)) < 1e-6, "{p:?}, not {up} over {q:?}");
        }
    };
    let r = run(&mut s, "sketch.move", json!({"entities": [piece], "translate": [0, 50], "copy": true}));
    ordinary(&s, &ids(&r["curves"])[0], 50.0);
    assert_on_s(s.doc.sketch(target).unwrap(), &piece, [-10.0, 30.0], 0.0, "the original stays live");
    run(&mut s, "edit.undo", json!({}));
    let r = run(&mut s, "sketch.move", json!({"entities": [piece], "translate": [0, 50]}));
    assert!(!r["released"].as_array().unwrap().is_empty(), "the constraints that held it are named: {r}");
    ordinary(&s, &piece, 50.0);
    run(&mut s, "edit.undo", json!({}));
    let link = s.doc.sketch(target).unwrap().links[0].id.clone();
    run(&mut s, "sketch.break_link", json!({"link": link}));
    ordinary(&s, &piece, 0.0);
    assert!(s.doc.sketch(target).unwrap().curve_index("s1").is_none(), "the hidden source is gone");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "sketch.delete", json!({"entities": [piece]}));
    let sk = s.doc.sketch(target).unwrap();
    assert_eq!(sk.curves.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["left"]);
}

/// An offset of a piece, 2 mm to its side, follows the piece when the spline moves by 20: its ends
/// are 2 mm from the piece's, as an offset's ends lie along the curve's normal (the offset is
/// fitted within 0.002 mm).
#[test]
fn an_offset_of_a_piece_follows_the_projected_spline() {
    let mut s = Session::default();
    let (station, target) = s_station_projected(&mut s);
    rail(&mut s, "left", -10.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    let r = run(&mut s, "sketch.offset", json!({"curves": [piece], "distance": 2}));
    let offset = ids(&r["curves"])[0].clone();
    let check = |sk: &solidcraft_sketch::Sketch, up: f64| {
        assert_on_s(sk, &piece, [-10.0, 30.0], up, "the piece");
        let ends = |id: &str| end_ids(sk, id).map(|p| sk.points[sk.point_index(&p).unwrap()].pos);
        for (p, q) in ends(&offset).into_iter().zip(ends(&piece)) {
            assert!((p.dist(q) - 2.0).abs() < 0.0021, "{p:?} from {q:?}");
        }
    };
    check(&evaluated(&s, target), 0.0);
    move_station(&mut s, station, [0.0, 20.0], target);
    check(&evaluated(&s, target), 20.0);
}

/// A sheet lofted from a piece that a later sketch projects, up to a short line at z = 20: it stays
/// when the piece's end is dragged from x = 12 over the spline's knot at x = 0 to x = -5, and when
/// the spline moves by 5, which takes the end to x = 0. The sheet reaches as far as the piece.
#[test]
fn a_loft_on_a_projected_piece_survives_a_drag_and_a_moved_source() {
    let mut s = Session::default();
    let (station, target) = s_station_projected(&mut s);
    rail(&mut s, "right", 12.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(20.0)}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    run(&mut s, "sketch.delete", json!({"entities": ["right"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Later"}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"sketch": target, "curve": piece}]}));
    let later = ids(&r["created"]["curves"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Upper"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [-29, 0]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "Later", "curves": [later]}, {"sketch": "Upper", "curves": ["l1"]}]}));
    let reaches = |s: &Session, x: f64, what: &str| {
        let said: Vec<String> = s.model.results.iter().flat_map(|r| [r.error.as_ref().map(|e| e.to_string()), r.warning.clone()]).flatten().collect();
        assert_eq!(said, Vec::<String>::new(), "{what}");
        let bounds = s.model.state().bodies[0].body.exact_bounds().unwrap();
        assert!((bounds.max.x - x).abs() < 1e-5, "{what}: {bounds:?}, not to x = {x}");
    };
    reaches(&s, 12.0, "made");
    run(&mut s, "sketch.edit", json!({"sketch": target}));
    let end = end_ids(s.doc.sketch(target).unwrap(), &piece)[1].clone();
    run(&mut s, "sketch.drag", json!({"entity": end, "from": at_s(12.0), "to": at_s(-5.0)}));
    run(&mut s, "sketch.finish", json!({}));
    reaches(&s, -5.0, "dragged");
    move_station(&mut s, station, [5.0, 0.0], target);
    run(&mut s, "sketch.finish", json!({}));
    reaches(&s, 0.0, "moved");
}

/// A projected fit point spline from (-30, 0) over (0, 14) to (30, 0), the same on both sides of
/// x = 0, broken there: at half its length. Its source gains a point and moves by (-5, 20): the
/// outer ends go to its new ends, and the break is at half of the new length. Both pieces keep
/// their ids and those of their ends, and a loft made on one of them still builds.
#[test]
fn the_pieces_of_a_projected_spline_survive_a_refined_source() {
    let mut s = Session::default();
    let source = station(&mut s);
    let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": source, "curve": "s1"}]}));
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": "s1", "points": [[0, 14]]}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Upper"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [0, 0]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "Target", "curves": [pieces[0]]}, {"sketch": "Upper", "curves": ["l1"]}]}));
    let ends = |sk: &solidcraft_sketch::Sketch| [end_ids(sk, &pieces[0]), end_ids(sk, &pieces[1])];
    let before = ends(&evaluated(&s, target));
    refine_and_move(&mut s, source, [-5.0, 20.0]);
    let said: Vec<String> = s.model.results.iter().flat_map(|r| [r.error.as_ref().map(|e| e.to_string()), r.warning.clone()]).flatten().collect();
    assert_eq!(said, Vec::<String>::new());
    let sk = evaluated(&s, target);
    assert_eq!(ends(&sk), before);
    let pos = |id: &str| sk.points[sk.point_index(id).unwrap()].pos;
    assert!(pos(&before[0][0]).dist(cad_values::Vec2::new(-35.0, 20.0)) < 1e-6 && pos(&before[1][1]).dist(cad_values::Vec2::new(25.0, 20.0)) < 1e-6);
    let spans: Vec<[f64; 2]> = pieces.iter().map(|id| sk.curves[sk.curve_index(id).unwrap()].cut_span.expect("live")).collect();
    assert!((spans[0][1] - 0.5).abs() < 1e-6 && (spans[1][0] - 0.5).abs() < 1e-6, "{spans:?}");
}

/// Two sketches each project the same spline and cut it at x = 10, and keep one side of it: two
/// lofts, up to two lines at z = 20 that meet at x = 10, share the straight edge from the cut to
/// there. Stitch joins them there: two faces and 7 edges, not the 8 of two sheets side by side.
/// After the station moved by 20 it does so again. 0.72.0 gives 7 for the same lofts on a
/// spline of the sketch's own, broken there.
#[test]
fn lofts_on_neighbouring_pieces_of_one_projected_spline_stitch() {
    let mut s = Session::default();
    let (station, _) = s_station_projected(&mut s);
    let half = |s: &mut Session, gone: f64| {
        rail(s, "cut", 10.0);
        let r = run(s, "sketch.trim", json!({"curve": "s1", "at": at_s(gone)}));
        run(s, "sketch.finish", json!({}));
        ids(&r["result"]["pieces"])[0].clone()
    };
    let left = half(&mut s, 20.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Right"}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": station, "curve": "s1"}]}));
    let right = half(&mut s, 0.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Upper"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [10, 0], [30, 0]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    for (sketch, piece, line) in [("Target", left, "l1"), ("Right", right, "l2")] {
        run(&mut s, "surface.loft", json!({"sections": [{"sketch": sketch, "curves": [piece]}, {"sketch": "Upper", "curves": [line]}]}));
    }
    run(&mut s, "surface.stitch", json!({"bodies": ["Body1", "Body2"]}));
    let counts = |s: &mut Session| {
        let r = run(s, "inspect.measure", json!({}));
        assert_eq!(r["body_count"], json!(1), "{r}");
        (r["bodies"][0]["kernel"]["faces"].clone(), r["bodies"][0]["kernel"]["edges"].clone())
    };
    assert_eq!(counts(&mut s), (json!(2), json!(7)));
    run(&mut s, "sketch.edit", json!({"sketch": station}));
    run(&mut s, "sketch.move", json!({"entities": ["s1"], "translate": [0, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(counts(&mut s), (json!(2), json!(7)), "after the station moved");
}

/// `projected-line-pieces-0.72.0.sc`, saved by the 0.72.0 release: a line projected, trimmed at
/// x = -10 and broken near x = 10, before the line it comes from moved up by 20. It opens as before:
/// both pieces live, on y = 20, from the cutting line to the line's end at x = 30.
#[test]
fn line_pieces_saved_by_0_72_0_follow_as_before() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/projected-line-pieces-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.doc.load_warnings.is_empty(), "{:?}", s.doc.load_warnings);
    let sk = evaluated(&s, 2);
    assert_eq!(pieces_of(&sk, "l1"), ["l2", "l4"]);
    let ([a, b], [c, d]) = (piece_ends(&sk, "l2"), piece_ends(&sk, "l4"));
    assert!([a, b, c, d].iter().all(|p| (p[1] - 20.0).abs() < 1e-6), "{a:?} {b:?} {c:?} {d:?}");
    assert!((a[0] + 10.0).abs() < 1e-6 && b == c && (d[0] - 30.0).abs() < 1e-6, "{a:?} {b:?} {c:?} {d:?}");
}

/// `projected-spline-piece-edited-0.72.0.sc`: a design with the piece of the S curve from x = -10,
/// where a line cuts it, to its end, in `Target` and again in `Loose`. 0.72.0 opened it with the
/// piece in the right shape, as a spline with fixed points, and saved it after these edits. In
/// `Target` a point joined to an inner point, another one freed and a line drawn from a third. In
/// `Loose` what holds the end on the spline deleted, and the end moved to (35, 5). Then the station
/// moved up by 20. It opens with a warning for each and evaluates: in `Target` the piece follows
/// again, and in `Loose` it is an ordinary spline where 0.72.0 left it.
#[test]
fn a_piece_edited_by_0_72_0_opens_and_follows_or_is_an_ordinary_spline() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/projected-spline-piece-edited-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.compute_all", json!({}));
    let said = s.doc.load_warnings.join("\n");
    for part in [
        "Target: removed constraints on points inside a piece of a projected curve",
        "(k1)",
        "Target: no longer joined",
        "from",
        "Target: computed again from the projected curve they were cut from: s2",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert!(said.contains("Loose: no longer on the projected curve they were cut from, ordinary splines now: s2"), "{said}");
    let failed: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect();
    assert_eq!(failed, Vec::<String>::new());
    assert_on_s(&evaluated(&s, 2), "s2", [-10.0, 30.0], 20.0, "Target");
    let loose = evaluated(&s, 3);
    assert!(loose.curves[loose.curve_index("s2").unwrap()].cut_from.is_none());
    let [_, end] = end_ids(&loose, "s2");
    assert!(loose.points[loose.point_index(&end).unwrap()].pos.dist(cad_values::Vec2::new(35.0, 5.0)) < 1e-9);
}

/// The points of `sk` that show nowhere because of a cut projected spline, by id.
fn hidden_points(sk: &solidcraft_sketch::Sketch) -> Vec<String> {
    let mut hidden = vec![false; sk.points.len()];
    sk.mark_points_behind_pieces(&mut hidden);
    sk.points.iter().zip(hidden).filter(|(_, hidden)| *hidden).map(|(p, _)| p.id.clone()).collect()
}

/// The constraints of `sk` that name one of the points `ids`.
fn holding(sk: &solidcraft_sketch::Sketch, ids: &[String]) -> Vec<String> {
    let holds = |k: &&solidcraft_sketch::Constraint| k.kind.indices().0.iter().any(|p| ids.contains(&sk.points[*p].id));
    sk.constraints.iter().filter(holds).map(|k| k.id.clone()).collect()
}

/// The right half of the projected S curve, cut at x = 0 by a line. It has as many control points as
/// the whole curve, five, with a knot that changes nothing in its middle, at x = 15. They are the
/// polar form at three neighbouring knots of 0 (four times), 15 and 30 (four times), `x` their mean
/// and `y` that mean less their product over 900: (0, 0), (5, 5), (15, 15), (25, 10), (30, 0). The
/// three in the middle show nowhere, and nor do the hidden curve's own, one of them at (20, 20) and
/// one at (30, 0). A line from the piece's (5, 5) and a rectangle on the curve's (20, 20) are drawn
/// there without being tied to them. No snap and no `near` finds them. A line drawn from the free end
/// at (30, 0) is joined to the piece, not to the hidden curve's end: it goes along when the end is
/// dragged.
#[test]
fn drawing_over_the_hidden_points_of_a_piece_joins_only_what_shows() {
    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    rail(&mut s, "cut", 0.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    let sk = s.doc.sketch(target).unwrap();
    let hidden = hidden_points(sk);
    assert_eq!(hidden.len(), 3 + 5, "three of the piece and the hidden curve's five: {hidden:?}");
    for at in [[5.0, 5.0], [15.0, 15.0], [25.0, 10.0], [20.0, 20.0], [30.0, 0.0]] {
        let at = cad_values::Vec2::new(at[0], at[1]);
        assert!(hidden.iter().any(|p| sk.points[sk.point_index(p).unwrap()].pos.dist(at) < 1e-9), "{at:?}");
    }
    let held = holding(sk, &hidden);
    let snaps = |s: &mut Session, at: [f64; 2]| -> Vec<String> {
        let r = run(s, "sketch.snap", json!({"at": at, "radius": 0.5}));
        r["snaps"].as_array().unwrap().iter().filter_map(|x| Some(x["point"].as_str()?.to_string())).collect()
    };
    for at in [[15.0, 15.0], [20.0, 20.0]] {
        assert_eq!(snaps(&mut s, at), Vec::<String>::new(), "{at:?}");
    }
    let [_, end] = end_ids(s.doc.sketch(target).unwrap(), &piece);
    assert_eq!(snaps(&mut s, [30.0, 0.0]), std::slice::from_ref(&end));
    let e = s.execute("sketch.move_points", &json!({"moves": [{"near": [20, 20], "to": [25, 25]}]})).unwrap_err().to_string();
    assert!(e.contains("no sketch point within"), "{e}");

    run(&mut s, "sketch.line", json!({"points": [[5, 5], [5, 40]], "ids": ["up"], "infer": false}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 20], "p1": [40, 50]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [50, 0]], "ids": ["on"], "infer": false}));
    let sk = s.doc.sketch(target).unwrap();
    assert_eq!(holding(sk, &hidden), held, "nothing new holds a hidden point");
    let uses = |p: &String| sk.curves.iter().filter(|c| c.kind.uses(sk.point_index(p).unwrap())).count();
    assert!(hidden.iter().all(|p| uses(p) == 1), "and nothing drawn runs from one");
    assert_on_s(sk, &piece, [0.0, 30.0], 0.0, "drawn over");
    run(&mut s, "sketch.drag", json!({"entity": end, "from": at_s(30.0), "to": at_s(24.0)}));
    let sk = s.doc.sketch(target).unwrap();
    assert_on_s(sk, &piece, [0.0, 24.0], 0.0, "dragged");
    let [start, _] = end_ids(sk, "on");
    let start = sk.points[sk.point_index(&start).unwrap()].pos;
    assert!(start.dist(on_s(24.0, 0.0)) < 1e-5, "the line goes along: {start:?}");
}

/// Auto Constrain joins what shows and lies together, here a point 0.005 mm from the free end of
/// the same half of the S curve, and leaves out the hidden points: another point is as near to
/// the piece's own control point at (15, 15). So of the freedoms, 1 of the end along the curve and
/// 2 of each point, the joined point's 2 go.
#[test]
fn auto_constrain_passes_over_the_hidden_points_of_a_piece() {
    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    rail(&mut s, "cut", 0.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    for at in [[15.005, 15.0], [30.005, 0.0]] {
        run(&mut s, "sketch.point", json!({"point": at}));
    }
    let sk = s.doc.sketch(target).unwrap();
    let hidden = hidden_points(sk);
    let held = holding(sk, &hidden);
    let r = run(&mut s, "sketch.auto_constrain", json!({"dimensions": false}));
    assert_eq!((r["added"].as_array().unwrap().len(), &r["dof"]), (1, &json!(3)), "{r}");
    let sk = s.doc.sketch(target).unwrap();
    assert_eq!(holding(sk, &hidden), held);
    let [_, end] = end_ids(sk, &piece);
    let added = r["added"][0].as_str().unwrap();
    assert!(holding(sk, &[end]).iter().any(|k| k == added), "{r}");
    assert_eq!(sk.curves[sk.curve_index(&piece).unwrap()].cut_from.as_deref(), Some("s1"));
}

/// Trim takes a projected curve that nothing crosses away whole, and Trim along a path does the same
/// and says the same, its dry run too: the curve, in one undo step, and its link with it as it had
/// no other. The same for the last piece of a projected spline that is left: its hidden source
/// doesn't come back.
#[test]
fn both_trims_take_an_uncrossed_projected_spline_away_whole() {
    let gone = |s: &Session, target: u64, rest: &[&str], what: &str| {
        let sk = s.doc.sketch(target).unwrap();
        assert_eq!(sk.curves.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), rest, "{what}");
        assert!(sk.links.is_empty(), "{what}: {:?}", sk.links);
    };
    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    for cut in [false, true] {
        let (curve, rest): (String, &[&str]) = if cut {
            rail(&mut s, "left", -10.0);
            let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}));
            (ids(&r["result"]["pieces"])[0].clone(), &["left"])
        } else {
            ("s1".into(), &[])
        };
        let (before, undo) = (s.doc.to_json(), s.undo.len());
        let deleted = json!({"deleted": curve});
        let r = run(&mut s, "sketch.trim", json!({"curve": curve, "at": at_s(20.0)}));
        assert_eq!(r["result"], deleted, "{r}");
        gone(&s, target, rest, "Trim");
        assert_eq!(s.undo.len(), undo + 1);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);

        let stroke = json!([[20, 5], [20, 18]]);
        let dry = run(&mut s, "sketch.trim.path", json!({"points": stroke, "dry_run": true}));
        assert_eq!(s.doc.to_json(), before, "a dry run changes nothing");
        let r = run(&mut s, "sketch.trim.path", json!({"points": stroke}));
        for r in [&dry, &r] {
            assert_eq!((&r["trimmed"], &r["skipped"]), (&json!([deleted]), &json!([])), "{r}");
            assert_eq!(r["removed"].as_array().unwrap().len(), 1, "{r}");
        }
        assert_eq!(dry["removed"], r["removed"]);
        gone(&s, target, rest, "Trim along a path");
        assert_eq!(s.undo.len(), undo + 1);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
    }
}

/// One stroke over a projected edge of a face, which nothing crosses, and on over a line of the
/// sketch's own: both go, in the order the stroke crosses them, in one undo step. The link stays for
/// the face's three other edges, and the edge doesn't come back when the model is recomputed.
#[test]
fn a_stroke_over_an_uncrossed_projected_edge_goes_on_after_it() {
    let mut s = Session::default();
    let (sid, bottom, _) = top_face_sketch(&mut s);
    run(&mut s, "sketch.line", json!({"points": [[3, 2], [8, 2]], "ids": ["own"], "connect": false, "infer": false}));
    let undo = s.undo.len();
    let stroke = json!([[5, -3], [5, 5]]);
    let dry = run(&mut s, "sketch.trim.path", json!({"points": stroke, "dry_run": true}));
    assert_eq!(s.undo.len(), undo);
    let r = run(&mut s, "sketch.trim.path", json!({"points": stroke}));
    for r in [&dry, &r] {
        assert_eq!(r["trimmed"], json!([{"deleted": bottom}, {"deleted": "own"}]), "{r}");
        assert_eq!(r["removed"].as_array().unwrap().len(), 2, "{r}");
    }
    assert_eq!(s.undo.len(), undo + 1);
    let left = |sk: &solidcraft_sketch::Sketch| {
        assert_eq!(sk.links.len(), 1);
        assert_eq!((sk.curves.len(), sk.link_curves(&sk.links[0].id).len()), (3, 3));
        assert!(sk.curve_index(&bottom).is_none() && sk.curves.iter().all(|c| !c.construction));
    };
    left(s.doc.sketch(sid).unwrap());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    left(&evaluated(&s, sid));
}

/// The rest of a cut projected edge is hidden, so nothing of the user's own stops there: a spline
/// over it at (6, 0), where the edge was cut away up to x = 10, is crossed by nothing that shows
/// and goes whole. Another one, below the edge, extends over it to the next line that shows, at
/// y = 8. 0.72.0 stopped both at the hidden rest, at y = 0.
#[test]
fn trimming_an_own_spline_passes_over_the_hidden_rest_of_a_projected_edge() {
    let mut s = Session::default();
    let (sid, bottom, _) = top_face_sketch(&mut s);
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 10]], "ids": ["cut"], "connect": false, "infer": false}));
    run(&mut s, "sketch.trim", json!({"curve": bottom, "at": [5, 0]}));
    let spline = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[3, -10], [6, 0], [3, 10]]}))["curves"])[0].clone();
    run(&mut s, "sketch.trim", json!({"curve": spline, "at": [3, -10]}));
    let sk = s.doc.sketch(sid).unwrap();
    assert!(sk.curves.iter().all(|c| !matches!(c.kind, solidcraft_sketch::CurveKind::Spline { .. })), "{:?}", sk.curves);
    assert_eq!(pieces_of(sk, &bottom).len(), 1, "the edge's piece stays");
    run(&mut s, "sketch.line", json!({"points": [[3, 8], [7, 8]], "ids": ["stop"], "connect": false, "infer": false}));
    let spline = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[4, -20], [5, -12], [5, -5]]}))["curves"])[0].clone();
    run(&mut s, "sketch.extend", json!({"curve": spline, "at": [5, -5]}));
    let sk = s.doc.sketch(sid).unwrap();
    let [_, end] = end_ids(sk, &spline);
    let end = sk.points[sk.point_index(&end).unwrap()].pos;
    assert!((end.y - 8.0).abs() < 1e-5, "{end:?}");
}

/// The rim of a cylinder of radius 20 on a plane turned by 60 degrees is an ellipse with half axes
/// 20 and 10, about (0, 10 sin 60°). It is cut by x = 0. With the plane turned back to 0 it is a
/// circle, which the piece can't follow. The next edit of the sketch, a point somewhere else,
/// stores the piece as an ordinary spline, and says so. So does the first frame of a drag.
#[test]
fn an_edit_names_the_pieces_that_the_changed_model_released() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "60 deg"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "diameter": 40, "height": 10, "operation": "new_body"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "tilt", "name": "Tilted"}));
    let target = run(&mut s, "sketch.create", json!({"plane": "Tilted", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [20, 0, 10], "body": "Body1"}]}));
    rail(&mut s, "cut", 0.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "e1", "at": [20, 10.0 * 0.75_f64.sqrt()]}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    run(&mut s, "sketch.point", json!({"point": [50, 40]}));
    let free = evaluated(&s, target).points.iter().find(|p| p.pos == cad_values::Vec2::new(50.0, 40.0)).unwrap().id.clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "0 deg"}));
    run(&mut s, "sketch.edit", json!({"sketch": target}));
    let undo = s.undo.len();
    let mut drag = |to: f64| run(&mut s, "sketch.drag", json!({"entity": free, "from": [to - 2.0, 40], "to": [to, 40], "live": true}));
    let (first, second) = (drag(52.0), drag(54.0));
    assert_eq!(first["sketch"]["released"], json!([piece]), "{first}");
    assert!(second["sketch"].get("released").is_none(), "said once: {second}");
    run(&mut s, "sketch.drag_end", json!({}));
    while s.undo.len() > undo {
        run(&mut s, "edit.undo", json!({}));
    }
    let r = run(&mut s, "sketch.point", json!({"point": [50, 50]}));
    assert_eq!(r["sketch"]["released"], json!([piece]), "{r}");
    let r = run(&mut s, "sketch.point", json!({"point": [50, 55]}));
    assert!(r["sketch"].get("released").is_none(), "said once: {r}");
    let sk = s.doc.sketch(target).unwrap();
    assert!(sk.curves[sk.curve_index(&piece).unwrap()].cut_from.is_none());
}

/// The curves the one Surface Extrude of `s` names, and the area it makes.
fn extruded(s: &Session) -> (Vec<String>, f64) {
    let listed = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::SurfaceExtrude { curves, .. } => Some(curves.clone()),
        _ => None,
    });
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1, "{:?}", said(s));
    (listed.unwrap(), solidcraft_kernel::measure_mass(&bodies[0].body).unwrap().area)
}

/// A sheet extruded from one piece of a projected curve, which Break cuts in two and Trim then
/// takes a part out of: the sheet names both pieces, and has the area of what is left, as it does
/// after the same cuts of a line of the sketch's own. A projected line, 40 long, is cut at x = 10,
/// at 20, and between 25 and 30: 30, 30 and then 25 mm of it by 10 high. For the S curve, cut at x = -10
/// and 0, the area after Break is the one before it.
#[test]
fn a_sheet_on_a_piece_of_a_projected_curve_keeps_all_that_it_is_cut_into() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Rails", "curve": "l1"}]}));
    let source = s.doc.sketch(target).unwrap().curves[0].id.clone();
    for (id, x) in [("a", 10.0), ("b", 25.0), ("c", 30.0)] {
        rail(&mut s, id, x);
    }
    run(&mut s, "sketch.trim", json!({"curve": source, "at": [5, 0]}));
    let piece = pieces_of(s.doc.sketch(target).unwrap(), &source)[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Target", "curves": [piece], "distance": 10}));
    let (_, area) = extruded(&s);
    assert!((area - 300.0).abs() < 1e-6, "{area}");
    run(&mut s, "sketch.edit", json!({"sketch": target}));
    let cut = ids(&run(&mut s, "sketch.break", json!({"curve": piece, "points": [[20, 0]]}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    let (listed, area) = extruded(&s);
    let names = |ids: &[String]| ids.iter().cloned().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(names(&listed), names(&cut));
    assert!((area - 300.0).abs() < 1e-6, "{area}");
    run(&mut s, "sketch.edit", json!({"sketch": target}));
    run(&mut s, "sketch.trim", json!({"curve": cut[1], "at": [27, 0]}));
    let left = pieces_of(s.doc.sketch(target).unwrap(), &source);
    run(&mut s, "sketch.finish", json!({}));
    // Two sheets now: up to x = 25, and from 30 on.
    let listed = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::SurfaceExtrude { curves, .. } => Some(curves.clone()),
        _ => None,
    });
    assert_eq!((left.len(), names(&listed.unwrap())), (3, names(&left)));
    let area: f64 = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure_mass(&b.body).unwrap().area).sum();
    assert!((area - 250.0).abs() < 1e-6, "{area}");

    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    rail(&mut s, "cut", -10.0);
    let piece = ids(&run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(-20.0)}))["result"]["pieces"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Target", "curves": [piece], "distance": 10}));
    let (_, before) = extruded(&s);
    run(&mut s, "sketch.edit", json!({"sketch": target}));
    let cut = ids(&run(&mut s, "sketch.break", json!({"curve": piece, "points": [at_s(0.0)]}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    let (listed, area) = extruded(&s);
    assert_eq!((cut.len(), names(&listed)), (2, names(&cut)));
    assert!((area - before).abs() < 1e-6 * before, "{area}, not {before}");
}

/// Trim asks what crosses a projected curve where the curve is now. It moves by 20, from x between
/// -30 and 30 to between -10 and 50, after `Target` was last stored. The line at x = 40 crosses it
/// since: Trim leaves the piece up to there. The line at x = -20 no longer does: Trim takes the whole
/// projection away.
#[test]
fn trim_looks_for_what_crosses_a_projected_spline_where_it_is_now() {
    for (at, want) in [(40.0, Some([-10.0, 40.0])), (-20.0, None)] {
        let mut s = Session::default();
        let (station, target) = s_station_projected(&mut s);
        rail(&mut s, "rail", at);
        move_station(&mut s, station, [20.0, 0.0], target);
        let [x, y] = at_s(if want.is_some() { 25.0 } else { 0.0 });
        let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": [x + 20.0, y]}));
        let sk = s.doc.sketch(target).unwrap();
        match want {
            Some(want) => {
                let pieces = ids(&r["result"]["pieces"]);
                assert_eq!(pieces.len(), 1, "{r}");
                let along = along_piece(sk, &pieces[0]);
                let got = [along[0].x, along[32].x];
                assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5), "{got:?}");
            }
            None => {
                assert_eq!(r["result"], json!({"deleted": "s1"}), "{r}");
                assert!(sk.links.is_empty());
            }
        }
    }
}

/// The projected fit point spline gets a point more and moves 100 away from the line that cuts it,
/// so that the sketch can't be solved. The piece had a number of points for the curve as it was, and
/// is as last solved: with those points and their ids, and where it was.
#[test]
fn a_piece_keeps_its_last_shape_when_its_source_gains_a_point_and_leaves_its_cutter() {
    let mut s = Session::default();
    let station = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-30, 0], [-10, 10], [10, -10], [30, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": station, "curve": "s1"}]}));
    rail(&mut s, "cut", 0.0);
    let piece = ids(&run(&mut s, "sketch.trim", json!({"curve": "s1", "at": [-10, 10]}))["result"]["pieces"])[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let whole = |s: &Session| {
        let sk = evaluated(s, target);
        let curve = &sk.curves[sk.curve_index(&piece).unwrap()];
        let points: Vec<_> = curve.kind.point_ids().iter().map(|p| sk.points[*p].id.clone()).collect();
        (points, along_piece(&sk, &piece))
    };
    let (points, shape) = whole(&s);
    run(&mut s, "sketch.edit", json!({"sketch": station}));
    run(&mut s, "sketch.spline.insert_point", json!({"curve": "s1", "at": [20, -6]}));
    run(&mut s, "sketch.move", json!({"entities": ["s1"], "translate": [100, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(!said(&s).is_empty(), "the sketch does not solve");
    let (kept, now) = whole(&s);
    assert_eq!(kept, points);
    let miss = now.iter().zip(&shape).map(|(a, b)| a.dist(*b)).fold(0.0, f64::max);
    assert!(miss < 1e-6, "{piece} moved by {miss}");
}

/// Break leaves a piece 1 mm wide in the middle of the S curve. A constraint that joins its two ends
/// would leave it no length, and is refused with that reason; nothing changes.
#[test]
fn a_constraint_that_would_bring_the_ends_of_a_piece_together_is_refused() {
    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": "s1", "points": [at_s(0.0), at_s(1.0)]}))["curves"]);
    assert_eq!(pieces.len(), 3);
    let [a, b] = end_ids(s.doc.sketch(target).unwrap(), &pieces[1]);
    let before = s.doc.to_json();
    let e = s.execute("sketch.constraint.coincident", &json!({"a": a, "b": b})).unwrap_err().to_string();
    assert!(e.contains(&format!("that would bring the ends of {} together", pieces[1])), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A point constrained to the piece from x = -30 to 12 of the S curve, from a place beside the part
/// that was cut off, goes to the piece and not to the hidden rest of the curve. It is still on the
/// piece when the curve is 20 higher.
#[test]
fn a_point_constrained_to_a_piece_goes_to_what_shows_of_it() {
    let mut s = Session::default();
    let (station, target) = s_station_projected(&mut s);
    rail(&mut s, "cut", 12.0);
    let piece = ids(&run(&mut s, "sketch.trim", json!({"curve": "s1", "at": at_s(20.0)}))["result"]["pieces"])[0].clone();
    run(&mut s, "sketch.point", json!({"point": [28, 4]}));
    let free = s.doc.sketch(target).unwrap().points.last().unwrap().id.clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": free, "b": piece}));
    let at = |s: &Session| {
        let sk = evaluated(s, target);
        sk.points[sk.point_index(&free).unwrap()].pos
    };
    assert!(at(&s).dist(on_s(12.0, 0.0)) < 1e-5, "{:?}", at(&s));
    move_station(&mut s, station, [0.0, 20.0], target);
    let (p, sk) = (at(&s), evaluated(&s, target));
    assert!(p.dist(on_s(p.x, 20.0)) < 1e-5 && p.x < 12.0 + 1e-5, "{p:?}");
    assert_on_s(&sk, &piece, [-30.0, 12.0], 20.0, "moved");
}

/// Two lines of the sketch start at the point that two pieces of a projected spline share. They make
/// the corner there, which Fillet rounds by the point alone, and the pieces stay. With one of the
/// lines gone there is only a corner of the other one and a piece, which is refused.
#[test]
fn a_corner_of_two_lines_at_the_end_of_a_piece_is_theirs() {
    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": "s1", "points": [at_s(0.0)]}))["curves"]);
    let [_, corner] = end_ids(s.doc.sketch(target).unwrap(), &pieces[0]);
    run(&mut s, "sketch.line", json!({"points": [corner, [0, 40]], "ids": ["up"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [corner, [40, -30]], "ids": ["down"], "infer": false}));
    let (before, undo) = (s.doc.to_json(), s.undo.len());
    run(&mut s, "sketch.fillet", json!({"point": corner, "radius": 2}));
    let sk = s.doc.sketch(target).unwrap();
    let radii: Vec<f64> = (0..sk.curves.len())
        .filter(|c| matches!(sk.curves[*c].kind, solidcraft_sketch::CurveKind::Arc { .. }))
        .filter_map(|c| sk.radius(c))
        .collect();
    assert!(matches!(radii.as_slice(), [r] if (r - 2.0).abs() < 1e-6), "{radii:?}");
    assert_eq!(pieces_of(sk, "s1"), pieces);
    while s.undo.len() > undo {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "sketch.delete", json!({"entities": ["down"]}));
    for (cmd, size) in [("sketch.fillet", "radius"), ("sketch.chamfer.equal_distance", "distance")] {
        let e = s.execute(cmd, &json!({"point": corner, size: 2})).unwrap_err().to_string();
        assert!(e.contains("follows a projected curve"), "{cmd}: {e}");
    }
}

/// Messages send people to Break Link with a piece of a projected curve. It takes the piece, as it
/// does the curve: the whole projection is ordinary geometry after it, and its hidden rest is gone.
/// The other commands of a link take it too.
#[test]
fn break_link_takes_a_piece_of_a_projected_curve() {
    let mut s = Session::default();
    let (_, target) = s_station_projected(&mut s);
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": "s1", "points": [at_s(0.0)]}))["curves"]);
    let link = s.doc.sketch(target).unwrap().links[0].id.clone();
    run(&mut s, "sketch.freeze_link", json!({"entities": [pieces[1]]}));
    assert!(s.doc.sketch(target).unwrap().links[0].frozen);
    let r = run(&mut s, "sketch.break_link", json!({"entities": pieces}));
    assert_eq!(r["broken"], json!([link]), "{r}");
    let sk = s.doc.sketch(target).unwrap();
    assert!(sk.links.is_empty() && sk.curve_index("s1").is_none());
    assert!(pieces.iter().all(|id| sk.curves[sk.curve_index(id).unwrap()].cut_from.is_none()));
}

/// Every error and warning of the timeline.
fn said(s: &Session) -> Vec<String> {
    s.model.results.iter().flat_map(|r| [r.error.as_ref().map(|e| e.to_string()), r.warning.clone()]).flatten().collect()
}

/// One more fit point for the closed spline of radius 20 by 10 about (`x`, 0) in sketch `name`.
fn refine_ring(s: &mut Session, name: &str, x: f64) {
    run(s, "sketch.edit", json!({"sketch": name}));
    run(s, "sketch.spline.insert_point", json!({"curve": "s1", "at": [x - 14.0, -7]}));
    run(s, "sketch.finish", json!({}));
}

/// `projection-ids-named-0.73.0.sc`, saved by the 0.73.0 release: three closed splines, each
/// projected into another sketch and then given a point more, so that release has the projection
/// as `s2` while the saved sketch has `s1`. Each `s2` is named in one place only: the connector of
/// a solid loft whose sections take every profile, the red colour of a side face (`F7:side:s2`) of
/// an extrude, and a surface loft from a sketch that also has an edge of the body `Block`.
fn projection_ids_named() -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/projection-ids-named-0.73.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    s
}

/// The bodies have `areas`, in order, and nothing failed or warned.
fn has_areas(s: &Session, areas: &[f64], what: &str) {
    assert_eq!(said(s), Vec::<String>::new(), "{what}");
    let got: Vec<f64> = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure_mass(&b.body).unwrap().area).collect();
    assert!(got.len() == areas.len() && got.iter().zip(areas).all(|(a, b)| (a - b).abs() < 1e-3), "{what}: {got:?}, not {areas:?}");
}

/// The areas of `projection-ids-named-0.73.0.sc` in the 0.73.0 release, as saved and after one more
/// point on each source.
const NAMED: [f64; 4] = [5057.360385, 1703.419207, 600.0, 3835.844154];
const NAMED_REFINED: [f64; 4] = [5040.188622, 1722.56861, 600.0, 3843.896774];

/// The id 0.73.0 gave a refined projection is found wherever the design names it: only in a loft's
/// connector, which says no sketch, or only in the colour of a face. Without it the loft fails, its
/// connector's curve gone, and the colour is on a face that no longer has its name.
#[test]
fn a_projection_named_only_by_a_connector_or_a_face_colour_builds_as_in_0_73_0() {
    let mut s = projection_ids_named();
    has_areas(&s, &NAMED, "opened");
    for (sketch, x) in [("Ring", 0.0), ("Ring 2", 100.0), ("Ring 3", 200.0)] {
        refine_ring(&mut s, sketch, x);
    }
    has_areas(&s, &NAMED_REFINED, "refined again");
    for sketch in [2, 6, 10] {
        assert!(s.model.state().sketch(sketch).unwrap().sketch.curve_index("s2").is_some(), "sketch {sketch}");
    }
}

/// Renaming a body writes the sketches that project its edges anew. The projected spline of such a
/// sketch still gets the id the loft names, then and after another refinement.
#[test]
fn renaming_a_body_keeps_the_ids_named_in_a_sketch_that_projects_its_edge() {
    let mut s = projection_ids_named();
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Brick"}));
    has_areas(&s, &NAMED, "renamed");
    refine_ring(&mut s, "Ring 3", 200.0);
    has_areas(&s, &[NAMED[0], NAMED[1], NAMED[2], NAMED_REFINED[3]], "renamed, then refined");
}

/// A copy of the sketch and the loft builds as they do, and so does the design made again by adding
/// its features one by one, each a saved record, where the loft comes after its sketch was evaluated.
#[test]
fn a_projection_named_by_its_new_id_can_be_pasted_and_added_again() {
    let mut s = projection_ids_named();
    run(&mut s, "timeline.copy", json!({"features": ["Both", "Upper 3", "SurfaceLoft1"]}));
    run(&mut s, "timeline.paste", json!({}));
    has_areas(&s, &[NAMED[0], NAMED[1], NAMED[2], NAMED[3], NAMED[3]], "pasted");

    let saved = projection_ids_named();
    let mut again = Session::default();
    for f in &saved.doc.features {
        run(&mut again, "timeline.add", json!({"feature": serde_json::to_value(f).unwrap()}));
    }
    has_areas(&again, &NAMED, "added again");
}

/// What the user calls something is no reference to a curve: an extrude and its body called `s2`, by
/// a distance from the parameter `p9`, leave the refined projection its curve `s1`, which the loft
/// names. So does a construction point on the new fit point, whose id the projection has either way.
/// The design builds the same before it is saved and after. A closed spline on both sides 20 apart.
#[test]
fn a_label_or_a_new_fit_point_does_not_change_a_refined_projection_on_reopening() {
    let mut s = Session::default();
    let ring = json!({"points": [[20, 0], [0, 10], [-20, 0], [0, -10]], "periodic": true});
    for (name, offset) in [("Ring", 0), ("Upper", 20)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": offset, "name": name}));
        run(&mut s, "sketch.spline.fit_point", ring.clone());
        run(&mut s, "sketch.finish", json!({}));
    }
    let lower = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lower"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Ring", "curve": "s1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "Lower", "curves": ["s1"]}, {"sketch": "Upper", "curves": ["s1"]}]}));
    run(&mut s, "parameters.add", json!({"name": "p9", "expression": "5"}));
    let made = run(&mut s, "solid.extrude", json!({"sketch": "Lower", "distance": "p9", "operation": "new_body", "name": "s2"}));
    run(&mut s, "body.rename", json!({"body": made["bodies"].as_array().unwrap().last().unwrap(), "name": "s2"}));
    refine_ring(&mut s, "Ring", 0.0);
    let ids = |sk: &solidcraft_sketch::Sketch| -> std::collections::BTreeSet<String> { sk.points.iter().map(|p| p.id.clone()).collect() };
    let shown = ids(&s.model.state().sketch(lower).unwrap().sketch);
    let stored = ids(s.doc.sketch(lower).unwrap());
    let new: Vec<&String> = shown.difference(&stored).collect();
    assert_eq!(new.len(), 1, "{new:?}");
    run(&mut s, "construct.point.vertex", json!({"point": {"sketch": "Lower", "point": new[0]}}));

    let areas: Vec<f64> = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure_mass(&b.body).unwrap().area).collect();
    has_areas(&s, &areas, "refined");
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    has_areas(&opened, &areas, "opened");
    run(&mut opened, "timeline.compute_all", json!({}));
    has_areas(&opened, &areas, "computed again");
    assert!(opened.model.state().sketch(lower).unwrap().sketch.curve_index("s1").is_some());
}

/// Edits spline `s1` of the sketch `name` with one command.
fn edit_spline(s: &mut Session, name: &str, command: &str, mut params: Value) {
    run(s, "sketch.edit", json!({"sketch": name}));
    let key = if command == "sketch.move" { "entities" } else { "curve" };
    params[key] = if command == "sketch.move" { json!(["s1"]) } else { json!("s1") };
    run(s, command, params);
    run(s, "sketch.finish", json!({}));
}

/// The points of sketch `name` as evaluated, by id.
fn points_of(s: &Session, name: &str) -> std::collections::BTreeMap<String, cad_values::Vec2> {
    let sketch = s.model.state().sketches.iter().find(|k| k.name == name).unwrap();
    sketch.sketch.points.iter().map(|p| (p.id.clone(), p.pos)).collect()
}

/// The end of the line `hang` of sketch `name` that is on the projection, as evaluated. In each stored
/// sketch, what a projection says it was made from holds for it as it is stored.
fn hangs_at(s: &Session, name: &str) -> cad_values::Vec2 {
    for sketch in s.doc.features.iter().filter_map(|f| s.doc.sketch(f.id).ok()) {
        for link in &sketch.links {
            assert_eq!(link.noted_source(), sketch.made_from(&link.id), "{}", link.id);
        }
    }
    let sketch = &s.model.state().sketches.iter().find(|k| k.name == name).unwrap().sketch;
    let (on, _) = sketch.curves[sketch.curve_index("hang").unwrap()].kind.ends().unwrap();
    sketch.points[on].pos
}

/// A line hangs on a point of a projected spline: on its start, or on the second point of a closed
/// one, whose start is the same both ways. Reversing the source moves nothing, and each edit after
/// it takes the line along: a move by (1, 0), with a save and an open before it or not, one fit
/// point more (of a spline by fit points), Undo and Redo. Before, the line jumped to the other end
/// as soon as the source was reversed. Splines by fit points and by control points, open and closed,
/// and one with handles, which is projected as a chain of cubics; a second projection, of the
/// first, does the same.
#[test]
fn what_hangs_on_a_projection_stays_when_its_source_is_reversed_and_then_moved() {
    let fit = "sketch.spline.fit_point";
    let control = "sketch.spline.control_point";
    let hill = json!({"points": [[-30, 0], [-20, 16], [30, 0]]});
    let cases = [
        ("open", fit, hill.clone(), false, "p1", [-30.0, 0.0], Some([0, 14])),
        ("closed", fit, json!({"points": [[20, 0], [5, 12], [-20, 0], [0, -10]], "periodic": true}), false, "p2", [5.0, 12.0], Some([-14, -7])),
        ("control points", control, json!({"points": [[-30, 0], [-25, 20], [0, 12], [10, 20], [30, 0]]}), false, "p1", [-30.0, 0.0], None),
        (
            "closed control points",
            control,
            json!({"points": [[20, 0], [12, 18], [-10, 9], [-20, -4], [3, -12]], "periodic": true}),
            false,
            "p1",
            [20.0, 0.0],
            None,
        ),
        ("handles", fit, hill, true, "p1", [-30.0, 0.0], None),
    ];
    for (what, command, params, handles, on, at, inside) in cases {
        let at = cad_values::Vec2::new(at[0], at[1]);
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}));
        run(&mut s, command, params);
        if handles {
            run(&mut s, "sketch.spline.handles", json!({"curve": "s1"}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let names = ["Lower", "Upper"];
        for (from, name) in ["Station", "Lower"].into_iter().zip(names) {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            // The chain that a spline with handles gives is one curve each to project again.
            let refs = if handles && name == "Upper" {
                json!([{"sketch": from, "curve": "s1"}, {"sketch": from, "curve": "s2"}])
            } else {
                json!([{"sketch": from, "curve": "s1"}])
            };
            run(&mut s, "sketch.project", json!({"refs": refs}));
            run(&mut s, "sketch.line", json!({"points": [on, [-40, -30]], "ids": ["hang"], "infer": false}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let here = |s: &Session, by: f64, step: &str| {
            assert_eq!(said(s), Vec::<String>::new(), "{what}, {step}");
            for name in names {
                let is = hangs_at(s, name);
                assert!(is.dist(at + cad_values::Vec2::new(by, 0.0)) < 1e-9, "{what}, {step}: in {name} at {is:?}");
            }
        };
        here(&s, 0.0, "drawn");
        let drawn = names.map(|name| points_of(&s, name));
        edit_spline(&mut s, "Station", "sketch.spline.reverse", json!({}));
        here(&s, 0.0, "reversed");
        for (name, drawn) in names.iter().zip(&drawn) {
            let now = points_of(&s, name);
            let stay = now.len() == drawn.len() && now.iter().zip(drawn).all(|((id, p), (was, q))| id == was && p.dist(*q) < 1e-9);
            assert!(stay, "{what}: in {name} {drawn:?} went to {now:?}");
        }
        let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        here(&opened, 0.0, "reversed, saved and opened");
        for s in [&mut s, &mut opened] {
            edit_spline(s, "Station", "sketch.move", json!({"translate": [1, 0]}));
            here(s, 1.0, "reversed, then moved");
            if let Some(inside) = inside {
                edit_spline(s, "Station", "sketch.spline.insert_point", json!({"at": inside}));
                here(s, 1.0, "reversed, moved, then refined");
                run(s, "edit.undo", json!({}));
            }
            run(s, "edit.undo", json!({}));
            here(s, 0.0, "the move undone");
            run(s, "edit.redo", json!({}));
            here(s, 1.0, "the move redone");
            run(s, "edit.undo", json!({}));
        }
        run(&mut s, "edit.undo", json!({}));
        here(&s, 0.0, "the reversal undone");
        edit_spline(&mut s, "Station", "sketch.move", json!({"translate": [1, 0]}));
        here(&s, 1.0, "the reversal undone, then moved");
    }
}

/// Reversed twice, with a point more in between, and moved after each: the line stays on the end it
/// was drawn on, also where the dependent sketch is edited in between, which saves the projection as
/// it is then.
#[test]
fn a_projection_follows_a_source_reversed_and_refined_over_several_edits() {
    for edited in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[-30, 0], [-20, 16], [30, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lower"}));
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "s1"}]}));
        run(&mut s, "sketch.line", json!({"points": ["p1", [-40, -30]], "ids": ["hang"], "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
        let steps = [
            ("sketch.spline.reverse", json!({}), 0.0),
            ("sketch.spline.insert_point", json!({"at": [0, 14]}), 0.0),
            ("sketch.move", json!({"translate": [40, 0]}), 40.0),
            ("sketch.spline.reverse", json!({}), 40.0),
            ("sketch.move", json!({"translate": [-60, 0]}), -20.0),
        ];
        for (k, (command, params, by)) in steps.into_iter().enumerate() {
            edit_spline(&mut s, "Station", command, params);
            if edited {
                run(&mut s, "sketch.edit", json!({"sketch": "Lower"}));
                run(&mut s, "sketch.point", json!({"point": [k, -40]}));
                run(&mut s, "sketch.finish", json!({}));
            }
            let is = hangs_at(&s, "Lower");
            assert!(is.dist(cad_values::Vec2::new(by - 30.0, 0.0)) < 1e-9, "edited: {edited}, step {k}, {command}: at {is:?}");
            assert_eq!(said(&s), Vec::<String>::new(), "edited: {edited}, step {k}, {command}");
        }
    }
}

/// Reversing a source leaves the projection as it is stored, with what it says it was made from: that
/// tells the next reading that it runs the other way. Only one that something keeps to a side or a
/// share along, an offset on a face or a solid loft's connector, is turned as it is stored too, each
/// point in place, and only if nothing else goes by the way it runs, as an included curve and a surface
/// loft do. A frozen one never is.
#[test]
fn a_stored_projection_is_turned_with_its_source_only_for_a_side_or_a_share() {
    let cases = [
        ("nothing", false),
        ("offset", true),
        ("connector", true),
        ("offset, included", false),
        ("connector, included", false),
        ("connector of a surface loft", false),
        ("offset, frozen", false),
    ];
    for (with, turns) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": "200 mm", "width": "120 mm", "height": "10 mm", "center": [0, 0, -5]}));
        drawn_on_xy(&mut s, "Station", json!([[-30, 0], [-20, 16], [30, 0]]), false);
        let lower = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lower"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "s1"}]}));
        let closed = json!({"points": ["s1.start", [-30, -30], [30, -30], "s1.end"], "infer": false});
        let solid = with.starts_with("connector") && !with.ends_with("surface loft");
        if solid {
            run(&mut s, "sketch.line", closed.clone());
        }
        run(&mut s, "sketch.finish", json!({}));
        if with.starts_with("offset") {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "D"}));
            run(&mut s, "surface.offset_curve", json!({"face": [0, -40, 0], "from": {"sketch": "Lower", "curve": "s1"}, "distance": 3}));
            run(&mut s, "sketch.finish", json!({}));
        }
        if with.ends_with("included") {
            included_with_a_line(&mut s, "C", "Lower");
        }
        if with.starts_with("connector") {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 40, "name": "High"}));
            run(&mut s, "sketch.spline.fit_point", json!({"points": [[-30, 0], [-20, 16], [30, 0]]}));
            if solid {
                run(&mut s, "sketch.line", closed);
            }
            run(&mut s, "sketch.finish", json!({}));
            let point = json!({"curve": "s1", "at": 0.2});
            let connectors = json!([[point, point]]);
            if solid {
                run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Lower"}, {"sketch": "High"}], "connectors": connectors}));
            } else {
                let sections = json!([{"sketch": "Lower", "curves": ["s1"]}, {"sketch": "High", "curves": ["s1"]}]);
                run(&mut s, "surface.loft", json!({"sections": sections, "connectors": connectors}));
            }
        }
        if with.ends_with("frozen") {
            run(&mut s, "sketch.freeze_link", json!({"sketch": "Lower", "links": ["j1"]}));
        }
        let before = s.doc.sketch(lower).unwrap().clone();
        edit_spline(&mut s, "Station", "sketch.spline.reverse", json!({}));
        let after = s.doc.sketch(lower).unwrap();
        if !turns {
            assert_eq!(after, &before, "{with}");
            continue;
        }
        let made = |sketch: &solidcraft_sketch::Sketch| sketch.made_from("j1").unwrap().source.points.clone();
        assert_eq!([made(&before), made(after)], [["p1", "p2", "p3"], ["p3", "p2", "p1"]].map(|ids| ids.map(String::from).to_vec()), "{with}");
        assert_eq!(after.source_points("s1").unwrap().points, ["p3", "p2", "p1"], "{with}");
        for p in &before.points {
            assert_eq!(after.points[after.point_index(&p.id).unwrap()].pos, p.pos, "{with}: {}", p.id);
        }
    }
}

/// Sketch `name` with `s1` of `from` included in 3D as `w1`, and the 3D line `w2` that ends on its start.
fn included_with_a_line(s: &mut Session, name: &str, from: &str) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": name}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    run(s, "sketch.include_3d", json!({"refs": [{"sketch": from, "curve": "s1"}]}));
    run(s, "sketch.line3d", json!({"points": [[-20, 0, 60], [-20, 0, 40]]}));
    run(s, "sketch.constraint.coincident", json!({"a": "w2.end", "b": "w1.start"}));
    run(s, "sketch.finish", json!({}));
}

/// Sketch `D` with an offset, 3 mm aside on the top of a slab at z = 0, from the projection in `B`.
fn offset_beside(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "D"}));
    run(s, "surface.offset_curve", json!({"face": [100, -80, 0], "from": {"sketch": "B", "curve": "s1"}, "distance": 3}));
    run(s, "sketch.finish", json!({}));
}

/// The left end of the offset in `D`.
fn left_end_of_the_offset(s: &Session) -> Spot {
    let pts = &shown_in(s, "D")["w1"];
    [pts[0], pts[pts.len() - 1]].into_iter().min_by(|p, q| p.x.total_cmp(&q.x)).unwrap()
}

/// What goes by the way a projection runs is where 0.74.0 had it, with no parameter changed between
/// the steps: the spline reversed and then suppressed, or deleted, reversed while it is suppressed, and
/// for comparison with a parameter changed after the reversal. While the spline is lost the projection
/// shows as it was last stored, which is before the reversal. For a 3D line on an included curve and on
/// one put on a face, a pattern along the projection, a disc on a plane along it, and a sheet made from
/// it and thickened, each also with an offset on a face beside it, which keeps to a side of the
/// projection. An X of each as drawn and as reversed, measured in 0.74.0.
#[test]
fn what_goes_by_the_way_a_projection_runs_is_where_0_74_0_had_it_when_its_source_is_lost() {
    let rows = [
        ("line on an included curve", 10.0, 70.0, true),
        ("line on a curve on a face", 70.0, 10.0, true),
        ("pattern", 18.79, -0.57, false),
        ("plane", 14.85, 54.17, true),
        ("thickened sheet", 10.0, 7.29, true),
    ];
    let orders = [
        ("reverse suppress unsuppress", "back drawn back"),
        ("reverse delete", "back drawn"),
        ("suppress reverse unsuppress", "drawn drawn back"),
        ("reverse T suppress", "back moved moved"),
    ];
    for ((what, drawn, back, goes_along), offset) in rows.into_iter().flat_map(|row| [(row, false), (row, true)]) {
        for (steps, places) in orders {
            let mut s = at_a_parameter("", false);
            run(&mut s, "solid.box", json!({"length": "300 mm", "width": "200 mm", "height": "10 mm", "corner": [-150, -100, -10], "name": "Slab"}));
            if offset {
                offset_beside(&mut s);
            }
            match what {
                "line on an included curve" => included_with_a_line(&mut s, "C", "B"),
                "line on a curve on a face" => {
                    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}));
                    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
                    let onto = json!({"curves": [{"sketch": "B", "curve": "s1"}], "face": [100, -80, 0]});
                    run(&mut s, "sketch.project_to_surface", onto);
                    run(&mut s, "sketch.line3d", json!({"points": [[-20, 0, 60], [-20, 0, 40]]}));
                    run(&mut s, "sketch.constraint.coincident", json!({"a": "w2.end", "b": "w1.start"}));
                    run(&mut s, "sketch.finish", json!({}));
                }
                "pattern" => {
                    run(&mut s, "solid.box", json!({"length": "4 mm", "width": "4 mm", "height": "4 mm", "center": [10, 0, 0]}));
                    let along = json!({"bodies": ["Body2"], "path_sketch": "B", "path": ["s1"], "count": 3, "spacing": 10});
                    run(&mut s, "solid.pattern.path", along);
                }
                "plane" => {
                    run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "B", "curve": "s1"}, "t": 0.2, "name": "Pl"}));
                    run(&mut s, "sketch.create", json!({"plane": "Pl", "name": "K"}));
                    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
                    run(&mut s, "sketch.finish", json!({}));
                    run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": "2 mm"}));
                }
                _ => {
                    run(&mut s, "surface.extrude", json!({"sketch": "B", "curves": ["s1"], "distance": "20 mm"}));
                    run(&mut s, "surface.thicken", json!({"bodies": ["Body2"], "thickness": "3 mm"}));
                }
            }
            let place = |s: &mut Session| {
                if what.starts_with("line") {
                    let line = shown_in(s, "C")["w2"].clone();
                    return line[line.len() - 1].x;
                }
                let bodies = run(s, "inspect.measure", json!({}))["bodies"].clone();
                bodies.as_array().unwrap().last().unwrap()["bbox"]["min"][0].as_f64().unwrap()
            };
            let near =
                |is: f64, want: f64, step: &str| assert!((is - want).abs() < 0.02, "{what}, offset: {offset}, {steps}, {step}: {is}, not {want}");
            near(place(&mut s), drawn, "made");
            for (step, shows) in steps.split(' ').zip(places.split(' ')) {
                match step {
                    "reverse" => edit_spline(&mut s, "A", "sketch.spline.reverse", json!({})),
                    "delete" => drop(run(&mut s, "timeline.delete", json!({"feature": "A"}))),
                    "T" => drop(run(&mut s, "parameters.change", json!({"name": "T", "expression": "5 mm"}))),
                    _ => drop(run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": step == "suppress"}))),
                }
                let want = match shows {
                    "drawn" => drawn,
                    "back" => back,
                    _ if goes_along => back + 5.0,
                    _ => back,
                };
                near(place(&mut s), want, step);
                let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                near(place(&mut opened), want, &format!("{step}, opened"));
            }
        }
    }
}

/// A projection with both an offset on a face, which keeps to a side of it, and an included curve,
/// which starts where it does, with a line on that start. The stored projection can fit only one of
/// them while the spline can't be read, and is left as 0.74.0 has it: the line is where it was there,
/// and the offset is on its other side while the spline is suppressed and was reversed since the
/// projection was stored, as there. It is on its own side after every other step: once the spline is
/// back, once it is deleted, and once the projection is frozen, where 0.74.0 left it on the other side.
#[test]
fn an_offset_and_an_included_curve_of_one_projection_when_its_reversed_source_is_lost() {
    let orders = [
        ("reverse suppress unsuppress", "70 10,aside 70"),
        ("suppress reverse unsuppress", "10 10,aside 70"),
        ("reverse delete", "70 10"),
        ("reverse suppress delete", "70 10,aside 10"),
        ("reverse suppress freeze unsuppress resume", "70 10,aside 10 10 70"),
        ("suppress freeze reverse resume unsuppress", "10 10 10 10,aside 70"),
        ("suppress freeze reverse resume freeze", "10 10 10 10,aside 10"),
        ("reverse edit suppress", "70 70 70"),
    ];
    for (steps, places) in orders {
        let mut s = at_a_parameter("", false);
        run(&mut s, "solid.box", json!({"length": "300 mm", "width": "200 mm", "height": "10 mm", "corner": [-150, -100, -10]}));
        offset_beside(&mut s);
        included_with_a_line(&mut s, "C", "B");
        let check = |s: &Session, shows: &str, step: &str| {
            let (x, aside) = (shows.trim_end_matches(",aside").parse::<f64>().unwrap(), shows.ends_with("aside"));
            let line = &shown_in(s, "C")["w2"];
            assert!((line[line.len() - 1].x - x).abs() < 1e-6, "{steps}, {step}: the line at {:?}", line[line.len() - 1]);
            let want = if aside { Spot::new(7.29, 1.28, 0.0) } else { Spot::new(12.71, -1.28, 0.0) };
            let is = left_end_of_the_offset(s);
            assert!(is.dist(want) < 0.01, "{steps}, {step}: the offset at {is:?}, not {want:?}");
        };
        check(&s, "10", "made");
        for (step, shows) in steps.split(' ').zip(places.split(' ')) {
            match step {
                "reverse" => edit_spline(&mut s, "A", "sketch.spline.reverse", json!({})),
                "delete" => drop(run(&mut s, "timeline.delete", json!({"feature": "A"}))),
                "freeze" => freeze(&mut s, "sketch.freeze_link"),
                "resume" => freeze(&mut s, "sketch.resume_link"),
                "edit" => {
                    run(&mut s, "sketch.edit", json!({"sketch": "B"}));
                    run(&mut s, "sketch.point", json!({"point": [-90, -90]}));
                    run(&mut s, "sketch.finish", json!({}));
                }
                _ => drop(run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": step == "suppress"}))),
            }
            check(&s, shows, step);
            check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), shows, &format!("{step}, opened"));
        }
    }
}

/// `A`, a spline by fit points whose X follow the parameter `T`, 0 mm at first, with `four` points or
/// three; for `how` "repaired" also `A2`, 40 above it, drawn from the other end; and `B`, a projection
/// of `A` with the line `hang` on its start, at (10 + T, 0).
fn at_a_parameter(how: &str, four: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "T", "expression": "0 mm"}));
    let mut spline = |name: &str, points: &[[i32; 2]]| {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        for [x, y] in points {
            run(&mut s, "sketch.point", json!({"point": [format!("{x} + T"), y]}));
        }
        let ids: Vec<String> = (1..=points.len()).map(|i| format!("p{i}")).collect();
        run(&mut s, "sketch.spline.fit_point", json!({"points": ids}));
        run(&mut s, "sketch.finish", json!({}));
    };
    let points: &[[i32; 2]] = if four { &[[10, 0], [20, 16], [45, 13], [70, 0]] } else { &[[10, 0], [20, 16], [70, 0]] };
    spline("A", points);
    if how == "repaired" {
        spline("A2", &[[70, 40], [20, 56], [10, 40]]);
    }
    hung_on(&mut s, "B", "A", "p1", false);
    s
}

/// Has the source of a projection run the other way, in the way `how` says, while `T` is `t`. Which
/// sketches have the line on it then, and the sketch that they are projected from.
fn run_the_other_way(s: &mut Session, how: &str, t: i32) -> (&'static [&'static str], &'static str) {
    let refine = |s: &mut Session| edit_spline(s, "A", "sketch.spline.insert_point", json!({"at": [40 + t, 14]}));
    match how {
        "reversed" | "reversed and refined" => {
            edit_spline(s, "A", "sketch.spline.reverse", json!({}));
            if how != "reversed" {
                refine(s);
            }
        }
        "pasted" | "pasted, refined" => {
            run(s, "timeline.copy", json!({"features": ["B"]}));
            edit_spline(s, "A", "sketch.spline.reverse", json!({}));
            if how != "pasted" {
                refine(s);
            }
            run(s, "timeline.paste", json!({}));
            return (&["B", "B (2)"], "A");
        }
        "replaced" => {
            drawn_on_xy(s, "A2", json!([[70 + t, 0], [20 + t, 16], [10 + t, 0]]), false);
            run(s, "sketch.replace", json!({"sketch": "A", "from": "A2", "keep_ids": true}));
        }
        "resumed" => {
            run(s, "sketch.freeze_link", json!({"sketch": "B", "links": ["j1"]}));
            edit_spline(s, "A", "sketch.spline.reverse", json!({}));
            run(s, "sketch.resume_link", json!({"sketch": "B", "links": ["j1"]}));
        }
        "repaired" => {
            run(s, "sketch.edit", json!({"sketch": "B"}));
            run(s, "sketch.repair_link", json!({"link": "j1", "ref": {"sketch": "A2", "curve": "s1"}}));
            run(s, "sketch.finish", json!({}));
            return (&["B"], "A2");
        }
        "reversed by 0.74.0" => {
            // It leaves the projection and what that says as they are stored.
            let mut doc = (*s.doc).clone();
            let a = doc.features.iter().find(|f| f.name == "A").unwrap().id;
            doc.sketch_mut(a).unwrap().reverse_spline(0).unwrap();
            *s = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        }
        _ => panic!("{how}"),
    }
    (&["B"], "A")
}

/// Changes `T` to `before`, has the source run the other way as `how` says, changes `T` by `after` and
/// then takes the source away as `lost` says. The line is on the same end all along, and goes along
/// with every change of `T` that the source follows. With the source lost, a projection stays where it
/// was last stored: a source with another number of points than the stored projection isn't, as in
/// 0.74.0. The points of a sketch put in place of `A` follow no parameter.
fn the_line_stays(how: &str, four: bool, before: i32, after: i32, lost: &str) {
    let what = format!("{how}, four points: {four}, {before} before and {after} after, {lost}");
    let mut s = at_a_parameter(how, four);
    let change = |s: &mut Session, t: i32| run(s, "parameters.change", json!({"name": "T", "expression": format!("{t} mm")}));
    if before != 0 {
        change(&mut s, before);
    }
    let (names, source) = run_the_other_way(&mut s, how, before);
    if after != 0 {
        change(&mut s, before + after);
    }
    match lost {
        "" => assert!(how == "replaced" || said(&s).is_empty(), "{what}: {:?}", said(&s)),
        "suppressed" => drop(run(&mut s, "timeline.suppress", json!({"feature": source, "suppressed": true}))),
        "deleted" => drop(run(&mut s, "timeline.delete", json!({"feature": source}))),
        _ => panic!("{lost}"),
    }
    let follows = how != "replaced" && (lost.is_empty() || !how.contains("refined"));
    let x = 10 + before + if follows { after } else { 0 };
    let at = cad_values::Vec2::new(f64::from(x), if how == "repaired" { 40.0 } else { 0.0 });
    for name in names {
        let is = hangs_at(&s, name);
        assert!(is.dist(at) < 1e-9, "{what}, {name}: at {is:?}, not {at:?}");
    }
}

/// How the source of a projection can come to run the other way, with three points or four.
const OTHER_WAY: [(&str, bool); 9] = [
    ("reversed", false),
    ("reversed and refined", false),
    ("pasted", false),
    ("pasted", true),
    ("pasted, refined", false),
    ("replaced", false),
    ("resumed", false),
    ("repaired", false),
    ("reversed by 0.74.0", false),
];

/// A change of a parameter that moves the source moves the stored projection too, and with it what
/// that says it was made from, so whatever is done to the source next is known. In 0.74.0 the line
/// jumped to the other end each time but for the refined ones.
#[test]
fn what_hangs_on_a_projection_stays_with_a_parameter_change_before_its_source_runs_the_other_way() {
    for (how, four) in OTHER_WAY {
        the_line_stays(how, four, 5, 0, "");
        the_line_stays(how, four, 5, 5, "");
    }
}

/// The same with the parameter changed only after that.
#[test]
fn what_hangs_on_a_projection_stays_with_a_parameter_change_after_its_source_runs_the_other_way() {
    for (how, four) in OTHER_WAY {
        the_line_stays(how, four, 0, 5, "");
    }
}

/// With the source suppressed or deleted after it ran the other way, the projection shows as it is
/// stored: where the last change of a parameter left it.
#[test]
fn what_hangs_on_a_projection_stays_when_a_source_that_ran_the_other_way_is_lost() {
    for (how, four) in OTHER_WAY {
        for (before, after) in [(0, 0), (5, 0), (0, 5)] {
            the_line_stays(how, four, before, after, "suppressed");
        }
        the_line_stays(how, four, 0, 5, "deleted");
    }
}

/// An arch that is its own mirror image, on a plane that is then flipped, and refined: the ids of its
/// points say that nothing was reversed, also with a parameter changed before or after, so the line on
/// (-30 + T, 0) goes along to (30 - T, 0) and nothing warns. In 0.74.0 it jumped to the other end.
#[test]
fn a_flipped_arch_is_known_with_a_parameter_change_before_or_after() {
    for (before, after) in [(0, 5), (5, 0), (5, 5)] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "T", "expression": "0 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
        for (x, y) in [(-30, 0), (0, 14), (30, 0)] {
            run(&mut s, "sketch.point", json!({"point": [format!("{x} + T"), y]}));
        }
        run(&mut s, "sketch.spline.fit_point", json!({"points": ["p1", "p2", "p3"]}));
        run(&mut s, "sketch.finish", json!({}));
        hung_on(&mut s, "B", "A", "p1", false);
        if before != 0 {
            run(&mut s, "parameters.change", json!({"name": "T", "expression": format!("{before} mm")}));
        }
        run(&mut s, "sketch.redefine", json!({"sketch": "A", "plane": "XY", "flip": "y"}));
        edit_spline(&mut s, "A", "sketch.spline.insert_point", json!({"at": [before - 15, 9]}));
        if after != 0 {
            run(&mut s, "parameters.change", json!({"name": "T", "expression": format!("{} mm", before + after)}));
        }
        let is = hangs_at(&s, "B");
        let at = cad_values::Vec2::new(f64::from(30 - before - after), 0.0);
        assert!(is.dist(at) < 1e-9 && said(&s).is_empty(), "{before}, {after}: at {is:?}, {:?}", said(&s));
    }
}

/// `s` saved and opened again, with the record of what its projections were made from taken out, as a
/// release up to 0.74.0 leaves it.
fn saved_by_an_older_release(s: &Session) -> Session {
    let mut doc = (*s.doc).clone();
    let sketches: Vec<u64> = doc.features.iter().map(|f| f.id).filter(|id| doc.sketch(*id).is_ok()).collect();
    for id in sketches {
        doc.sketch_mut(id).unwrap().links.iter_mut().for_each(solidcraft_sketch::Link::drop_noted_source);
    }
    Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap())
}

/// A sketch copied before its source is reversed and pasted after that holds on to the same end as the
/// one it was copied from, with as many points and with one more. In 0.74.0 both lines jumped to the
/// other end with as many.
#[test]
fn a_projection_pasted_after_a_reversal_keeps_its_ends() {
    for more in [false, true] {
        let mut s = Session::default();
        drawn_on_xy(&mut s, "A", json!([[10, 0], [20, 16], [70, 0]]), false);
        hung_on(&mut s, "B", "A", "p1", false);
        run(&mut s, "timeline.copy", json!({"features": ["B"]}));
        edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
        if more {
            edit_spline(&mut s, "A", "sketch.spline.insert_point", json!({"at": [40, 14]}));
        }
        run(&mut s, "timeline.paste", json!({}));
        for name in ["B", "B (2)"] {
            let is = hangs_at(&s, name);
            assert!(is.dist(cad_values::Vec2::new(10.0, 0.0)) < 1e-9 && said(&s).is_empty(), "{name}, more: {more}: at {is:?}, {:?}", said(&s));
        }
    }
}

/// Replace Sketch with `keep_ids` puts other points under the ids of the old ones. A line on a
/// projection stays at its end where the new spline is drawn from the other one, with as many points
/// (in 0.74.0 it jumped) and with one more, and where it is drawn from the same one.
#[test]
fn a_projection_of_a_replaced_sketch_keeps_its_ends() {
    let cases = [
        ("the other way", json!([[70, 0], [20, 16], [10, 0]])),
        ("the other way, a point more", json!([[70, 0], [45, 13], [20, 16], [10, 0]])),
        ("the same way", json!([[10, 0], [20, 16], [70, 0]])),
    ];
    for (what, points) in cases {
        let mut s = Session::default();
        drawn_on_xy(&mut s, "A", json!([[10, 0], [20, 16], [70, 0]]), false);
        hung_on(&mut s, "B", "A", "p1", false);
        drawn_on_xy(&mut s, "A2", points, false);
        run(&mut s, "sketch.replace", json!({"sketch": "A", "from": "A2", "keep_ids": true}));
        let is = hangs_at(&s, "B");
        assert!(is.dist(cad_values::Vec2::new(10.0, 0.0)) < 1e-9, "{what}: at {is:?}");
        // From then on the projection knows the new points.
        run(&mut s, "sketch.edit", json!({"sketch": "B"}));
        run(&mut s, "sketch.point", json!({"point": [0, -40]}));
        run(&mut s, "sketch.finish", json!({}));
        edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
        let is = hangs_at(&s, "B");
        assert!(is.dist(cad_values::Vec2::new(10.0, 0.0)) < 1e-9 && said(&s).is_empty(), "{what}, reversed: at {is:?}, {:?}", said(&s));
    }
}

/// 0.74.0 keeps the record of what a projection was made from in a design it saves again, and doesn't
/// follow it. Where it only reversed the source, the line is on its end here. Where it stored the
/// sketch with the projection again after that, start to start, the line is where it put it, and stays
/// there when the source is reversed here.
#[test]
fn a_design_saved_again_by_an_older_release_keeps_what_that_stored() {
    let v = cad_values::Vec2::new;
    for (stored_again, at) in [(false, v(10.0, 0.0)), (true, v(70.0, 0.0))] {
        let mut s = Session::default();
        drawn_on_xy(&mut s, "A", json!([[10, 0], [20, 16], [70, 0]]), false);
        let lower = hung_on(&mut s, "B", "A", "p1", false);
        // As 0.74.0 does: the spline alone.
        let mut doc = (*s.doc).clone();
        let a = doc.features.iter().find(|f| f.name == "A").unwrap().id;
        doc.sketch_mut(a).unwrap().reverse_spline(0).unwrap();
        if stored_again {
            let sketch = doc.sketch_mut(lower).unwrap();
            for (id, at) in [("p1", v(70.0, 0.0)), ("p3", v(10.0, 0.0))] {
                let i = sketch.point_index(id).unwrap();
                sketch.points[i].pos = at;
            }
        }
        let mut s = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        for step in ["opened", "reversed"] {
            let is = hangs_at(&s, "B");
            assert!(is.dist(at) < 1e-9 && said(&s).is_empty(), "stored again: {stored_again}, {step}: at {is:?}, {:?}", said(&s));
            edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
        }
    }
}

/// A projection that 0.74.0 saved with as many points as its source runs as that does, so it is known
/// from then on: a reversal here leaves the line on its end, also while the projection is frozen, on a
/// plane at an angle, and for a projection of a projection.
#[test]
fn a_projection_in_an_older_design_is_known_from_when_it_opens() {
    for (what, plane) in [("live", "XY"), ("frozen", "XY"), ("at an angle", "Tilt")] {
        let mut s = Session::default();
        drawn_on_xy(&mut s, "A", json!([[10, 0], [20, 16], [70, 0]]), false);
        run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "30 deg", "name": "Tilt"}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "B"}));
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "A", "curve": "s1"}]}));
        run(&mut s, "sketch.line", json!({"points": ["p1", [-40, -30]], "ids": ["hang"], "infer": false}));
        if what == "frozen" {
            run(&mut s, "sketch.freeze_link", json!({"links": ["j1"]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        hung_on(&mut s, "C", "B", "p1", false);
        let was = [hangs_at(&s, "B"), hangs_at(&s, "C")];
        let mut s = saved_by_an_older_release(&s);
        edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
        if what == "frozen" {
            run(&mut s, "sketch.resume_link", json!({"sketch": "B", "links": ["j1"]}));
        }
        for step in ["reversed", "refined"] {
            if step == "refined" {
                edit_spline(&mut s, "A", "sketch.spline.insert_point", json!({"at": [40, 14]}));
            }
            for (name, was) in ["B", "C"].into_iter().zip(was) {
                let is = hangs_at(&s, name);
                assert!(is.dist(was) < 1e-6 && said(&s).is_empty(), "{what}, {step}, {name}: {was:?} went to {is:?}, {:?}", said(&s));
            }
        }
    }
}

/// `reversed-source-refined-0.73.0.sc`, saved by the 0.73.0 release: a spline from (-30, 0) over
/// (-20, 16) to (30, 0) projected into `Lower`, where a line hangs on its left end. The source was
/// then reversed, given a point more and moved by (1, 0), and `Lower` still has the projection as it
/// was drawn. 0.73.0 finds the left end by its place, at (-29, 0), and so it stays, also when the
/// source is reversed once more and moved on.
#[test]
fn a_projection_of_a_reversed_and_refined_source_saved_by_0_73_0_keeps_its_ends() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reversed-source-refined-0.73.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    let at = |s: &Session, x: f64, what: &str| {
        let is = hangs_at(s, "Lower");
        assert!(is.dist(cad_values::Vec2::new(x, 0.0)) < 1e-9, "{what}: at {is:?}");
    };
    at(&s, -29.0, "opened");
    run(&mut s, "timeline.compute_all", json!({}));
    at(&s, -29.0, "computed again");
    edit_spline(&mut s, "Station", "sketch.move", json!({"translate": [2, 0]}));
    at(&s, -27.0, "moved");
    edit_spline(&mut s, "Station", "sketch.spline.reverse", json!({}));
    at(&s, -27.0, "reversed again");
}

/// A piece trimmed from a projected spline is the same stretch of it when the source is reversed,
/// and goes along when it is then moved by (1, 2), with a save and an open before that or not, and
/// after Undo and Redo. The hill keeps its part right of x = -10, and the closed spline its half left
/// of x = 0. The S curve is the same after half a turn, so nothing about its shape says that it
/// was reversed.
#[test]
fn a_piece_stays_on_its_part_when_its_source_is_reversed_and_then_moved() {
    let s_points: Vec<[f64; 2]> = [-30.0, -20.0, -10.0, 0.0, 10.0, 20.0, 30.0].map(at_s).to_vec();
    let cases = [
        ("hill", json!({"points": [[-30, 0], [-20, 16], [30, 0]]}), -10.0, [-30.0, 0.0]),
        ("S curve", json!({"points": s_points}), -10.0, at_s(-30.0)),
        ("ring", json!({"points": [[20, 0], [5, 12], [-20, 0], [0, -10]], "periodic": true}), 0.0, [20.0, 0.0]),
    ];
    for (what, points, x, away) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}));
        run(&mut s, "sketch.spline.fit_point", points);
        run(&mut s, "sketch.finish", json!({}));
        let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "s1"}]}));
        rail(&mut s, "cut", x);
        let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": away}));
        let piece = ids(&r["result"]["pieces"])[0].clone();
        run(&mut s, "sketch.delete", json!({"entities": ["cut"]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = along_piece(&evaluated(&s, target), &piece);
        let is_at = |s: &Session, by: [f64; 2], step: &str| {
            assert_eq!(said(s), Vec::<String>::new(), "{what}, {step}");
            let by = cad_values::Vec2::new(by[0], by[1]);
            let miss = along_piece(&evaluated(s, target), &piece).iter().zip(&before).map(|(p, q)| p.dist(*q + by)).fold(0.0, f64::max);
            assert!(miss < 1e-5, "{what}, {step}: {miss} off");
        };
        edit_spline(&mut s, "Station", "sketch.spline.reverse", json!({}));
        is_at(&s, [0.0, 0.0], "reversed");
        let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for s in [&mut s, &mut opened] {
            edit_spline(s, "Station", "sketch.move", json!({"translate": [1, 2]}));
            is_at(s, [1.0, 2.0], "reversed, then moved");
            run(s, "edit.undo", json!({}));
            is_at(s, [0.0, 0.0], "the move undone");
            run(s, "edit.redo", json!({}));
            is_at(s, [1.0, 2.0], "the move redone");
        }
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        is_at(&s, [0.0, 0.0], "the reversal undone");
    }
}

/// Flipping the plane of the source's sketch or of the one with the piece mirrors the piece, and it
/// is still that stretch when the source then gets a point more: at each step the mirror image of
/// the piece in a design where nothing was flipped. So is a line on the start of the projection.
#[test]
fn a_piece_stays_on_its_part_when_a_plane_is_flipped() {
    let cases = [
        ("hill", json!({"points": [[-30, 0], [-20, 16], [30, 0]]}), -10.0, [-30.0, 0.0], [0, 14]),
        ("ring", json!({"points": [[20, 0], [5, 12], [-20, 0], [0, -10]], "periodic": true}), 0.0, [20.0, 0.0], [-14, -7]),
        ("arch", json!({"points": [[-30, 0], [0, 14], [30, 0]]}), -10.0, [-30.0, 0.0], [-15, 9]),
    ];
    for (what, points, x, away, more) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}));
        run(&mut s, "sketch.spline.fit_point", points);
        run(&mut s, "sketch.finish", json!({}));
        let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "s1"}]}));
        run(&mut s, "sketch.line", json!({"points": ["p1", [-40, -30]], "ids": ["hang"], "infer": false}));
        rail(&mut s, "cut", x);
        let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": away}));
        let piece = ids(&r["result"]["pieces"])[0].clone();
        run(&mut s, "sketch.delete", json!({"entities": ["cut"]}));
        run(&mut s, "sketch.finish", json!({}));
        for flipped in ["Station", "Target"] {
            let mut stays = Session::new((*s.doc).clone());
            let mut goes = Session::new((*s.doc).clone());
            run(&mut goes, "sketch.redefine", json!({"sketch": flipped, "plane": "XY", "flip": "y"}));
            for step in ["flipped", "flipped, then refined"] {
                if step != "flipped" {
                    for s in [&mut stays, &mut goes] {
                        edit_spline(s, "Station", "sketch.spline.insert_point", json!({"at": more}));
                    }
                }
                assert_eq!((said(&stays), said(&goes)), (Vec::new(), Vec::new()), "{what}, {flipped}, {step}");
                let of = |p: cad_values::Vec2| cad_values::Vec2::new(-p.x, p.y);
                let [was, now] = [&stays, &goes].map(|s| along_piece(&evaluated(s, target), &piece));
                let miss = now.iter().zip(&was).map(|(p, q)| p.dist(of(*q))).fold(0.0, f64::max);
                assert!(miss < 1e-5, "{what}, {flipped}, {step}: {miss} off");
                assert!(hangs_at(&goes, "Target").dist(of(hangs_at(&stays, "Target"))) < 1e-9, "{what}, {flipped}, {step}");
            }
        }
    }
}

/// A piece of a frozen projection stays where it is when the source is reversed, and when the
/// projection is resumed, with a point more on the source or not.
#[test]
fn a_piece_of_a_frozen_projection_stays_when_it_is_resumed_after_a_reversal() {
    for refined in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[-30, 0], [-20, 16], [30, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "s1"}]}));
        rail(&mut s, "cut", -10.0);
        let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": [-30, 0]}));
        let piece = ids(&r["result"]["pieces"])[0].clone();
        run(&mut s, "sketch.delete", json!({"entities": ["cut"]}));
        run(&mut s, "sketch.freeze_link", json!({"links": ["j1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = along_piece(&evaluated(&s, target), &piece);
        let near = |s: &Session, within: f64, step: &str| {
            assert_eq!(said(s), Vec::<String>::new(), "{refined}, {step}");
            let miss = along_piece(&evaluated(s, target), &piece).iter().zip(&before).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
            assert!(miss < within, "{refined}, {step}: {miss} off");
        };
        edit_spline(&mut s, "Station", "sketch.spline.reverse", json!({}));
        if refined {
            edit_spline(&mut s, "Station", "sketch.spline.insert_point", json!({"at": [0, 14]}));
        }
        near(&s, 1e-9, "reversed");
        run(&mut s, "sketch.resume_link", json!({"sketch": target, "links": ["j1"]}));
        // The point more changes the shape and the length a little.
        near(&s, if refined { 3.0 } else { 1e-5 }, "resumed");
    }
}

/// A piece trimmed from a projected spline is the same stretch of it wherever the sketch learns that
/// the source runs the other way now: in one pasted after the reversal, in a design saved in between
/// by a release that keeps no record of the source's points, where the source's sketch was replaced by
/// one drawn from the other end, and where the projection was repaired to such a spline. So it is where
/// the source follows a parameter that was changed before: by the next change of it the piece goes
/// along. It is still there when the source is suppressed or deleted, right away and after such a
/// change. After each step the design shows the same from what is stored.
#[test]
fn a_piece_stays_on_its_part_however_its_source_came_to_run_the_other_way() {
    let ways = ["reversed", "pasted", "older", "replaced", "repaired"];
    for (what, t) in ways.into_iter().flat_map(|what| [(what, 0), (what, 5)]) {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "T", "expression": "0 mm"}));
        let change = |s: &mut Session, t: i32| run(s, "parameters.change", json!({"name": "T", "expression": format!("{t} mm")}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}));
        for (x, y) in [(-30, 0), (-20, 16), (30, 0)] {
            run(&mut s, "sketch.point", json!({"point": [format!("{x} + T"), y]}));
        }
        run(&mut s, "sketch.spline.fit_point", json!({"points": ["p1", "p2", "p3"]}));
        run(&mut s, "sketch.finish", json!({}));
        drawn_on_xy(&mut s, "Other", json!([[30 + t, 0], [t - 20, 16], [t - 30, 0]]), false);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}));
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "s1"}]}));
        rail(&mut s, "cut", -10.0);
        let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": [-30, 0]}));
        let piece = ids(&r["result"]["pieces"])[0].clone();
        run(&mut s, "sketch.delete", json!({"entities": ["cut"]}));
        run(&mut s, "sketch.finish", json!({}));
        let along = |s: &Session, name: &str| {
            let state = s.model.state();
            along_piece(&state.sketches.iter().find(|k| k.name == name).unwrap().sketch, &piece)
        };
        if t != 0 {
            change(&mut s, t);
        }
        let before = along(&s, "Target");
        let name = if what == "pasted" { "Target (2)" } else { "Target" };
        match what {
            "reversed" => edit_spline(&mut s, "Station", "sketch.spline.reverse", json!({})),
            "pasted" => {
                run(&mut s, "timeline.copy", json!({"features": ["Target"]}));
                edit_spline(&mut s, "Station", "sketch.spline.reverse", json!({}));
                run(&mut s, "timeline.paste", json!({}));
            }
            "older" => {
                s = saved_by_an_older_release(&s);
                edit_spline(&mut s, "Station", "sketch.spline.reverse", json!({}));
            }
            "replaced" => {
                run(&mut s, "sketch.replace", json!({"sketch": "Station", "from": "Other", "keep_ids": true}));
            }
            _ => {
                run(&mut s, "sketch.edit", json!({"sketch": "Target"}));
                let r = run(&mut s, "sketch.repair_link", json!({"link": "j1", "ref": {"sketch": "Other", "curve": "s1"}}));
                assert!(r.get("released").is_none(), "{r}");
                run(&mut s, "sketch.finish", json!({}));
            }
        }
        // In the design as it is; saved and opened again; and with what it was solved to stored first.
        let near = |s: &Session, by: f64, step: &str| {
            let mut solved = (*s.doc).clone();
            s.model.clone().adopt_solved_sketches(&mut solved);
            let again = |doc: &solidcraft_doc::Document| Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
            let by = cad_values::Vec2::new(by, 0.0);
            for (from, s) in [("shown", s), ("opened", &again(&s.doc)), ("stored and opened", &again(&solved))] {
                let miss = along(s, name).iter().zip(&before).map(|(p, q)| p.dist(*q + by)).fold(0.0, f64::max);
                assert!(miss < 1e-5, "{what}, {t}, {step}, {from}: {miss} off");
            }
        };
        assert_eq!(said(&s), Vec::<String>::new(), "{what}, {t}");
        near(&s, 0.0, "done");
        for lost in ["timeline.suppress", "timeline.delete"] {
            let mut without = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            run(&mut without, lost, json!({"feature": if what == "repaired" { "Other" } else { "Station" }}));
            near(&without, 0.0, lost);
        }
        change(&mut s, t + 5);
        assert_eq!(said(&s), Vec::<String>::new(), "{what}, {t}, moved");
        // The points of the other spline follow no parameter.
        let (source, by) = match what {
            "replaced" => ("Station", 0.0),
            "repaired" => ("Other", 0.0),
            _ => ("Station", 5.0),
        };
        near(&s, by, "moved");
        run(&mut s, "timeline.suppress", json!({"feature": source, "suppressed": true}));
        near(&s, by, "source suppressed");
    }
}

/// Repair Link names the pieces that the new source has no place for: one cut from a projected
/// spline can't follow a line. It names none where the new source is a spline.
#[test]
fn repair_link_names_the_pieces_it_released() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Station"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-30, 0], [-20, 16], [30, 0]]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[30, 40], [-20, 56], [-30, 40]]}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 90], [30, 95]], "ids": ["straight"], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let target = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "s1"}]}));
    rail(&mut s, "cut", -10.0);
    let r = run(&mut s, "sketch.trim", json!({"curve": "s1", "at": [-30, 0]}));
    let piece = ids(&r["result"]["pieces"])[0].clone();
    let r = run(&mut s, "sketch.repair_link", json!({"link": "j1", "ref": {"sketch": "Station", "curve": "s2"}}));
    assert!(r.get("released").is_none(), "{r}");
    let from = |s: &Session| {
        let sk = s.doc.sketch(target).unwrap();
        sk.curves[sk.curve_index(&piece).unwrap()].cut_from.clone()
    };
    assert_eq!(from(&s).as_deref(), Some("s1"));
    let r = run(&mut s, "sketch.repair_link", json!({"link": "j1", "ref": {"sketch": "Station", "curve": "straight"}}));
    assert_eq!(r["released"], json!([piece]), "{r}");
    assert_eq!(from(&s), None);
}

/// Sketch `name` on XY with a spline by fit points `points`.
fn drawn_on_xy(s: &mut Session, name: &str, points: Value, periodic: bool) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.spline.fit_point", json!({"points": points, "periodic": periodic}));
    run(s, "sketch.finish", json!({}));
}

/// Sketch `name` on XY with the projection of `s1` of `from`, the line `hang` from its point `on`,
/// and, with `divided`, the three points that divide it into quarters.
fn hung_on(s: &mut Session, name: &str, from: &str, on: &str, divided: bool) -> u64 {
    let id = run(s, "sketch.create", json!({"plane": "XY", "name": name}))["sketch"].as_u64().unwrap();
    run(s, "sketch.project", json!({"refs": [{"sketch": from, "curve": "s1"}]}));
    run(s, "sketch.line", json!({"points": [on, [-40, -30]], "ids": ["hang"], "infer": false}));
    if divided {
        run(s, "sketch.point.divide", json!({"curve": "s1", "segments": 4}));
    }
    run(s, "sketch.finish", json!({}));
    id
}

/// Where the points at a share of a curve's length are in sketch `name`, as evaluated, in the order
/// they were made.
fn shares_at(s: &Session, name: &str) -> Vec<cad_values::Vec2> {
    let sketch = &s.model.state().sketches.iter().find(|k| k.name == name).unwrap().sketch;
    let held = sketch.constraints.iter().filter_map(|k| match k.kind {
        solidcraft_sketch::ConstraintKind::PointAlong { p, .. } => Some(sketch.points[p].pos),
        _ => None,
    });
    held.collect()
}

/// Flipping the plane of the source, or of the sketch with the projection, mirrors what that shows
/// without reversing anything. A line on the projection and the points that divide it go along, and
/// stay on their ends when the source then gets a point more. 0.73.0 let the line jump to the other
/// end and lost the points. The line is on the start of an open spline and on the second point of a
/// closed one, which a flip makes turn the other way.
#[test]
fn a_flipped_plane_is_not_taken_for_a_reversed_source() {
    let v = cad_values::Vec2::new;
    let cases = [
        ("open", json!([[10, 0], [20, 16], [70, 0]]), false, "p1", v(-10.0, 0.0), [40, 14]),
        ("closed", json!([[70, 0], [55, 12], [10, 0], [50, -10]]), true, "p2", v(-55.0, 12.0), [24, -7]),
        // Its own mirror image, so that nothing in the reading tells it from a reversed one.
        ("symmetric", json!([[-30, 0], [0, 14], [30, 0]]), false, "p1", v(30.0, 0.0), [-15, 9]),
    ];
    for (what, points, periodic, on, at, more) in cases {
        for flipped in ["A", "B"] {
            let mut s = Session::default();
            drawn_on_xy(&mut s, "A", points.clone(), periodic);
            hung_on(&mut s, "B", "A", on, true);
            let before = shares_at(&s, "B");
            assert_eq!(before.len(), 3, "{what}");
            let check = |s: &Session, step: &str| {
                assert_eq!(said(s), Vec::<String>::new(), "{what}, {flipped}, {step}");
                let is = hangs_at(s, "B");
                assert!(is.dist(at) < 1e-9, "{what}, {flipped}, {step}: at {is:?}");
                let now = shares_at(s, "B");
                let mirrored = now.len() == before.len() && now.iter().zip(&before).all(|(p, q)| p.dist(v(-q.x, q.y)) < 3.0);
                assert!(mirrored, "{what}, {flipped}, {step}: {before:?} went to {now:?}");
            };
            run(&mut s, "sketch.redefine", json!({"sketch": flipped, "plane": "XY", "flip": "y"}));
            check(&s, "flipped");
            edit_spline(&mut s, "A", "sketch.spline.insert_point", json!({"at": more}));
            check(&s, "flipped, then refined");
            let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            check(&opened, "saved and opened");
        }
    }
}

/// An arch that is its own mirror image, mirrored, and an S turned half round, then refined, have
/// the points they have when they are reversed. The projection knows the points of its source, and
/// the line goes along to the other side: in a design of this release, and in one of an older release
/// from when it was opened. Where that one refined the source and left the stored projection, nothing
/// tells: the line stays where it was and the sketch warns, until it is edited.
#[test]
fn a_curve_like_its_own_image_is_guessed_at_only_where_an_older_release_refined_it() {
    let v = cad_values::Vec2::new;
    let cases = [
        ("arch", json!([[-30, 0], [0, 14], [30, 0]]), "sketch.redefine", json!({"sketch": "A", "plane": "XY", "flip": "y"})),
        ("S", json!([[-30, 0], [-15, 10], [0, 0], [15, -10], [30, 0]]), "sketch.move", json!({"angle": 180})),
    ];
    for (what, points, command, params) in cases {
        for older in ["no", "before", "after"] {
            let mut s = Session::default();
            drawn_on_xy(&mut s, "A", points.clone(), false);
            hung_on(&mut s, "B", "A", "p1", false);
            if older == "before" {
                s = saved_by_an_older_release(&s);
            }
            if command == "sketch.move" {
                edit_spline(&mut s, "A", command, params.clone());
            } else {
                run(&mut s, command, params.clone());
            }
            let is = hangs_at(&s, "B");
            assert!(is.dist(v(30.0, 0.0)) < 1e-9 && said(&s).is_empty(), "{what}, {older}: at {is:?}, {:?}", said(&s));
            edit_spline(&mut s, "A", "sketch.spline.insert_point", json!({"at": [-8, if what == "S" { 7 } else { 13 }]}));
            let guess = older == "after";
            if guess {
                s = saved_by_an_older_release(&s);
            }
            let (is, says) = (hangs_at(&s, "B"), said(&s));
            assert!(is.dist(v(if guess { -30.0 } else { 30.0 }, 0.0)) < 1e-9, "{what}, {older}: at {is:?}");
            assert_eq!(says.len(), usize::from(guess), "{what}, {older}: {says:?}");
            assert!(says.iter().all(|w| w.contains("reversed, mirrored, turned round or replaced")), "{says:?}");
            run(&mut s, "sketch.edit", json!({"sketch": "B"}));
            run(&mut s, "sketch.point", json!({"point": [0, -40]}));
            run(&mut s, "sketch.finish", json!({}));
            assert_eq!((said(&s), hangs_at(&s, "B")), (Vec::new(), is), "{what}, {older}: edited");
        }
    }
}

/// A projection keeps which points of its source it was made from. In a design that 0.73.0 saved with
/// other points in the source than the projection was made from, nothing says that, until the sketch is
/// stored again.
#[test]
fn a_projection_left_behind_by_0_73_0_is_unknown_until_its_sketch_is_edited() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reversed-source-refined-0.73.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let known = |s: &Session| {
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let of = |doc: &solidcraft_doc::Document| -> Vec<Option<Vec<String>>> {
            let sketches = doc.features.iter().filter_map(|f| doc.sketch(f.id).ok());
            sketches.flat_map(|sk| sk.links.iter().map(|l| sk.made_from(&l.id).map(|made| made.source.points.clone()))).collect()
        };
        assert_eq!(of(&doc), of(&s.doc), "saved and opened");
        of(&doc)
    };
    assert_eq!(known(&s), [None]);
    run(&mut s, "sketch.edit", json!({"sketch": "Lower"}));
    run(&mut s, "sketch.point", json!({"point": [0, -40]}));
    run(&mut s, "sketch.finish", json!({}));
    let points =
        |s: &Session, name: &str| s.model.state().sketches.iter().find(|k| k.name == name).unwrap().sketch.source_points("s1").unwrap().points;
    assert_eq!(known(&s), [Some(points(&s, "Station"))]);

    let mut s = Session::default();
    drawn_on_xy(&mut s, "A", json!([[10, 0], [20, 16], [70, 0]]), false);
    hung_on(&mut s, "B", "A", "p1", false);
    assert_eq!(known(&s), [Some(["p1", "p2", "p3"].map(String::from).to_vec())]);
}

/// Repair Link to a spline drawn the other way turns the projection, and with it what is projected
/// from that: a line on the end of each is at the same place, now and after the new source is
/// refined. In 0.73.0 both lines jumped to the other end.
#[test]
fn repair_link_turns_what_follows_the_repaired_projection() {
    let mut s = Session::default();
    drawn_on_xy(&mut s, "A", json!([[10, 0], [20, 16], [70, 0]]), false);
    drawn_on_xy(&mut s, "A2", json!([[70, 40], [20, 56], [10, 40]]), false);
    hung_on(&mut s, "B", "A", "p1", true);
    hung_on(&mut s, "C", "B", "p1", true);
    let shares = shares_at(&s, "C");
    run(&mut s, "sketch.edit", json!({"sketch": "B"}));
    run(&mut s, "sketch.repair_link", json!({"link": "j1", "ref": {"sketch": "A2", "curve": "s1"}}));
    run(&mut s, "sketch.finish", json!({}));
    let check = |s: &Session, step: &str| {
        assert_eq!(said(s), Vec::<String>::new(), "{step}");
        for name in ["B", "C"] {
            let is = hangs_at(s, name);
            assert!(is.dist(cad_values::Vec2::new(10.0, 40.0)) < 1e-9, "{step}: in {name} at {is:?}");
            let now = shares_at(s, name);
            let up = now.len() == 3 && now.iter().zip(&shares).all(|(p, q)| p.dist(*q + cad_values::Vec2::new(0.0, 40.0)) < 3.0);
            assert!(up, "{step}: in {name} {shares:?} went to {now:?}");
        }
    };
    check(&s, "repaired");
    edit_spline(&mut s, "A2", "sketch.spline.insert_point", json!({"at": [40, 54]}));
    check(&s, "repaired, then refined");
}

/// `B` has a frozen projection of `A` and `C` one of `B`. Reversing `A`, refined after it or not,
/// moves neither. Resuming the frozen one, or reading it once with Update References, turns both
/// copies: the lines on their ends stay, and go along when `A` moves.
#[test]
fn a_frozen_projection_resumed_after_its_source_was_reversed_keeps_its_ends() {
    for refined in [false, true] {
        for resumed in [true, false] {
            let mut s = Session::default();
            drawn_on_xy(&mut s, "A", json!([[10, 0], [20, 16], [70, 0]]), false);
            let b = hung_on(&mut s, "B", "A", "p1", false);
            run(&mut s, "sketch.freeze_link", json!({"sketch": b, "links": ["j1"]}));
            hung_on(&mut s, "C", "B", "p1", false);
            let check = |s: &Session, x: f64, step: &str| {
                assert_eq!(said(s), Vec::<String>::new(), "{refined}, {resumed}, {step}");
                for name in ["B", "C"] {
                    let is = hangs_at(s, name);
                    assert!(is.dist(cad_values::Vec2::new(x, 0.0)) < 1e-9, "{refined}, {resumed}, {step}: in {name} at {is:?}");
                }
            };
            edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
            if refined {
                edit_spline(&mut s, "A", "sketch.spline.insert_point", json!({"at": [40, 14]}));
            }
            check(&s, 10.0, "reversed");
            let read = |s: &mut Session| {
                if resumed {
                    run(s, "sketch.resume_link", json!({"sketch": b, "links": ["j1"]}));
                } else {
                    run(s, "sketch.update_references", json!({"sketch": b, "reproject": true}));
                }
            };
            read(&mut s);
            check(&s, 10.0, "read");
            edit_spline(&mut s, "A", "sketch.move", json!({"translate": [1, 0]}));
            if !resumed {
                check(&s, 10.0, "moved, still frozen");
                read(&mut s);
            }
            check(&s, 11.0, "moved");
        }
    }
}

/// An offset on a face keeps to a side of the curve it is from. A frozen projection doesn't turn
/// when its source is reversed, so an offset from it stays where it is, as one from a live
/// projection does. 0.73.0 put it on the other side, 6 mm away.
#[test]
fn an_offset_on_a_face_from_a_frozen_projection_stays_on_its_side() {
    for frozen in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": "200 mm", "width": "120 mm", "height": "10 mm", "center": [0, 0, -5]}));
        drawn_on_xy(&mut s, "A", json!([[-30, 0], [-20, 16], [30, 0]]), false);
        let b = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "A", "curve": "s1"}]}));
        if frozen {
            run(&mut s, "sketch.freeze_link", json!({"links": ["j1"]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "D"}));
        run(&mut s, "surface.offset_curve", json!({"face": [0, -30, 0], "from": {"sketch": "B", "curve": "s1"}, "distance": 3}));
        run(&mut s, "sketch.finish", json!({}));
        let top = |s: &Session| {
            assert_eq!(said(s), Vec::<String>::new(), "{frozen}");
            let sketch = &s.model.state().sketches.iter().find(|k| k.name == "D").unwrap().sketch;
            sketch.wires[0].pts.iter().fold(f64::MIN, |top, p| top.max(p.y))
        };
        let made = top(&s);
        edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
        assert!((top(&s) - made).abs() < 0.1, "{frozen}: from {made} to {}", top(&s));
        if frozen {
            run(&mut s, "sketch.resume_link", json!({"sketch": b, "links": ["j1"]}));
            assert!((top(&s) - made).abs() < 0.1, "resumed: from {made} to {}", top(&s));
        }
    }
}

/// An offset on a face from a projection stays on its side when the source is reversed and then
/// suppressed or deleted: the projection shows as it is stored, and that runs the way the side goes by.
/// Also with a parameter changed before, and for a projection that was pasted after a reversal and
/// reversed again. In 0.74.0 the offset went to the other side, 6 mm away.
#[test]
fn an_offset_on_a_face_stays_on_its_side_when_its_reversed_source_is_lost() {
    for (what, from) in [("projected", "B"), ("pasted", "B (2)")] {
        for before in [0, 5] {
            for lost in ["timeline.suppress", "timeline.delete"] {
                let mut s = Session::default();
                run(&mut s, "parameters.add", json!({"name": "T", "expression": "0 mm"}));
                run(&mut s, "solid.box", json!({"length": "300 mm", "width": "200 mm", "height": "10 mm", "center": [0, 0, -5]}));
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
                for (x, y) in [(10, 0), (20, 16), (70, 0)] {
                    run(&mut s, "sketch.point", json!({"point": [format!("{x} + T"), y]}));
                }
                run(&mut s, "sketch.spline.fit_point", json!({"points": ["p1", "p2", "p3"]}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
                run(&mut s, "sketch.project", json!({"refs": [{"sketch": "A", "curve": "s1"}]}));
                run(&mut s, "sketch.finish", json!({}));
                if what == "pasted" {
                    run(&mut s, "timeline.copy", json!({"features": ["B"]}));
                    edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
                    run(&mut s, "timeline.paste", json!({}));
                }
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "D"}));
                run(&mut s, "surface.offset_curve", json!({"face": [30, -40, 0], "from": {"sketch": from, "curve": "s1"}, "distance": 3}));
                run(&mut s, "sketch.finish", json!({}));
                let top = |s: &Session| {
                    let sketch = &s.model.state().sketches.iter().find(|k| k.name == "D").unwrap().sketch;
                    sketch.wires[0].pts.iter().fold(f64::MIN, |top, p| top.max(p.y))
                };
                let made = top(&s);
                if before != 0 {
                    run(&mut s, "parameters.change", json!({"name": "T", "expression": format!("{before} mm")}));
                }
                edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
                assert!((top(&s) - made).abs() < 0.1, "{what}, {before}, reversed: from {made} to {}", top(&s));
                run(&mut s, lost, json!({"feature": "A"}));
                assert!((top(&s) - made).abs() < 0.1, "{what}, {before}, {lost}: from {made} to {}", top(&s));
            }
        }
    }
}

type Spot = cad_values::Vec3;

/// What a copy of spline `A` is read from: `T` moves the spline along X, `H` is the height of the
/// face, and `back` says that the spline runs the other way than it was drawn.
#[derive(Clone, Copy, Debug)]
struct Reading {
    t: f64,
    h: f64,
    back: bool,
}

const AS_MADE: Reading = Reading { t: 0.0, h: 10.0, back: false };

/// The places in a sketch, evaluated or stored: of its points by their ids, and of the ends of its
/// curves and all points of its 3D curves by theirs.
type Places = std::collections::BTreeMap<String, Vec<Spot>>;

fn places_of(sk: &solidcraft_sketch::Sketch) -> Places {
    let at = |p: usize| Spot::new(sk.points[p].pos.x, sk.points[p].pos.y, 0.0);
    let points = sk.points.iter().enumerate().map(|(i, p)| (p.id.clone(), vec![at(i)]));
    let curves = sk.curves.iter().filter_map(|c| c.kind.ends().map(|(a, b)| (c.id.clone(), vec![at(a), at(b)])));
    points.chain(curves).chain(sk.wires.iter().map(|w| (w.id.clone(), w.pts.clone()))).collect()
}

fn shown_in(s: &Session, name: &str) -> Places {
    places_of(&s.model.state().sketches.iter().find(|k| k.name == name).unwrap_or_else(|| panic!("no {name}")).sketch)
}

fn stored(doc: &solidcraft_doc::Document, name: &str) -> Places {
    places_of(doc.sketch(doc.features.iter().find(|f| f.name == name).unwrap().id).unwrap())
}

fn same_places(got: &Places, want: &Places, what: &str) {
    assert!(got.keys().eq(want.keys()), "{what}: {:?}, not {:?}", got.keys(), want.keys());
    for (id, want) in want {
        let got = &got[id];
        let same = got.len() == want.len() && got.iter().zip(want).all(|(p, q)| p.dist(*q) < 1e-6);
        assert!(same, "{what}: {id} at {got:?}, not {want:?}");
    }
}

/// A design with a spline `A` and copies of it, on which something is held.
struct Copies {
    kind: &'static str,
    s: Session,
    /// The sketches with a copy: `B` of `A`, and `C` of the one in `B`.
    names: &'static [&'static str],
    /// What the copy in the last of them, pasted too and copied before anything was changed, was last
    /// stored from, and whether that is frozen.
    pasted: Option<(Reading, bool)>,
    /// Whether `B` is a 3D copy, and whether the last one is.
    in_3d: [bool; 2],
    /// The first and the last point of each piece of the 3D copy, as made and once `A` is reversed,
    /// as 0.74.0 has them after the same steps.
    pieces: [&'static [[[f64; 2]; 2]]; 2],
    on_face: bool,
    /// On the top face, which `H` moves.
    on_top: bool,
    /// The point of the copy in the plane that the line `hang` is on.
    on: &'static str,
    /// Where each of `names` was as made.
    made: Vec<Places>,
    now: Reading,
    /// What the copy in `B` was last stored from, which it shows while it can't be read.
    stored: Reading,
    /// `A` is suppressed or deleted.
    lost: bool,
    /// The copy in `B` is frozen.
    frozen: bool,
}

const OPEN: &[[i32; 2]] = &[[10, 0], [20, 16], [70, 0]];
const CLOSED: &[[i32; 2]] = &[[70, 0], [55, 12], [10, 0], [50, -10]];
const POLES: &[[i32; 2]] = &[[70, 0], [55, 12], [10, 0], [50, -10], [60, -9]];

/// The design for one kind of copy.
fn copies(kind: &'static str) -> Copies {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "T", "expression": "0 mm"}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
    let (points, closed) = match kind {
        "projected closed" | "chain closed" | "on a face, closed" => (CLOSED, true),
        "included closed" => (POLES, true),
        _ => (OPEN, false),
    };
    // The holes go along with the spline, so that it always has the same pieces on the face.
    let holes: Option<&[[i32; 2]]> = match kind {
        "on a face, cut" => Some(&[[45, 13]]),
        "on a face, closed" => Some(&[[55, 12], [12, 0]]),
        "offset on a face, cut" | "offset from a copy" => Some(&[[25, 14]]),
        _ => None,
    };
    if let Some(holes) = holes {
        run(&mut s, "solid.box", json!({"length": "300 mm", "width": "200 mm", "height": "H", "corner": [-150, -100, 0]}));
        for [x, y] in holes {
            let base = json!([format!("{x} + T"), y, -20]);
            run(&mut s, "solid.cylinder", json!({"base": base, "diameter": "6 mm", "height": "60 mm", "operation": "cut"}));
        }
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    for [x, y] in points {
        run(&mut s, "sketch.point", json!({"point": [format!("{x} + T"), y]}));
    }
    let ids: Vec<String> = (1..=points.len()).map(|i| format!("p{i}")).collect();
    let command = if kind == "included closed" { "sketch.spline.control_point" } else { "sketch.spline.fit_point" };
    run(&mut s, command, json!({"points": ids, "periodic": closed}));
    if kind.starts_with("chain") {
        run(&mut s, "sketch.spline.handles", json!({"curve": "s1"}));
    }
    run(&mut s, "sketch.finish", json!({}));

    let on = match kind {
        "projected closed" => "p2",
        "chain closed" => "p4",
        _ => "p1",
    };
    let on_face = holes.is_some();
    let from_a = json!({"sketch": "A", "curve": "s1"});
    let pieces: [&'static [[[f64; 2]; 2]]; 2] = match kind {
        "included closed" => [&[[[50.0, 8.0], [50.0, 8.0]]], &[[[45.0, -8.1667], [45.0, -8.1667]]]],
        "on a face, cut" => {
            [&[[[70.0, 0.0], [47.95, 13.52]], [[43.58, 15.64], [10.0, 0.0]]], &[[[47.95, 13.52], [70.0, 0.0]], [[10.0, 0.0], [43.58, 15.64]]]]
        }
        "on a face, closed" => {
            [&[[[57.83, 11.0], [11.34, -2.93]], [[10.84, 2.77], [52.1, 12.77]]], &[[[11.34, -2.93], [57.83, 11.0]], [[52.1, 12.77], [10.84, 2.77]]]]
        }
        "offset on a face, cut" | "offset from a copy" => [
            &[[[12.71, -1.28], [22.01, 13.77]], [[27.13, 16.11], [68.35, -2.51]]],
            &[[[68.35, -2.51], [27.13, 16.11]], [[22.01, 13.77], [12.71, -1.28]]],
        ],
        _ => [&[[[10.0, 0.0], [70.0, 0.0]]], &[[[70.0, 0.0], [10.0, 0.0]]]],
    };
    // A sketch with a 3D copy and a 3D line that ends on the start of its first piece.
    let hold_in_3d = |s: &mut Session, name: &str, command: &str, params: Value| {
        run(s, "sketch.create", json!({"plane": if on_face { "XY" } else { "XZ" }, "name": name}));
        run(s, "sketch.options", json!({"sketch_3d": true}));
        run(s, command, params);
        run(s, "sketch.line3d", json!({"points": [[-20, 0, 60], [-20, 0, 40]]}));
        run(s, "sketch.constraint.coincident", json!({"a": format!("w{}.end", pieces[0].len() + 1), "b": "w1.start"}));
        run(s, "sketch.finish", json!({}));
    };
    let include = |sketch: &str| json!({"refs": [{"sketch": sketch, "curve": "s1"}]});
    let onto = json!({"curves": [from_a], "face": [100, -80, 10]});
    let aside = |sketch: &str| json!({"face": [60, -60, 0], "from": {"sketch": sketch, "curve": "s1"}, "distance": 3});
    let mut names: &'static [&'static str] = &["B"];
    let in_3d = match kind {
        "projected" | "projected closed" | "chain" | "chain closed" | "frozen" => {
            hung_on(&mut s, "B", "A", on, false);
            [false, false]
        }
        "copy of a copy" | "included from a copy" | "offset from a copy" => {
            hung_on(&mut s, "B", "A", on, false);
            names = &["B", "C"];
            match kind {
                "copy of a copy" => drop(hung_on(&mut s, "C", "B", on, false)),
                "included from a copy" => hold_in_3d(&mut s, "C", "sketch.include_3d", include("B")),
                _ => hold_in_3d(&mut s, "C", "surface.offset_curve", aside("B")),
            }
            [false, kind != "copy of a copy"]
        }
        "included" | "included closed" | "included, frozen" => {
            hold_in_3d(&mut s, "B", "sketch.include_3d", include("A"));
            [true, true]
        }
        "copy of an included one" => {
            hold_in_3d(&mut s, "B", "sketch.include_3d", include("A"));
            names = &["B", "C"];
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}));
            run(&mut s, "sketch.project", json!({"refs": [{"sketch": "B", "curve": "w1"}]}));
            run(&mut s, "sketch.line", json!({"points": ["p1", [-40, -30]], "ids": ["hang"], "infer": false}));
            run(&mut s, "sketch.finish", json!({}));
            [true, false]
        }
        "offset on a face, cut" => {
            hold_in_3d(&mut s, "B", "surface.offset_curve", aside("A"));
            [true, true]
        }
        _ => {
            hold_in_3d(&mut s, "B", "sketch.project_to_surface", onto);
            [true, true]
        }
    };
    let frozen = kind.ends_with("frozen");
    if frozen {
        freeze(&mut s, "sketch.freeze_link");
    }
    let made = names.iter().map(|name| shown_in(&s, name)).collect();
    run(&mut s, "timeline.copy", json!({"features": [names.last().unwrap()]}));
    Copies {
        kind,
        s,
        names,
        pasted: None,
        in_3d,
        pieces,
        on_face,
        on_top: kind.starts_with("on a face"),
        on,
        made,
        now: AS_MADE,
        stored: AS_MADE,
        lost: false,
        frozen,
    }
}

/// Freeze or resume the copy in `B`.
fn freeze(s: &mut Session, command: &str) {
    run(s, command, json!({"sketch": "B", "links": ["j1"]}));
}

impl Copies {
    /// The names of the sketches with a copy, for each what its copy is read from, and which one of
    /// `names` it is.
    fn read_from(&self) -> Vec<(String, Reading, usize)> {
        let b = if self.lost || self.frozen { self.stored } else { self.now };
        let mut read: Vec<_> = self.names.iter().enumerate().map(|(i, name)| (name.to_string(), b, i)).collect();
        if let Some((kept, frozen)) = self.pasted {
            let last = self.names.len() - 1;
            // A copy of `B` is read from `A` as well, and one of `C` from `B`.
            let from = match last {
                0 if self.lost || frozen => kept,
                0 => self.now,
                _ => b,
            };
            read.push((format!("{} (2)", self.names[last]), from, last));
        }
        read
    }

    /// `step` is done: which copies are stored again by it. One in the plane is with each change of a
    /// parameter while it is read, a 3D one only when its sketch is edited, frozen or resumed. One in
    /// the plane that an offset keeps to a side of is turned as it is stored whenever its source is
    /// reversed, or was while it was frozen.
    fn stores(&mut self, step: &str) {
        let read = !self.lost && !self.frozen;
        let in_the_plane = !self.in_3d[0];
        let turned = self.kind == "offset from a copy";
        match step {
            "T" | "H" => {
                if in_the_plane && read {
                    self.stored = self.now;
                }
                if let Some((kept, false)) = &mut self.pasted
                    && in_the_plane
                    && !self.lost
                {
                    *kept = self.now;
                }
            }
            "edit" | "freeze" | "resume" if !self.lost && (step != "edit" || read) => self.stored = self.now,
            "reverse" | "resume" if turned && !self.frozen => self.stored.back = self.now.back,
            _ => {}
        }
    }

    /// Everything is where it belongs, in the design as it is; saved and opened again; and with what it
    /// was solved to stored first, saved and opened again. The three show the same.
    fn check(&self, step: &str) {
        let (s, step) = (&self.s, format!("{}: {step}", self.kind));
        // A source that is suppressed is said to be missing.
        assert!(self.lost || said(s).is_empty(), "{step}: {:?}", said(s));
        let mut solved = (*s.doc).clone();
        s.model.clone().adopt_solved_sketches(&mut solved);
        for doc in [&*s.doc, &solved] {
            for sketch in doc.features.iter().filter_map(|f| doc.sketch(f.id).ok()) {
                for link in &sketch.links {
                    assert_eq!(link.noted_source(), sketch.made_from(&link.id), "{step}: {}", link.id);
                    let in_the_plane = !sketch.link_curves(&link.id).is_empty();
                    assert!(in_the_plane || link.noted_source().is_none(), "{step}: a 3D copy with a record");
                }
            }
        }
        let again = |doc: &solidcraft_doc::Document| Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        let (opened, stored_first) = (again(&s.doc), again(&solved));
        assert!(
            self.lost || said(&opened).is_empty() && said(&stored_first).is_empty(),
            "{step}, opened: {:?}, {:?}",
            said(&opened),
            said(&stored_first)
        );
        for (name, read, i) in self.read_from() {
            let what = format!("{step}, {name}");
            let shown = shown_in(s, &name);
            same_places(&shown_in(&opened, &name), &shown, &format!("{what}, opened"));
            same_places(&shown_in(&stored_first, &name), &shown, &format!("{what}, stored and opened"));
            let along = |p: Spot| Spot::new(p.x + read.t, p.y, p.z);
            let near = |is: Spot, want: Spot, of: &str| assert!(is.dist(want) < 0.01, "{what}: {of} at {is:?}, not {want:?}");
            if self.in_3d[i] {
                let z = if self.on_top { read.h } else { 0.0 };
                let pieces = self.pieces[usize::from(read.back)];
                for (k, [start, end]) in pieces.iter().enumerate() {
                    let piece = &shown[&format!("w{}", k + 1)];
                    near(piece[0], along(Spot::new(start[0], start[1], z)), "the start of a piece");
                    near(piece[piece.len() - 1], along(Spot::new(end[0], end[1], z)), "the end of a piece");
                }
                let line = &shown[&format!("w{}", pieces.len() + 1)];
                assert_eq!(shown.keys().filter(|id| id.starts_with('w')).count(), pieces.len() + 1, "{what}");
                near(line[line.len() - 1], shown["w1"][0], "the line");
                continue;
            }
            same_places(&stored(&solved, &name), &shown, &format!("{what}, as stored"));
            if self.in_3d[0] {
                // In the plane, of a 3D copy: start to start.
                let [x, y] = self.pieces[usize::from(read.back)][0][0];
                near(shown["hang"][0], along(Spot::new(x, y, 0.0)), "the line");
                continue;
            }
            // Each point stays where it was, and so each piece between its two, whichever way it runs.
            for (id, was) in &self.made[i] {
                let is = &shown[id];
                let mut want: Vec<Spot> = was.iter().map(|p| if id.starts_with("hang.") || id == "origin" { *p } else { along(*p) }).collect();
                if id == "hang" {
                    want[1] = was[1];
                } else if want.len() == 2 && is[0].dist(want[0]) > 1e-6 {
                    want.reverse();
                }
                assert!(is.iter().zip(&want).all(|(p, q)| p.dist(*q) < 1e-6), "{what}: {id} at {is:?}, not {want:?}");
            }
            assert!(shown["hang"][0].dist(shown[self.on][0]) < 1e-9, "{what}: the line is on another point");
        }
    }

    /// The steps `steps` on this design, with [`Copies::check`] after each, and then undone one by one,
    /// which shows what each had shown. "T" and "H" change that parameter, "edit" adds a point to `B`,
    /// and "delete" deletes `A`, which is undone at once.
    fn go_through(mut self, steps: &str) {
        self.check("made");
        // An offset pasted once its spline was reversed is on its other side in 0.74.0 as well.
        let offset = self.kind.starts_with("offset");
        let mut shown = vec![self.shown()];
        let (mut widths, mut heights) = ([5.0, 8.0, 3.0].into_iter().cycle(), [12.0, 14.0].into_iter().cycle());
        let mut done = Vec::new();
        for step in steps.split_whitespace() {
            match step {
                "reverse" => {
                    edit_spline(&mut self.s, "A", "sketch.spline.reverse", json!({}));
                    self.now.back = !self.now.back;
                }
                "paste" if !offset => {
                    run(&mut self.s, "timeline.paste", json!({}));
                    self.pasted = Some((AS_MADE, self.kind.ends_with("frozen")));
                }
                "suppress" | "unsuppress" => {
                    self.lost = step == "suppress";
                    run(&mut self.s, "timeline.suppress", json!({"feature": "A", "suppressed": self.lost}));
                }
                "delete" => {
                    let lost = std::mem::replace(&mut self.lost, true);
                    run(&mut self.s, "timeline.delete", json!({"feature": "A"}));
                    self.check(&format!("{}, delete", done.join(", ")));
                    run(&mut self.s, "edit.undo", json!({}));
                    self.lost = lost;
                }
                "freeze" | "resume" if self.frozen != (step == "freeze") => {
                    freeze(&mut self.s, if step == "freeze" { "sketch.freeze_link" } else { "sketch.resume_link" });
                    self.frozen = step == "freeze";
                }
                "edit" => {
                    run(&mut self.s, "sketch.edit", json!({"sketch": "B"}));
                    run(&mut self.s, "sketch.point", json!({"point": [-90, -90]}));
                    run(&mut self.s, "sketch.finish", json!({}));
                }
                // An offset from a copy that stays goes on being cut by the holes, which don't.
                "T" if self.kind != "offset from a copy" || !(self.lost || self.frozen) => self.now.t = widths.next().unwrap(),
                "H" if self.on_face => self.now.h = heights.next().unwrap(),
                _ => continue,
            }
            if step == "T" || step == "H" {
                let value = if step == "T" { self.now.t } else { self.now.h };
                run(&mut self.s, "parameters.change", json!({"name": step, "expression": format!("{value} mm")}));
            }
            self.stores(step);
            done.push(step);
            self.check(&done.join(", "));
            shown.push(self.shown());
        }
        // The last one shown is the one that is there now.
        while let Some((undo, was)) = shown.pop() {
            while self.s.undo.len() > undo {
                run(&mut self.s, "edit.undo", json!({}));
            }
            for (name, was) in was {
                same_places(&shown_in(&self.s, &name), &was, &format!("{}: undone to {} steps, {name}", self.kind, shown.len()));
            }
        }
    }

    fn id(&self, name: &str) -> u64 {
        self.s.doc.features.iter().find(|f| f.name == name).unwrap().id
    }

    /// How many steps can be undone now, and what each sketch with a copy shows.
    fn shown(&self) -> (usize, Vec<(String, Places)>) {
        (self.s.undo.len(), self.read_from().into_iter().map(|(name, ..)| (name.clone(), shown_in(&self.s, &name))).collect())
    }
}

/// Every step from every state, whether the spline is lost, the copy is frozen, and the spline was
/// reversed since that was stored; and every two steps after each other.
const EVERY_TWO: [&str; 7] = [
    "reverse T paste T reverse reverse suppress reverse reverse T T unsuppress reverse suppress T unsuppress T",
    "reverse edit paste edit reverse suppress unsuppress suppress delete reverse unsuppress delete T suppress delete unsuppress freeze",
    "reverse freeze paste resume suppress freeze reverse reverse T unsuppress reverse reverse T suppress delete delete resume",
    "reverse suppress paste unsuppress delete suppress freeze T unsuppress T suppress delete resume reverse delete freeze unsuppress",
    "reverse suppress unsuppress paste suppress reverse edit T delete edit unsuppress edit suppress edit delete reverse edit",
    "freeze reverse resume paste freeze reverse delete edit resume T freeze suppress resume unsuppress T edit freeze",
    "reverse delete paste delete reverse delete freeze delete edit edit T resume delete freeze resume freeze edit suppress edit reverse edit unsuppress resume edit",
];

/// The steps one after another, also with the face moved, and each reversal right before the spline is
/// suppressed, deleted and moved by a parameter, and while it is suppressed.
const IN_TURN: [&str; 2] = [
    "reverse T paste H T H suppress unsuppress reverse freeze reverse resume T",
    "reverse suppress unsuppress delete paste suppress reverse H unsuppress freeze reverse delete resume suppress unsuppress T edit reverse H suppress edit unsuppress",
];

/// After every step a design shows the same as it is, saved and opened again, and with its solution
/// stored first; and what is held on a copy of a spline is where it belongs. For a copy in the plane of
/// its sketch that is where it was, moved along with the spline, whichever way that runs: 0.74.0 let the
/// line jump to the other end at each reversal. The steps, and then all of them undone: the spline
/// reversed, moved by a parameter, suppressed, back and deleted, the copy frozen and resumed, its
/// sketch edited, and pasted from before the first of them.
#[test]
fn a_copy_in_the_plane_shows_the_same_from_what_is_stored_after_every_step() {
    for kind in ["projected", "projected closed", "chain", "chain closed", "copy of a copy", "frozen"] {
        for steps in EVERY_TWO.into_iter().chain(IN_TURN) {
            copies(kind).go_through(steps);
        }
    }
}

/// The same steps with a 3D copy, which is read start to start: a line held on the start of it goes to
/// the other end when the spline is reversed, and is back where the sketch was last edited while that is
/// lost. One of a copy in the plane goes by the way that was last stored then: a parameter was changed,
/// or its sketch was edited. The numbers are those of 0.74.0 for the same steps.
#[test]
fn a_3d_copy_shows_what_0_74_0_did_after_every_step() {
    for kind in ["included", "included closed", "included, frozen", "included from a copy", "copy of an included one"] {
        for steps in EVERY_TWO.into_iter().chain(IN_TURN) {
            copies(kind).go_through(steps);
        }
    }
}

/// As [`a_3d_copy_shows_what_0_74_0_did_after_every_step`], on a face that a parameter moves up twice.
/// A hole cuts the curve in two, and each piece keeps its id.
#[test]
fn a_curve_on_a_moving_face_shows_what_0_74_0_did_after_every_step() {
    IN_TURN.into_iter().for_each(|steps| copies("on a face, cut").go_through(steps));
}

/// The same with a closed curve that two holes cut.
#[test]
fn a_closed_curve_on_a_moving_face_shows_what_0_74_0_did_after_every_step() {
    IN_TURN.into_iter().for_each(|steps| copies("on a face, closed").go_through(steps));
}

/// The same with an offset on a face, which stays on its side.
#[test]
fn an_offset_on_a_face_shows_what_0_74_0_did_after_every_step() {
    IN_TURN.into_iter().for_each(|steps| copies("offset on a face, cut").go_through(steps));
}

/// The same with an offset on a face from a copy in the plane: it stays on its side also while that
/// shows as it was stored. In 0.74.0 it went to the other one when the spline was suppressed or deleted
/// right after a reversal.
#[test]
fn an_offset_from_a_copy_stays_on_its_side_after_every_step() {
    for steps in EVERY_TWO.into_iter().chain(IN_TURN) {
        copies("offset from a copy").go_through(steps);
    }
}

/// A closed spline on a face that two holes cut: its long piece is `w1` and stays that when the spline
/// is reversed, so a pipe along `w1` keeps its shape. 948.2 mm² is what 0.74.0 gives for the pipe both
/// ways.
#[test]
fn a_pipe_along_a_piece_of_a_closed_curve_on_a_face_stays_on_it_when_that_is_reversed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": "300 mm", "width": "200 mm", "height": "10 mm", "center": [0, 0, -5]}));
    for base in [[0, 31, -20], [-41, 0, -20]] {
        run(&mut s, "solid.cylinder", json!({"base": base, "diameter": "14 mm", "height": "40 mm", "operation": "cut"}));
    }
    drawn_on_xy(&mut s, "A", json!([[40, 0], [0, 30], [-40, 0], [0, -30]]), true);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
    let made = run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": "A", "curve": "s1"}], "face": [100, -80, 0]}));
    assert_eq!(made["wires"], json!(["w1", "w2"]));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "B", "path": ["w1"], "diameter": "2 mm", "name": "Pipe1"}));
    let pipe = |s: &Session, what: &str| {
        assert!(what == "suppressed" || said(s).is_empty(), "{what}: {:?}", said(s));
        let area = solidcraft_kernel::measure_mass(&s.model.state().bodies.last().unwrap().body).unwrap().area;
        assert!((area - 948.2).abs() < 0.1, "{what}: {area}");
    };
    pipe(&s, "made");
    edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
    pipe(&s, "reversed");
    pipe(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), "opened");
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": true}));
    pipe(&s, "suppressed");
}

/// A sketch with a projection was copied, its source reversed and the sketch pasted. When a parameter
/// then moves the face that the pasted projection has a curve on, twice, that curve stays on its side
/// and goes along, and so does the line on the projection: each reading is held against the one stored
/// before it, which the change of the parameter stored.
#[test]
fn a_pasted_copy_stays_when_the_face_it_is_used_on_moves_twice() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": "300 mm", "width": "200 mm", "height": "H", "corner": [-150, -100, 0]}));
    drawn_on_xy(&mut s, "A", json!([[10, 0], [20, 16], [70, 0]]), false);
    hung_on(&mut s, "B", "A", "p1", false);
    run(&mut s, "timeline.copy", json!({"features": ["B"]}));
    edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
    run(&mut s, "timeline.paste", json!({}));
    for (name, from) in [("D", "B"), ("E", "B (2)")] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        run(&mut s, "sketch.project_to_surface", json!({"curves": [{"sketch": from, "curve": "s1"}], "face": [100, -80, 10]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let ends = |s: &Session, name: &str| {
        let pts = &shown_in(s, name)["w1"];
        [pts[0], pts[pts.len() - 1]]
    };
    let made = [ends(&s, "D"), ends(&s, "E")];
    for h in [10.0, 12.0, 14.0] {
        if h > 10.0 {
            run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
        }
        let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for s in [&s, &opened] {
            assert_eq!(said(s), Vec::<String>::new(), "{h}");
            for name in ["B", "B (2)"] {
                let is = hangs_at(s, name);
                assert!(is.dist(cad_values::Vec2::new(10.0, 0.0)) < 1e-9, "{h}, {name}: at {is:?}");
            }
            for (name, made) in ["D", "E"].iter().zip(&made) {
                for (is, was) in ends(s, name).iter().zip(made) {
                    assert!(is.dist(Spot::new(was.x, was.y, h)) < 1e-6, "{h}, {name}: {is:?}, {was:?} as made");
                }
            }
        }
    }
}

/// `included-spline-stored-again-0.74.0.sc`, saved by the 0.74.0 release: a spline from (10, 0) to
/// (70, 0), moved along X by `T`, projected into `B` and included in `C`, with a line on the start of
/// each. It was reversed, which took both lines to (70, 0) there, and both sketches were edited after
/// that, so they are stored so. They open as saved. Reversed again and with `T` at 5 mm the line on the
/// projection stays at its end, now at 75, and the included curve is read start to start, as in 0.74.0,
/// which has the line at 15 and at 70 once the spline is suppressed.
#[test]
fn an_included_spline_stored_again_by_0_74_0_reads_as_there() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/included-spline-stored-again-0.74.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    let at = |s: &Session, projected: f64, copy: [f64; 2], what: &str| {
        assert!(what == "suppressed" || said(s).is_empty(), "{what}: {:?}", said(s));
        let is = hangs_at(s, "B");
        assert!(is.dist(cad_values::Vec2::new(projected, 0.0)) < 1e-9, "{what}: the projection's at {is:?}");
        let shown = shown_in(s, "C");
        let (copied, line) = (&shown["w1"], &shown["w2"]);
        for (is, x) in [(copied[0], copy[0]), (copied[copied.len() - 1], copy[1]), (line[line.len() - 1], copy[0])] {
            assert!(is.dist(Spot::new(x, 0.0, 0.0)) < 1e-6, "{what}: at {is:?}, not {x}");
        }
    };
    at(&s, 70.0, [70.0, 10.0], "opened");
    run(&mut s, "timeline.compute_all", json!({}));
    at(&s, 70.0, [70.0, 10.0], "computed again");
    edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
    at(&s, 70.0, [10.0, 70.0], "reversed again");
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "5 mm"}));
    at(&s, 75.0, [15.0, 75.0], "moved");
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": true}));
    at(&s, 75.0, [70.0, 10.0], "suppressed");
}

/// `closed-projection-stored-again-0.74.0.sc`, saved by the 0.74.0 release: a closed spline by the
/// points (70, 0), (55, 12), (10, 0) and (50, -10), moved along X by `T`, and its projection `B`, with
/// what that says it was made from, and the lines `hang` from its second point and `late` from its last.
/// The spline was reversed there, and `B` edited, so it is stored as reversed, and the record no longer
/// holds, though the copy starts where it did: the last point before its start again tells. Both lines
/// stay where they were saved, when the design opens, when the spline is reversed again, and go along
/// with `T`, also once the spline is suppressed.
#[test]
fn a_closed_projection_stored_again_by_0_74_0_keeps_its_points() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/closed-projection-stored-again-0.74.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    let at = |s: &Session, by: f64, what: &str| {
        assert!(what == "suppressed" || said(s).is_empty(), "{what}: {:?}", said(s));
        let shown = shown_in(s, "B");
        for (line, x, y) in [("hang", 50.0, -10.0), ("late", 55.0, 12.0)] {
            let is = shown[line][0];
            assert!(is.dist(Spot::new(x + by, y, 0.0)) < 1e-9, "{what}: {line} at {is:?}");
        }
    };
    at(&s, 0.0, "opened");
    run(&mut s, "timeline.compute_all", json!({}));
    at(&s, 0.0, "computed again");
    let mut moved = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut moved, "parameters.change", json!({"name": "T", "expression": "5 mm"}));
    at(&moved, 5.0, "moved");
    edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
    at(&s, 0.0, "reversed again");
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "5 mm"}));
    at(&s, 5.0, "reversed again and moved");
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": true}));
    at(&s, 5.0, "suppressed");
}

/// A frozen copy that says nothing of what it was made from: a 3D one, and one in the plane in a design
/// that a release up to 0.74.0 saved after its source had got a point more. An offset on a face from it
/// is on the side it was made on once the copy is resumed after its source was reversed, as in 0.74.0.
/// For a copy that says so see [`an_offset_on_a_face_from_a_frozen_projection_stays_on_its_side`].
#[test]
fn an_offset_from_a_frozen_copy_without_a_record_is_on_its_side_once_that_is_resumed() {
    for in_3d in [true, false] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": "200 mm", "width": "120 mm", "height": "10 mm", "center": [0, 0, -5]}));
        drawn_on_xy(&mut s, "A", json!([[-30, 0], [-20, 16], [30, 0]]), false);
        let b = run(&mut s, "sketch.create", json!({"plane": if in_3d { "XZ" } else { "XY" }, "name": "B"}))["sketch"].as_u64().unwrap();
        if in_3d {
            run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        }
        let command = if in_3d { "sketch.include_3d" } else { "sketch.project" };
        run(&mut s, command, json!({"refs": [{"sketch": "A", "curve": "s1"}]}));
        run(&mut s, "sketch.freeze_link", json!({"links": ["j1"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "D"}));
        let from = json!({"sketch": "B", "curve": if in_3d { "w1" } else { "s1" }});
        run(&mut s, "surface.offset_curve", json!({"face": [0, -30, 0], "from": from, "distance": 3}));
        run(&mut s, "sketch.finish", json!({}));
        if !in_3d {
            edit_spline(&mut s, "A", "sketch.spline.insert_point", json!({"at": [5, 14]}));
            s = saved_by_an_older_release(&s);
        }
        assert!(s.doc.sketch(b).unwrap().links[0].noted_source().is_none(), "{in_3d}");
        let top = |s: &Session| {
            assert_eq!(said(s), Vec::<String>::new(), "{in_3d}");
            shown_in(s, "D")["w1"].iter().fold(f64::MIN, |top, p| top.max(p.y))
        };
        let made = top(&s);
        edit_spline(&mut s, "A", "sketch.spline.reverse", json!({}));
        run(&mut s, "sketch.resume_link", json!({"sketch": b, "links": ["j1"]}));
        assert!((top(&s) - made).abs() < 0.3, "in 3D: {in_3d}, from {made} to {}", top(&s));
    }
}

/// A loft's connector is on a section's curve at a share from its start, 0.2 here on both sections.
/// Reversing the curve leaves it where it is, at 0.8, so the loft keeps its shape: of a curve drawn
/// in the section, and of one projected into it, also with its source
/// suppressed or deleted after that, and reversed while it is suppressed. In 0.73.0
/// the first twisted the loft and the second failed it.
#[test]
fn a_loft_connector_stays_in_place_when_its_curve_is_reversed() {
    let spline = json!([[-30, 0], [-20, 16], [30, 0]]);
    for projected in [false, true] {
        let mut s = Session::default();
        if projected {
            drawn_on_xy(&mut s, "Station", spline.clone(), false);
        }
        for (name, offset) in [("Low", 0), ("High", 40)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": offset, "name": name}));
            if projected && name == "Low" {
                run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Station", "curve": "s1"}]}));
            } else {
                run(&mut s, "sketch.spline.fit_point", json!({"points": spline}));
            }
            run(&mut s, "sketch.line", json!({"points": ["s1.start", [-30, -30], [30, -30], "s1.end"], "infer": false}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let point = json!({"curve": "s1", "at": 0.2});
        let loft = json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "connectors": [[point, point]], "name": "Loft"});
        run(&mut s, "solid.loft", loft);
        let shares = |s: &Session| -> Vec<f64> {
            let Some(solidcraft_doc::FeatureKind::Loft { connectors, .. }) = s.doc.features.last().map(|f| &f.kind) else { panic!("no loft") };
            connectors[0].points.iter().map(|p| p.at).collect()
        };
        let area = solidcraft_kernel::measure_mass(&s.model.state().bodies[0].body).unwrap().area;
        assert_eq!(shares(&s), [0.2, 0.2]);
        let source = if projected { "Station" } else { "Low" };
        edit_spline(&mut s, source, "sketch.spline.reverse", json!({}));
        assert_eq!(shares(&s), [0.8, 0.2], "{projected}");
        has_areas(&s, &[area], "reversed");
        if projected {
            let same = |s: &Session, what: &str| {
                let now = solidcraft_kernel::measure_mass(&s.model.state().bodies[0].body).unwrap().area;
                assert!((now - area).abs() < 1e-3, "{what}: {now}, not {area}");
            };
            let again = |s: &Session| Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            let mut deleted = again(&s);
            run(&mut deleted, "timeline.delete", json!({"feature": "Station"}));
            same(&deleted, "source deleted");
            let mut lost = again(&s);
            run(&mut lost, "timeline.suppress", json!({"feature": "Station", "suppressed": true}));
            same(&lost, "source suppressed");
            edit_spline(&mut lost, "Station", "sketch.spline.reverse", json!({}));
            assert!(shares(&lost).iter().all(|at| (at - 0.2).abs() < 1e-12), "reversed while suppressed: {:?}", shares(&lost));
            same(&lost, "reversed while suppressed");
            run(&mut lost, "timeline.suppress", json!({"feature": "Station", "suppressed": false}));
            has_areas(&lost, &[area], "back");
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shares(&s), [0.2, 0.2], "{projected}, undone");
        has_areas(&s, &[area], "undone");
    }
}

/// The share from the start on a closed control point spline of five points and degree 3, whose
/// start moves by two of its five pieces when it is reversed: a connector at 0.1 is at 0.3 then, and
/// one at 0.7 at 0.7.
#[test]
fn a_loft_connector_stays_in_place_on_a_reversed_closed_control_point_spline() {
    let mut s = Session::default();
    for (name, offset) in [("Low", 0), ("High", 40)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": offset, "name": name}));
        run(
            &mut s,
            "sketch.spline.control_point",
            json!({"points": [[20, 0], [12, 18], [-10, 9], [-20, -4], [3, -12]], "periodic": true, "degree": 3}),
        );
        run(&mut s, "sketch.finish", json!({}));
    }
    let on = |at: f64| json!([{"curve": "s1", "at": at}, {"curve": "s1", "at": at}]);
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "connectors": [on(0.1), on(0.7)], "name": "Loft"}));
    let place = |s: &Session, connector: usize| {
        let Some(solidcraft_doc::FeatureKind::Loft { connectors, .. }) = s.doc.features.last().map(|f| &f.kind) else { panic!("no loft") };
        let at = connectors[connector].points[0].at;
        let sketch = &s.model.state().sketches.iter().find(|k| k.name == "Low").unwrap().sketch;
        let pieces = sketch.exact_segs(0).unwrap_or_else(|| sketch.segs(0));
        solidcraft_kernel::profile_curve_point(&pieces, at).unwrap()
    };
    let before = [place(&s, 0), place(&s, 1)];
    edit_spline(&mut s, "Low", "sketch.spline.reverse", json!({}));
    assert_eq!(said(&s), Vec::<String>::new());
    for (connector, was) in before.into_iter().enumerate() {
        let is = place(&s, connector);
        assert!(is.dist(was) < 1e-9, "connector {connector} went from {was:?} to {is:?}");
    }
}
