//! Named selections and annotations on the faces of a part, through Extract to File and Break Link (#42756), and
//! through Change Part Size and Edit Gear (#42641).

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::ModelBody;
use solidcraft_doc::naming::{edge_names, edge_names_at, face_names, vertex_index_at, vertex_names};
use solidcraft_geom::Vec3Geom as _;

use crate::Session;

#[track_caller]
fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A component `name` whose body is the boxes 30 or 10 wide at `corners`, joined.
fn part(s: &mut Session, name: &str, length: f64, corners: &[f64]) -> (u64, u64) {
    let made = run(s, "component.create", json!({"name": name, "grounded": false}));
    let body = format!("{name}Body");
    for (i, x) in corners.iter().enumerate() {
        let operation = if i == 0 { json!({"operation": "new", "body_name": body}) } else { json!({"operation": "join", "targets": [body]}) };
        let mut p = json!({"length": length, "width": 20, "height": 8, "corner": [x, 0, 0]});
        p.as_object_mut().unwrap().extend(operation.as_object().unwrap().clone());
        run(s, "solid.box", p);
    }
    run(s, "component.activate", json!({"component": 0}));
    (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap())
}

fn plane(s: &mut Session, component: u64, name: &str, on: Value) -> u64 {
    run(s, "annotation.plane.add", json!({"component": component, "name": name, "on": on}))["plane"].as_u64().unwrap()
}

/// What each annotation and annotation plane of the design reads, and how many items of the named selection `Kept`
/// are selected and skipped.
fn read(s: &mut Session) -> (Vec<String>, u64, u64) {
    let list = run(s, "annotation.list", json!({}));
    let planes = run(s, "annotation.plane.list", json!({}));
    let rows = list["items"].as_array().unwrap().iter().chain(planes["planes"].as_array().unwrap());
    let status = rows.map(|row| row["status"].as_str().unwrap().to_string()).collect();
    let applied = run(s, "named_selection.apply", json!({"selection": "Kept"}));
    (status, applied["selected"].as_u64().unwrap(), applied["skipped"].as_u64().unwrap())
}

/// The projection `link` names the face, edge or vertex of `b` that is at `at`, and the edges round its face.
#[track_caller]
fn projected_where_it_was(b: &ModelBody, link: &solidcraft_sketch::Link, at: [f64; 3]) {
    let at = Vec3::from(at);
    assert_eq!(link.source.bodies(), [b.name.as_str()], "{link:?}");
    let (faces, edges) = (face_names(b), edge_names(b));
    match (&link.face_name, &link.edge_name, &link.vertex_name) {
        (Some(face), None, None) => {
            let i = solidcraft_doc::appearance::face_index_at(b, at).unwrap();
            assert_eq!(*face, faces[i], "{link:?}");
            // (an edge is named after both its faces)
            let mut round: Vec<&String> = edges.iter().filter(|edge| edge.split('|').any(|of| of == face)).collect();
            let mut kept: Vec<&String> = link.curve_edges.iter().collect();
            round.sort();
            kept.sort();
            assert_eq!((kept, 4), (round, link.curve_edges.len()), "{link:?}");
        }
        (None, Some(edge), None) => assert_eq!(std::slice::from_ref(edge), edge_names_at(b, &[at]), "{link:?}"),
        (None, None, Some(vertex)) => assert_eq!(*vertex, vertex_names(b)[vertex_index_at(b, at).unwrap()], "{link:?}"),
        _ => panic!("{link:?}"),
    }
}

fn all_ok(n: usize) -> (Vec<String>, u64, u64) {
    (vec!["ok".to_string(); n], 2, 0)
}

