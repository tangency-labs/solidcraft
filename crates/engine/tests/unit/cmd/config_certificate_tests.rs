use crate::Session;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{
    FeatureKind,
    config::{Column, FaceCertificate},
};
use solidcraft_geom::prelude::*;

fn run(session: &mut Session, command: &str, params: Value) -> Value {
    session.execute(command, &params).unwrap_or_else(|error| panic!("{command} {params}: {error}"))
}
fn paint(session: &mut Session, body: &str, point: Value) {
    let table = run(session, "config.configure", json!({"face_appearances":[{"body":body,"point":point}]}));
    let key = table["columns"][0].as_str().unwrap();
    run(session, "config.row", json!({"name":"Painted","values":{key:"ABS - Red"}}));
    run(session, "config.activate", json!({"row":"Painted"}));
}
/// Every painted face of `name` lies on the cylinder of `radius` round its axis; how many faces
/// are painted, to compare a copy with its original.
fn painted_radius(session: &Session, name: &str, radius: f64) -> usize {
    let state = session.model.state();
    let body =
        state.body(name).unwrap_or_else(|| panic!("missing {name}; bodies {:?}", state.bodies.iter().map(|body| &body.name).collect::<Vec<_>>()));
    let painted = session.doc.face_colors(body);
    let mesh = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
    let inverse = solidcraft_doc::mat_inverse(&body.source_transform).unwrap();
    for (triangle, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
        if painted.iter().any(|(index, _)| *index == *face as usize) {
            for vertex in mesh.tri(triangle).unwrap() {
                let vertex = solidcraft_doc::apply_point(&inverse, vertex);
                assert!((vertex.x.det_hypot(vertex.y) - radius).abs() < 1e-7, "{name}: {vertex:?}");
            }
        }
    }
    assert!(!painted.is_empty(), "{name}: nothing painted");
    painted.len()
}

#[test]
fn certified_annulus_side_rows_follow_radius_edits_and_clone() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"RingPart"}))["component"].as_u64().unwrap();
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10,"id":"outer"}));
    run(&mut s, "sketch.dimension", json!({"entities":["outer"],"type":"radius","value":10}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":9,"id":"inner"}));
    run(&mut s, "sketch.dimension", json!({"entities":["inner"],"type":"radius","value":9}));
    let FeatureKind::Sketch { sketch: source_sketch, .. } = &s.doc.feature(sketch).unwrap().kind else { panic!() };
    let dimensions: Vec<_> = source_sketch.constraints.iter().filter_map(|dimension| dimension.param.clone()).collect();
    assert_eq!(dimensions.len(), 2);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10,"profiles":[{"point":[9.5,0]}],"body_name":"Ring"}));
    paint(&mut s, "Ring", json!([10, 0, 5]));
    let pieces = painted_radius(&s, "Ring", 10.);
    let Column::FaceAppearance(target) = &s.doc.configs.columns[0] else { panic!() };
    assert_eq!(target.certificate, Some(FaceCertificate::ExtrudeSide { sketch, curve: "outer".into() }));
    run(&mut s, "parameters.change", json!({"name":dimensions[0],"expression":"12 mm"}));
    run(&mut s, "parameters.change", json!({"name":dimensions[1],"expression":"9.25 mm"}));
    run(&mut s, "config.activate", json!({"row":"Painted"}));
    assert_eq!(painted_radius(&s, "Ring", 12.), pieces);
    run(&mut s, "component.paste_new", json!({"component":part,"translate":[30,0,0]}));
    assert_eq!(s.doc.configs.columns.len(), 2);
    run(&mut s, "config.activate", json!({"row":"Painted"}));
    assert_eq!(painted_radius(&s, "Ring (2)", 12.), pieces);
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut reopened = Session::new(reopened);
    run(&mut reopened, "config.activate", json!({"row":"Painted"}));
    assert_eq!(painted_radius(&reopened, "Ring", 12.), pieces);
    assert_eq!(painted_radius(&reopened, "Ring (2)", 12.), pieces);
    run(&mut reopened, "config.activate", json!({"row":"Default"}));
    assert!(reopened.doc.appearances.faces.is_empty());
}

