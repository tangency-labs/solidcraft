//! Edit by Curve: a chain of Form edges carried by one smooth curve through a few handles.
//!
//! Most cases use a flat sheet of 4 by 4 faces of 10 mm and one of its rows of five points. With
//! four handles the curve is the natural cubic spline through handles at the first, second,
//! fourth and fifth point (steps of 1, 2 and 1 between them), and the middle point has the
//! weights -3/16, 11/16, 11/16 and -3/16 of the four, as the kernel's test derives: a handle
//! beside it lifted by 3.2 mm lifts it by 2.2 mm.
use crate::Session;
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
fn undo(s: &Session) -> u64 {
    form(s).inspect()["undo"].as_u64().unwrap()
}
fn message(result: crate::Result<Value>) -> String {
    result.unwrap_err().to_string()
}
/// A flat sheet of 4 by 4 faces of 10 mm about the origin.
fn sheet() -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
    s
}
/// The control of the active Form above (x, y).
fn id(s: &Session, x: f64, y: f64) -> usize {
    form(s).control_positions().iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap()
}
fn rounded(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z].map(|v| (v * 1e6).round() / 1e6 + 0.0)
}
/// Where a control is, and where its point of the evaluated Form is, to a millionth of a mm.
fn at(s: &Session, id: usize) -> [f64; 3] {
    rounded(form(s).control_positions()[id])
}
fn on_surface(s: &Session, id: usize) -> [f64; 3] {
    rounded(form(s).surface.vertices[id])
}
/// The points above the given places, and the edges from each to the next.
fn chain(s: &Session, places: &[[f64; 2]]) -> (Vec<usize>, Vec<[usize; 2]>) {
    let ids: Vec<usize> = places.iter().map(|&[x, y]| id(s, x, y)).collect();
    let edges = ids.windows(2).map(|pair| [pair[0], pair[1]]).collect();
    (ids, edges)
}
/// The row of the sheet at `y`, from x = -20 to x = 20.
fn row(s: &Session, y: f64) -> (Vec<usize>, Vec<[usize; 2]>) {
    chain(s, &[-20.0, -10.0, 0.0, 10.0, 20.0].map(|x| [x, y]))
}
/// The handles a reply gives, with the one above (x, y) lifted by `dz`.
fn lifted(reply: &Value, x: f64, y: f64, dz: f64) -> Value {
    let mut handles: Vec<[f64; 3]> = serde_json::from_value(reply["edit_curve"]["handles"].clone()).unwrap();
    let handle = handles.iter_mut().find(|h| (h[0] - x).abs() < 1e-9 && (h[1] - y).abs() < 1e-9).unwrap();
    handle[2] += dz;
    json!(handles)
}
/// The row at y = 0 fitted with four handles, and the request that lifts its handle at x = -10.
fn lift_request(s: &mut Session, dz: f64, points: &str) -> Value {
    let (_, edges) = row(s, 0.0);
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":4,"points":points})).unwrap();
    json!({"edges":edges,"positions":lifted(&fit, -10.0, 0.0, dz),"points":points})
}
/// The ring of eight points about the centre of the sheet, from a corner: its points in the order
/// given here, and its edges. The plane x = 0 passes through two of its points.
fn ring(s: &Session) -> (Vec<usize>, Vec<[usize; 2]>) {
    let places = [[-10.0, -10.0], [0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [-10.0, 10.0], [-10.0, 0.0]];
    let (ids, mut edges) = chain(s, &places);
    edges.push([ids[7], ids[0]]);
    (ids, edges)
}
/// The places a reply lists under `key`.
fn listed(reply: &Value, key: &str) -> Vec<Vec3> {
    serde_json::from_value::<Vec<[f64; 3]>>(reply["edit_curve"][key].clone()).unwrap().into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect()
}
/// What a reply tells of its chain: the points in the chain's order, and the place in it of the
/// point each handle sits at.
fn told(reply: &Value) -> (Vec<usize>, Vec<usize>) {
    let list = |key: &str| serde_json::from_value::<Vec<usize>>(reply["edit_curve"][key].clone()).unwrap();
    (list("vertices"), list("stations"))
}
/// How far `p` is from the curve a reply draws (mm): from the nearest piece of its polyline.
fn off_curve(reply: &Value, p: Vec3) -> f64 {
    let pieces = listed(reply, "curve");
    let from = |a: Vec3, b: Vec3| {
        let along = ((p - a).dot(b - a) / (b - a).dot(b - a)).clamp(0.0, 1.0);
        p.dist(a + (b - a) * along)
    };
    pieces.windows(2).map(|pair| from(pair[0], pair[1])).fold(f64::INFINITY, f64::min)
}
/// The control points of the chain a reply tells lie on its curve: each handle's own point on
/// the handle, and every point no farther from the drawn polyline than the polyline is from the
/// curve (twelve pieces to a span of some 10 to 20 mm: within 0.05 mm).
fn assert_on_curve(s: &Session, reply: &Value, case: &str) {
    let (order, stations) = told(reply);
    let places = form(s).control_positions();
    for (handle, station) in listed(reply, "handles").into_iter().zip(stations) {
        assert!(places[order[station]].dist(handle) < 1e-9, "{case}: handle {handle:?}, its point {:?}", places[order[station]]);
    }
    for &id in &order {
        assert!(off_curve(reply, places[id]) < 0.05, "{case}: {:?} is {} mm off", places[id], off_curve(reply, places[id]));
    }
}
/// `places` are their own mirror image in the plane x = 0: each has one that is its image.
fn assert_mirrored(places: &[Vec3], case: &str) {
    for &p in places {
        assert!(places.iter().any(|q| q.dist(Vec3::new(-p.x, p.y, p.z)) < 1e-9), "{case}: {p:?} has no mirror image in {places:?}");
    }
}

#[test]
fn a_curve_is_fitted_to_a_straight_chain_and_leaves_it_as_it_is() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    let before = form(&s).inspect();
    // The chain starts at its end with the lower point.
    let ordered: Vec<usize> = if ids[0] < ids[4] { ids.clone() } else { ids.iter().rev().copied().collect() };
    let mut shuffled = edges.clone();
    shuffled.swap(0, 2);
    shuffled[1].reverse();
    let reply = s.execute("form.prototype.edit_curve", &json!({"edges":shuffled,"handles":4,"points":"control"})).unwrap();
    let curve = &reply["edit_curve"];
    assert_eq!(curve["vertices"], json!(ordered));
    assert_eq!(curve["closed"], false);
    assert_eq!(curve["stations"], json!([0, 1, 3, 4]));
    assert_eq!(curve["held"], json!([]));
    let handles: Vec<[f64; 3]> = serde_json::from_value(curve["handles"].clone()).unwrap();
    let expected: Vec<[f64; 3]> = [0, 1, 3, 4].iter().map(|&station| at(&s, ordered[station])).collect();
    assert_eq!(handles.iter().map(|&[x, y, z]| rounded(Vec3::new(x, y, z))).collect::<Vec<_>>(), expected);
    // Twelve pieces between two handles, from the first point of the chain to the last.
    let drawn: Vec<[f64; 3]> = serde_json::from_value(curve["curve"].clone()).unwrap();
    assert_eq!(drawn.len(), 37);
    assert_eq!([drawn[0], drawn[36]].map(|[x, y, z]| rounded(Vec3::new(x, y, z))), [at(&s, ordered[0]), at(&s, ordered[4])]);
    assert!(drawn.iter().all(|p| p[1].abs() < 1e-9 && p[2].abs() < 1e-9));
    // The chain is straight, so nothing moves and there is nothing to undo.
    assert_eq!(form(&s).inspect(), before);
    assert_eq!(undo(&s), 0);
    // Without a count an open chain gets five handles; this one has five points, one each.
    let reply = s.execute("form.prototype.edit_curve", &json!({"edges":edges})).unwrap();
    assert_eq!(reply["edit_curve"]["stations"], json!([0, 1, 2, 3, 4]));
    assert_eq!(form(&s).inspect(), before);
    // Two handles: a straight line from end to end, and three: a spline through the middle.
    for (count, stations) in [(2, json!([0, 4])), (3, json!([0, 2, 4]))] {
        let reply = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":count})).unwrap();
        assert_eq!(reply["edit_curve"]["stations"], stations);
        assert_eq!(form(&s).inspect(), before);
    }
    // A longer open chain gets five as well, alike from both ends: the row and two more edges
    // up the side at x = 20 are seven points, and 0, 1.5, 3, 4.5 and 6 go to 0, 1, 3, 5 and 6.
    let (_, longer) = chain(&s, &[[-20.0, 0.0], [-10.0, 0.0], [0.0, 0.0], [10.0, 0.0], [20.0, 0.0], [20.0, 10.0], [20.0, 20.0]]);
    let reply = s.execute("form.prototype.edit_curve", &json!({"edges":longer,"points":"control"})).unwrap();
    assert_eq!(reply["edit_curve"]["stations"], json!([0, 1, 3, 5, 6]));
}

