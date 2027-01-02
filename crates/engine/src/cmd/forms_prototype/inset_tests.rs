//! Inset Faces: the selected faces shrink inwards and a border of faces fills the gap.
use crate::Session;
use serde_json::{Value, json};
use solidcraft_geom::PlaneGeom;

const COMMAND: &str = "form.prototype.topology";

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
/// A flat sheet of 4 by 4 faces of 10 mm about the origin, as the active Form.
fn sheet() -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
    s
}
/// The face whose middle lies here.
fn face(s: &Session, middle: [f64; 3]) -> usize {
    let cage = &form(s).cage;
    let near = |face: &Vec<usize>| {
        let sum = |axis: fn(&solidcraft_kernel::api::Vec3) -> f64| face.iter().map(|&id| axis(&cage.points[id])).sum::<f64>() / face.len() as f64;
        [sum(|p| p.x), sum(|p| p.y), sum(|p| p.z)].iter().zip(middle).all(|(a, b)| (a - b).abs() < 1e-9)
    };
    cage.faces.iter().position(near).unwrap()
}
fn counts(s: &Session) -> [usize; 2] {
    let cage = &form(s).cage;
    assert!(cage.faces.iter().all(|face| face.len() == 4));
    [cage.points.len(), cage.faces.len()]
}
/// A sheet of 2 by 2 faces with Match on the top of a box, as the active Form. It extrudes on a path of its own.
fn matched() -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
    let body = s.model.state().body("Support").unwrap().body.clone();
    let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
    s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
    let rim = form(&s).cage.boundary_loops().unwrap().remove(0);
    s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":[rim[0], rim[1]],"order":0,"tolerance":0.01})).unwrap();
    s
}
/// A refusal: its message, with the Form and its history as they were.
fn refused(s: &mut Session, params: Value) -> String {
    let before = (form(s).definition(), form(s).inspect());
    let message = s.execute(COMMAND, &params).unwrap_err().to_string();
    assert_eq!((form(s).definition(), form(s).inspect()), before, "{params}");
    message
}

#[test]
fn faces_get_one_border_or_one_each_in_one_undo_step() {
    let mut s = sheet();
    let faces = [face(&s, [-5.0, 5.0, 0.0]), face(&s, [5.0, 5.0, 0.0])];
    let source = form(&s).definition();
    s.execute(COMMAND, &json!({"tool":"inset_faces","faces":faces,"distance":2})).unwrap();
    assert_eq!((counts(&s), form(&s).inspect()["undo"].clone()), ([31, 22], json!(1)));
    // The selected faces are still those two, now with 2 mm less on three sides.
    assert_eq!(faces, [face(&s, [-4.0, 5.0, 0.0]), face(&s, [4.0, 5.0, 0.0])]);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
    s.execute(COMMAND, &json!({"tool":"inset_faces","faces":faces,"fraction":0.25,"each":true})).unwrap();
    assert_eq!(counts(&s), [33, 24]);
    assert_eq!(faces, [face(&s, [-5.0, 5.0, 0.0]), face(&s, [5.0, 5.0, 0.0])]);
}

#[test]
fn symmetry_insets_the_mirror_image_and_every_sector() {
    let mut s = sheet();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    // One face beside the plane: with its image it is one area across it.
    let one = face(&s, [5.0, 5.0, 0.0]);
    s.execute(COMMAND, &json!({"tool":"inset_faces","faces":[one],"distance":2})).unwrap();
    assert_eq!(counts(&s), [31, 22]);
    assert!(form(&s).symmetry.is_some());
    // One apart from the plane has an image apart from it.
    let one = face(&s, [15.0, -5.0, 0.0]);
    s.execute(COMMAND, &json!({"tool":"inset_faces","faces":[one],"distance":2})).unwrap();
    assert_eq!(counts(&s), [39, 30]);
    assert!(form(&s).symmetry.is_some());
    // Four sectors about the Z axis of a box: a face on each side.
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,1],"levels":1})).unwrap();
    s.execute("form.prototype.make_circular", &json!({"line":{"origin":[0,0,0],"dir":[0,0,1]},"sectors":4})).unwrap();
    let [points, faces] = counts(&s);
    let side = face(&s, [20.0, 10.0, 0.0]);
    s.execute(COMMAND, &json!({"tool":"inset_faces","faces":[side],"distance":3})).unwrap();
    assert_eq!(counts(&s), [points + 16, faces + 16]);
    assert!(form(&s).symmetry.is_some());
}

