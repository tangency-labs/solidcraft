//! Bridge between picked rim edges: only those are joined, not the openings they lie on.
use crate::Session;
use serde_json::{Value, json};
use solidcraft_geom::PlaneGeom;

const COMMAND: &str = "form.prototype.topology";

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
/// A flat sheet of 3 by 2 faces of 10 mm about the origin, without its upper middle one, as the
/// active Form, and the two sides of that notch.
fn notched() -> (Session, [[usize; 2]; 2]) {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[30,20,1],"segments":[3,2,1],"levels":1})).unwrap();
    let cage = &form(&s).cage;
    let notch = (0..cage.faces.len()).find(|&id| cage.faces[id].iter().all(|&v| cage.points[v].x.abs() < 6.0 && cage.points[v].y > -1.0)).unwrap();
    s.execute(COMMAND, &json!({"tool":"delete_faces","faces":[notch]})).unwrap();
    let sides = [-5.0, 5.0].map(|x| [id(&s, [x, 0.0]), id(&s, [x, 10.0])]);
    (s, sides)
}
fn id(s: &Session, [x, y]: [f64; 2]) -> usize {
    form(s).control_positions().iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap()
}
fn counts(s: &Session) -> [usize; 3] {
    let cage = &form(s).cage;
    [cage.points.len(), cage.faces.len(), cage.boundary_loops().unwrap().len()]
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
fn refused(s: &mut Session, params: Value) -> String {
    let before = (form(s).definition(), form(s).inspect());
    let message = s.execute(COMMAND, &params).unwrap_err().to_string();
    assert_eq!((form(s).definition(), form(s).inspect()), before, "{params}");
    message
}

#[test]
fn picked_edges_of_one_opening_are_bridged_in_one_undo_step() {
    let (mut s, sides) = notched();
    assert_eq!(counts(&s), [12, 5, 1]);
    // Without `picked` a Bridge joins openings, and the sheet has only one.
    assert!(refused(&mut s, json!({"tool":"bridge","edges":sides})).contains("two distinct boundary loops"));
    let (source, history) = (form(&s).definition(), form(&s).inspect()["undo"].as_u64().unwrap());
    s.execute(COMMAND, &json!({"tool":"bridge","picked":true,"edges":sides})).unwrap();
    assert_eq!(counts(&s), [12, 6, 1]);
    assert_eq!(form(&s).inspect()["undo"], history + 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
    // Two rows of faces: the new points lie half way across, and every other point keeps its number.
    s.execute(COMMAND, &json!({"tool":"bridge","picked":true,"edges":sides,"segments":2,"blend":0})).unwrap();
    assert_eq!(form(&s).cage.points[..12], source.cage.points[..]);
    // They are not the points at the bottom of the notch, so a slit stays open there.
    assert_eq!(counts(&s), [14, 7, 2]);
    id(&s, [0.0, 10.0]);
}

#[test]
fn two_edges_of_two_openings_join_only_there_and_whole_openings_as_before() {
    // A box of three rows of faces without the middle one: two cups with openings of four edges.
    let cups = || {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,60],"segments":[1,1,3],"levels":0})).unwrap();
        let cage = &form(&s).cage;
        let middle: Vec<_> = (0..cage.faces.len()).filter(|&id| cage.faces[id].iter().all(|&v| cage.points[v].z.abs() < 11.0)).collect();
        s.execute(COMMAND, &json!({"tool":"delete_faces","faces":middle})).unwrap();
        // The edge at y = -20 of each opening.
        let cage = &form(&s).cage;
        let at = |x: f64, z: f64| cage.points.iter().position(|p| p.x == x && p.y == -20.0 && (p.z - z).abs() < 1e-9).unwrap();
        let edges = [-10.0, 10.0].map(|z| [at(-20.0, z), at(20.0, z)]);
        (s, edges)
    };
    let (mut s, edges) = cups();
    s.execute(COMMAND, &json!({"tool":"bridge","edges":edges})).unwrap();
    assert_eq!(counts(&s), [16, 14, 0]);
    let (mut s, edges) = cups();
    s.execute(COMMAND, &json!({"tool":"bridge","edges":edges,"picked":true})).unwrap();
    assert_eq!(counts(&s), [16, 11, 1]);
}

#[test]
fn symmetry_and_frozen_points_stay_through_a_bridge_of_picked_edges() {
    let (mut s, sides) = notched();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let corner = id(&s, [-5.0, 10.0]);
    s.execute("form.prototype.freeze", &json!({"vertices":[corner]})).unwrap();
    let frozen = form(&s).definition().frozen;
    s.execute(COMMAND, &json!({"tool":"bridge","picked":true,"edges":sides,"segments":2})).unwrap();
    assert_eq!(counts(&s), [14, 7, 2]);
    assert!(form(&s).symmetry.is_some());
    assert_eq!(form(&s).definition().frozen, frozen);
}

#[test]
fn requests_that_are_no_bridge_between_edges_are_refused_and_change_nothing() {
    let (mut s, sides) = notched();
    for request in [
        json!({"edges":[]}),
        json!({"edges":sides[..1]}),
        json!({"edges":[[0, 999], sides[0]]}),
        json!({"edges":sides,"vertices":[0]}),
        json!({"edges":sides,"faces":[0]}),
        json!({"edges":sides,"offset":1}),
        json!({"edges":sides,"segments":0}),
        json!({"edges":sides,"blend":2}),
    ] {
        let mut asked = json!({"tool":"bridge","picked":true});
        asked.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
        refused(&mut s, asked);
    }
    assert!(refused(&mut s, json!({"tool":"thicken","distance":1,"picked":true})).contains("only the bridge tool takes it"));
    let extrude = json!({"tool":"extrude_faces","faces":[0],"displacement":[0,0,1],"picked":true});
    assert!(refused(&mut matched(), extrude).contains("only the bridge tool takes it"));
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    assert!(refused(&mut s, json!({"tool":"bridge","picked":true,"edges":sides})).contains("requires a base cage"));
}