#[test]
fn a_moved_handle_moves_the_chain_by_its_weights_in_one_undo_step() {
    let mut s = sheet();
    let (ids, _) = row(&s, 0.0);
    let source = form(&s).definition();
    let others: Vec<usize> = (0..form(&s).control_positions().len()).filter(|id| !ids.contains(id)).collect();
    let rest: Vec<[f64; 3]> = others.iter().map(|&id| at(&s, id)).collect();
    let request = lift_request(&mut s, 3.2, "control");
    assert_eq!(undo(&s), 0);
    let reply = s.execute("form.prototype.edit_curve", &request).unwrap();
    // The handle's own point by 3.2 mm, the middle point by 11/16 of it (2.2 mm), the others not
    // at all.
    let expected = [[-20.0, 0.0, 0.0], [-10.0, 0.0, 3.2], [0.0, 0.0, 2.2], [10.0, 0.0, 0.0], [20.0, 0.0, 0.0]];
    assert_eq!(ids.iter().map(|&id| at(&s, id)).collect::<Vec<_>>(), expected);
    assert_eq!(others.iter().map(|&id| at(&s, id)).collect::<Vec<_>>(), rest);
    assert_eq!(reply["points"], form(&s).inspect()["points"]);
    assert_eq!(reply["edit_curve"]["handles"], request["positions"]);
    assert_eq!(undo(&s), 1);
    let moved = form(&s).definition();
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
    s.execute("form.prototype.redo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), moved);
    // A handle for each point passes through the chain as it now is: nothing more to undo.
    let (_, edges) = row(&s, 0.0);
    let through = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":5,"points":"control"})).unwrap();
    let handles: Vec<[f64; 3]> = serde_json::from_value(through["edit_curve"]["handles"].clone()).unwrap();
    let mut places: Vec<[f64; 3]> = handles.iter().map(|&[x, y, z]| rounded(Vec3::new(x, y, z))).collect();
    places.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(places, expected);
    assert_eq!((undo(&s), form(&s).definition()), (1, moved));
}

#[test]
fn the_tool_previews_each_curve_from_its_source_and_applies_one_edit() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    let source = form(&s).definition();
    let request = lift_request(&mut s, 3.2, "control");
    let higher = lift_request(&mut s, 6.4, "control");
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    // The fitted curve first, for its handles: nothing moves.
    let fit = s.execute("form.prototype.tool.preview", &json!({"edit_curve":{"edges":edges,"handles":4,"points":"control"}})).unwrap();
    assert_eq!(fit["edit_curve"]["stations"], json!([0, 1, 3, 4]));
    assert_eq!(at(&s, ids[1]), [-10.0, 0.0, 0.0]);
    let reply = s.execute("form.prototype.tool.preview", &json!({"edit_curve":request})).unwrap();
    assert_eq!(reply["edit_curve"]["handles"], request["positions"]);
    assert_eq!([ids[1], ids[2]].map(|id| at(&s, id)), [[-10.0, 0.0, 3.2], [0.0, 0.0, 2.2]]);
    // The next preview starts from the source again: 6.4 mm, not 3.2 + 6.4.
    s.execute("form.prototype.tool.preview", &json!({"edit_curve":higher})).unwrap();
    assert_eq!([ids[1], ids[2]].map(|id| at(&s, id)), [[-10.0, 0.0, 6.4], [0.0, 0.0, 4.4]]);
    s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
    assert_eq!((undo(&s), form(&s).definition()), (0, source.clone()));
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    s.execute("form.prototype.tool.preview", &json!({"edit_curve":higher})).unwrap();
    s.execute("form.prototype.tool.preview", &json!({"edit_curve":request})).unwrap();
    s.execute("form.prototype.tool.apply", &json!({})).unwrap();
    assert_eq!([ids[1], ids[2]].map(|id| at(&s, id)), [[-10.0, 0.0, 3.2], [0.0, 0.0, 2.2]]);
    assert_eq!(undo(&s), 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
    // Two operations in one preview are refused as for every tool.
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    let both = json!({"edit_curve":request,"smooth":{}});
    assert_eq!(message(s.execute("form.prototype.tool.preview", &both)), "preview exactly one Form operation");
}

#[test]
fn surface_points_follow_the_curve_and_the_cage_is_solved_for() {
    let mut s = sheet();
    let (ids, _) = row(&s, 0.0);
    // On the flat sheet each point of the row lies where its control does.
    assert_eq!(ids.iter().map(|&id| on_surface(&s, id)).collect::<Vec<_>>(), ids.iter().map(|&id| at(&s, id)).collect::<Vec<_>>());
    let request = lift_request(&mut s, 3.2, "surface");
    s.execute("form.prototype.edit_curve", &request).unwrap();
    let expected = [[-20.0, 0.0, 0.0], [-10.0, 0.0, 3.2], [0.0, 0.0, 2.2], [10.0, 0.0, 0.0], [20.0, 0.0, 0.0]];
    assert_eq!(ids.iter().map(|&id| on_surface(&s, id)).collect::<Vec<_>>(), expected);
    // A point of the surface is an average of its control and the controls around it, most of
    // which stay at 0: the control of the lifted point went further than its 3.2 mm.
    assert!(at(&s, ids[1])[2] > 3.7, "{:?}", at(&s, ids[1]));
    assert_eq!(undo(&s), 1);
    // Surface points are the default.
    s.execute("form.prototype.undo", &json!({})).unwrap();
    let mut default = request.clone();
    default.as_object_mut().unwrap().remove("points");
    s.execute("form.prototype.edit_curve", &default).unwrap();
    assert_eq!(ids.iter().map(|&id| on_surface(&s, id)).collect::<Vec<_>>(), expected);
}

#[test]
fn the_mirror_side_follows_and_the_handles_of_a_chain_across_the_plane_meet_in_the_middle() {
    let mut s = sheet();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let steps = undo(&s);
    // A chain on one side, along y at x = 10: its mirror image at x = -10 takes the same shape.
    let (ids, edges) = chain(&s, &[-20.0, -10.0, 0.0, 10.0, 20.0].map(|y| [10.0, y]));
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":4,"points":"control"})).unwrap();
    let request = json!({"edges":edges,"positions":lifted(&fit, 10.0, -10.0, 3.2),"points":"control"});
    s.execute("form.prototype.edit_curve", &request).unwrap();
    let heights = [0.0, 3.2, 2.2, 0.0, 0.0];
    assert_eq!(ids.iter().map(|&id| at(&s, id)[2]).collect::<Vec<_>>(), heights);
    let mirrored: Vec<f64> = [-20.0, -10.0, 0.0, 10.0, 20.0].iter().map(|&y| at(&s, id(&s, -10.0, y))[2]).collect();
    assert_eq!(mirrored, heights);
    assert_eq!(undo(&s), steps + 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // A chain across the plane is its own mirror image, and so are its handles: the one at
    // x = -10 given 3.2 mm higher than its mirror image at x = 10, the two meet at their mean,
    // 1.6 mm, and that curve is the one told. Its points follow it: the handles' own by 1.6 mm,
    // the point on the plane by 11/16 of both, 2.2 mm.
    let (ids, _) = row(&s, 0.0);
    let request = lift_request(&mut s, 3.2, "control");
    let reply = s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!(reply["edit_curve"]["stations"], json!([0, 1, 3, 4]));
    assert_eq!(listed(&reply, "handles").iter().map(|handle| rounded(*handle)[2]).collect::<Vec<_>>(), [0.0, 1.6, 1.6, 0.0]);
    assert_eq!(ids.iter().map(|&id| at(&s, id)[2]).collect::<Vec<_>>(), [0.0, 1.6, 2.2, 1.6, 0.0]);
    // Both given alike stay as given: the handles 3.2 mm up, the point on the plane 4.4 mm.
    s.execute("form.prototype.undo", &json!({})).unwrap();
    let mut both = listed(&reply, "handles");
    (both[1].z, both[2].z) = (3.2, 3.2);
    let request = json!({"edges":request["edges"],"positions":both.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>(),"points":"control"});
    s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!(ids.iter().map(|&id| at(&s, id)[2]).collect::<Vec<_>>(), [0.0, 3.2, 4.4, 3.2, 0.0]);
    // Five handles would put the middle one on the plane: the chain has a point there.
    s.execute("form.prototype.undo", &json!({})).unwrap();
    let reply = s.execute("form.prototype.edit_curve", &json!({"edges":request["edges"],"points":"control"})).unwrap();
    assert_eq!(reply["edit_curve"]["stations"], json!([0, 1, 2, 3, 4]));
}

#[test]
fn frozen_points_of_the_chain_stay_and_a_chain_of_frozen_points_is_refused() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    let request = lift_request(&mut s, 3.2, "control");
    s.execute("form.prototype.freeze", &json!({"vertices":[ids[2]]})).unwrap();
    let reply = s.execute("form.prototype.edit_curve", &request).unwrap();
    // The middle point is frozen: it is told, and stays, and the handle's point goes its 3.2 mm.
    assert_eq!(reply["edit_curve"]["held"], json!([ids[2]]));
    assert_eq!(ids.iter().map(|&id| at(&s, id)[2]).collect::<Vec<_>>(), [0.0, 3.2, 0.0, 0.0, 0.0]);
    assert_eq!(reply["frozen"], json!([ids[2]]));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    s.execute("form.prototype.freeze", &json!({"edges":edges})).unwrap();
    let before = form(&s).inspect();
    assert_eq!(
        message(s.execute("form.prototype.edit_curve", &request)),
        "every point of the chain is held: frozen points and the rim of a Form Surface stay where they are; unfreeze points to edit them"
    );
    assert_eq!(form(&s).inspect(), before);
}

/// Freezing holds the control point, not the surface, in Edit by Curve as in every edit: the
/// frozen middle point of the row is told as held and its control stays where it is, to the bit,
/// while the surface there follows the controls moved beside it.
///
/// A point of the evaluated Form inside the flat sheet is (16 × its control + 4 × each of the
/// four beside it + each of the four diagonal ones) / 36, and the rows beside the chain stay.
/// With surface points, the point at x = -10 needs its control 9/4 of its 3.2 mm up, 7.2 mm, and
/// a ninth of that, 0.8 mm, lifts the surface at the frozen point. With control points the
/// control goes its 3.2 mm, which lifts the point of the surface by 4/9 of it and the surface at
/// the frozen point by 1/9: 1.422222 and 0.355556 mm. Those are the points of the limit surface,
/// which the display level (1, 2 or 3 here) does not change.
#[test]
fn a_frozen_point_keeps_its_control_and_the_surface_there_follows_its_neighbours() {
    for (levels, points, controls, surface) in [
        (1, "surface", [0.0, 7.2, 0.0, 0.0, 0.0], [0.0, 3.2, 0.8, 0.0, 0.0]),
        (2, "surface", [0.0, 7.2, 0.0, 0.0, 0.0], [0.0, 3.2, 0.8, 0.0, 0.0]),
        (3, "surface", [0.0, 7.2, 0.0, 0.0, 0.0], [0.0, 3.2, 0.8, 0.0, 0.0]),
        (1, "control", [0.0, 3.2, 0.0, 0.0, 0.0], [0.0, 1.422222, 0.355556, 0.0, 0.0]),
    ] {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":levels})).unwrap();
        let (ids, _) = row(&s, 0.0);
        let request = lift_request(&mut s, 3.2, points);
        s.execute("form.prototype.freeze", &json!({"vertices":[ids[2]]})).unwrap();
        let frozen = form(&s).control_positions()[ids[2]];
        let reply = s.execute("form.prototype.edit_curve", &request).unwrap();
        let case = format!("{points}, {levels} levels");
        assert_eq!(reply["edit_curve"]["held"], json!([ids[2]]), "{case}");
        assert_eq!(form(&s).control_positions()[ids[2]], frozen, "{case}");
        assert_eq!(ids.iter().map(|&id| at(&s, id)[2]).collect::<Vec<_>>(), controls, "{case}");
        assert_eq!(ids.iter().map(|&id| on_surface(&s, id)[2]).collect::<Vec<_>>(), surface, "{case}");
    }
}

#[test]
fn the_rim_of_a_form_surface_stays() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
    let base = s.model.state().bodies[0].body.clone();
    let top = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
    s.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
    // Three by three guides: 4 is the one inside, the others lie on the rim of the face.
    let original = form(&s).control_positions();
    let surface = form(&s).surface.vertices.clone();
    let through = json!({"edges":[[3, 4], [4, 5]],"handles":3,"points":"control"});
    let fit = s.execute("form.prototype.edit_curve", &through).unwrap();
    assert_eq!(fit["edit_curve"]["held"], json!([3, 5]));
    assert_eq!(fit["edit_curve"]["stations"], json!([0, 1, 2]));
    let mut handles: Vec<[f64; 3]> = serde_json::from_value(fit["edit_curve"]["handles"].clone()).unwrap();
    // All three handles up by 1 mm: the inner guide goes, the two on the rim stay.
    for handle in &mut handles {
        handle[2] += 1.0;
    }
    s.execute("form.prototype.edit_curve", &json!({"edges":[[3, 4], [4, 5]],"positions":handles,"points":"control"})).unwrap();
    let after = form(&s).control_positions();
    assert!(after[4].dist(original[4] + Vec3::Z) < 1e-9, "{:?}", after[4]);
    assert!((0..9).filter(|&id| id != 4).all(|id| after[id] == original[id]));
    // The rim is the face's: its points of the evaluated Form stay too, whatever the guide does.
    let moved: Vec<f64> = (0..9).map(|id| form(&s).surface.vertices[id].dist(surface[id])).collect();
    assert!(moved[4] > 0.1 && (0..9).filter(|&id| id != 4).all(|id| moved[id] < 1e-9), "{moved:?}");
    // A chain along the rim has no point to move.
    let before = form(&s).inspect();
    assert_eq!(
        message(s.execute("form.prototype.edit_curve", &json!({"edges":[[0, 1], [1, 2]],"handles":3}))),
        "every point of the chain is held: frozen points and the rim of a Form Surface stay where they are; unfreeze points to edit them"
    );
    assert_eq!(form(&s).inspect(), before);
}