fn imported(session: &mut Session, step: String, name: &str) -> u64 {
    let owner = session.active_component;
    let id = session
        .doc_mut()
        .add_feature(
            FeatureKind::Import {
                file: "fixture.step".into(),
                step: step.into(),
                components: vec![],
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            Some(name),
        )
        .unwrap();
    let feature = session.doc_mut().feature_mut(id).unwrap();
    feature.body_names = vec![name.into()];
    feature.component = owner;
    session.refresh();
    assert!(session.model.result(id).unwrap().error.is_none());
    id
}

#[cfg(feature = "solidcore")]
#[test]
fn legacy_v9_imported_emboss_anchor_and_ordinary_face_paint_replay_without_renaming() {
    let mut s = Session::default();
    let cylinder = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
    let step = solidcraft_kernel::step_export(&[&cylinder], "legacy anchored cylinder").unwrap();
    let source = imported(&mut s, step, "Sleeve");
    run(&mut s, "material.assign", json!({"bodies":["Sleeve"],"material":"Steel"}));
    let before_volume = s.model.state().body("Sleeve").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
    let legacy_names = solidcraft_doc::naming::face_names(s.model.state().body("Sleeve").unwrap());
    assert!(legacy_names.iter().all(|name| name.starts_with(&format!("F{source}:face:"))));
    run(&mut s, "appearance.assign", json!({"faces":[{"body":"Sleeve","point":[6,0,20]}],"appearance":"ABS - Blue"}));
    assert!(s.doc.appearances.faces[0].certificate.is_none());
    let badge = run(&mut s, "sketch.create", json!({"plane":{"face":[0,0,20]},"name":"Badge","project_edges":false}))["sketch"].as_u64().unwrap();
    let FeatureKind::Sketch { plane: saved_plane, .. } = &s.doc.feature(badge).unwrap().kind else { panic!() };
    let saved_plane = saved_plane.clone();
    assert!(matches!(&saved_plane, solidcraft_doc::PlaneRef::Face { name: Some(name), .. } if legacy_names.contains(name)));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,-2],"p1":[2,2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","profiles":"all","depth":1,"targets":["Sleeve"],"name":"Raised Badge"}));
    let anchored = s.doc.find_feature("Raised Badge").unwrap().clone();
    assert!(matches!(anchored.kind, FeatureKind::Emboss { face: None, .. }));
    let paint = s.doc.appearances.faces.clone();
    let mut legacy: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    legacy["format"] = json!("solidcraft/9");
    let legacy_json = legacy.to_string();
    let (volume, (reopened, reopened_volume)) = std::thread::scope(|scope| {
        let h = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || {
                let reopened = Session::new(solidcraft_doc::Document::from_json(&legacy_json).unwrap());
                let vol = reopened
                    .model
                    .state()
                    .body("Sleeve")
                    .unwrap()
                    .body
                    .mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4))
                    .unwrap()
                    .measure()
                    .volume;
                (reopened, vol)
            })
            .unwrap();
        let volume = s.model.state().body("Sleeve").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
        (volume, h.join().unwrap())
    });
    assert!((volume - std::f64::consts::PI * 2000. - 16.).abs() < 0.1, "volume {volume}");
    assert!((volume - before_volume - 16.).abs() < 0.01, "addedvolume {} baseline {before_volume}", volume - before_volume);
    // Saved before format 14, it keeps naming the pieces it makes in the kernel's shell order,
    // and numbering the pieces of its faces as that build did (#3902); saved before joins split
    // off pieces that touch only along an edge or at a point, it keeps them in
    // one body; saved before #21552, it orders its pieces by their least face name.
    let anchored = solidcraft_doc::Feature {
        shell_piece_order: true,
        kernel_piece_order: true,
        least_face_piece_order: true,
        guessed_side_names: false,
        touching: solidcraft_doc::Touching::OneBody,
        ..anchored
    };
    assert_eq!(reopened.doc.feature(anchored.id).unwrap(), &anchored);
    // Names saved before format 14 open with the legacy mark; the sketch is held by its anchor,
    // not by its name.
    let mark = |name: &Option<String>| name.as_ref().map(|n| format!("{}{n}", solidcraft_doc::naming::LEGACY_MARK));
    let mut saved_plane = saved_plane;
    if let solidcraft_doc::PlaneRef::Face { name, anchor, .. } = &mut saved_plane {
        *name = mark(name);
        anchor.as_mut().unwrap().old_kernel_frame = true;
    }
    let paint: Vec<_> = paint
        .into_iter()
        .map(|mut face| {
            if !face.strict_name {
                face.name = mark(&face.name);
            }
            face
        })
        .collect();
    let FeatureKind::Sketch { plane, .. } = &reopened.doc.feature(badge).unwrap().kind else { panic!() };
    assert_eq!(plane, &saved_plane);
    assert_eq!(reopened.doc.appearances.faces, paint);
    assert_eq!(reopened.doc.materials.get("Sleeve"), Some(&"Steel".to_string()));
    assert!(reopened.model.result(anchored.id).unwrap().error.is_none());
    let state = reopened.model.state();
    let body = state.body("Sleeve").unwrap();
    assert!((reopened_volume - volume).abs() < 1e-8);
    assert!(!reopened.doc.face_colors(body).is_empty());
}

