//! Slide Edge: the points of selected cage edges move along the cage edges beside them.
use crate::Session;
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;

const COMMAND: &str = "form.prototype.slide_edge";

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
fn undo(s: &Session) -> u64 {
    form(s).inspect()["undo"].as_u64().unwrap()
}
/// A flat sheet of 4 by 4 faces of 10 mm about the origin, as the active Form. Its faces run
/// anticlockwise seen from +Z, so an edge read toward +X has its face toward +Y.
fn sheet() -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
    s
}
/// The control of the active Form at (x, y, z).
fn id(s: &Session, [x, y, z]: [f64; 3]) -> usize {
    form(s).control_positions().iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9 && (p.z - z).abs() < 1e-9).unwrap()
}
/// Where a control is, and where its point on the surface is, to nine decimals.
fn control(s: &Session, id: usize) -> [f64; 3] {
    let p = form(s).control_positions()[id];
    [p.x, p.y, p.z].map(|v| (v * 1e9).round() / 1e9 + 0.0)
}
fn shown(s: &Session, id: usize) -> [f64; 3] {
    let p = form(s).surface.vertices[id];
    [p.x, p.y, p.z].map(|v| (v * 1e7).round() / 1e7 + 0.0)
}
const XS: [f64; 5] = [-20.0, -10.0, 0.0, 10.0, 20.0];
/// The five points of the sheet's row at `y`, and its four edges read toward +X.
fn row(s: &Session, y: f64) -> ([usize; 5], Vec<[usize; 2]>) {
    let ids = XS.map(|x| id(s, [x, y, 0.0]));
    (ids, ids.windows(2).map(|pair| [pair[0], pair[1]]).collect())
}
/// The five points of the sheet's column at `x`, and its four edges read toward +Y.
fn column(s: &Session, x: f64) -> ([usize; 5], Vec<[usize; 2]>) {
    let ids = XS.map(|y| id(s, [x, y, 0.0]));
    (ids, ids.windows(2).map(|pair| [pair[0], pair[1]]).collect())
}
/// A refusal: its message, with the Form, its history and the recovery data as they were.
fn refused(s: &mut Session, params: Value) -> String {
    let before = (form(s).definition(), form(s).inspect(), crate::recovery::capture_bytes(s).unwrap());
    let message = s.execute(COMMAND, &params).unwrap_err().to_string();
    assert_eq!((form(s).definition(), form(s).inspect(), crate::recovery::capture_bytes(s).unwrap()), before, "{params}");
    message
}

#[test]
fn slide_moves_a_row_along_the_cage_edges_by_a_share_or_a_length_in_one_undo_step() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    let source = form(&s).definition();
    let history = undo(&s);
    let at_y = |s: &Session, y: f64| assert_eq!(ids.map(|id| control(s, id)), XS.map(|x| [x, y, 0.0]));
    // 30 % of the 10 mm to the row y = 10, on the side of the face that has the first edge as given.
    s.execute(COMMAND, &json!({"edges":edges,"fraction":0.3,"points":"control","path":"straight"})).unwrap();
    at_y(&s, 3.0);
    assert_eq!(undo(&s), history + 1);
    // The faces and every other point are as they were.
    let slid = form(&s).definition();
    assert_eq!(slid.cage.faces, source.cage.faces);
    assert!((0..25).filter(|id| !ids.contains(id)).all(|id| slid.cage.points[id] == source.cage.points[id]));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
    s.execute("form.prototype.redo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), slid);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // A negative amount goes to the other side, and a distance is in millimetres. On a flat sheet
    // the curve through the rows is the straight edge.
    for (amount, y) in
        [(json!({"fraction":-0.25}), -2.5), (json!({"distance":4}), 4.0), (json!({"distance":-9.5}), -9.5), (json!({"fraction":0.99}), 9.9)]
    {
        for path in ["straight", "curved"] {
            let mut params = json!({"edges":edges,"points":"control","path":path});
            params.as_object_mut().unwrap().extend(amount.as_object().unwrap().clone());
            s.execute(COMMAND, &params).unwrap();
            at_y(&s, y);
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }
    }
    // The first edge read the other way: positive is now toward -Y. Any edge order gives the same path.
    let mut turned: Vec<_> = edges.iter().rev().copied().collect();
    turned[0].reverse();
    s.execute(COMMAND, &json!({"edges":turned,"fraction":0.3,"points":"control"})).unwrap();
    at_y(&s, -3.0);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // Two edges of the row: their three points.
    s.execute(COMMAND, &json!({"edges":edges[1..3],"fraction":0.5,"points":"control"})).unwrap();
    assert_eq!(ids.map(|id| control(&s, id)[1]), [0.0, 5.0, 5.0, 5.0, 0.0]);
    assert_eq!(undo(&s), history + 1);
}

