//! Join Triangles: neighbouring triangles become four-sided faces, two by two.
use crate::Session;
use serde_json::{Value, json};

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
/// The face whose middle lies here on the sheet.
fn face(s: &Session, [x, y]: [f64; 2]) -> usize {
    let cage = &form(s).cage;
    let middle = |face: &Vec<usize>, axis: fn(&solidcraft_kernel::api::Vec3) -> f64| {
        face.iter().map(|&id| axis(&cage.points[id])).sum::<f64>() / face.len() as f64
    };
    cage.faces.iter().position(|face| (middle(face, |p| p.x) - x).abs() < 1e-9 && (middle(face, |p| p.y) - y).abs() < 1e-9).unwrap()
}
/// Splits the inner face here into two triangles. They become the last two faces; with symmetry its
/// copies are split too.
fn split(s: &mut Session, middle: [f64; 2]) {
    let id = face(s, middle);
    let [a, b, c, d] = form(s).cage.faces[id][..] else { panic!("four sides") };
    s.execute(COMMAND, &json!({"tool":"delete_faces","faces":[id]})).unwrap();
    for corners in [[a, b, c], [a, c, d]] {
        s.execute(COMMAND, &json!({"tool":"add_face","vertices":corners})).unwrap();
    }
}
/// How many faces have three and four sides.
fn sides(s: &Session) -> [usize; 2] {
    [3, 4].map(|n| form(s).cage.faces.iter().filter(|face| face.len() == n).count())
}
/// A refusal: its message, with the Form and its history as they were.
fn refused(s: &mut Session, params: Value) -> String {
    let before = (form(s).definition(), form(s).inspect());
    let message = s.execute(COMMAND, &params).unwrap_err().to_string();
    assert_eq!((form(s).definition(), form(s).inspect()), before, "{params}");
    message
}

#[test]
fn triangles_are_joined_in_one_undo_step_and_the_reply_counts_them() {
    let mut s = sheet();
    split(&mut s, [5.0, 5.0]);
    split(&mut s, [-5.0, 5.0]);
    s.execute("form.prototype.freeze", &json!({"vertices":[0, 12]})).unwrap();
    let source = form(&s).definition();
    let undo = form(&s).inspect()["undo"].as_u64().unwrap();
    assert_eq!(sides(&s), [4, 14]);
    // Three of the four triangles: one pair and one that stays.
    let reply = s.execute(COMMAND, &json!({"tool":"join_triangles","faces":[14, 15, 16]})).unwrap();
    assert_eq!((sides(&s), reply["joined"].clone()), ([2, 15], json!({"faces":1,"left":1})));
    assert_eq!((form(&s).definition().frozen, form(&s).definition().cage.points), (source.frozen.clone(), source.cage.points.clone()));
    assert_eq!(form(&s).inspect()["undo"], json!(undo + 1));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
    // All of them without a selection, with the same reply from the preview.
    let request = json!({"tool":"join_triangles","angle":10});
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    let preview = s.execute("form.prototype.tool.preview", &json!({"topology":request})).unwrap();
    assert_eq!((sides(&s), preview["joined"].clone()), ([0, 16], json!({"faces":2,"left":0})));
    s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
    s.execute(COMMAND, &request).unwrap();
    assert_eq!(sides(&s), [0, 16]);
    // The sheet is as it was before the split, and finishes.
    s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
}

#[test]
fn symmetry_joins_the_copies_too() {
    let mut s = sheet();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    split(&mut s, [5.0, 5.0]);
    assert_eq!(sides(&s), [4, 14]);
    let right: Vec<usize> = (0..form(&s).cage.faces.len())
        .filter(|&id| form(&s).cage.faces[id].len() == 3 && form(&s).cage.faces[id].iter().all(|&point| form(&s).cage.points[point].x > -1e-9))
        .collect();
    let reply = s.execute(COMMAND, &json!({"tool":"join_triangles","faces":right})).unwrap();
    assert_eq!((right.len(), sides(&s), reply["joined"].clone()), (2, [0, 16], json!({"faces":2,"left":0})));
    assert!(form(&s).symmetry.is_some());
}

#[test]
fn requests_that_join_nothing_are_refused_and_change_nothing() {
    let mut s = sheet();
    assert!(refused(&mut s, json!({"tool":"join_triangles"})).contains("no triangles to join"));
    split(&mut s, [5.0, 5.0]);
    assert!(refused(&mut s, json!({"tool":"join_triangles","faces":[15]})).contains("no two of these triangles fit"));
    for request in [json!({"faces":[99]}), json!({"angle":-1}), json!({"angle":90.5}), json!({"edges":[[0, 1]]}), json!({"vertices":[0]})] {
        let mut asked = json!({"tool":"join_triangles"});
        asked.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
        refused(&mut s, asked);
    }
    assert!(refused(&mut s, json!({"tool":"thicken","distance":1,"angle":10})).contains("only the join_triangles tool takes it"));
    // A refined Form has no triangles, and is refused before they are looked for.
    let mut s = sheet();
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    assert!(refused(&mut s, json!({"tool":"join_triangles"})).contains("requires a base cage"));
}