#[test]
fn certified_side_refuses_reused_body_name_from_a_new_producer() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10,"id":"circle"}));
    run(&mut s, "sketch.finish", json!({}));
    let source = run(&mut s, "solid.extrude", json!({"distance":10,"body_name":"Round"}))["feature"].as_u64().unwrap();
    paint(&mut s, "Round", json!([10, 0, 5]));
    let Column::FaceAppearance(target) = s.doc.configs.columns[0].clone() else { panic!() };
    let mut replacement = s.doc.feature(source).unwrap().clone();
    replacement.id = s.doc.next_id;
    assert!(matches!(replacement.kind, FeatureKind::Extrude { sketch: original, .. } if original == sketch));
    s.doc_mut().feature_mut(source).unwrap().suppressed = true;
    s.doc_mut().next_id += 1;
    s.doc_mut().features.push(replacement);
    s.refresh();
    let state = s.model.state();
    let body = state.body("Round").unwrap();
    assert!(s.doc.configuration_face_indices(body, &target).is_err());
    assert!(s.doc.face_colors(body).is_empty());
    let before = s.doc.clone();
    let history = s.undo.len();
    assert!(s.execute("config.activate", &json!({"row":"Painted", "refuse_failures": true})).is_err());
    assert_eq!(s.doc, before);
    assert_eq!(s.undo.len(), history);
}

#[test]
fn legacy_v9_annulus_outer_side_emboss_asks_for_its_face_again() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10,"id":"outer"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":9,"id":"inner"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":20,"profiles":[{"point":[9.5,0]}],"body_name":"Sleeve"}));
    let names = solidcraft_doc::naming::face_names(s.model.state().body("Sleeve").unwrap());
    // The outer wall is named after its own sketch curve: its history says so. (Builds before
    // format 14 named it after the curve nearest its centre, the inner circle; see below.)
    let name = solidcraft_doc::naming::face_names_at(&s.model.state(), &[Vec3::new(0., 10., 7.5)]).remove(0);
    assert!(name.contains("side:outer"));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","profiles":"all","face":[0,10,7.5],"depth":1,"targets":["Sleeve"],"name":"Raised Badge"}));
    let feature = s.doc.find_feature("Raised Badge").unwrap();
    assert_eq!(feature.face_names, vec![name]);
    assert!(feature.face_names.iter().all(|name| names.contains(name)));
    let feature_id = feature.id;
    let volume = s.model.state().body("Sleeve").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
    assert!((volume - std::f64::consts::PI * 380. - 21.).abs() < 0.2, "volume {volume}");
    let mut legacy: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    legacy["format"] = json!("solidcraft/9");
    // What a version 9 design stored for that pick: the centroid-family name of the outer wall
    // piece holding the point, worked out from geometry. It names no face today (the outer wall
    // is one face, named after its own curve): the emboss fails and asks for its face again,
    // and the sleeve is built without it.
    for feature in legacy["features"].as_array_mut().unwrap() {
        if feature["id"] == json!(feature_id) {
            feature["face_names"] = json!(["F2:side:inner#4"]);
        }
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&legacy.to_string()).unwrap());
    let error = reopened.model.result(feature_id).unwrap().error.clone().unwrap();
    assert_eq!(solidcraft_doc::reselect_parts(&error), Some(("Raised Badge", "?F2:side:inner#4")), "{error}");
    let sleeve = reopened.model.state().body("Sleeve").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
    assert!((sleeve - std::f64::consts::PI * 380.).abs() < 0.2, "volume {sleeve}");
    assert!(reopened.model.results.iter().filter(|r| r.id != feature_id).all(|r| r.error.is_none()), "{:?}", reopened.model.results);
}