#[test]
fn slide_follows_the_curve_of_the_cage_unless_the_path_is_straight_or_creased() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    // The row lifted by 1 mm: the rows y = -10, 0 and 10 sample z = 1 - y²/100.
    let lifted: Vec<_> = XS.iter().map(|&x| [x, 0.0, 1.0]).collect();
    s.execute("form.prototype.set_vertices", &json!({"vertices":ids,"positions":lifted})).unwrap();
    let slide = |s: &mut Session, path: &str| {
        s.execute(COMMAND, &json!({"edges":edges,"fraction":0.5,"points":"control","path":path})).unwrap();
        let places = ids.map(|id| control(s, id));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        places
    };
    // Half the way along the parabola: z = 1 - 25/100. Along the straight edge: halfway down to 0.
    assert_eq!(slide(&mut s, "curved"), XS.map(|x| [x, 5.0, 0.75]));
    assert_eq!(slide(&mut s, "straight"), XS.map(|x| [x, 5.0, 0.5]));
    // The curve is the default.
    s.execute(COMMAND, &json!({"edges":edges,"fraction":0.5,"points":"control"})).unwrap();
    assert_eq!(ids.map(|id| control(&s, id)), XS.map(|x| [x, 5.0, 0.75]));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // A crease on the row is a ridge: its points slide down the straight edges, and the crease
    // stays on the same edges.
    s.execute("form.prototype.topology", &json!({"tool":"crease","edges":edges,"distance":2})).unwrap();
    let creases = form(&s).definition().cage.edge_creases;
    assert_eq!(creases.len(), 4);
    s.execute(COMMAND, &json!({"edges":edges,"fraction":0.5,"points":"control"})).unwrap();
    assert_eq!(ids.map(|id| control(&s, id)), XS.map(|x| [x, 5.0, 0.5]));
    assert_eq!(form(&s).definition().cage.edge_creases, creases);
}

#[test]
fn slide_of_surface_points_moves_the_shown_row_and_previews_like_any_tool() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    let source = form(&s).definition();
    // Away from its corners a flat, even sheet shows every point where its control is.
    assert_eq!(ids.map(|id| shown(&s, id)), XS.map(|x| [x, 0.0, 0.0]));
    // Surface points are the default: the shown row moves by the 4 mm. A shown point takes 4/6 of
    // its control's move and 1/6 of each neighbour's across the row, so the controls go 6 mm.
    let params = json!({"edges":edges,"distance":4});
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    s.execute("form.prototype.tool.preview", &json!({"slide_edge":params})).unwrap();
    assert_eq!(ids.map(|id| shown(&s, id)), XS.map(|x| [x, 4.0, 0.0]));
    assert_eq!(ids.map(|id| control(&s, id)), XS.map(|x| [x, 6.0, 0.0]));
    s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
    assert_eq!(undo(&s), 0);
    // Every preview starts from the Form as it was when the tool began.
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    s.execute("form.prototype.tool.preview", &json!({"slide_edge":{"edges":edges,"fraction":-0.9}})).unwrap();
    s.execute("form.prototype.tool.preview", &json!({"slide_edge":params})).unwrap();
    s.execute("form.prototype.tool.preview", &json!({"slide_edge":params})).unwrap();
    s.execute("form.prototype.tool.apply", &json!({})).unwrap();
    assert_eq!(ids.map(|id| shown(&s, id)), XS.map(|x| [x, 4.0, 0.0]));
    assert_eq!(undo(&s), 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
}