#[test]
fn frozen_points_stay_where_they_are_and_stay_frozen() {
    let mut s = sheet();
    s.execute("form.prototype.freeze", &json!({"vertices":[0, 12]})).unwrap();
    let frozen = form(&s).definition().frozen;
    let middle = face(&s, [5.0, 5.0, 0.0]);
    s.execute(COMMAND, &json!({"tool":"inset_faces","faces":[middle],"fraction":0.3})).unwrap();
    assert_eq!((counts(&s), form(&s).definition().frozen), ([29, 20], frozen));
}

#[test]
fn a_box_with_an_inset_end_finishes_as_a_solid_that_is_fuller_there() {
    let volume = |inset: bool| {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[1,1,1],"levels":1})).unwrap();
        if inset {
            let top = face(&s, [0.0, 0.0, 20.0]);
            s.execute(COMMAND, &json!({"tool":"inset_faces","faces":[top],"distance":5})).unwrap();
            assert_eq!(counts(&s), [12, 10]);
        }
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        let state = s.model.state();
        let [body] = state.bodies.as_slice() else { panic!("one body") };
        crate::kernel::measure(&body.body).unwrap().volume
    };
    let (soft, tight) = (volume(false), volume(true));
    // The surface comes nearer to the cage, a cube of 64000 mm³, and stays inside it.
    assert!(soft < tight && tight < 64_000.0, "{soft} {tight}");
}

#[test]
fn requests_that_are_no_inset_are_refused_and_change_nothing() {
    let mut s = sheet();
    let two = [face(&s, [-5.0, 5.0, 0.0]), face(&s, [5.0, 5.0, 0.0])];
    let wide = refused(&mut s, json!({"tool":"inset_faces","faces":two,"distance":6}));
    assert!(wide.ends_with("the inset is too wide: its width must be below 5 mm here"), "{wide}");
    for faces in [json!([]), json!([999])] {
        assert!(refused(&mut s, json!({"tool":"inset_faces","faces":faces,"distance":2})).contains("select distinct existing faces"));
    }
    for request in [
        json!({"faces":two}),
        json!({"faces":two,"distance":0}),
        json!({"faces":two,"distance":-1}),
        json!({"faces":two,"fraction":0}),
        json!({"faces":two,"fraction":1e308}),
        json!({"faces":two,"fraction":0.2,"distance":2}),
        json!({"faces":two,"distance":2,"edges":[[0, 1]]}),
        json!({"faces":two,"distance":2,"vertices":[0]}),
    ] {
        let mut asked = json!({"tool":"inset_faces"});
        asked.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
        refused(&mut s, asked);
    }
    for other in [json!({"tool":"thicken","distance":1,"fraction":0.5}), json!({"tool":"thicken","distance":1,"each":true})] {
        assert!(refused(&mut s, other).contains("only the inset_faces tool takes them"));
    }
    let mut matched = matched();
    for option in [json!({"fraction":0.5}), json!({"each":true})] {
        let mut extrude = json!({"tool":"extrude_faces","faces":[0],"displacement":[0,0,1]});
        extrude.as_object_mut().unwrap().extend(option.as_object().unwrap().clone());
        assert!(refused(&mut matched, extrude).contains("only the inset_faces tool takes them"));
    }
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    assert!(refused(&mut s, json!({"tool":"inset_faces","faces":two,"distance":2})).contains("requires a base cage"));
}