/// The ring of eight points about the centre of the sheet: a square of side 20 mm with the
/// middles of its sides, 10 mm apart. Four handles sit at the corners (the chain starts at its
/// lowest point, a corner) and make a uniform periodic cubic spline, which passes the middle of
/// a side at 19/32 of each of the two handles beside it and -3/32 of each of the two across:
/// 1.375 times as far from the centre as the square's side is. The least squares over a factor
/// f on the handles, corners at f * (10, 10) and middles at 1.375 f * 10, give
/// 1600 (f - 1) + 1100 (1.375 f - 1) = 0, f = 2700 / 3112.5 = 0.86746988: corners at
/// 8.674699 mm, middles at 1.375 f * 10 = 11.927711 mm.
#[test]
fn a_ring_of_edges_is_a_closed_chain_on_a_closed_curve() {
    let mut s = sheet();
    let places = [[-10.0, -10.0], [0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [-10.0, 10.0], [-10.0, 0.0]];
    let (ids, mut edges) = chain(&s, &places);
    edges.push([ids[7], ids[0]]);
    let before = form(&s).inspect();
    // A handle for each point: the curve passes through them all, and nothing moves.
    let reply = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":8,"points":"control"})).unwrap();
    let curve = &reply["edit_curve"];
    assert_eq!(curve["closed"], true);
    assert_eq!(curve["stations"], json!([0, 1, 2, 3, 4, 5, 6, 7]));
    let order: Vec<usize> = serde_json::from_value(curve["vertices"].clone()).unwrap();
    assert_eq!(order[0], *ids.iter().min().unwrap());
    assert_eq!(order.iter().copied().collect::<std::collections::BTreeSet<_>>(), ids.iter().copied().collect());
    let drawn: Vec<[f64; 3]> = serde_json::from_value(curve["curve"].clone()).unwrap();
    assert_eq!((drawn.len(), drawn[0]), (97, drawn[96]));
    assert_eq!(form(&s).inspect(), before);
    // Without a count a closed chain gets six handles: 8/6 points apart, to the nearest point.
    // The curve does not pass through the eight points, and they keep their offsets from it.
    let reply = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"points":"control"})).unwrap();
    assert_eq!(reply["edit_curve"]["stations"], json!([0, 1, 3, 4, 5, 7]));
    assert_eq!((undo(&s), form(&s).inspect()), (0, before.clone()));
    // Four handles, at f of the corners, and still nothing moves.
    let start = at(&s, order[0]);
    assert_eq!([start[0].abs(), start[1].abs()], [10.0, 10.0]);
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":4,"points":"control"})).unwrap();
    let handles: Vec<[f64; 3]> = serde_json::from_value(fit["edit_curve"]["handles"].clone()).unwrap();
    assert_eq!(
        rounded(Vec3::new(handles[0][0], handles[0][1], handles[0][2])),
        [start[0], start[1], 0.0].map(|v| (v * 0.867_469_88 * 1e6).round() / 1e6 + 0.0)
    );
    assert_eq!((undo(&s), form(&s).inspect()), (0, before));
    // Put onto the curve, the points go to where it passes: one edit.
    s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":4,"points":"control","on_curve":true})).unwrap();
    for (&id, [x, y]) in ids.iter().zip(places) {
        let to = if x != 0.0 && y != 0.0 { 0.867_469_88 } else { 1.192_771_08 };
        assert_eq!(at(&s, id), [x * to, y * to, 0.0].map(|v: f64| (v * 1e6).round() / 1e6 + 0.0));
    }
    assert_eq!(undo(&s), 1);
}