#[test]
fn slide_keeps_mirror_symmetry_and_holds_points_on_the_mirror_plane() {
    let mut s = sheet();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    // A column beside the mirror plane, read toward +Y: its face lies toward -X. Its mirror image
    // at x = -10 follows, away from the plane as well.
    let (right, edges) = column(&s, 10.0);
    let (left, _) = column(&s, -10.0);
    s.execute(COMMAND, &json!({"edges":edges,"fraction":-0.3,"points":"control"})).unwrap();
    assert_eq!(right.map(|id| control(&s, id)), XS.map(|y| [13.0, y, 0.0]));
    assert_eq!(left.map(|id| control(&s, id)), XS.map(|y| [-13.0, y, 0.0]));
    let symmetry = form(&s).symmetry.clone().expect("symmetry stays on");
    symmetry.validate_reflection(&form(&s).cage).unwrap();
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // A row across the plane slides as a whole; its point on the plane stays on it.
    let (ids, edges) = row(&s, 0.0);
    s.execute(COMMAND, &json!({"edges":edges,"distance":2.5,"points":"control"})).unwrap();
    assert_eq!(ids.map(|id| control(&s, id)), XS.map(|x| [x, 2.5, 0.0]));
    form(&s).symmetry.as_ref().unwrap().validate_reflection(&form(&s).cage).unwrap();
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // The column on the plane would leave it: nothing moves, and the slide is refused.
    let (_, edges) = column(&s, 0.0);
    for fraction in [0.3, -0.3] {
        assert_eq!(
            refused(&mut s, json!({"edges":edges,"fraction":fraction,"points":"control"})),
            "nothing moves: the points are held on the mirror plane or on the fixed rim of a Form Surface"
        );
    }
}

#[test]
fn slide_leaves_frozen_points_where_they_are() {
    let mut s = sheet();
    let (ids, edges) = row(&s, 0.0);
    s.execute("form.prototype.freeze", &json!({"vertices":[ids[2]]})).unwrap();
    s.execute(COMMAND, &json!({"edges":edges,"fraction":0.4,"points":"control"})).unwrap();
    assert_eq!(ids.map(|id| control(&s, id)[1]), [4.0, 4.0, 0.0, 4.0, 4.0]);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":ids})).unwrap();
    for points in ["control", "surface"] {
        assert_eq!(refused(&mut s, json!({"edges":edges,"fraction":0.4,"points":points})), "the selected points are frozen");
    }
}

/// A box of 40 x 20 x 20 mm with four faces along X, its faces anticlockwise seen from outside.
fn long_box() -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
    let cage = &form(&s).cage;
    // The top face from x = -20 to -10 runs anticlockwise seen from above.
    let top = cage.faces.iter().find(|face| face.iter().all(|&id| cage.points[id].z > 9.0 && cage.points[id].x < -9.0)).unwrap();
    let [a, b, c] = [top[0], top[1], top[2]].map(|id| cage.points[id]);
    assert!((b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x) > 0.0);
    s
}
/// The loop of the box around X at `x`: its four points, and its edges from the one along +Y on top.
fn ring(s: &Session, x: f64) -> ([usize; 4], Vec<[usize; 2]>) {
    let ids = [[-10.0, 10.0], [10.0, 10.0], [10.0, -10.0], [-10.0, -10.0]].map(|[y, z]| id(s, [x, y, z]));
    (ids, (0..4).map(|k| [ids[k], ids[(k + 1) % 4]]).collect())
}

