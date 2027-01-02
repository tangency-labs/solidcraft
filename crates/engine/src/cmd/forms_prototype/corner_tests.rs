//! Insert Point around corners: the chain splits the cage and closes into a loop.
use crate::Session;
use serde_json::{Value, json};

const COMMAND: &str = "form.prototype.insert_points";

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
/// A primitive with 10 mm faces about the origin, as the active Form.
fn session(primitive: &str, segments: [usize; 3]) -> Session {
    let mut s = Session::default();
    let dimensions = segments.map(|count| count * 10);
    s.execute("form.prototype.create", &json!({"primitive":primitive,"dimensions":dimensions,"segments":segments,"levels":1})).unwrap();
    s
}
/// The edge between two places, cut at `share` of the way from the first.
fn cut(s: &Session, from: [f64; 3], to: [f64; 3], share: f64) -> Value {
    let near = |[x, y, z]: [f64; 3]| form(s).cage.points.iter().position(|p| (p.x - x).abs().max((p.y - y).abs()).max((p.z - z).abs()) < 1e-9);
    let [a, b] = [from, to].map(|end| near(end).unwrap());
    json!({"edge":[a.min(b), a.max(b)],"fraction":if a < b { share } else { 1.0 - share }})
}
/// The loop around the point at the height `z` of the axis: its four edges, and the first again.
fn around(s: &Session, z: f64) -> Vec<Value> {
    [[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0], [10.0, 0.0]].map(|[x, y]| cut(s, [0.0, 0.0, z], [x, y, z], 0.5)).to_vec()
}
/// A refusal: its message, with the Form and its history as they were.
fn refused(s: &mut Session, points: &[Value]) -> String {
    let before = (form(s).definition(), form(s).inspect());
    let message = s.execute(COMMAND, &json!({"points":points})).unwrap_err().to_string();
    assert_eq!((form(s).definition(), form(s).inspect()), before);
    message
}

#[test]
fn a_loop_around_a_point_splits_the_cage_in_one_undo_step() {
    let mut s = session("plane", [4, 4, 1]);
    s.execute("form.prototype.freeze", &json!({"vertices":[0, 24]})).unwrap();
    let source = form(&s).definition();
    let undo = form(&s).inspect()["undo"].as_u64().unwrap();
    let points = around(&s, 0.0);
    let reply = s.execute(COMMAND, &json!({"points":points})).unwrap();
    assert_eq!((&reply["undo"], &reply["hierarchy"]), (&json!(undo + 1), &Value::Null));
    let cut = form(&s).definition();
    assert_eq!((cut.cage.faces.len(), &cut.cage.points[..25], &cut.frozen), (24, &source.cage.points[..], &source.frozen));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
}

#[test]
fn with_symmetry_half_a_loop_is_enough() {
    let mut s = session("plane", [4, 4, 1]);
    let whole = around(&s, 0.0);
    s.execute(COMMAND, &json!({"points":whole})).unwrap();
    let expected = form(&s).cage.clone();
    s.execute("form.prototype.undo", &json!({})).unwrap();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    // From the plane around the right side and back to the plane.
    s.execute(COMMAND, &json!({"points":[whole[3], whole[0], whole[1]]})).unwrap();
    assert_eq!(form(&s).cage, expected);
    assert!(form(&s).symmetry.is_some());
}

#[test]
fn a_box_cut_around_a_point_finishes_as_a_solid() {
    let mut s = session("box", [4, 4, 4]);
    let points = around(&s, 20.0);
    s.execute(COMMAND, &json!({"points":points})).unwrap();
    s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
    let state = s.model.state();
    let [body] = state.bodies.as_slice() else { panic!("one body") };
    let volume = crate::kernel::measure(&body.body).unwrap().volume;
    // The surface stays inside the cage, a cube of 64000 mm³.
    assert!((40_000.0..64_000.0).contains(&volume), "{volume}");
}

/// A straight chain around a box closes as well, and refines its faces as straight chains do.
#[test]
fn a_straight_chain_closes_on_its_first_point() {
    let mut s = session("box", [4, 4, 4]);
    let corners = [[20.0, 20.0], [-20.0, 20.0], [-20.0, -20.0], [20.0, -20.0], [20.0, 20.0]];
    let mut points: Vec<_> = corners
        .windows(2)
        .flat_map(|side| {
            let [from, to] = [side[0], side[1]];
            [0.0, 0.25, 0.5, 0.75].map(|t| [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t])
        })
        .map(|[x, y]| cut(&s, [x, y, 0.0], [x, y, 10.0], 0.5))
        .collect();
    points.push(points[0].clone());
    let undo = form(&s).inspect()["undo"].as_u64().unwrap();
    let reply = s.execute(COMMAND, &json!({"points":points})).unwrap();
    assert_eq!(reply["undo"], json!(undo + 1));
    let leaves = form(&s).hierarchy.as_ref().unwrap().leaves.iter().filter(|leaf| leaf.active).count();
    assert_eq!(leaves, 96 + 16);
}

#[test]
fn chains_that_cannot_turn_are_refused_and_change_nothing() {
    let mut s = session("plane", [4, 4, 1]);
    let points = around(&s, 0.0);
    assert!(refused(&mut s, &points[..3]).contains("close into a loop or run from one open border to another"));
    let mut elsewhere = points.clone();
    elsewhere[4]["fraction"] = json!(0.25);
    assert!(refused(&mut s, &elsewhere).contains("one edge at two places"));
    elsewhere[4]["fraction"] = json!(1.0);
    assert!(refused(&mut s, &elsewhere).contains("inside their edges"));
    // The same edges, but the second lies across the point from the first, on no face with it.
    let across = [0, 2, 1, 3, 0].map(|at| points[at].clone());
    assert!(refused(&mut s, &across).contains("must lie on one face with the edge before it"));
    // Straight chains still refine, and a refined Form takes no corners.
    let straight = [0.0, 10.0].map(|x| cut(&s, [x, 0.0, 0.0], [x, 10.0, 0.0], 0.5));
    s.execute(COMMAND, &json!({"points":straight})).unwrap();
    assert!(form(&s).hierarchy.is_some());
    assert!(refused(&mut s, &points).contains("without local refinement"));
}