#[test]
fn certified_side_transfer_preserves_geometry_and_unsupported_taper_refuses_atomically() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}));
    run(&mut s, "sketch.finish", json!({}));
    let source = run(&mut s, "solid.extrude", json!({"distance":10,"body_name":"Round"}))["feature"].as_u64().unwrap();
    paint(&mut s, "Round", json!([10, 0, 5]));
    let created = run(&mut s, "component.create", json!({"name":"Placed","grounded":false}));
    let destination = created["component"].as_u64().unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,20,0],"angle":90,"axis":[0,0,1],"capture":false}));
    run(&mut s, "component.move_bodies", json!({"component":destination,"bodies":["Round"]}));
    run(&mut s, "config.activate", json!({"row":"Painted"}));
    let pieces = painted_radius(&s, "Round", 10.);
    let before = s.world_state().unwrap().body("Round").unwrap().mesh().bounds();
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut s, "config.activate", json!({"row":"Painted"}));
    assert_eq!(painted_radius(&s, "Round", 10.), pieces);
    assert!(
        s.world_state().unwrap().body("Round").unwrap().mesh().bounds().min.dist(before.min) < 1e-8,
        "before {before:?}, reopened {:?}",
        s.world_state().unwrap().body("Round").unwrap().mesh().bounds()
    );
    // A successful ordinary modifier has no exact untapered source certificate.
    let FeatureKind::Extrude { extent, .. } = &mut s.doc_mut().feature_mut(source).unwrap().kind else { panic!() };
    extent.taper = Some("5 deg".into());
    s.refresh();
    assert!(s.model.result(source).unwrap().error.is_none());
    assert!(s.doc.face_colors(s.model.state().body("Round").unwrap()).is_empty());
    let document = s.doc.clone();
    let history = s.undo.len();
    assert!(s.execute("config.preview", &json!({"row":"Painted", "refuse_failures": true})).is_err());
    assert!(s.execute("config.activate", &json!({"row":"Painted", "refuse_failures": true})).is_err());
    assert_eq!(s.doc, document);
    assert_eq!(s.undo.len(), history);
}