#[test]
fn slide_moves_a_closed_loop_and_an_end_loop_only_onto_its_sides() {
    let mut s = long_box();
    let source = form(&s).definition();
    // On top the first edge runs toward +Y, with its face toward -X: positive slides toward the
    // loop at x = -20.
    let (ids, edges) = ring(&s, -10.0);
    let yz = [[-10.0, 10.0], [10.0, 10.0], [10.0, -10.0], [-10.0, -10.0]];
    s.execute(COMMAND, &json!({"edges":edges,"fraction":0.5,"points":"control"})).unwrap();
    assert_eq!(ids.map(|id| control(&s, id)), yz.map(|[y, z]| [-15.0, y, z]));
    assert_eq!(form(&s).definition().cage.faces, source.cage.faces);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    s.execute(COMMAND, &json!({"edges":edges,"distance":-7,"points":"control"})).unwrap();
    assert_eq!(ids.map(|id| control(&s, id)), yz.map(|[y, z]| [-3.0, y, z]));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // The loop around the end at x = -20 goes through the box's corners, where three edges meet.
    // Onto the sides each corner has its long edge; toward the end face it has none.
    let (ids, edges) = ring(&s, -20.0);
    s.execute(COMMAND, &json!({"edges":edges,"fraction":-0.2,"points":"control"})).unwrap();
    assert_eq!(ids.map(|id| control(&s, id)), yz.map(|[y, z]| [-18.0, y, z]));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(
        refused(&mut s, json!({"edges":edges,"fraction":0.2,"points":"control"})),
        format!("subdivision: point {} has no edge to slide along on that side: the selected edges turn a corner of one face there", ids[0])
    );
}

#[test]
fn slide_survives_finish_save_and_reopen() {
    let mut s = long_box();
    let (ids, edges) = ring(&s, 10.0);
    s.execute(COMMAND, &json!({"edges":edges,"distance":2,"points":"control"})).unwrap();
    let slid = form(&s).definition();
    let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
    let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
    let mut s = Session::new(solidcraft_io::read_design(&saved).unwrap());
    s.execute("form.edit", &json!({"feature":feature})).unwrap();
    assert_eq!(form(&s).definition(), slid);
    assert_eq!(ids.map(|id| control(&s, id)[0]), [8.0; 4]);
}

#[test]
fn slide_refusals_leave_the_form_history_and_recovery_unchanged() {
    let mut s = sheet();
    let (_, edges) = row(&s, 0.0);
    let (_, rim) = row(&s, -20.0);
    let amount = "give either a fraction or a distance to slide by";
    let fraction = "the fraction must be above -1 and below 1, and not 0";
    let reach = "the distance must be shorter than every edge the points slide along; the shortest is 10.000 mm";
    for (params, message) in [
        (json!({"edges":edges}), amount),
        (json!({"edges":edges,"fraction":0.3,"distance":2}), amount),
        (json!({"edges":edges,"fraction":0}), fraction),
        (json!({"edges":edges,"fraction":1}), fraction),
        (json!({"edges":edges,"fraction":-1}), fraction),
        (json!({"edges":edges,"fraction":1.5}), fraction),
        (json!({"edges":edges,"distance":0}), "the distance must be a length other than 0"),
        (json!({"edges":edges,"distance":10,"points":"control"}), reach),
        (json!({"edges":edges,"distance":-12}), reach),
        // Within a millionth of the edge is too far as well (5 nm short of 10 mm), and says the same.
        (json!({"edges":edges,"distance":9.999_995,"points":"control"}), reach),
        (json!({"edges":[],"fraction":0.3}), "subdivision: select edges to slide"),
        (json!({"edges":[edges[0],edges[0]],"fraction":0.3}), "subdivision: select distinct existing cage edges"),
        (
            json!({"edges":[edges[0],edges[2]],"fraction":0.3}),
            "subdivision: the selected edges are not connected; slide one path or one loop at a time",
        ),
        // The rim y = -20 read toward +X has its only face toward +Y.
        (
            json!({"edges":rim,"fraction":-0.3}),
            &*format!(
                "subdivision: edge {}-{} has no face on that side: it is on the Form's open boundary; slide it the other way",
                rim[3][1], rim[3][0]
            ),
        ),
        // A share so small that the points would stay within a millionth of the edge.
        (json!({"edges":edges,"fraction":1e-7}), "subdivision: form cage: invalid input: the fraction to slide by must be above 0 and below 1"),
    ] {
        assert_eq!(refused(&mut s, params), message);
    }
    for unknown in [json!({"edges":edges,"fraction":0.3,"path":"arc"}), json!({"edges":edges,"fraction":0.3,"vertices":[1]}), json!({"fraction":0.3})]
    {
        assert!(s.execute(COMMAND, &unknown).is_err());
    }
    // The rim slides inward.
    s.execute(COMMAND, &json!({"edges":rim,"fraction":0.3,"points":"control"})).unwrap();
    // Local refinement, and a dissolved seam, give the Form levels that Slide Edge does not take.
    let base = "Slide Edge requires a base cage without local refinement or dissolved seams";
    let mut refined = sheet();
    refined.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    assert_eq!(refused(&mut refined, json!({"edges":edges,"fraction":0.3})), base);
    let mut dissolved = sheet();
    dissolved.execute("form.prototype.topology", &json!({"tool":"dissolve","edges":[edges[0]]})).unwrap();
    assert_eq!(refused(&mut dissolved, json!({"edges":edges[2..],"fraction":0.3})), base);
    let mut none = Session::default();
    assert_eq!(none.execute(COMMAND, &json!({"edges":edges,"fraction":0.3})).unwrap_err().to_string(), "no Form is being edited");
}