/// A datum and an annotation plane on the top of a part, a frame on an edge of it, what is projected onto the plane and
/// a named selection stay on the same face and edge when the part's history goes into a file, and when it comes back.
#[test]
fn what_is_kept_on_a_parts_faces_follows_extract_and_break_link() {
    let dir = crate::tests::Folder::new("extract-references");
    for (case, linked_before) in [("extract", false), ("break", true)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 200, 0], "body_name": "Base"}));
        let (lid, placed) = part(&mut s, "Lid", 30.0, &[0.0]);
        run(&mut s, "occurrence.move", json!({"occurrence": placed, "translate": [100, 0, 0]}));
        let file = dir.path(&format!("{case}.sc"));
        let extract = json!({"component": lid, "path": file});
        if linked_before {
            run(&mut s, "component.extract", extract.clone());
        }
        let (top, edge) = ([125, 5, 8], [115, 0, 8]);
        let on_top = plane(&mut s, lid, "Top", json!({"face": top}));
        let front = plane(&mut s, lid, "Front", json!({"view": "front"}));
        run(&mut s, "annotation.datum.add", json!({"plane": front, "controls": {"face": top}, "at": [30, 20], "letters": "A"}));
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": front, "controls": {"edge": {"edge": edge}}, "at": [30, 40], "characteristic": "straightness", "tolerance_mm": 0.05}),
        );
        run(&mut s, "sketch.project", json!({"sketch": on_top, "refs": [{"edge": [15, 0, 8]}, {"face": [25, 5, 8]}, {"vertex": [30, 20, 8]}]}));
        let items = json!([{"type": "face", "body": "LidBody", "point": top}, {"type": "edge", "body": "LidBody", "point": edge}]);
        run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
        // One on a body that is not the part's: it is not touched.
        let root = plane(&mut s, 0, "Root", json!({"view": "front"}));
        run(&mut s, "annotation.datum.add", json!({"plane": root, "controls": {"face": [5, 205, 10]}, "at": [30, 20], "letters": "A"}));
        let base = s.doc.annotations.plane(root).cloned();
        assert_eq!(read(&mut s), all_ok(6), "{case}: before");

        if linked_before {
            let out = run(&mut s, "component.break_link", json!({"component": lid}));
            assert_eq!(out["history"], true, "{out}");
        } else {
            run(&mut s, "component.extract", extract);
        }
        assert_eq!(read(&mut s), all_ok(6), "{case}");
        assert_eq!(s.doc.annotations.plane(root).cloned(), base, "{case}");
        // They are on the top and on its front edge, under the names those have now.
        let state = s.model.state();
        let b = state.body("LidBody").unwrap();
        let top_now = {
            let i = solidcraft_doc::appearance::face_index_at(b, Vec3::new(25.0, 5.0, 8.0)).unwrap();
            face_names(b)[i].clone()
        };
        let datum = s.doc.annotations.plane(front).unwrap().datums[0].controls.clone();
        let solidcraft_doc::annotations::ModelControls::Face { face, .. } = datum else { panic!("{datum:?}") };
        assert_eq!((face.name.as_str(), face.origin_feature), (top_now.as_str(), b.feature), "{case}");
        let links = &s.doc.annotations.plane(on_top).unwrap().sketch.links;
        assert_eq!(links.len(), 3, "{case}");
        projected_where_it_was(b, &links[0], [15.0, 0.0, 8.0]);
        projected_where_it_was(b, &links[1], [25.0, 5.0, 8.0]);
        projected_where_it_was(b, &links[2], [30.0, 20.0, 8.0]);

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(read(&mut s), all_ok(6), "{case}: undone");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(read(&mut s), all_ok(6), "{case}: redone");
        let design = dir.path(&format!("{case}-assembly.sc"));
        run(&mut s, "file.save", json!({"path": design}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": design}));
        assert_eq!(read(&mut reopened), all_ok(6), "{case}: reopened");
    }
}