/// The row at y = 0 with its second and fourth point lifted by 1 mm: a zigzag of five points,
/// evenly spaced along the chain. The curve of two handles is the straight line nearest the five
/// points, which by the symmetry of the zigzag is level, at the mean of 0, 1, 0, 1 and 0: 0.4 mm.
#[test]
fn the_fitted_curve_moves_nothing_and_on_request_the_points_go_onto_it() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    s.execute("form.prototype.set_vertices", &json!({"vertices":[ids[1], ids[3]],"positions":[[-10, 0, 1], [10, 0, 1]]})).unwrap();
    let heights = |s: &Session| ids.iter().map(|&id| at(s, id)[2]).collect::<Vec<_>>();
    let (steps, source) = (undo(&s), form(&s).definition());
    // Fewer handles than points: the curve leaves the chain, and the chain stays.
    let line = json!({"edges":edges,"handles":2,"points":"control"});
    let fit = s.execute("form.prototype.edit_curve", &line).unwrap();
    assert_eq!(fit["edit_curve"]["stations"], json!([0, 4]));
    let mut handles: Vec<[f64; 3]> = serde_json::from_value(fit["edit_curve"]["handles"].clone()).unwrap();
    handles.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(handles.iter().map(|&[x, y, z]| rounded(Vec3::new(x, y, z))).collect::<Vec<_>>(), [[-20.0, 0.0, 0.4], [20.0, 0.0, 0.4]]);
    assert_eq!((undo(&s), form(&s).definition()), (steps, source.clone()));
    // The tool opened and applied without a drag: no edit, and nothing to undo.
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    s.execute("form.prototype.tool.preview", &json!({"edit_curve":line})).unwrap();
    s.execute("form.prototype.tool.apply", &json!({})).unwrap();
    assert_eq!((undo(&s), form(&s).definition()), (steps, source.clone()));
    // The handle at x = -20 lifted by 1.6 mm lifts the line by 1.6, 1.2, 0.8, 0.4 and 0 mm along
    // the row, and each point by as much from where it is.
    let request = json!({"edges":edges,"positions":lifted(&fit, -20.0, 0.0, 1.6),"points":"control"});
    s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!(heights(&s), [1.6, 2.2, 0.8, 1.4, 0.0]);
    assert_eq!(undo(&s), steps + 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // On request the points go onto the line: the zigzag is flat at 0.4 mm, in one edit.
    let onto = json!({"edges":edges,"handles":2,"points":"control","on_curve":true});
    s.execute("form.prototype.edit_curve", &onto).unwrap();
    assert_eq!(heights(&s), [0.4; 5]);
    assert_eq!(undo(&s), steps + 1);
    // They are on it now: once more changes nothing.
    let flat = form(&s).definition();
    s.execute("form.prototype.edit_curve", &onto).unwrap();
    assert_eq!((undo(&s), form(&s).definition()), (steps + 1, flat));
    // Onto the line through given handles as well: the one lifted at x = -20, which is at 2 mm
    // there and at 0.4 mm at x = 20, 0.4 mm lower with each point.
    s.execute("form.prototype.undo", &json!({})).unwrap();
    let lifted_onto = json!({"edges":edges,"positions":request["positions"],"points":"control","on_curve":true});
    s.execute("form.prototype.edit_curve", &lifted_onto).unwrap();
    assert_eq!(heights(&s), [2.0, 1.6, 1.2, 0.8, 0.4]);
}

