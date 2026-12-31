//! Fit to circle: a closed ring of Form edges made round.
//!
//! Most cases use a flat sheet of 4 by 4 faces of 10 mm and its ring of eight points about the
//! centre: four at 10 mm and four at 10 √2 mm from it. The nearest circle has the mean of the two
//! as its radius, 5 + 5 √2 = 12.0711 mm, and the points keep their directions.
use crate::Session;
use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

const RING: [[f64; 2]; 8] = [[-10.0, -10.0], [0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [-10.0, 10.0], [-10.0, 0.0]];

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
fn undo(s: &Session) -> u64 {
    form(s).inspect()["undo"].as_u64().unwrap()
}
fn message(result: crate::Result<Value>) -> String {
    result.unwrap_err().to_string()
}
fn sheet() -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":3})).unwrap();
    s
}
/// The points above the given places, and the edges around them.
fn ring(s: &Session, places: &[[f64; 2]]) -> (Vec<usize>, Vec<[usize; 2]>) {
    let points = form(s).control_positions();
    let id = |&[x, y]: &[f64; 2]| points.iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap();
    let ids: Vec<usize> = places.iter().map(id).collect();
    let edges = ids.iter().zip(ids.iter().cycle().skip(1)).map(|(&a, &b)| [a, b]).collect();
    (ids, edges)
}
fn on_surface(s: &Session, ids: &[usize]) -> Vec<Vec3> {
    ids.iter().map(|&id| form(s).surface.vertices[id]).collect()
}
fn controls(s: &Session, ids: &[usize]) -> Vec<Vec3> {
    let points = form(s).control_positions();
    ids.iter().map(|&id| points[id]).collect()
}
/// `places` in their directions from `middle`, at `radius` from it.
fn around(places: &[[f64; 2]], middle: Vec3, radius: f64) -> Vec<Vec3> {
    places.iter().map(|&[x, y]| Vec3::new(x, y, 0.0) - middle).map(|from| middle + from * (radius / from.length())).collect()
}
fn assert_at(places: &[Vec3], expected: &[Vec3]) {
    assert_eq!(places.len(), expected.len());
    assert!(places.iter().zip(expected).all(|(a, b)| a.dist(*b) < 1e-6), "{places:?} is not {expected:?}");
}

#[test]
fn the_surface_ring_goes_onto_the_nearest_circle_in_one_undo_step() {
    let mut s = sheet();
    let (ids, edges) = ring(&s, &RING);
    let before = form(&s).definition();
    let others: Vec<usize> = (0..form(&s).cage.points.len()).filter(|id| !ids.contains(id)).collect();
    let beside = controls(&s, &others);
    let reply = s.execute("form.prototype.fit_circle", &json!({"edges":edges})).unwrap();
    let radius = 5.0 + 50.0_f64.sqrt();
    assert_at(&on_surface(&s, &ids), &around(&RING, Vec3::ZERO, radius));
    let circle = &reply["fit_circle"];
    assert!((circle["diameter"].as_f64().unwrap() - 2.0 * radius).abs() < 1e-9);
    let list = |key: &str| serde_json::from_value::<Vec<f64>>(circle[key].clone()).unwrap();
    assert!(list("center").iter().all(|v| v.abs() < 1e-9));
    assert!((list("normal")[2].abs() - 1.0).abs() < 1e-12);
    let mut told: Vec<usize> = serde_json::from_value(circle["vertices"].clone()).unwrap();
    told.sort_unstable();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(told, sorted);
    // The cage was solved for the ring alone, and one step puts it back.
    assert_eq!(controls(&s, &others), beside);
    assert_eq!(undo(&s), 1);
    // It is that circle now: once more moves nothing and takes no step.
    let round = form(&s).definition();
    s.execute("form.prototype.fit_circle", &json!({"edges":edges})).unwrap();
    assert_eq!((undo(&s), form(&s).definition()), (1, round));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), before);
}

#[test]
fn a_diameter_is_that_of_the_surface_or_of_the_control_points() {
    let mut s = sheet();
    let (ids, edges) = ring(&s, &RING);
    let expected = around(&RING, Vec3::ZERO, 15.0);
    let reply = s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":30})).unwrap();
    assert_eq!(reply["fit_circle"]["diameter"], 30.0);
    assert_at(&on_surface(&s, &ids), &expected);
    assert!(controls(&s, &ids).iter().zip(&expected).any(|(a, b)| a.dist(*b) > 0.1));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    let reply = s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":30,"points":"control"})).unwrap();
    assert_at(&controls(&s, &ids), &expected);
    // What the surface does under them is not told as if it were the circle.
    assert!(reply["fit_circle"].get("deviation").is_none());
}