/// The faces a part's general surface profile leaves out stay left out when the part's history goes into a file, and
/// when it comes back, also one that a later feature cut in two (#36553).
#[test]
fn the_faces_a_general_profile_leaves_out_follow_extract_and_break_link() {
    let dir = crate::tests::Folder::new("extract-references-left-out");
    let mut s = Session::default();
    let (lid, _) = part(&mut s, "Lid", 30.0, &[0.0]);
    let surface = json!({"tolerance_mm": 0.3, "except": [[30, 5, 4], [15, 0, 4]]});
    run(&mut s, "annotation.general.set", json!({"component": lid, "surface": surface}));
    run(&mut s, "component.activate", json!({"component": lid}));
    let slot = json!({"length": 4, "width": 3, "height": 10, "corner": [13, -1, -1], "operation": "cut", "targets": ["LidBody"]});
    run(&mut s, "solid.box", slot);
    run(&mut s, "component.activate", json!({"component": 0}));
    let left_out = |s: &mut Session| {
        let from = |s: &mut Session, at: [i32; 3]| {
            let said = run(s, "annotation.query", json!({"on": {"face": at}, "include_general": true}));
            said["general"][0]["from"].as_str().unwrap_or_default().to_string()
        };
        let sides = [[30, 5, 4], [5, 0, 4], [25, 0, 4], [15, 20, 4]].map(|at| from(s, at));
        (sides, run(s, "annotation.general.inspect", json!({"component": lid}))["attention"].clone())
    };
    let kept = (["left_out", "left_out", "left_out", "general"].map(str::to_string), Value::Null);
    assert_eq!(left_out(&mut s), kept, "before");
    run(&mut s, "component.extract", json!({"component": lid, "path": dir.path("lid.sc")}));
    assert_eq!(left_out(&mut s), kept, "extracted");
    let out = run(&mut s, "component.break_link", json!({"component": lid}));
    assert_eq!(out["history"], true, "{out}");
    assert_eq!(left_out(&mut s), kept, "its history back");
}