#[cfg(feature = "solidcore")]
#[test]
fn certified_import_payload_binding_roundtrip_clone_and_replacement_refusal() {
    let geometry = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 10.).unwrap();
    let step = solidcraft_kernel::step_export(&[&geometry], "certificate fixture").unwrap();
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"ImportedPart"}))["component"].as_u64().unwrap();
    let source = imported(&mut s, step.clone(), "Imported");
    paint(&mut s, "Imported", json!([10, 0, 5]));
    let pieces = painted_radius(&s, "Imported", 10.);
    let Column::FaceAppearance(target) = &s.doc.configs.columns[0] else { panic!() };
    assert!(
        matches!(&target.certificate, Some(FaceCertificate::Imported { item, face, payload_sha256 }) if *item != 0 && *face != 0 && payload_sha256.len() == 64)
    );
    run(&mut s, "component.paste_new", json!({"component":part,"translate":[30,0,0]}));
    run(&mut s, "config.activate", json!({"row":"Painted"}));
    assert_eq!(painted_radius(&s, "Imported (2)", 10.), pieces);
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut s = Session::new(reopened);
    run(&mut s, "config.activate", json!({"row":"Painted"}));
    assert_eq!(painted_radius(&s, "Imported", 10.), pieces);
    // Identical geometry, entity IDs and item IDs, but a replaced embedded payload.
    let FeatureKind::Import { step: payload, .. } = &mut s.doc_mut().feature_mut(source).unwrap().kind else { panic!() };
    *payload = step.replace("certificate fixture", "replacement fixture").into();
    assert_ne!(&**payload, step.as_str());
    s.refresh();
    assert!(s.doc.face_colors(s.model.state().body("Imported").unwrap()).is_empty());
    assert_eq!(painted_radius(&s, "Imported (2)", 10.), pieces);
    let before = s.doc.clone();
    let history = s.undo.len();
    assert!(s.execute("config.preview", &json!({"row":"Painted", "refuse_failures": true})).is_err());
    assert!(s.execute("config.activate", &json!({"row":"Painted", "refuse_failures": true})).is_err());
    assert_eq!(s.doc, before);
    assert_eq!(s.undo.len(), history);
}

/// `step` with its first face's plane turned over and the face used against it: the same solid.
fn with_first_face_reversed(step: &str) -> String {
    let line = |id: &str| step.lines().find(|l| l.starts_with(&format!("{id}="))).unwrap_or_else(|| panic!("no {id}"));
    let args = |l: &str| l[l.find('(').unwrap() + 1..l.rfind(')').unwrap()].split(',').map(str::to_string).collect::<Vec<_>>();
    let face = step.lines().find(|l| l.contains("=ADVANCED_FACE(") && l.ends_with(",.T.);")).unwrap();
    let surface = args(face).into_iter().rev().nth(1).unwrap();
    let placement = args(line(&surface))[1].clone();
    let placed = line(&placement);
    let axis = args(placed)[2].clone();
    let direction = line(&axis);
    let xyz: Vec<f64> =
        direction[direction.rfind('(').unwrap() + 1..direction.find(')').unwrap()].split(',').map(|v| v.trim().parse().unwrap()).collect();
    let next = step.lines().filter_map(|l| l.strip_prefix('#')?.split('=').next()?.parse::<u64>().ok()).max().unwrap() + 1;
    let turned = format!("#{next}=DIRECTION('',({:?},{:?},{:?}));", -xyz[0], -xyz[1], -xyz[2]);
    let out = step.replacen(face, &face.replace(",.T.);", ",.F.);"), 1).replacen(
        placed,
        &placed.replacen(&format!(",{axis},"), &format!(",#{next},"), 1),
        1,
    );
    let data = out.find("DATA;").unwrap();
    let end = data + out[data..].find("ENDSEC;").unwrap();
    format!("{}{turned}\n{}", &out[..end], &out[end..])
}