/// How far the surface is off the circle between the points of the ring. A rim and a full crease
/// are the closed uniform cubic B-spline of their own control points. With `t` = 45 degrees from
/// one of eight points to the next, that spline through points at 1 from the middle has its
/// control points at 6 / (4 + 2 cos t), and halfway between two points, where it is farthest off,
/// it is at (46 cos(t / 2) + 2 cos(3 t / 2)) / 48 of that. A smooth ring inside the Form also
/// follows the points beside it.
#[test]
fn a_rim_and_a_crease_follow_the_circle_and_a_smooth_ring_inside_the_form_less() {
    let off = |tool: Option<&str>| {
        let mut s = sheet();
        let (_, edges) = ring(&s, &RING);
        let points = form(&s).control_positions();
        let inside = |face: &Vec<usize>| face.iter().all(|&id| points[id].x.abs().max(points[id].y.abs()) < 10.1);
        let faces: Vec<usize> = form(&s).cage.faces.iter().enumerate().filter(|(_, face)| inside(face)).map(|(face, _)| face).collect();
        assert_eq!(faces.len(), 4);
        match tool {
            Some("delete_faces") => s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":faces})).unwrap(),
            Some(tool) => s.execute("form.prototype.topology", &json!({"tool":tool,"edges":edges,"distance":10})).unwrap(),
            None => Value::Null,
        };
        // The hole takes the middle point away, so the edges are looked up once more.
        let (_, edges) = ring(&s, &RING);
        let reply = s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":20})).unwrap();
        reply["fit_circle"]["deviation"].as_f64().unwrap()
    };
    let cos = |degrees: f64| degrees.to_radians().det_cos();
    let expected = 10.0 * (1.0 - 6.0 / (4.0 + 2.0 * cos(45.0)) * (46.0 * cos(22.5) + 2.0 * cos(67.5)) / 48.0);
    for tool in ["delete_faces", "crease"] {
        let deviation = off(Some(tool));
        assert!((deviation - expected).abs() < 1e-6, "{tool}: {deviation} is not {expected}");
    }
    let smooth = off(None);
    assert!((0.9..1.0).contains(&smooth), "{smooth}");
    // Faces of half the width put 16 points on the same outline, and the surface nearer the circle.
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[8,8,1],"levels":3})).unwrap();
    let halfway = |(&[a, b], &[c, d]): (&[f64; 2], &[f64; 2])| [[a, b], [0.5 * (a + c), 0.5 * (b + d)]];
    let places: Vec<[f64; 2]> = RING.iter().zip(RING.iter().cycle().skip(1)).flat_map(halfway).collect();
    let (_, edges) = ring(&s, &places);
    let reply = s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":20})).unwrap();
    let finer = reply["fit_circle"]["deviation"].as_f64().unwrap();
    assert!((0.6..0.7).contains(&finer), "{finer}");
}