/// On the second placement of a part, a named selection and a datum follow as on the first.
#[test]
fn what_is_kept_on_a_second_placement_follows_too() {
    let dir = crate::tests::Folder::new("extract-references-twice");
    let mut s = Session::default();
    let (lid, _) = part(&mut s, "Lid", 30.0, &[0.0]);
    let second = run(&mut s, "occurrence.copy", json!({"component": lid, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    let front = plane(&mut s, 0, "Front", json!({"view": "front"}));
    let face = json!({"point": [25, 55, 8], "path": [second]});
    run(&mut s, "annotation.datum.add", json!({"plane": front, "controls": {"face": face}, "at": [30, 20], "letters": "A"}));
    let copy = {
        let world = s.world_state().unwrap();
        world.bodies.iter().find(|b| b.name != "LidBody").unwrap().name.clone()
    };
    let items = json!([{"type": "face", "body": copy, "point": [25, 55, 8]}, {"type": "body", "name": copy}]);
    run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
    assert_eq!(read(&mut s), all_ok(2));
    run(&mut s, "component.extract", json!({"component": lid, "path": dir.path("lid.sc")}));
    assert_eq!(read(&mut s), all_ok(2), "extracted");
    let out = run(&mut s, "component.break_link", json!({"component": lid}));
    assert_eq!(out["history"], true, "{out}");
    assert_eq!(read(&mut s), all_ok(2), "link broken");
}

/// A linked design that places a part twice brings one body back, placed twice (#39552). A datum, a frame, a named
/// selection and a kept measurement on the second one stay where they were: on that body, by the way down to that placement. What is
/// projected from the first stays; what is projected from the second reads lost, and is said to.
#[test]
fn what_is_kept_on_a_part_the_linked_design_places_twice_follows_to_that_placement() {
    let dir = crate::tests::Folder::new("break-references-inner-twice");
    let file = dir.path("rig.sc");
    let mut rig = Session::default();
    let (lid, _) = part(&mut rig, "Lid", 30.0, &[0.0]);
    run(&mut rig, "occurrence.copy", json!({"component": lid, "translate": [0, 50, 0]}));
    run(&mut rig, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let linked = run(&mut s, "component.insert_design", json!({"path": file, "name": "Rig"}));
    let (comp, occ) = (linked["component"].as_u64().unwrap(), s.doc.occurrences[0].id);
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [100, 0, 0], "capture": true}));
    let body_at = |s: &Session, y: f64| {
        let world = s.world_state().unwrap();
        let at = |b: &&ModelBody| (b.body.exact_bounds().unwrap().min.y - y).abs() < 1e-6;
        world.bodies.iter().find(at).unwrap().name.clone()
    };
    let front = plane(&mut s, 0, "Front", json!({"view": "front"}));
    let on_top = plane(&mut s, comp, "Top", json!({"view": "top"}));
    for (y, letters) in [(5, "A"), (55, "B")] {
        let face = json!({"point": [125, y, 8], "path": [occ]});
        run(&mut s, "annotation.datum.add", json!({"plane": front, "controls": {"face": face}, "at": [30, 20 + y], "letters": letters}));
        let edge = json!({"point": [115, y - 5, 8], "path": [occ]});
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": front, "controls": {"edge": {"edge": edge}}, "at": [30, 40 + y], "characteristic": "straightness", "tolerance_mm": 0.05}),
        );
    }
    run(&mut s, "sketch.project", json!({"sketch": on_top, "refs": [{"edge": [15, 0, 8]}, {"edge": [15, 50, 8]}]}));
    let copy = body_at(&s, 50.0);
    let items = json!([{"type": "face", "body": copy, "point": [125, 55, 8]}, {"type": "body", "name": copy}]);
    run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
    // Kept measurements: from the front of the first to the front of the second, and the second's volume (30 x 20 x 8).
    let front_of = |s: &Session, y: f64| json!({"type": "face", "body": body_at(s, y), "at": [125.0, y, 4.0]});
    let across = json!([front_of(&s, 0.0), front_of(&s, 50.0)]);
    run(&mut s, "measurement.add", json!({"value": "distance", "items": across}));
    run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": copy}]}));
    let measured = |s: &mut Session| {
        let list = run(s, "measurement.list", json!({}));
        let near = |i: usize, unit: &str, want: f64| list["measurements"][i][unit].as_f64().is_some_and(|n| (n - want).abs() < 1e-6);
        assert!(near(0, "mm", 50.0) && near(1, "mm3", 4800.0), "{list}");
    };
    measured(&mut s);
    assert_eq!(read(&mut s), all_ok(6), "linked");

    let out = run(&mut s, "component.break_link", json!({"component": comp}));
    assert_eq!(out["history"], true, "{out}");
    measured(&mut s);
    assert_eq!(s.model.state().bodies.len(), 1, "one body, placed twice");
    let warnings = out["warnings"].as_array().unwrap();
    assert!(warnings.len() == 1 && warnings[0].as_str().unwrap().contains("1 projection on annotation planes"), "{out}");
    assert_eq!(read(&mut s), all_ok(6), "link broken");
    // Each is on its own placement, found by the way down to it.
    let planes = s.doc.annotations.plane(front).unwrap();
    let paths: Vec<Vec<u64>> = planes.datums.iter().map(|d| d.controls.reference().unwrap().path().to_vec()).collect();
    assert!(paths[0].len() == 2 && paths[1].len() == 2 && paths[0] != paths[1], "{paths:?}");
    let picked = s.doc.named_selections[0].items[1]["name"].as_str().unwrap();
    assert_eq!(picked, body_at(&s, 50.0));
    let links = &s.doc.annotations.plane(on_top).unwrap().sketch.links;
    projected_where_it_was(&s.model.state().bodies[0], &links[0], [15.0, 0.0, 8.0]);
    assert!(s.model.state().body(links[1].source.bodies()[0]).is_none(), "{:?}", links[1]);
}