#[cfg(feature = "solidcore")]
/// A sketch 0.30.1 put on a reversed plane face of an imported body opens where it was drawn (#15891).
#[test]
fn a_sketch_saved_by_0_30_1_on_a_reversed_imported_face_opens_where_it_was_drawn() {
    let mut s = Session::default();
    let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(30., 20., 10.)).unwrap();
    let step = with_first_face_reversed(&solidcraft_kernel::step_export(&[&block], "reversed face").unwrap());
    imported(&mut s, step, "Block");
    let state = s.model.state();
    let block = &state.body("Block").unwrap().body;
    let reversed: Vec<u64> = (0..block.face_count()).filter(|&face| !block.face_forward(face)).map(|face| face as u64).collect();
    let faces = run(&mut s, "model.faces", json!({"body":"Block"}));
    let faces = faces.get("faces").unwrap_or(&faces).as_array().unwrap().clone();
    let face = faces
        .iter()
        .find(|face| face["index"].as_u64().is_some_and(|index| reversed.contains(&index)) && !face["plane_normal"].is_null())
        .unwrap_or_else(|| panic!("no reversed plane face among {faces:?}"));
    let sketch =
        run(&mut s, "sketch.create", json!({"plane":{"face":face["point"]},"name":"OnFace","project_edges":false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[1,2],"p1":[4,3]}));
    run(&mut s, "sketch.finish", json!({}));
    let drawn = s.model.state().sketch(sketch).unwrap().plane;

    // As 0.30.1 saved it: format 48, the anchor in that kernel's frame, today's (x, y) as (-y, x).
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(!s.doc.to_json().contains("old_kernel_frame"), "a design saved now has no old-frame mark");
    old["format"] = json!("solidcraft/48");
    old.as_object_mut().unwrap().remove("format_pending");
    let feature = old["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == json!(sketch)).unwrap();
    let anchor = &mut feature["plane"]["anchor"];
    assert_eq!(anchor["target"]["certificate"]["kind"], "imported", "{anchor}");
    for key in ["coordinates", "x_axis"] {
        let [a, b] = [anchor[key][0].as_f64().unwrap(), anchor[key][1].as_f64().unwrap()];
        anchor[key] = json!([-b, a]);
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    let plane = reopened.model.state().sketch(sketch).unwrap().plane;
    assert!(plane.origin.dist(drawn.origin) < 1e-9, "origin {:?}, drawn at {:?}", plane.origin, drawn.origin);
    assert!(plane.x.dist(drawn.x) < 1e-9 && plane.y.dist(drawn.y) < 1e-9, "axes {:?} {:?}, drawn {:?} {:?}", plane.x, plane.y, drawn.x, drawn.y);
}

#[cfg(feature = "solidcore")]
#[test]
fn imported_plate_keeps_decal_and_config_paint_after_hole_cut_join_and_split() {
    let png = |w: u32, h: u32| {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        crate::tests::image_file(&b)
    };
    let plate = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(60., 40., 10.)).unwrap();
    let step = solidcraft_kernel::step_export(&[&plate], "decal plate fixture").unwrap();
    let mut s = Session::default();
    imported(&mut s, step, "Plate");

    // Place a decal and a configuration face paint on the imported top face.
    run(&mut s, "canvas.decal", json!({"path": png(20, 10), "face": [20, 20, 10], "width": 10, "name": "Logo"}));
    paint(&mut s, "Plate", json!([20, 20, 10]));
    let corners = |s: &Session| {
        let (vals, _) = s.doc.param_values();
        let c = s.doc.canvases.iter().find(|c| c.name == "Logo").expect("Logo decal");
        s.doc.canvas_corners(&vals, c, &s.model.state())
    };
    let before = corners(&s).expect("decal resolves on imported plate");
    let assert_same_corners = |s: &Session, label: &str| {
        let now = corners(s).unwrap_or_else(|e| panic!("decal lost after {label}: {e}"));
        for (a, b) in before.iter().zip(&now) {
            assert!(a.dist(*b) < 1e-9, "decal shifted after {label}: {before:?} vs {now:?}");
        }
    };

    // 1. Drill a hole beside the decal on the same face (#25067).
    run(&mut s, "solid.hole", json!({"position": [45, 20, 10], "diameter": 6, "depth": 10}));
    assert_same_corners(&s, "hole");
    run(&mut s, "config.activate", json!({"row": "Painted"}));
    assert!(!s.doc.face_colors(s.model.state().body("Plate").unwrap()).is_empty(), "config paint kept after hole");

    // 2. Join a boss onto the same face (beside the decal).
    run(&mut s, "solid.box", json!({"corner": [40, 2, 10], "length": 10, "width": 10, "height": 5, "operation": "join", "participants": ["Plate"]}));
    assert_same_corners(&s, "join");
    run(&mut s, "config.activate", json!({"row": "Painted"}));
    assert!(!s.doc.face_colors(s.model.state().body("Plate").unwrap()).is_empty(), "config paint kept after join");

    // 3. Split off an end clear of the decal.
    run(&mut s, "solid.split_body", json!({"body": "Plate", "plane": {"origin": [54, 0, 0], "normal": [1, 0, 0]}}));
    assert_same_corners(&s, "split");

    // 4. Cutting away the entire top face must report the decal and config face as lost.
    run(&mut s, "solid.box", json!({"corner": [-1, -1, 8], "length": 70, "width": 50, "height": 10, "operation": "cut"}));
    assert!(corners(&s).is_err(), "decal must be lost once its imported face is milled away");
    assert!(s.execute("config.activate", &json!({"row": "Painted", "refuse_failures": true})).is_err());
}