/// The deviation is measured on the displayed surface, so it is told only where that shows more of
/// an edge than its ends and its middle.
#[test]
fn the_deviation_is_left_out_where_the_display_does_not_show_it() {
    let mut s = sheet();
    let (_, edges) = ring(&s, &RING);
    for (levels, told) in [(0, false), (1, false), (2, true)] {
        s.execute("form.prototype.quality", &json!({"levels":levels})).unwrap();
        let reply = s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":20})).unwrap();
        let deviation = reply["fit_circle"].get("deviation").and_then(Value::as_f64);
        assert_eq!(deviation.is_some(), told, "{levels}");
        assert!(deviation.is_none_or(|deviation| (0.9..0.92).contains(&deviation)), "{deviation:?}");
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
}

/// The Form of one face, turned a quarter about X and moved: the circle is told where the Form
/// is. The ring is every point of the Form, which has no other to solve for.
#[test]
fn the_circle_is_told_in_the_design_and_can_take_every_point_of_the_form() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[20,10,1],"segments":[1,1,1],"levels":2})).unwrap();
    let (ids, edges) = ring(&s, &[[-10.0, -5.0], [10.0, -5.0], [10.0, 5.0], [-10.0, 5.0]]);
    s.execute("form.prototype.transform", &json!({"matrix":[[1,0,0,0],[0,0,1,0],[0,-1,0,0],[5,6,7,1]]})).unwrap();
    let steps = undo(&s);
    let before = on_surface(&s, &ids);
    let reply = s.execute("form.prototype.fit_circle", &json!({"edges":edges})).unwrap();
    // The rim is the closed cubic B-spline of the four corners. At a corner (10, 5) it is at
    // (4 (10, 5) + (-10, 5) + (10, -5)) / 6, two thirds of it, so the four points are on a circle of
    // two thirds of the diagonal already. At even steps, the least way keeps both axes of the
    // rectangle: the points go to 45 degrees from them.
    let (diameter, middle) = (500.0_f64.sqrt() * 2.0 / 3.0, Vec3::new(5.0, 6.0, 7.0));
    let circle = &reply["fit_circle"];
    let list = |key: &str| serde_json::from_value::<[f64; 3]>(circle[key].clone()).map(|[x, y, z]| Vec3::new(x, y, z)).unwrap();
    assert!((circle["diameter"].as_f64().unwrap() - diameter).abs() < 1e-9);
    assert!(list("center").dist(middle) < 1e-9 && (list("normal").y.abs() - 1.0).abs() < 1e-12);
    let side = 0.5 * diameter / 2.0_f64.sqrt();
    let round = [[-side, -side], [side, -side], [side, side], [-side, side]].map(|[x, z]| middle + Vec3::new(x, 0.0, z));
    assert_at(&on_surface(&s, &ids), &round);
    assert_eq!(undo(&s), steps + 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_at(&on_surface(&s, &ids), &before);
    s.execute("form.prototype.redo", &json!({})).unwrap();
    assert_at(&on_surface(&s, &ids), &round);
}

/// Four sectors about Z: the ring about the axis is its own turned copy and stays so, and the
/// ring of one sector has three copies.
#[test]
fn turned_copies_follow_and_a_ring_about_the_axis_stays_its_own_copy() {
    let mut s = sheet();
    s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":4})).unwrap();
    let (ids, edges) = ring(&s, &RING);
    s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":24})).unwrap();
    assert_at(&on_surface(&s, &ids), &around(&RING, Vec3::ZERO, 12.0));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    let mut face = [[10.0, 10.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0]];
    let copies: Vec<(Vec<usize>, Vec<Vec3>)> = (0..4)
        .map(|_| {
            let middle = Vec3::new(0.5 * (face[0][0] + face[2][0]), 0.5 * (face[0][1] + face[2][1]), 0.0);
            let copy = (ring(&s, &face).0, around(&face, middle, 4.0));
            face = face.map(|[x, y]| [-y, x]);
            copy
        })
        .collect();
    let (_, edges) = ring(&s, &face);
    s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":8,"points":"control"})).unwrap();
    for (ids, expected) in copies {
        assert_at(&controls(&s, &ids), &expected);
    }
}