/// Behind a link each piece of a body is a body of its own: what was kept on the second piece is on that body, also
/// what is projected from it and what was selected on a second placement.
#[test]
fn what_is_kept_on_a_piece_of_a_body_goes_to_the_body_of_that_piece() {
    let dir = crate::tests::Folder::new("extract-references-pieces");
    let mut s = Session::default();
    // 0.5 mm apart: the nearest face to a point of the one is easily the other's.
    let (pair, _) = part(&mut s, "Pair", 10.0, &[0.0, 10.5]);
    run(&mut s, "occurrence.copy", json!({"component": pair, "translate": [0, 50, 0]}));
    let front = plane(&mut s, pair, "Front", json!({"view": "front"}));
    let flat = plane(&mut s, pair, "Flat", json!({"plane": "XY"}));
    let on = |s: &mut Session, letters: &str, x: i32| {
        run(s, "annotation.datum.add", json!({"plane": front, "controls": {"face": [x, 5, 8]}, "at": [30, 20], "letters": letters}));
    };
    on(&mut s, "A", 5);
    on(&mut s, "B", 11);
    let refs = json!([{"edge": [15.5, 0, 8]}, {"face": [11, 5, 8]}, {"vertex": [10.5, 20, 8]}]);
    run(&mut s, "sketch.project", json!({"sketch": flat, "refs": refs}));
    let copy = {
        let world = s.world_state().unwrap();
        world.bodies.iter().find(|b| b.name != "PairBody").unwrap().name.clone()
    };
    let items = json!([{"type": "face", "body": "PairBody", "point": [11, 5, 8]}, {"type": "face", "body": copy, "point": [11, 55, 8]}]);
    run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
    assert_eq!(read(&mut s), all_ok(4));
    let out = run(&mut s, "component.extract", json!({"component": pair, "path": dir.path("pair.sc")}));
    assert_eq!(read(&mut s), all_ok(4), "{out}");
    let datums = &s.doc.annotations.plane(front).unwrap().datums;
    let bodies: Vec<String> = datums.iter().map(|d| d.controls.reference().unwrap().body().to_string()).collect();
    assert_ne!(bodies[0], bodies[1], "{out}");
    let state = s.model.state();
    for (body, x) in bodies.iter().zip([0.0, 10.5]) {
        assert!((state.body(body).unwrap().body.exact_bounds().unwrap().min.x - x).abs() < 1e-6, "{body}");
    }
    let second = state.body(&bodies[1]).unwrap();
    let links = &s.doc.annotations.plane(flat).unwrap().sketch.links;
    assert_eq!(links.len(), 3);
    for (link, at) in links.iter().zip([[15.5, 0.0, 8.0], [11.0, 5.0, 8.0], [10.5, 20.0, 8.0]]) {
        projected_where_it_was(second, link, at);
    }
    // Each selected face is on the second piece, in its own placement.
    let world = s.world_state().unwrap();
    for (item, y) in s.doc.named_selections[0].items.iter().zip([0.0, 50.0]) {
        let min = world.body(item["body"].as_str().unwrap()).unwrap().body.exact_bounds().unwrap().min;
        assert!((min.x - 10.5).abs() < 1e-6 && (min.y - y).abs() < 1e-6, "{item}: {min:?}");
    }
}