/// Wall, a sketch on the side face of `producer` at `face` (an `extrude_side` certificate).
fn wall_on(s: &mut Session, face: [f64; 3]) -> u64 {
    let wall = run(s, "sketch.create", json!({"plane":{"face":face},"name":"Wall"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.rectangle.two_point", json!({"p0":[-1,-1],"p1":[1,1]}));
    run(s, "sketch.finish", json!({}));
    let FeatureKind::Sketch { plane, .. } = &s.doc.feature(wall).unwrap().kind else { panic!("a sketch") };
    let plane = serde_json::to_value(plane).unwrap();
    assert_eq!(plane["anchor"]["target"]["certificate"]["kind"], "extrude_side", "{plane}");
    wall
}

fn extrude_square(s: &mut Session, p0: [f64; 2], p1: [f64; 2], params: Value) -> u64 {
    run(s, "sketch.create", json!({"plane":"XY"}));
    run(s, "sketch.rectangle.two_point", json!({"p0":p0,"p1":p1}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", params)["feature"].as_u64().unwrap()
}

/// A sketch on an extrude's side that no face carries the certificate of any more fails plainly,
/// never with the certificate's own wording (T-5161): the join that made the side fails here, so
/// the side is gone while its body stays.
#[test]
fn a_sketch_on_a_side_that_is_gone_fails_plainly() {
    let mut s = Session::default();
    extrude_square(&mut s, [0., 0.], [20., 20.], json!({"distance":5,"body_name":"Base"}));
    let post = extrude_square(&mut s, [5., 5.], [15., 15.], json!({"distance":10,"operation":"join"}));
    let wall = wall_on(&mut s, [10., 5., 8.]);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let FeatureKind::Extrude { extent, .. } = &mut s.doc_mut().feature_mut(post).unwrap().kind else { panic!("an extrude") };
    extent.distance = "0 mm".into();
    s.refresh();
    assert!(s.model.result(post).unwrap().error.is_some(), "{:?}", s.model.result(post));
    assert!(s.model.state().body("Base").is_some());
    let error = s.model.result(wall).unwrap().error.clone().expect("Wall's face is gone");
    assert!(!error.contains("certificate") && !error.starts_with("unknown"), "{error}");
    assert!(error.contains("no longer exists"), "{error}");
}

/// A side that no face carries the certificate of any more is found by its history name
/// (T-5161): a join rolled in before the sketch merges it with a coplanar face of another extrude.
#[test]
fn a_sketch_on_a_side_merged_by_an_earlier_join_follows_its_name() {
    let mut s = Session::default();
    extrude_square(&mut s, [0., 0.], [10., 10.], json!({"distance":10,"body_name":"Base"}));
    let wall = wall_on(&mut s, [5., 0., 5.]);
    let before = s.model.state().sketch(wall).unwrap().plane;
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    extrude_square(&mut s, [10., 0.], [20., 10.], json!({"distance":10,"operation":"join"}));
    run(&mut s, "timeline.roll_to", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let after = s.model.state().sketch(wall).unwrap().plane;
    assert!(after.origin.dist(before.origin) < 1e-9 && (after.x - before.x).len() < 1e-9, "{before:?} {after:?}");
    assert!((after.normal() - before.normal()).len() < 1e-9, "{before:?} {after:?}");
}