/// Surface points are solved for, at most 256 at a time, and the symmetry partners of the
/// chain's points are solved for with them. A sheet of 16 by 16 faces of 10 mm has 17 by 17
/// points; the chain runs up and down the 8 columns of its side x > 0, from x = 10 to x = 80,
/// stepping over to the next column at the sheet's rim: 8 times 17 are 136 points.
#[test]
fn a_long_chain_is_refused_with_its_count_and_its_symmetry_partners() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[160,160,1],"segments":[16,16,1],"levels":1})).unwrap();
    let places: Vec<[f64; 2]> = (0..8_i32)
        .flat_map(|column| {
            (0..17_i32).map(move |step| {
                let row = if column % 2 == 0 { step } else { 16 - step };
                [10.0 + 10.0 * f64::from(column), -80.0 + 10.0 * f64::from(row)]
            })
        })
        .collect();
    let (ids, edges) = chain(&s, &places);
    assert_eq!(ids.len(), 136);
    // Two handles: a straight line, which weighs its first handle 1 at the chain's first point
    // and 0 at its last. That handle lifted by 3 mm lifts the first point by 3 mm, and the last
    // not at all.
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":2})).unwrap();
    assert_eq!(undo(&s), 0);
    let order: Vec<usize> = serde_json::from_value(fit["edit_curve"]["vertices"].clone()).unwrap();
    let mut handles: Vec<[f64; 3]> = serde_json::from_value(fit["edit_curve"]["handles"].clone()).unwrap();
    handles[0][2] += 3.0;
    let request = json!({"edges":edges,"positions":handles});
    // 136 points alone are solved for.
    s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!([order[0], order[135]].map(|id| on_surface(&s, id)[2]), [3.0, 0.0]);
    assert_eq!(undo(&s), 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // With their mirror images on the side x < 0 they are 272.
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let before = form(&s).inspect();
    assert_eq!(
        message(s.execute("form.prototype.edit_curve", &request)),
        "surface edits require 1..256 matching vertices and positions; the chain has 136 points to move, 272 with their symmetry partners"
    );
    assert_eq!(form(&s).inspect(), before);
}

/// A wall drawn up from a side of a hole in a refined sheet has two points of its own, its upper
/// rim, which move only together. A chain over them is refused, alone or with points of the Form.
#[test]
fn a_chain_over_the_rim_of_a_trim_wall_is_refused_in_words() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
    s.execute("form.prototype.refine", &json!({"faces":[5],"counts":[2,2]})).unwrap();
    let hole = form(&s).logical.faces[16].clone();
    s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[16]})).unwrap();
    let hierarchy = form(&s).hierarchy.as_ref().unwrap();
    let side = hole
        .iter()
        .zip(hole.iter().cycle().skip(1))
        .find_map(|(&a, &b)| hierarchy.trim_attachments(&[[a, b]]).ok()?.into_iter().find(|t| t.root == 5).map(|t| t.edge))
        .unwrap();
    s.execute("form.prototype.extrude_drag", &json!({"edges":[side],"displacement":[0,0,2]})).unwrap();
    let wall = form(&s).cage.points.len();
    assert!(form(&s).hierarchy.as_ref().unwrap().has_trim_wall() && form(&s).logical.points.len() == wall + 2 && form(&s).selectable_control(wall));
    // The foot of the first rim point: the end of the hole's side 2 mm below it.
    let points = form(&s).control_positions();
    let foot = side.into_iter().find(|&foot| points[wall].dist(points[foot] + Vec3::Z * 2.0) < 1e-9).unwrap();
    let before = form(&s).inspect();
    for edges in [json!([[wall, wall + 1]]), json!([[foot, wall]]), json!([side, [foot, wall]]), json!([side, [foot, wall], [wall, wall + 1]])] {
        for points in ["control", "surface"] {
            assert_eq!(
                message(s.execute("form.prototype.edit_curve", &json!({"edges":edges,"points":points}))),
                "the chain runs along the rim of a trim wall, which moves only as a whole: select edges of the Form itself",
                "{edges} {points}"
            );
            assert_eq!(form(&s).inspect(), before);
        }
    }
    // The side of the hole itself is a chain of the Form: it takes its curve.
    let reply = s.execute("form.prototype.edit_curve", &json!({"edges":[side],"points":"control"})).unwrap();
    assert_eq!(reply["edit_curve"]["stations"], json!([0, 1]));
}