/// In a design from before moves between components were features, a body can have an offset of its own. One that moves
/// nothing keeps what is on the body, like any other; one that moves it is refused, and nothing is lost.
#[test]
fn what_is_kept_on_a_body_with_an_offset_follows_or_the_extract_is_refused() {
    let dir = crate::tests::Folder::new("extract-references-offset");
    for (x, extracted) in [(0.0, true), (7.0, false)] {
        let mut s = Session::default();
        let (lid, _) = part(&mut s, "Lid", 30.0, &[0.0]);
        s.doc_mut().body_offsets.insert("LidBody".into(), solidcraft_doc::rigid(Vec3::new(x, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        s.refresh();
        let front = plane(&mut s, lid, "Front", json!({"view": "front"}));
        let top = [x + 25.0, 5.0, 8.0];
        run(&mut s, "annotation.datum.add", json!({"plane": front, "controls": {"face": top}, "at": [30, 20], "letters": "A"}));
        let items = json!([{"type": "face", "body": "LidBody", "point": top}, {"type": "body", "name": "LidBody"}]);
        run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
        assert_eq!(read(&mut s), all_ok(2), "{x}");
        let out = s.execute("component.extract", &json!({"component": lid, "path": dir.path(&format!("lid-{x}.sc"))}));
        assert_eq!(out.is_ok(), extracted, "{x}: {out:?}");
        assert_eq!(read(&mut s), all_ok(2), "{x}");
    }
}

/// The names of the coloured faces of `body` in the design, each of which the body has.
fn coloured(s: &Session, body: &str) -> Vec<String> {
    let state = s.model.state();
    let names = face_names(state.body(body).unwrap());
    let looks = s.doc.appearances.faces.iter().filter(|look| look.body == body).filter_map(|look| look.name.clone());
    looks.filter(|name| names.iter().filter(|n| *n == name).count() == 1).collect()
}

/// A socket head cap screw keeps what is on the top of its head and on the edge of its socket through another length,
/// thread and size: a colour, a named selection, an annotation plane, a datum and a frame. Its features get other
/// ids, which turn the order of the two faces the edge is named by.
#[test]
fn what_is_kept_on_a_standard_parts_faces_follows_change_part_size() {
    for change in [json!({"length": 25}), json!({"thread": "modeled"}), json!({"size": "M8"})] {
        let mut s = Session::default();
        let screw = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let comp = screw["component"].as_u64().unwrap();
        let (top, edge) = ([0.0, 3.22, 6.0], [0.0, -2.5, 6.0]);
        plane(&mut s, comp, "Top", json!({"face": top}));
        let front = plane(&mut s, comp, "Front", json!({"view": "front"}));
        run(&mut s, "annotation.datum.add", json!({"plane": front, "controls": {"face": top}, "at": [30, 20], "letters": "A"}));
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": front, "controls": {"edge": {"edge": edge}}, "at": [30, 40], "characteristic": "straightness", "tolerance_mm": 0.05}),
        );
        let items = json!([{"type": "face", "body": "Body1", "point": top}, {"type": "edge", "body": "Body1", "point": edge}]);
        run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
        run(&mut s, "appearance.assign", json!({"body": "Body1", "faces": [top], "color": "#445566"}));
        assert_eq!(read(&mut s), all_ok(4), "{change}: before");
        let before = coloured(&s, "Body1");
        assert_eq!(before.len(), 1);

        let mut p = change.clone();
        p["component"] = json!(comp);
        run(&mut s, "parts.resize", p);
        assert_eq!(read(&mut s), all_ok(4), "{change}");
        // The colour is on the top of the head, and nowhere else.
        let height = if change["size"] == "M8" { 8.0 } else { 6.0 };
        let now = {
            let state = s.model.state();
            let b = state.body("Body1").unwrap();
            let i = solidcraft_doc::appearance::face_index_at(b, Vec3::new(0.0, height * 0.6, height)).unwrap();
            face_names(b)[i].clone()
        };
        assert_eq!(coloured(&s, "Body1"), std::slice::from_ref(&now), "{change}");
        assert_ne!(before, [now], "{change}: the features were built again");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((read(&mut s), coloured(&s, "Body1")), (all_ok(4), before), "{change}: undone");
    }
}

/// A dog point set screw too short for its dog has another outline, in which the name of the shank's face is another
/// face's. A named selection and a datum of the shank are then lost, as a joint on it is, and not on the wrong face.
#[test]
fn what_was_kept_on_an_outline_drawn_otherwise_is_lost_not_moved() {
    let mut s = Session::default();
    let screw = run(&mut s, "parts.insert", json!({"family": "set_screw_dog", "size": "M6", "length": 16}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let comp = screw["component"].as_u64().unwrap();
    let shank = [3, 0, -8];
    let front = plane(&mut s, comp, "Front", json!({"view": "front"}));
    run(&mut s, "annotation.datum.add", json!({"plane": front, "controls": {"face": shank}, "at": [30, 20], "letters": "A"}));
    run(&mut s, "named_selection.save", json!({"name": "Kept", "items": [{"type": "face", "body": "Body1", "point": shank}]}));
    assert_eq!(read(&mut s), (vec!["ok".to_string(); 2], 1, 0));
    run(&mut s, "parts.resize", json!({"component": comp, "length": 1}));
    assert_eq!(read(&mut s), (vec!["lost".to_string(), "ok".to_string()], 0, 1));
}

/// Edit Gear builds the teeth again: a datum on the gear's end face stays, and so do its colour and a named selection
/// of it, on either placement.
#[test]
fn what_is_kept_on_a_gears_faces_follows_edit_gear() {
    let mut s = Session::default();
    let gear = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 20}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let comp = gear["component"].as_u64().unwrap();
    let end = [0, 0, 20];
    let front = plane(&mut s, comp, "Front", json!({"view": "front"}));
    run(&mut s, "annotation.datum.add", json!({"plane": front, "controls": {"face": end}, "at": [30, 20], "letters": "A"}));
    run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [100, 0, 0]}));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let items = json!([{"type": "face", "body": names[0], "point": end}, {"type": "face", "body": names[1], "point": [100, 0, 20]}]);
    run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
    run(&mut s, "appearance.assign", json!({"body": names[0], "faces": [end], "color": "#445566"}));
    let before = coloured(&s, &names[0]);
    assert_eq!((read(&mut s), before.len()), (all_ok(2), 1));
    run(&mut s, "gear.edit", json!({"component": comp, "face_width": 12}));
    assert_eq!(read(&mut s), all_ok(2));
    // The colour is on the end face, 12 mm up now, and nowhere else.
    let now = {
        let state = s.model.state();
        let b = state.body(&names[0]).unwrap();
        let i = solidcraft_doc::appearance::face_index_at(b, Vec3::new(0.0, 0.0, 12.0)).unwrap();
        face_names(b)[i].clone()
    };
    assert_eq!(coloured(&s, &names[0]), std::slice::from_ref(&now));
    assert_ne!(before, [now], "the teeth were built again");
    // Each on its own placement of the gear.
    let world = s.world_state().unwrap();
    for (item, x) in s.doc.named_selections[0].items.iter().zip([0.0, 100.0]) {
        let bounds = world.body(item["body"].as_str().unwrap()).unwrap().body.exact_bounds().unwrap();
        assert!(((bounds.min.x + bounds.max.x) / 2.0 - x).abs() < 1e-3, "{item}: {bounds:?}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((read(&mut s), coloured(&s, &names[0])), (all_ok(2), before), "undone");
}

/// The middle of each edge of `body`, by the name the edge has.
fn middles(s: &mut Session, body: &str) -> std::collections::BTreeMap<String, Value> {
    let edges = run(s, "model.edges", json!({"body": body}));
    edges["edges"].as_array().unwrap().iter().map(|e| (e["name"].as_str().unwrap().to_string(), e["mid"].clone())).collect()
}

/// Each of the twelve edges of a box with a corner at the origin keeps its frame. Three of them end in that
/// corner.
#[test]
fn a_frame_on_any_edge_stays_on_that_edge() {
    let dir = crate::tests::Folder::new("extract-references-edges");
    let mut s = Session::default();
    let (lid, _) = part(&mut s, "Lid", 30.0, &[0.0]);
    let front = plane(&mut s, lid, "Front", json!({"view": "front"}));
    let picked: Vec<Value> = middles(&mut s, "LidBody").into_values().collect();
    assert_eq!(picked.len(), 12);
    for mid in &picked {
        let controls = json!({"edge": {"edge": mid}});
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": front, "controls": controls, "at": [30, 40], "characteristic": "straightness", "tolerance_mm": 0.05}),
        );
    }
    let check = |s: &mut Session, when: &str| {
        let now = middles(s, "LidBody");
        let list = run(s, "annotation.list", json!({}));
        assert_eq!(list["items"].as_array().unwrap().len(), picked.len(), "{when}");
        for (item, mid) in list["items"].as_array().unwrap().iter().zip(&picked) {
            assert_eq!(item["status"], "ok", "{when}");
            assert_eq!(now.get(item["references"][0]["name"].as_str().unwrap()), Some(mid), "{when}: {item}");
        }
    };
    check(&mut s, "drawn");
    run(&mut s, "component.extract", json!({"component": lid, "path": dir.path("lid.sc")}));
    check(&mut s, "extracted");
    run(&mut s, "component.break_link", json!({"component": lid}));
    check(&mut s, "link broken");
}

/// An edge kept by a point at its end, where two others end too, stays that edge: selected, or projected onto an
/// annotation plane.
#[test]
fn an_edge_kept_by_its_end_stays_that_edge() {
    let dir = crate::tests::Folder::new("extract-references-ends");
    let mut s = Session::default();
    let (lid, _) = part(&mut s, "Lid", 30.0, &[0.0]);
    let flat = plane(&mut s, lid, "Flat", json!({"plane": "XY"}));
    let edges = run(&mut s, "model.edges", json!({"body": "LidBody"}))["edges"].as_array().unwrap().clone();
    // (one each: two edges picked at the same end would be kept as one item)
    for (i, e) in edges.iter().enumerate() {
        let item = json!({"type": "edge", "body": "LidBody", "index": e["index"], "point": e["start"]});
        run(&mut s, "named_selection.save", json!({"name": format!("Edge {i}"), "items": [item]}));
    }
    run(&mut s, "sketch.project", json!({"sketch": flat, "refs": [{"edge": [15, 0, 8]}, {"edge": [0, 10, 0]}]}));
    // The projections' points at the ends of their edges, as an edit of the part can leave them.
    let links = &mut s.doc_mut().annotations.plane_mut(flat).unwrap().sketch.links;
    assert_eq!(links.len(), 2);
    for (link, end) in links.iter_mut().zip([[0.0, 0.0, 8.0], [0.0, 0.0, 0.0]]) {
        let solidcraft_sketch::LinkSource::Edge { at, .. } = &mut link.source else { panic!("not an edge") };
        *at = Vec3::from(end);
    }
    let at = |v: &Value| Vec3::from(serde_json::from_value::<[f64; 3]>(v.clone()).unwrap());
    let picked: Vec<Vec3> = edges.iter().map(|e| at(&e["mid"])).collect();
    let check = |s: &mut Session, when: &str| {
        let now = middles(s, "LidBody");
        let on = |name: &str, mid: Vec3| now.get(name).is_some_and(|found| at(found).dist(mid) < 1e-6);
        assert_eq!(s.doc.named_selections.len(), 12, "{when}");
        for (selection, mid) in s.doc.named_selections.iter().zip(&picked) {
            let name = selection.items[0]["name"].as_str().unwrap();
            assert!(on(name, *mid), "{when}: {} is on {:?}, not {mid:?}", selection.name, now.get(name));
        }
        let links = &s.doc.annotations.plane(flat).unwrap().sketch.links;
        for (link, mid) in links.iter().zip([[15.0, 0.0, 8.0], [0.0, 10.0, 0.0]]) {
            assert!(on(link.edge_name.as_ref().unwrap(), Vec3::from(mid)), "{when}: {link:?}");
        }
    };
    check(&mut s, "drawn");
    run(&mut s, "component.extract", json!({"component": lid, "path": dir.path("lid.sc")}));
    check(&mut s, "extracted");
    run(&mut s, "component.break_link", json!({"component": lid}));
    check(&mut s, "link broken");
}