#[test]
fn a_form_surface_keeps_its_rim_and_a_matched_form_and_edit_face_are_refused() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
    let body = s.model.state().body("Support").unwrap().body.clone();
    let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
    // Four by four guides, the four inside around the middle face. The surface passes through
    // them, and its edges are drawn straight, which tells nothing about it between them.
    s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,3],"continuity":0,"partition":false})).unwrap();
    let around_face = |face: &[usize]| face.iter().zip(face.iter().cycle().skip(1)).map(|(&a, &b)| [a, b]).collect::<Vec<_>>();
    let [rim, inner] = [0, 4].map(|face| form(&s).logical.faces[face].clone());
    let before = form(&s).inspect();
    let error = message(s.execute("form.prototype.fit_circle", &json!({"edges":around_face(&rim)})));
    assert!(error.starts_with("points of the loop that stay where they are: 3. Frozen points and the rim of a Form Surface"), "{error}");
    assert_eq!(form(&s).inspect(), before);
    let reply = s.execute("form.prototype.fit_circle", &json!({"edges":around_face(&inner),"diameter":1.5})).unwrap();
    let middle: [f64; 3] = serde_json::from_value(reply["fit_circle"]["center"].clone()).unwrap();
    assert!(on_surface(&s, &inner).iter().all(|p| (p.dist(Vec3::new(middle[0], middle[1], middle[2])) - 0.75).abs() < 1e-6));
    assert!(reply["fit_circle"].get("deviation").is_none());
    s.execute("form.prototype.close", &json!({})).unwrap();
    // Match keeps the rim on its support and would take it off the circle again.
    s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
    let rim = form(&s).cage.boundary_loops().unwrap().remove(0);
    s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":[rim[0], rim[1]],"order":0,"tolerance":0.01})).unwrap();
    let before = form(&s).inspect();
    assert_eq!(message(s.execute("form.prototype.fit_circle", &json!({"edges":around_face(&rim)}))), "detach Match before Fit to circle");
    assert_eq!(form(&s).inspect(), before);
    s.execute("form.prototype.close", &json!({})).unwrap();
    // Edit Face shows the face's control net, where even steps on a circle do not make a round edge.
    s.execute("form.edit_face", &json!({"face":[0, 0, 0],"body":"Support","freeform":true})).unwrap();
    let before = form(&s).inspect();
    let edges = around_face(&form(&s).logical.faces[0]);
    assert_eq!(
        message(s.execute("form.prototype.fit_circle", &json!({"edges":edges}))),
        "Fit to circle rounds the surface of a Form; Edit Face moves the face's own control net: move its points, or Cancel"
    );
    assert_eq!(form(&s).inspect(), before);
}

#[test]
fn symmetry_partners_follow_and_a_ring_across_the_plane_stays_its_own_mirror_image() {
    let mut s = sheet();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let mirrored = |places: &[Vec3]| places.iter().map(|p| Vec3::new(-p.x, p.y, p.z)).collect::<Vec<_>>();
    // One face on the right, 10 mm wide about (15, 5): its image on the left follows.
    let right = [[10.0, 0.0], [20.0, 0.0], [20.0, 10.0], [10.0, 10.0]];
    let (ids, edges) = ring(&s, &right);
    let (images, _) = ring(&s, &right.map(|[x, y]| [-x, y]));
    s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":10,"points":"control"})).unwrap();
    assert_at(&controls(&s, &ids), &around(&right, Vec3::new(15.0, 5.0, 0.0), 5.0));
    assert_at(&controls(&s, &images), &mirrored(&controls(&s, &ids)));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // Across the plane.
    let (ids, edges) = ring(&s, &RING);
    s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":24})).unwrap();
    assert_at(&on_surface(&s, &ids), &around(&RING, Vec3::ZERO, 12.0));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // A face beside the plane has two points on it, which would have to leave it.
    let (_, edges) = ring(&s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    let before = form(&s).inspect();
    let error = message(s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":10})));
    assert!(error.starts_with("symmetry holds a point of the loop on its plane or axis"), "{error}");
    assert_eq!(form(&s).inspect(), before);
    // Two faces on one side and one on the other: across the plane, but not its own image.
    let across = [[-10.0, 0.0], [0.0, 0.0], [10.0, 0.0], [20.0, 0.0], [20.0, 10.0], [10.0, 10.0], [0.0, 10.0], [-10.0, 10.0]];
    let (_, edges) = ring(&s, &across);
    let error = message(s.execute("form.prototype.fit_circle", &json!({"edges":edges})));
    assert!(error.contains("the chain has points on both sides of the symmetry but is not its own mirror image"), "{error}");
    assert_eq!(form(&s).inspect(), before);
}

#[test]
fn a_refined_form_takes_the_circle_too() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[60,60,1],"segments":[6,6,1],"levels":2})).unwrap();
    // A face in the far corner refined: the Form now edits through its hierarchy.
    let (corner, _) = ring(&s, &[[20.0, 20.0], [30.0, 20.0], [30.0, 30.0], [20.0, 30.0]]);
    let face = form(&s).logical.faces.iter().position(|face| corner.iter().all(|id| face.contains(id))).unwrap();
    s.execute("form.prototype.refine", &json!({"faces":[face]})).unwrap();
    assert!(form(&s).hierarchy.is_some());
    let middle = Vec3::new(-10.0, -10.0, 0.0);
    let places = RING.map(|[x, y]| [x + middle.x, y + middle.y]);
    let (ids, edges) = ring(&s, &places);
    s.execute("form.prototype.fit_circle", &json!({"edges":edges,"diameter":22})).unwrap();
    assert_at(&on_surface(&s, &ids), &around(&places, middle, 11.0));
}