/// A Form of one face: the ring of its four edges is every point it has. The points go where the
/// curve says, one alone or all four at once.
#[test]
fn a_chain_of_every_point_of_the_form_goes_where_its_curve_says() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[20,20,1],"segments":[1,1,1],"levels":1})).unwrap();
    let places = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
    let (ids, mut edges) = chain(&s, &places);
    edges.push([ids[3], ids[0]]);
    assert_eq!(form(&s).control_positions().len(), 4);
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":4,"points":"control"})).unwrap();
    assert_eq!((fit["edit_curve"]["closed"].clone(), undo(&s)), (json!(true), 0));
    // A handle for each point. One lifted by 3 mm: its point alone, and the Form is not moved or
    // stretched as a whole to follow it.
    let request = json!({"edges":edges,"positions":lifted(&fit, -10.0, -10.0, 3.0),"points":"control"});
    s.execute("form.prototype.edit_curve", &request).unwrap();
    let now = |s: &Session| ids.iter().map(|&id| at(s, id)).collect::<Vec<_>>();
    assert_eq!(now(&s), [[-10.0, -10.0, 3.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0]]);
    assert_eq!(undo(&s), 1);
    // All four by 5 mm along X and 2 mm up: every point by as much, in one more edit.
    let mut handles: Vec<[f64; 3]> = serde_json::from_value(request["positions"].clone()).unwrap();
    for handle in &mut handles {
        handle[0] += 5.0;
        handle[2] += 2.0;
    }
    s.execute("form.prototype.edit_curve", &json!({"edges":edges,"positions":handles,"points":"control"})).unwrap();
    assert_eq!(now(&s), [[-5.0, -10.0, 5.0], [15.0, -10.0, 2.0], [15.0, 10.0, 2.0], [-5.0, 10.0, 2.0]]);
    assert_eq!(undo(&s), 2);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(now(&s), [[-10.0, -10.0, 3.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0]]);
}

/// One corner of the Form of one face frozen, and all four handles moved by 5 mm along X and 2 mm
/// up: the three free points go as far, the frozen one stays, and the Form is not moved as a
/// whole to follow them.
#[test]
fn a_frozen_point_of_a_chain_of_every_point_stays_and_the_form_keeps_its_place() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[20,20,1],"segments":[1,1,1],"levels":1})).unwrap();
    let (ids, mut edges) = chain(&s, &[[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]]);
    edges.push([ids[3], ids[0]]);
    s.execute("form.prototype.freeze", &json!({"vertices":[ids[0]]})).unwrap();
    let (steps, placement) = (undo(&s), form(&s).inspect()["placement"].clone());
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":4,"points":"control"})).unwrap();
    let handles: Vec<[f64; 3]> = listed(&fit, "handles").iter().map(|p| [p.x + 5.0, p.y, p.z + 2.0]).collect();
    let reply = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"positions":handles,"points":"control"})).unwrap();
    assert_eq!(reply["edit_curve"]["held"], json!([ids[0]]));
    assert_eq!(ids.iter().map(|&id| at(&s, id)).collect::<Vec<_>>(), [[-10.0, -10.0, 0.0], [15.0, -10.0, 2.0], [15.0, 10.0, 2.0], [-5.0, 10.0, 2.0]]);
    assert_eq!((undo(&s), form(&s).inspect()["placement"].clone()), (steps + 1, placement));
}

/// The ring of eight points about the centre of the sheet is its own mirror image in the plane
/// x = 0, which passes through two of its points. Its handles lie alike on both sides of the
/// plane and are mirror images of each other, so the curve is its own mirror image, and the
/// points that go onto it are on it: the symmetry has nothing to pull back.
///
/// Four handles are at the four corners, as without symmetry. Six are at the corners and the two
/// points on the plane. Five are at one point on the plane, the two points beside the ring's
/// middle (x = -10 and 10, y = 0), and the two corners across from the first.
#[test]
fn a_ring_across_the_mirror_plane_goes_onto_a_curve_that_is_its_own_mirror_image() {
    for count in [4_usize, 5, 6] {
        let case = format!("{count} handles");
        let mut s = sheet();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let (ids, edges) = ring(&s);
        let steps = undo(&s);
        let before = form(&s).control_positions();
        let request = json!({"edges":edges,"handles":count,"points":"control","on_curve":true});
        let reply = s.execute("form.prototype.edit_curve", &request).unwrap();
        assert_eq!(undo(&s), steps + 1, "{case}");
        let (order, stations) = told(&reply);
        let mut at_handles: Vec<[f64; 3]> = stations.iter().map(|&station| rounded(before[order[station]])).collect();
        at_handles.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let on_plane = at_handles.iter().find(|place| place[0] == 0.0).map_or(0.0, |place| place[1]);
        let expected: Vec<[f64; 3]> = match count {
            4 => vec![[-10.0, -10.0, 0.0], [-10.0, 10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0]],
            5 => vec![[-10.0, -on_plane, 0.0], [-10.0, 0.0, 0.0], [0.0, on_plane, 0.0], [10.0, -on_plane, 0.0], [10.0, 0.0, 0.0]],
            _ => vec![[-10.0, -10.0, 0.0], [-10.0, 10.0, 0.0], [0.0, -10.0, 0.0], [0.0, 10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0]],
        };
        let mut expected = expected;
        expected.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(at_handles, expected, "{case}");
        assert_mirrored(&listed(&reply, "handles"), &case);
        assert_on_curve(&s, &reply, &case);
        let now = |s: &Session| ids.iter().map(|&id| form(s).control_positions()[id]).collect::<Vec<_>>();
        assert_mirrored(&now(&s), &case);
        let again = s.execute("form.prototype.edit_curve", &request).unwrap();
        if count == 4 {
            // The curve through the corners nearest the ring has them at 72/83 of their places,
            // 8.674699 mm, and the points between at 1.375 times as far out, 11.927711 mm (the
            // kernel's test derives both).
            let (corner, between) = (8.674699, 11.927711);
            let expected = [
                [-corner, -corner],
                [0.0, -between],
                [corner, -corner],
                [between, 0.0],
                [corner, corner],
                [0.0, between],
                [-corner, corner],
                [-between, 0.0],
            ];
            assert_eq!(ids.iter().map(|&id| at(&s, id)).collect::<Vec<_>>(), expected.map(|[x, y]| [x, y, 0.0]));
            // The points lie as evenly along that curve as they did along the ring: fitted again
            // it is the same curve, and nothing moves.
            assert_eq!(undo(&s), steps + 1);
        } else {
            // Handles that are not spread evenly: the points now lie otherwise along the chain
            // than before, the curve fitted to them is another, and it moves them once more, as
            // it would without symmetry. They are on that curve again, and mirror images still.
            assert_eq!(undo(&s), steps + 2, "{case}");
            assert_mirrored(&listed(&again, "handles"), &case);
            assert_on_curve(&s, &again, &case);
            assert_mirrored(&now(&s), &case);
        }
    }
}

