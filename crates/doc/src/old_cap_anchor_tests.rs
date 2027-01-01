use crate::Document;
use solidcraft_geom::prelude::*;

/// Sketch1 (a stadium) and Extrude1, Sketch2 on Extrude1's bottom cap and Extrude2 joined from it,
/// then Sketch3 on the same cap, as 0.30.1 saved them (#13323): the attachments carry an
/// `extrude_cap` certificate, which the SMLib kernel's join no longer marks the cap with.
fn old_doc(edit: impl FnOnce(&mut serde_json::Value)) -> Document {
    let mut fixture: serde_json::Value = serde_json::from_str(include_str!("old_cap_anchor_fixture.json")).unwrap();
    edit(&mut fixture["features"]);
    let doc = Document {
        features: serde_json::from_value(fixture["features"].take()).unwrap(),
        params: serde_json::from_value(fixture["params"].take()).unwrap(),
        ..Document::default()
    };
    crate::format::read(&doc.to_json()).unwrap()
}

fn evaluate(doc: &Document) -> crate::Model {
    let mut model = crate::Model::new();
    model.evaluate(doc);
    model
}

fn old_design(edit: impl FnOnce(&mut serde_json::Value)) -> crate::Model {
    evaluate(&old_doc(edit))
}

#[test]
fn the_name_does_not_rescue_a_cap_on_an_offset_body() {
    // Moved 5 mm along the cap's own plane: the plane and the saved point still match the body as
    // built, but the sketch would stay behind at the old place. It stays lost instead.
    let mut doc = old_doc(|_| {});
    let mut offset = crate::IDENTITY;
    offset[3][0] = 5.;
    doc.body_offsets.insert("Body1".into(), offset);
    let model = evaluate(&doc);
    assert!(model.result(5).unwrap().error.is_some(), "{:?}", model.result(5));
}

fn sketch3(features: &mut serde_json::Value) -> &mut serde_json::Value {
    features.as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Sketch3").unwrap()
}

#[test]
fn a_sketch_on_a_cap_that_a_join_left_uncertified_is_found_by_its_name() {
    let model = old_design(|_| {});
    for id in [1, 2, 3, 4, 5] {
        assert!(model.result(id).unwrap().error.is_none(), "feature {id}: {:?}", model.result(id).map(|r| (&r.name, &r.error)));
    }
    let state = model.state();
    let sketch = &state.sketch(5).expect("Sketch3 should be built").plane;
    // The plane the file saved: origin (0, 0, 0), x direction (-1, 0, 0), normal +Y.
    assert!(sketch.origin.len() < 1e-9, "{sketch:?}");
    assert!((sketch.x - cad_values::Vec3::new(-1.0, 0.0, 0.0)).len() < 1e-9, "{sketch:?}");
    assert!((sketch.normal() - cad_values::Vec3::new(0.0, 1.0, 0.0)).len() < 1e-9, "{sketch:?}");
}

#[test]
fn the_name_does_not_rescue_a_cap_that_is_not_where_the_sketch_was() {
    // The plane the sketch was attached in is 1 mm off the face the name finds now.
    let model = old_design(|features| {
        sketch3(features)["plane"]["plane"]["origin"] = serde_json::json!([0.0, 1.0, 0.0]);
    });
    assert!(model.result(5).unwrap().error.is_some(), "{:?}", model.result(5));
    // A name that is no longer a face of the body is not guessed either.
    let model = old_design(|features| {
        sketch3(features)["plane"]["name"] = serde_json::json!("F2:end");
    });
    assert!(model.result(5).unwrap().error.is_some(), "{:?}", model.result(5));
}

#[test]
fn an_uncertified_cap_in_the_same_occurrence_keeps_its_saved_plane() {
    let mut transform = crate::IDENTITY;
    transform[3][0] = 17.;
    same_occurrence_keeps_saved_plane(transform);
}

