//! Spin Edge: an edge between two faces turns to the next pair of their corners.
use crate::Session;
use serde_json::{Value, json};

const COMMAND: &str = "form.prototype.topology";

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
/// A flat sheet of 4 by 2 faces of 10 mm about the origin, as the active Form.
fn sheet() -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,20,1],"segments":[4,2,1],"levels":1})).unwrap();
    s
}
/// The edge between two places.
fn edge(s: &Session, ends: [[f64; 3]; 2]) -> [usize; 2] {
    let near = |[x, y, z]: [f64; 3]| form(s).cage.points.iter().position(|p| (p.x - x).abs().max((p.y - y).abs()).max((p.z - z).abs()) < 1e-9);
    ends.map(|end| near(end).unwrap())
}
/// Turns the edges once and returns where they went.
fn spin(s: &mut Session, edges: &Value) -> Value {
    s.execute(COMMAND, &json!({"tool":"spin_edge","edges":edges})).unwrap()["spun_edges"].clone()
}
/// A refusal: its message, with the Form and its history as they were.
fn refused(s: &mut Session, params: Value) -> String {
    let before = (form(s).definition(), form(s).inspect());
    let message = s.execute(COMMAND, &params).unwrap_err().to_string();
    assert_eq!((form(s).definition(), form(s).inspect()), before, "{params}");
    message
}

#[test]
fn each_turn_is_one_undo_step_and_tells_where_the_edges_went() {
    let mut s = sheet();
    s.execute("form.prototype.freeze", &json!({"vertices":[0, 7]})).unwrap();
    let source = form(&s).definition();
    let undo = form(&s).inspect()["undo"].as_u64().unwrap();
    // Two edges with no face in common.
    let picks = json!([edge(&s, [[10.0, 0.0, 0.0], [20.0, 0.0, 0.0]]), edge(&s, [[-20.0, 0.0, 0.0], [-10.0, 0.0, 0.0]])]);
    let went = spin(&mut s, &picks);
    let sorted = |mut ends: [usize; 2]| {
        ends.sort_unstable();
        ends
    };
    let expected = [[[10.0, -10.0, 0.0], [20.0, 10.0, 0.0]], [[-20.0, -10.0, 0.0], [-10.0, 10.0, 0.0]]].map(|ends| sorted(edge(&s, ends)));
    assert_eq!(went, json!(expected));
    let turned = form(&s).definition();
    assert_eq!((turned.cage.points, turned.frozen), (source.cage.points.clone(), source.frozen.clone()));
    assert_eq!(form(&s).inspect()["undo"], json!(undo + 1));
    // Turned on from there twice, the edges are back.
    let next = spin(&mut s, &went);
    assert_eq!(spin(&mut s, &next), json!(serde_json::from_value::<[[usize; 2]; 2]>(picks).unwrap().map(sorted)));
    for _ in 0..3 {
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
    assert_eq!(form(&s).definition(), source);
}

#[test]
fn with_symmetry_the_copies_turn_too_and_symmetry_stays() {
    let mut s = sheet();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let before = form(&s).cage.faces.clone();
    let right = json!([edge(&s, [[10.0, 0.0, 0.0], [20.0, 0.0, 0.0]])]);
    spin(&mut s, &right);
    assert_eq!(form(&s).cage.faces.iter().zip(&before).filter(|(new, old)| new != old).count(), 4);
    assert!(form(&s).symmetry.is_some());
    let on_plane = edge(&s, [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
    assert!(refused(&mut s, json!({"tool":"spin_edge","edges":[on_plane]})).contains("its own mirror image"));
}

#[test]
fn a_box_with_a_turned_edge_finishes_as_a_solid() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":1})).unwrap();
    let across = json!([edge(&s, [[0.0, 0.0, 20.0], [20.0, 0.0, 20.0]])]);
    spin(&mut s, &across);
    s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
    let state = s.model.state();
    let [body] = state.bodies.as_slice() else { panic!("one body") };
    let volume = crate::kernel::measure(&body.body).unwrap().volume;
    // The surface stays inside the cage, a cube of 64000 mm³.
    assert!((20_000.0..64_000.0).contains(&volume), "{volume}");
}

#[test]
fn requests_that_cannot_turn_are_refused_and_change_nothing() {
    let mut s = sheet();
    let one = edge(&s, [[10.0, 0.0, 0.0], [20.0, 0.0, 0.0]]);
    let rim = edge(&s, [[10.0, 10.0, 0.0], [20.0, 10.0, 0.0]]);
    for (request, why) in [
        (json!({}), "select one or more edges"),
        (json!({"edges":[[0, 999]]}), "select existing edges"),
        (json!({"edges":[rim]}), "open border"),
        (json!({"edges":[one],"faces":[0]}), "takes only edges"),
        (json!({"edges":[one],"vertices":[0]}), "takes only edges"),
    ] {
        let mut asked = json!({"tool":"spin_edge"});
        asked.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
        let message = refused(&mut s, asked);
        assert!(message.contains(why), "{message}");
    }
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    assert!(refused(&mut s, json!({"tool":"spin_edge","edges":[one]})).contains("requires a base cage"));
}
