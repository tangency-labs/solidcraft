//! Named selections and annotations on the faces of a part, through Extract to File and Break Link (#42756), and
//! through Change Part Size and Edit Gear (#42641).

use serde_json::{Value, json};
use solidcraft_doc::naming::{edge_names, face_names, vertex_names};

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
            let i = solidcraft_doc::appearance::face_index_at(b, cad_values::Vec3::new(25.0, 5.0, 8.0)).unwrap();
            face_names(b)[i].clone()
        };
        let datum = s.doc.annotations.plane(front).unwrap().datums[0].controls.clone();
        let solidcraft_doc::annotations::ModelControls::Face { face, .. } = datum else { panic!("{datum:?}") };
        assert_eq!((face.name.as_str(), face.origin_feature), (top_now.as_str(), b.feature), "{case}");
        let links = &s.doc.annotations.plane(on_top).unwrap().sketch.links;
        assert_eq!(links.len(), 3, "{case}");
        let (faces, edges, vertices) = (face_names(b), edge_names(b), vertex_names(b));
        for link in links {
            assert!(link.face_name.iter().all(|n| *n == top_now) && link.edge_name.iter().all(|n| edges.contains(n)), "{case}: {link:?}");
            assert!(link.vertex_name.iter().all(|n| vertices.contains(n)) && link.curve_edges.iter().all(|n| edges.contains(n)), "{case}: {link:?}");
        }
        assert!(faces.contains(&top_now));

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

/// Behind a link each piece of a body is a body of its own: what was kept on the second piece is on that body.
#[test]
fn what_is_kept_on_a_piece_of_a_body_goes_to_the_body_of_that_piece() {
    let dir = crate::tests::Folder::new("extract-references-pieces");
    let mut s = Session::default();
    // 0.5 mm apart: the nearest face to a point of the one is easily the other's.
    let (pair, _) = part(&mut s, "Pair", 10.0, &[0.0, 10.5]);
    let front = plane(&mut s, pair, "Front", json!({"view": "front"}));
    let on = |s: &mut Session, letters: &str, x: i32| {
        run(s, "annotation.datum.add", json!({"plane": front, "controls": {"face": [x, 5, 8]}, "at": [30, 20], "letters": letters}));
    };
    on(&mut s, "A", 5);
    on(&mut s, "B", 11);
    let items = json!([{"type": "face", "body": "PairBody", "point": [5, 5, 8]}, {"type": "face", "body": "PairBody", "point": [11, 5, 8]}]);
    run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
    assert_eq!(read(&mut s), all_ok(3));
    let out = run(&mut s, "component.extract", json!({"component": pair, "path": dir.path("pair.sc")}));
    assert_eq!(read(&mut s), all_ok(3), "{out}");
    let bodies: Vec<String> =
        s.doc.annotations.plane(front).unwrap().datums.iter().map(|d| d.controls.reference().unwrap().body().to_string()).collect();
    assert_ne!(bodies[0], bodies[1], "{out}");
    let state = s.model.state();
    for (body, x) in bodies.iter().zip([0.0, 10.5]) {
        assert!((state.body(body).unwrap().body.exact_bounds().unwrap().min.x - x).abs() < 1e-6, "{body}");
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
            let i = solidcraft_doc::appearance::face_index_at(b, cad_values::Vec3::new(0.0, height * 0.6, height)).unwrap();
            face_names(b)[i].clone()
        };
        assert_eq!(coloured(&s, "Body1"), [now.clone()], "{change}");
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

/// Edit Gear builds the teeth again: a named selection of the gear and of its end face, and a datum there, stay.
#[test]
fn what_is_kept_on_a_gears_faces_follows_edit_gear() {
    let mut s = Session::default();
    let gear = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 20}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let comp = gear["component"].as_u64().unwrap();
    let end = [0, 0, 20];
    let front = plane(&mut s, comp, "Front", json!({"view": "front"}));
    run(&mut s, "annotation.datum.add", json!({"plane": front, "controls": {"face": end}, "at": [30, 20], "letters": "A"}));
    let body = s.model.state().bodies[0].name.clone();
    let items = json!([{"type": "face", "body": body, "point": end}, {"type": "body", "name": body}]);
    run(&mut s, "named_selection.save", json!({"name": "Kept", "items": items}));
    assert_eq!(read(&mut s), all_ok(2));
    run(&mut s, "gear.edit", json!({"component": comp, "face_width": 12}));
    assert_eq!(read(&mut s), all_ok(2));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(read(&mut s), all_ok(2), "undone");
}