#[test]
fn the_tool_previews_from_its_source_and_applies_one_edit() {
    let mut s = sheet();
    let (ids, edges) = ring(&s, &RING);
    let source = form(&s).definition();
    let request = |diameter: f64| json!({"fit_circle":{"edges":edges,"diameter":diameter,"points":"control"}});
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    let reply = s.execute("form.prototype.tool.preview", &json!({"fit_circle":{"edges":edges}})).unwrap();
    assert!((reply["fit_circle"]["diameter"].as_f64().unwrap() - 10.0 - 200.0_f64.sqrt()).abs() < 1e-9);
    s.execute("form.prototype.tool.preview", &request(40.0)).unwrap();
    s.execute("form.prototype.tool.preview", &request(26.0)).unwrap();
    assert_at(&controls(&s, &ids), &around(&RING, Vec3::ZERO, 13.0));
    s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
    assert_eq!((undo(&s), form(&s).definition()), (0, source));
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    s.execute("form.prototype.tool.preview", &request(26.0)).unwrap();
    s.execute("form.prototype.tool.apply", &json!({})).unwrap();
    assert_eq!(undo(&s), 1);
    assert_at(&controls(&s, &ids), &around(&RING, Vec3::ZERO, 13.0));
}

#[test]
fn what_is_no_ring_or_cannot_be_round_is_refused_in_words() {
    let mut s = sheet();
    let (ids, edges) = ring(&s, &RING);
    let mut open = edges.clone();
    open.pop();
    let before = form(&s).inspect();
    let invalid = "subdivision: form cage: invalid input: ";
    for (request, refusal) in [
        (json!({"edges":[]}), "subdivision: select the edges of one chain".to_owned()),
        (json!({"edges":open}), "the selected edges are an open chain: select the edges of a closed loop".to_owned()),
        (json!({"edges":edges,"diameter":0}), format!("{invalid}the diameter must be greater than 0")),
        (json!({"edges":edges,"diameter":-5}), format!("{invalid}the diameter must be greater than 0")),
        (json!({"edges":edges,"diameter":1e-12}), format!("{invalid}the circle is too small to keep the points of the loop apart")),
        (json!({"edges":edges,"diameter":1e6}), format!("{invalid}the circle exceeds the Form coordinate budget")),
    ] {
        assert_eq!(message(s.execute("form.prototype.fit_circle", &request)), refusal, "{request}");
        assert_eq!(form(&s).inspect(), before);
    }
    for request in [json!({"edges":edges,"points":"both"}), json!({"edges":edges,"radius":4}), json!({"diameter":4})] {
        assert!(s.execute("form.prototype.fit_circle", &request).is_err(), "{request}");
    }
    s.execute("form.prototype.freeze", &json!({"vertices":[ids[2]]})).unwrap();
    let before = form(&s).inspect();
    let error = message(s.execute("form.prototype.fit_circle", &json!({"edges":edges})));
    assert!(error.starts_with("points of the loop that stay where they are: 1. Frozen points"), "{error}");
    assert_eq!(form(&s).inspect(), before);
}

/// The reply of the command and of its preview carries `fit_circle`, which the output schema
/// describes.
#[test]
fn a_fit_circle_reply_and_its_preview_match_their_output_schema() {
    use crate::schema::{forms_prototype as params, output_schema_for};
    let schema = output_schema_for::<params::Reply>();
    let schema = schema.as_value();
    let mut s = sheet();
    let (_, edges) = ring(&s, &RING);
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    let preview = s.execute("form.prototype.tool.preview", &json!({"fit_circle":{"edges":edges}})).unwrap();
    s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
    let direct = s.execute("form.prototype.fit_circle", &json!({"edges":edges})).unwrap();
    assert_eq!(preview["fit_circle"], direct["fit_circle"]);
    for reply in [&preview, &direct] {
        assert!(crate::schema::tests::conforms(schema, schema, reply), "{reply}");
        let mut other = (*reply).clone();
        other["fit_circle"]["diameter"] = json!("wide");
        assert!(!crate::schema::tests::conforms(schema, schema, &other));
    }
}