/// The handles of a ring that is its own mirror image stay mirror images of each other. One given
/// 3.2 mm higher than its mirror image: the two meet at their mean, 1.6 mm. Both given alike stay
/// as given. A handle on the plane given beside it goes back onto it. The curve told is the one
/// through those handles, and the points follow it.
#[test]
fn the_handles_of_a_mirrored_ring_stay_mirror_images() {
    let positions = |handles: &[Vec3]| json!(handles.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>());
    for count in [4_usize, 5, 6] {
        let mut s = sheet();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let (ids, edges) = ring(&s);
        let steps = undo(&s);
        let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":count,"points":"control"})).unwrap();
        // The fitted curve moves nothing.
        assert_eq!(undo(&s), steps, "{count} handles");
        let rest = listed(&fit, "handles");
        assert_mirrored(&rest, &format!("{count} handles fitted"));
        let lifted = rest.iter().position(|handle| handle.x > 1.0).unwrap();
        let image = rest.iter().position(|handle| handle.dist(Vec3::new(-rest[lifted].x, rest[lifted].y, rest[lifted].z)) < 1e-9).unwrap();
        let mut given = rest.clone();
        given[lifted].z += 3.2;
        for on_curve in [false, true] {
            let case = format!("{count} handles, on the curve: {on_curve}");
            let reply = s
                .execute("form.prototype.edit_curve", &json!({"edges":edges,"positions":positions(&given),"points":"control","on_curve":on_curve}))
                .unwrap();
            let handles = listed(&reply, "handles");
            assert!((handles[lifted].z - 1.6).abs() < 1e-9 && (handles[image].z - 1.6).abs() < 1e-9, "{case}: {handles:?}");
            assert_mirrored(&handles, &case);
            // Each handle's own point goes as far as its handle has gone, or onto the handle.
            let (order, stations) = told(&reply);
            let places = form(&s).control_positions();
            assert!([lifted, image].iter().all(|&handle| (places[order[stations[handle]]].z - 1.6).abs() < 1e-9), "{case}");
            assert_mirrored(&ids.iter().map(|&id| places[id]).collect::<Vec<_>>(), &case);
            if on_curve {
                assert_on_curve(&s, &reply, &case);
            }
            assert_eq!(undo(&s), steps + 1, "{case}");
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }
        given[image].z += 3.2;
        let reply = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"positions":positions(&given),"points":"control"})).unwrap();
        let handles = listed(&reply, "handles");
        assert!((handles[lifted].z - 3.2).abs() < 1e-9 && (handles[image].z - 3.2).abs() < 1e-9, "{count} handles: {handles:?}");
        s.execute("form.prototype.undo", &json!({})).unwrap();
        if let Some(on_plane) = rest.iter().position(|handle| handle.x.abs() < 1e-9) {
            let mut given = rest.clone();
            given[on_plane] += Vec3::new(2.0, 0.0, 1.0);
            let reply = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"positions":positions(&given),"points":"control"})).unwrap();
            let handle = listed(&reply, "handles")[on_plane];
            assert!(handle.dist(rest[on_plane] + Vec3::new(0.0, 0.0, 1.0)) < 1e-9, "{count} handles: {handle:?}");
        } else {
            assert_eq!(count, 4);
        }
    }
}

/// A chain that holds symmetry partners of its own points but is not its own mirror image has no
/// handles that lie alike on both sides: refused in words. The row from x = -20 to x = 10 has the
/// partners at -10 and 10, and the partner of its end at -20 is off it. The ring without its last
/// edge has the partner of every point, but the image of the missing edge is on it.
#[test]
fn a_chain_with_partners_that_is_not_its_own_mirror_image_is_refused_in_words() {
    let mut s = sheet();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let (_, row) = chain(&s, &[-20.0, -10.0, 0.0, 10.0].map(|x| [x, 0.0]));
    let (_, mut open) = ring(&s);
    open.pop();
    let before = form(&s).inspect();
    for edges in [row, open] {
        for points in ["control", "surface"] {
            assert_eq!(
                message(s.execute("form.prototype.edit_curve", &json!({"edges":edges,"points":points}))),
                "subdivision: the chain has points on both sides of the symmetry but is not its own mirror image: select the edges of one side, the other side follows",
                "{edges:?} {points}"
            );
            assert_eq!(form(&s).inspect(), before);
        }
    }
}

/// The sheet with four sectors about Z: a quarter turn takes the ring about its centre onto
/// itself, two points on. Its handles lie alike in every sector, four or eight of them, and are
/// turned copies of each other.
#[test]
fn a_ring_about_the_axis_of_a_circular_form_takes_handles_alike_in_every_sector() {
    let mut s = sheet();
    s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":4})).unwrap();
    let (ids, edges) = ring(&s);
    let steps = undo(&s);
    // Six handles, the usual number around a ring, do not go into four sectors: four it is.
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"points":"control"})).unwrap();
    assert_eq!((fit["edit_curve"]["stations"].clone(), undo(&s)), (json!([0, 2, 4, 6]), steps));
    assert_eq!(
        message(s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":6,"points":"control"}))),
        "subdivision: form cage: invalid input: a ring that its symmetry turns onto itself takes as many handles as the symmetry has sectors, or a multiple of them; with more than 16 sectors select the edges of one sector"
    );
    // One handle given 3.2 mm higher than its three turned copies: the four meet at 0.8 mm, and
    // their points go as far.
    let mut given = listed(&fit, "handles");
    given[0].z += 3.2;
    let request = json!({"edges":edges,"positions":given.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>(),"points":"control"});
    let reply = s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!(listed(&reply, "handles").iter().map(|handle| rounded(*handle)[2]).collect::<Vec<_>>(), [0.8; 4]);
    let (order, stations) = told(&reply);
    assert_eq!(stations.iter().map(|&station| at(&s, order[station])[2]).collect::<Vec<_>>(), [0.8; 4]);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // Onto the fitted curve. The chain is counted from a corner, so the handles are at the
    // corners: at 72/83 of them, 8.674699 mm, and the points between 1.375 times as far out,
    // 11.927711 mm, as on the ring across a mirror plane.
    let request = json!({"edges":edges,"points":"control","on_curve":true});
    let reply = s.execute("form.prototype.edit_curve", &request).unwrap();
    let (corner, between) = (8.674699, 11.927711);
    let expected = [
        [-corner, -corner],
        [0.0, -between],
        [corner, -corner],
        [between, 0.0],
        [corner, corner],
        [0.0, between],
        [-corner, corner],
        [-between, 0.0],
    ];
    assert_eq!(ids.iter().map(|&id| at(&s, id)).collect::<Vec<_>>(), expected.map(|[x, y]| [x, y, 0.0]));
    assert_on_curve(&s, &reply, "four sectors");
    // Again: the same curve, and nothing moves.
    s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!(undo(&s), steps + 1);
}