#[test]
fn slide_moves_the_guides_of_a_form_surface_and_keeps_its_rim() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
    let base = s.model.state().bodies[0].body.clone();
    let top = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
    s.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
    // Three by three guides: 4 is the one inside, the others lie on the rim of the face. The row
    // through it ends on the rim, where the points stay; the guide inside goes half the way to the
    // rim guide beside it.
    let original = form(&s).control_positions();
    let cage_edges = form(&s).cage.edges().unwrap();
    let mut beside: Vec<_> = cage_edges.iter().filter(|edge| edge.contains(&4)).map(|&[a, b]| if a == 4 { b } else { a }).collect();
    assert_eq!(beside.len(), 4);
    // The guide beside 4 that is farthest from the first one lies opposite it: those two give the
    // row, and the other two the sides the guide inside can go to.
    let along = beside.remove(0);
    beside.sort_by(|&a, &b| original[b].dist(original[along]).total_cmp(&original[a].dist(original[along])));
    let (opposite, sides) = (beside[0], [beside[1], beside[2]]);
    let edges = [[along, 4], [4, opposite]];
    let mut slid = Vec::new();
    for fraction in [0.5, -0.5] {
        s.execute(COMMAND, &json!({"edges":edges,"fraction":fraction,"points":"control","path":"straight"})).unwrap();
        let after = form(&s).control_positions();
        assert!((0..9).filter(|&id| id != 4).all(|id| after[id] == original[id]));
        slid.push(after[4]);
        s.execute("form.prototype.undo", &json!({})).unwrap();
    }
    // Halfway to the guide on the one side, and halfway to the guide on the other.
    let halves = sides.map(|side| (original[4] + original[side]) * 0.5);
    assert!(halves[0].dist(halves[1]) > 1.0);
    assert!(halves.iter().all(|half| slid.iter().any(|place| place.dist(*half) < 1e-9)), "{slid:?} are not {halves:?}");
    let beside = [along, opposite, sides[0], sides[1]];
    // A side of the rim has nowhere to go but inward, and stays.
    let corner = (0..9).find(|&id| id != 4 && !beside.contains(&id)).unwrap();
    let side = beside.iter().copied().find(|&id| cage_edges.iter().any(|edge| edge.contains(&id) && edge.contains(&corner))).unwrap();
    let messages: Vec<_> =
        [0.5, -0.5].map(|fraction| refused(&mut s, json!({"edges":[[corner, side]],"fraction":fraction,"points":"control"}))).into();
    assert!(
        messages.contains(&"nothing moves: the points are held on the mirror plane or on the fixed rim of a Form Surface".to_owned()),
        "{messages:?}"
    );
    assert!(messages.iter().any(|message| message.contains("has no face on that side")), "{messages:?}");
}