#[test]
fn an_uncertified_cap_in_a_rotated_occurrence_keeps_its_saved_plane() {
    // A rigid Z rotation by 8 degrees and translation by 17 mm. The rounded cos/sin
    // make inverse(frame) * frame differ from identity, though both paths name one frame.
    let c = 0.9902680687415704;
    let s = 0.13917310096006544;
    same_occurrence_keeps_saved_plane([[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [17., 0., 0., 1.]]);
}

fn same_occurrence_keeps_saved_plane(transform: crate::Mat) {
    let mut doc = old_doc(|_| {});
    let component = doc.add_component(Some("Part"), 0).unwrap();
    let occurrence = doc.occurrences.iter().find(|o| o.component == component).unwrap().id;
    // Put the existing join regression in a part, as in #9050. Both paths resolve to
    // the same frame; the occurrence's rigid placement cancels in source-to-author space.
    doc.occurrences.iter_mut().find(|o| o.id == occurrence).unwrap().transform = transform;
    let mut value = serde_json::to_value(&doc).unwrap();
    for feature in value["features"].as_array_mut().unwrap() {
        feature["component"] = component.into();
        if let Some(anchor) = feature["plane"].get_mut("anchor") {
            anchor["component"] = component.into();
            anchor["path"] = serde_json::json!([occurrence]);
            anchor["author_path"] = serde_json::json!([occurrence]);
        }
    }
    let doc = crate::format::read(&value.to_string()).unwrap();
    let model = evaluate(&doc);
    for id in 1..=5 {
        assert!(model.result(id).unwrap().error.is_none(), "{:?}", model.result(id));
    }
    // Same local plane as the root fixture: placing the occurrence cannot change
    // the sketch within its own part. The saved origin is zero and the normal is +Y.
    let state = model.state();
    let plane = &state.sketch(5).unwrap().plane;
    assert!(plane.origin.len() < 1e-9);
    assert!((plane.normal() - cad_values::Vec3::new(0., 1., 0.)).len() < 1e-9);
    // An in-plane body offset still cannot leave the attached sketch behind.
    let mut moved = doc.clone();
    let mut offset = crate::IDENTITY;
    offset[3][0] = 5.;
    moved.body_offsets.insert("Body1".into(), offset);
    assert!(evaluate(&moved).result(5).unwrap().error.is_some());
    let mut missing = doc.clone();
    missing.occurrences.retain(|o| o.id != occurrence);
    assert!(evaluate(&missing).result(5).unwrap().error.is_some());
}

/// A design as 0.30.1 saved one whose join lost its history (#15891): Block, 40 x 30 and z -9 to
/// 5, and Arm joined to it from a sketch on XY with a start offset, z 1 to 4, so both of Arm's own
/// caps are above its sketch. That build named every face of the joined body after Arm: Block's
/// bottom, below Arm's sketch plane, was `F4:bottom`, a cap Arm never made. Foot is drawn on that
/// face, on its projected edges, and joined 3 mm down from it; Rim projects the face's edge along
/// y = 0. `name` and `edge` are the saved names of the face and of that edge.
fn joined_body_named_after_its_last_extrude(name: &str, edge: &str, block_from: f64) -> crate::Model {
    use serde_json::json;
    let rectangle = |[x0, x1]: [f64; 2], [y0, y1]: [f64; 2], link: Option<&str>| {
        let point = |id: &str, x: f64, y: f64| match link {
            Some(link) => json!({"id": id, "pos": [x, y], "fixed": true, "link": link}),
            None => json!({"id": id, "pos": [x, y]}),
        };
        let line = |id: &str, a: usize, b: usize| match link {
            Some(link) => json!({"id": id, "type": "line", "a": a, "b": b, "construction": false, "link": link}),
            None => json!({"id": id, "type": "line", "a": a, "b": b, "construction": false}),
        };
        json!({
            "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, point("p1", x0, y0), point("p2", x1, y0), point("p3", x1, y1), point("p4", x0, y1)],
            "curves": [line("l1", 1, 2), line("l2", 2, 3), line("l3", 3, 4), line("l4", 4, 1)],
            "constraints": [],
            "counters": {"p": 4, "l": 4, "j": 1}
        })
    };
    let extrude = |id: u64, name: &str, sketch: u64, operation: &str, extent: serde_json::Value| {
        json!({
            "id": id, "name": name, "type": "extrude", "sketch": sketch, "operation": operation, "suppressed": false,
            "profiles": {"type": "curves", "loops": [["l1", "l2", "l3", "l4"]]}, "extent": extent
        })
    };
    let mut foot = rectangle([0.0, 40.0], [-30.0, 0.0], Some("j1"));
    foot["links"] = json!([{"id": "j1", "kind": "project", "face_name": name, "source": {"type": "face", "body": "Block", "at": [12.0, 8.0, -9.0]}}]);
    let rim = json!({
        "points": [
            {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
            {"id": "p1", "pos": [0.0, 0.0], "fixed": true, "link": "j1"},
            {"id": "p2", "pos": [40.0, 0.0], "fixed": true, "link": "j1"}
        ],
        "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false, "link": "j1"}],
        "links": [{"id": "j1", "kind": "project", "edge_name": edge, "source": {"type": "edge", "body": "Block", "at": [12.0, 0.0, -9.0]}}],
        "constraints": [],
        "counters": {"p": 2, "l": 1, "j": 1}
    });
    let mut block = extrude(2, "Block", 1, "new_body", json!({"distance": "14 mm", "direction": "positive", "convention": "total_distance"}));
    block["body_names"] = json!(["Block"]);
    let design = json!({
        "format": "solidcraft/48",
        "name": "Joined block",
        "next_id": 8,
        "params": [],
        "features": [
            {"id": 1, "name": "Block Outline", "type": "sketch", "suppressed": false, "sketch": rectangle([0.0, 40.0], [0.0, 30.0], None),
             "plane": {"type": "custom", "plane": {"origin": [0.0, 0.0, block_from], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}}},
            block,
            {"id": 3, "name": "Arm Outline", "type": "sketch", "suppressed": false, "sketch": rectangle([30.0, 60.0], [5.0, 25.0], None),
             "plane": {"type": "origin", "name": "XY"}},
            extrude(4, "Arm", 3, "join", json!({"distance": "3 mm", "start_offset": "1 mm", "direction": "positive", "convention": "total_distance"})),
            {"id": 7, "name": "Rim", "type": "sketch", "suppressed": false, "sketch": rim,
             "plane": {"type": "custom", "plane": {"origin": [0.0, 0.0, -9.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, -1.0, 0.0]}}},
            {"id": 5, "name": "Foot Outline", "type": "sketch", "suppressed": false, "sketch": foot,
             "plane": {"type": "face", "name": name, "at": [12.0, 8.0, -9.0],
                       "plane": {"origin": [0.0, 0.0, -9.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, -1.0, 0.0]}}},
            extrude(6, "Foot", 5, "join", json!({"distance": "3 mm", "direction": "positive", "convention": "total_distance"}))
        ]
    });
    evaluate(&Document::from_json(&design.to_string()).unwrap())
}

#[test]
fn a_sketch_on_a_face_0_30_1_named_after_the_last_join_is_found_where_it_was_picked() {
    for name in ["F4:bottom", "F4:bottom#[F4:side:l1,F4:side:l3]"] {
        let model = joined_body_named_after_its_last_extrude(name, &format!("{name}|F4:side:l1"), -9.0);
        for id in 1..=7 {
            assert!(model.result(id).unwrap().error.is_none(), "{name}, feature {id}: {:?}", model.result(id).map(|r| (&r.name, &r.error)));
        }
        let state = model.state();
        // No face has the saved name now: the face is Block's own.
        let block = state.body("Block").unwrap();
        assert!(crate::naming::face_names(block).iter().all(|now| !now.starts_with("F4:bottom")), "{:?}", crate::naming::face_names(block));
        let plane = state.sketch(5).unwrap().plane;
        assert!((plane.origin.z + 9.0).abs() < 1e-9 && plane.normal().z < -1.0 + 1e-9, "{plane:?}");
        assert!(model.result(5).unwrap().warning.as_ref().is_some_and(|w| w.contains("found again at its saved point")), "{:?}", model.result(5));
        assert!(model.result(7).unwrap().warning.as_ref().is_some_and(|w| w.contains("found again at its saved point")), "{:?}", model.result(7));
        // Block 40 x 30 x 14, Arm's 20 x 20 x 3 outside it and Foot 40 x 30 x 3.
        let volume = solidcraft_kernel::measure(&block.body).unwrap().volume;
        assert!((volume - (16_800.0 + 1_200.0 + 3_600.0)).abs() < 1e-6, "{volume}");
    }
}

#[test]
fn a_cap_name_the_picked_face_would_not_have_had_is_not_guessed() {
    // Not the side of Arm's sketch plane the face is on; a feature that made no part of the body; a copy.
    for name in ["F4:start", "F9:bottom", "F4:bottom@F9.1"] {
        let model = joined_body_named_after_its_last_extrude(name, &format!("{name}|F4:side:l1"), -9.0);
        assert!(model.result(4).unwrap().error.is_none(), "{:?}", model.result(4));
        for id in [5, 7] {
            assert!(model.result(id).unwrap().error.is_some(), "{name}: {:?}", model.result(id));
        }
    }
    // The face is below the point it was picked at: by 1 mm, and by 0.1 mm, within a pick's reach
    // of the edge, which projects to the same line from there.
    for block_from in [-10.0, -9.1] {
        let model = joined_body_named_after_its_last_extrude("F4:bottom", "F4:bottom|F4:side:l1", block_from);
        assert!(model.result(4).unwrap().error.is_none(), "{:?}", model.result(4));
        for id in [5, 7] {
            assert!(model.result(id).unwrap().error.is_some(), "{block_from}: {:?}", model.result(id));
        }
    }
}

/// A design as 0.30.1 saved one whose rib end stayed apart from the wall's flush end (#14525):
/// Wall, x 0 to 60, y 0 to 10 and z 0 to 20, and Rib joined to it, x 20 to 35 and y `foot` to 30,
/// as high as the wall. Back is drawn on the rib's end, on its projected outline, which that build
/// put 0.0003 mm below the wall's end and 0.7 mm into the wall, and cuts 20 mm back. `format` is
/// the design format it was saved in. With `piece`, two features before these made a block that
/// the wall was joined to and touches along an edge alone, so wall and rib are a piece of their
/// own beside the block, whose body keeps the name. Returns the model and Back's number.
fn rib_cut_back(format: &str, foot: f64, piece: bool) -> (crate::Model, u64) {
    use serde_json::json;
    let first = if piece { 3 } else { 1 };
    let (wall_id, rib, back_id, cut) = (first + 1, first + 3, first + 4, first + 5);
    let end_name = format!("F{rib}:top");
    let rectangle = |[x0, x1]: [f64; 2], [y0, y1]: [f64; 2]| {
        json!({
            "points": [
                {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                {"id": "p1", "pos": [x0, y0]}, {"id": "p2", "pos": [x1, y0]}, {"id": "p3", "pos": [x1, y1]}, {"id": "p4", "pos": [x0, y1]}
            ],
            "curves": [
                {"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false}, {"id": "l2", "type": "line", "a": 2, "b": 3, "construction": false},
                {"id": "l3", "type": "line", "a": 3, "b": 4, "construction": false}, {"id": "l4", "type": "line", "a": 4, "b": 1, "construction": false}
            ],
            "constraints": [],
            "counters": {"p": 4, "l": 4, "j": 1}
        })
    };
    let mut back = rectangle([20.0, 35.0], [9.3, 30.0]);
    for list in ["points", "curves"] {
        for entry in back[list].as_array_mut().unwrap().iter_mut().filter(|entry| entry["id"] != "origin") {
            entry["link"] = json!("j1");
        }
    }
    let end = 20.0 - 0.0003;
    back["links"] = json!([{"id": "j1", "kind": "project", "auto_face": true, "face_name": end_name,
        "source": {"type": "face", "body": "Wall", "at": [27.0, 22.0, end]}}]);
    let plane = json!({"type": "face", "name": end_name, "at": [27.0, 22.0, end],
        "plane": {"origin": [0.0, 0.0, end], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]},
        "anchor": {"component": 0, "path": [], "author_path": [], "coordinates": [0.0, 0.0], "x_axis": [1.0, 0.0],
            "target": {"body": "Wall", "name": end_name, "certificate": {"kind": "lineage"}, "origin_feature": rib, "point": [27.0, 22.0, end]}}});
    let extrude = |id: u64, name: &str, sketch: u64, operation: &str, direction: &str| {
        json!({"id": id, "name": name, "type": "extrude", "sketch": sketch, "operation": operation, "suppressed": false,
            "profiles": {"type": "curves", "loops": [["l1", "l2", "l3", "l4"]]},
            "extent": {"distance": "20 mm", "direction": direction, "convention": "total_distance"}})
    };
    let mut wall = extrude(wall_id, "Wall", first, "new_body", "positive");
    wall["body_names"] = json!(["Wall"]);
    let xy = json!({"type": "origin", "name": "XY"});
    let mut design = json!({"format": format, "name": "Rib", "next_id": cut + 1, "params": [], "features": [
        {"id": first, "name": "Sketch1", "type": "sketch", "suppressed": false, "plane": xy, "sketch": rectangle([0.0, 60.0], [0.0, 10.0])},
        wall,
        {"id": first + 2, "name": "Sketch2", "type": "sketch", "suppressed": false, "plane": xy, "sketch": rectangle([20.0, 35.0], [foot, 30.0])},
        extrude(rib, "Rib", first + 2, "join", "positive"),
        {"id": back_id, "name": "Back", "type": "sketch", "suppressed": false, "plane": plane, "sketch": back},
        extrude(cut, "Cut", back_id, "cut", "negative")
    ]});
    if piece {
        let features = design["features"].as_array_mut().unwrap();
        features[1]["operation"] = json!("join");
        features[1].as_object_mut().unwrap().remove("body_names");
        let mut block = extrude(2, "Block", 1, "new_body", "positive");
        block["body_names"] = json!(["Wall"]);
        let drawn =
            json!({"id": 1, "name": "Sketch3", "type": "sketch", "suppressed": false, "plane": xy, "sketch": rectangle([-40.0, 0.0], [-40.0, 0.0])});
        features.splice(0..0, [drawn, block]);
    }
    let mut doc = crate::format::read(&design.to_string()).unwrap();
    if piece {
        // An old design keeps what only touches in one body until its join is changed.
        doc.feature_mut(wall_id).unwrap().touching = crate::Touching::Separate;
    }
    // Opened, the cut takes the whole face its sketch projects.
    assert!(matches!(&doc.feature(cut).unwrap().kind, crate::FeatureKind::Extrude { profiles: crate::ProfileSel::LinkedFaces { .. }, .. }));
    let model = evaluate(&doc);
    for id in 1..=cut {
        assert!(model.result(id).unwrap().error.is_none(), "feature {id}: {:?}", model.result(id));
    }
    (model, back_id)
}

/// The corners of the outline the sketch Back holds, sorted.
fn sketched_corners(model: &crate::Model, back: u64) -> Vec<[f64; 2]> {
    let state = model.state();
    let back = &state.sketch(back).unwrap().sketch;
    let mut corners: Vec<[f64; 2]> = back.link_points("j1").into_iter().map(|i| back.point(i).unwrap()).map(|p| [p.x, p.y]).collect();
    corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
    corners
}

/// The part's own corners, where the rib meets the wall, not those saved a hair off.
fn assert_rib_end(model: &crate::Model, back: u64) {
    let corners = sketched_corners(model, back);
    assert_eq!(corners.len(), 4, "{corners:?}");
    for (corner, expected) in corners.iter().zip([[20.0, 10.0], [20.0, 30.0], [35.0, 10.0], [35.0, 30.0]]) {
        assert!((corner[0] - expected[0]).abs() < 1e-9 && (corner[1] - expected[1]).abs() < 1e-9, "{corners:?}");
    }
    assert!(model.result(back).unwrap().warning.is_none(), "{:?}", model.result(back));
}

#[test]
fn a_cut_from_a_rib_end_that_is_one_face_with_the_wall_now_takes_the_rib_alone() {
    let (model, back) = rib_cut_back("solidcraft/48", 10.0, false);
    assert_rib_end(&model, back);
}

#[test]
fn a_rib_end_on_a_piece_split_off_its_body_keeps_its_part_of_the_face() {
    let (model, back) = rib_cut_back("solidcraft/48", 10.0, true);
    // The block kept the name the sketch is attached by; the wall is the piece.
    let state = model.state();
    let faces = |body: &crate::ModelBody| crate::naming::names(body).faces.clone();
    let bodies: Vec<_> = state.bodies.iter().map(|body| (body.name.clone(), faces(body))).collect();
    let kept = &bodies.iter().find(|(name, _)| name == "Wall").unwrap().1;
    assert!(bodies.len() == 2 && kept.iter().all(|face| face.as_str().starts_with("F2:")), "{bodies:?}");
    assert_rib_end(&model, back);
}

#[test]
fn a_rib_end_whose_part_of_the_face_cannot_be_told_is_taken_whole_and_says_so() {
    // The rib was drawn 4 mm into the wall: no line of its sketch runs where the two ends met.
    let (model, back) = rib_cut_back("solidcraft/48", 6.0, false);
    let warning = model.result(back).unwrap().warning.clone().unwrap_or_default();
    assert!(warning.contains("one face with its neighbour"), "{warning}");
}