#[test]
fn a_refined_form_takes_the_curve_too() {
    let mut s = sheet();
    // A face away from the row refined: the Form now edits through its hierarchy.
    let corners = [id(&s, 10.0, 10.0), id(&s, 20.0, 20.0)];
    let face = form(&s).logical.faces.iter().position(|face| corners.iter().all(|id| face.contains(id))).unwrap();
    s.execute("form.prototype.refine", &json!({"faces":[face]})).unwrap();
    assert!(form(&s).hierarchy.is_some());
    let steps = undo(&s);
    let (ids, edges) = row(&s, -10.0);
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":4,"points":"control"})).unwrap();
    assert_eq!(undo(&s), steps);
    let request = json!({"edges":edges,"positions":lifted(&fit, -10.0, -10.0, 3.2),"points":"control"});
    s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!(ids.iter().map(|&id| at(&s, id)[2]).collect::<Vec<_>>(), [0.0, 3.2, 2.2, 0.0, 0.0]);
    assert_eq!(undo(&s), steps + 1);
}

#[test]
fn the_edited_chain_is_saved_with_the_form_and_edits_again_when_reopened() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    let request = lift_request(&mut s, 3.2, "control");
    s.execute("form.prototype.edit_curve", &request).unwrap();
    let source = form(&s).definition();
    let finish = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
    let feature = finish["feature"].as_u64().unwrap();
    let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
    let mut s = Session::new(solidcraft_io::read_design(&saved).unwrap());
    s.execute("form.edit", &json!({"feature":feature})).unwrap();
    assert_eq!(form(&s).definition(), source);
    assert_eq!([ids[1], ids[2]].map(|id| at(&s, id)), [[-10.0, 0.0, 3.2], [0.0, 0.0, 2.2]]);
    // The curve is not saved with the Form: it is fitted anew. A handle for each point passes
    // through the chain as it was saved, and moves nothing.
    let fit = s.execute("form.prototype.edit_curve", &json!({"edges":edges,"handles":5,"points":"control"})).unwrap();
    assert_eq!(form(&s).definition(), source);
    // Each handle moves its own point alone: the two lifted ones lowered make the row flat again.
    let lowered = json!({"edit_curve":{"handles":lifted(&fit, -10.0, 0.0, -3.2)}});
    let request = json!({"edges":edges,"positions":lifted(&lowered, 0.0, 0.0, -2.2),"points":"control"});
    s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!(ids.iter().map(|&id| at(&s, id)[2]).collect::<Vec<_>>(), [0.0; 5]);
}

#[test]
fn what_is_not_one_chain_or_no_curve_is_refused_in_words() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    let (above, upper) = row(&s, 10.0);
    let places = [[-10.0, -10.0], [0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [-10.0, 10.0], [-10.0, 0.0]];
    let (around, mut ring) = chain(&s, &places);
    ring.push([around[7], around[0]]);
    let mut branching = edges.clone();
    branching.push([ids[2], above[2]]);
    let before = form(&s).inspect();
    let invalid = "subdivision: form cage: invalid input: ";
    for (request, refusal) in [
        (json!({"edges":[]}), "subdivision: select the edges of one chain".to_owned()),
        (json!({"edges":[[ids[0], above[1]]]}), "subdivision: a selected edge is not an edge of the Form".to_owned()),
        (json!({"edges":[[ids[0], 999_999]]}), "subdivision: a selected edge is not an edge of the Form".to_owned()),
        (json!({"edges":[edges[0], edges[0]]}), "subdivision: an edge is selected twice".to_owned()),
        (
            json!({"edges":branching}),
            format!("subdivision: the selected edges branch at point {}: select one chain of edges, each point on at most two of them", ids[2]),
        ),
        (
            json!({"edges":[edges[0], upper[3]]}),
            "subdivision: the selected edges are more than one chain: select edges that join end to end".to_owned(),
        ),
        (json!({"edges":edges,"handles":6}), format!("{invalid}the chain has fewer points than the curve has handles")),
        (json!({"edges":edges,"handles":1}), format!("{invalid}a curve through an open chain takes 2 to 16 handles")),
        (json!({"edges":edges,"handles":17}), format!("{invalid}a curve through an open chain takes 2 to 16 handles")),
        (json!({"edges":ring,"handles":2}), format!("{invalid}a curve through a closed chain takes 3 to 16 handles")),
        (json!({"edges":edges,"positions":[[0, 0, 0]]}), format!("{invalid}a curve through an open chain takes 2 to 16 handles")),
        (
            json!({"edges":edges,"handles":4,"positions":[[-20, 0, 0], [0, 0, 5], [20, 0, 0]]}),
            "give one position for each of the 4 handles, or leave handles out".to_owned(),
        ),
        (json!({"edges":edges,"positions":[[-20, 0, 0], [0, 0, 1e9], [20, 0, 0]]}), format!("{invalid}the handles lie outside the editable range")),
    ] {
        assert_eq!(message(s.execute("form.prototype.edit_curve", &request)), refusal, "{request}");
        assert_eq!(form(&s).inspect(), before);
    }
    for request in [json!({"edges":edges,"points":"both"}), json!({"edges":edges,"count":4}), json!({"handles":4})] {
        assert!(s.execute("form.prototype.edit_curve", &request).is_err(), "{request}");
        assert_eq!(form(&s).inspect(), before);
    }
}

/// The reply of the command and of its preview carries `edit_curve`, which the output schema
/// describes.
#[test]
fn an_edit_curve_reply_and_its_preview_match_their_output_schema() {
    use crate::schema::{forms_prototype as params, output_schema_for};
    let schema = output_schema_for::<params::Reply>();
    let schema = schema.as_value();
    assert!(schema["properties"].get("edit_curve").is_some(), "{schema}");
    let mut s = sheet();
    let request = lift_request(&mut s, 3.0, "control");
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    let preview = s.execute("form.prototype.tool.preview", &json!({"edit_curve":request})).unwrap();
    s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
    let direct = s.execute("form.prototype.edit_curve", &request).unwrap();
    assert_eq!(preview["edit_curve"], direct["edit_curve"]);
    for reply in [&preview, &direct] {
        let described: Vec<&String> = schema["properties"].as_object().map(|p| p.keys().collect()).unwrap_or_default();
        let undescribed: Vec<&String> = reply.as_object().into_iter().flat_map(|o| o.keys()).filter(|k| !described.contains(k)).collect();
        assert!(undescribed.is_empty(), "{undescribed:?} of {reply} are not in the schema's {described:?}");
        assert!(crate::schema::tests::conforms(schema, schema, reply), "{reply}");
        let mut other = (*reply).clone();
        other["edit_curve"]["closed"] = json!("open");
        assert!(!crate::schema::tests::conforms(schema, schema, &other), "{}", other["edit_curve"]);
    }
}
