//! `surface.edit_face`: control points of one spline face moved and kept as an offset field.
//! The field is made at the face's own degrees and knots, so the edited net is the old net with
//! each moved point displaced exactly: every expectation here is that sum, read off the nets.

use super::*;
use crate::Session;
use serde_json::json;

fn run(s: &mut Session, c: &str, p: Value) -> Value {
    s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("surface.edit_face", &p) {
        Ok(r) => panic!("surface.edit_face {p} was not refused: {r}"),
        Err(e) => e.to_string(),
    }
}

/// A control-point cubic through (0,0), (10,10), (20,-10), (30,0) in a sketch on `plane`.
fn cubic(s: &mut Session, plane: &str, name: &str) -> Value {
    run(s, "sketch.create", json!({"plane": plane, "name": name}));
    let r = run(s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}));
    run(s, "sketch.finish", json!({}));
    r["curves"][0].clone()
}

/// The panel: the cubic at z = 0, 10 and 20 lofted into one open sheet, `Panel`, whose net has
/// a point inside it each way (four points along the cubic, three sections across).
fn panel(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"}));
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    let a = cubic(s, "XY", "S0");
    let b = cubic(s, "Mid", "S1");
    let c = cubic(s, "Upper", "S2");
    run(
        s,
        "surface.loft",
        json!({"sections": [{"sketch": "S0", "curves": [a]}, {"sketch": "S1", "curves": [b]}, {"sketch": "S2", "curves": [c]}], "body_name": "Panel"}),
    );
}

/// A point on the panel: where the cubic starts, on the lowest section.
const ON_PANEL: [f64; 3] = [0.0, 0.0, 0.0];

/// The panel's net: its counts and its points, row i holding u index i, read with the loft's
/// sections along v. The loft's face has its sections along u, so the net read is turned over: it
/// is the same points either way.
fn net(s: &mut Session) -> ((usize, usize), Vec<Vec<[f64; 3]>>) {
    let r = run(s, "model.control_net", json!({"body": "Panel", "face": {"index": 0}}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    // the sections lie at z = 0, 10 and 20: along v, the first column is all at z = 0
    let along_v = rows.iter().all(|row| row.first().is_some_and(|p| p[2].abs() < 1e-9));
    let rows = if along_v {
        rows
    } else {
        let cols = rows.first().map_or(0, Vec::len);
        (0..cols).map(|j| rows.iter().map(|row| row[j]).collect()).collect()
    };
    ((rows.len(), rows.first().map_or(0, Vec::len)), rows)
}

fn moved(by: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    [p[0] + by[0], p[1] + by[1], p[2] + by[2]]
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9)
}

/// An inner point moved: the edited net is the old one with that point displaced and every other
/// point (each side's row with it) where it was, one face as before, and undo takes it back.
#[test]
fn an_inner_point_moves_by_exactly_its_move_and_the_sides_stay() {
    let mut s = Session::default();
    panel(&mut s);
    let (counts, before) = net(&mut s);
    assert!(counts.0 >= 3 && counts.1 >= 3, "a point inside the net each way: {counts:?}");
    let by = [0.0, 4.0, 3.0];
    let r = run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": by}]}));
    assert_eq!(r["body"], json!("Panel"), "{r}");
    // the field is the face's own net, read the face's way round
    let field = (r["count"]["u"].as_u64(), r["count"]["v"].as_u64());
    let (a, b) = (u64::try_from(counts.0).unwrap_or(0), u64::try_from(counts.1).unwrap_or(0));
    assert!(field == (Some(a), Some(b)) || field == (Some(b), Some(a)), "{r}");
    assert!((r["largest_move_mm"].as_f64().unwrap_or(f64::NAN) - 5.0).abs() <= 1e-12, "|(0, 4, 3)| = 5: {r}");
    let (after_counts, after) = net(&mut s);
    assert_eq!(after_counts, counts, "the same net");
    for (i, row) in before.iter().enumerate() {
        for (j, &p) in row.iter().enumerate() {
            let want = if (i, j) == (1, 1) { moved(by, p) } else { p };
            assert!(near(after[i][j], want), "point ({i}, {j}): {:?}, want {want:?}", after[i][j]);
        }
    }
    assert_eq!(s.world_state().unwrap().body("Panel").unwrap().body.face_count(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(net(&mut s).1, before, "undo takes the edit back");
}

/// The edit is live: the top section moved up after the edit, the panel is lofted again and the
/// same displacement is added to the new net, as it is to the panel built that way from the start.
#[test]
fn the_edit_follows_its_face_through_an_upstream_change() {
    let by = [0.0, -6.0, 0.0];
    let mut plain = Session::default();
    panel(&mut plain);
    run(&mut plain, "timeline.edit", json!({"feature": "Upper", "set": {"plane.distance": "35"}}));
    let (counts, base) = net(&mut plain);

    let mut s = Session::default();
    panel(&mut s);
    run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": by}]}));
    run(&mut s, "timeline.edit", json!({"feature": "Upper", "set": {"plane.distance": "35"}}));
    let (now_counts, now) = net(&mut s);
    assert_eq!(now_counts, counts);
    for (i, row) in base.iter().enumerate() {
        for (j, &p) in row.iter().enumerate() {
            let want = if (i, j) == (1, 1) { moved(by, p) } else { p };
            assert!(near(now[i][j], want), "point ({i}, {j}) after the change: {:?}, want {want:?}", now[i][j]);
        }
    }
}

/// The points of `body`'s face at `at` that Edit Face moves, analytic faces on their exact NURBS
/// form (`model.control_net` with `edit`), each with its `[i, j]` index.
fn edit_points(s: &mut Session, body: &str, at: [f64; 3]) -> Vec<([usize; 2], [f64; 3])> {
    let r = run(s, "model.control_net", json!({"body": body, "face": at, "edit": true}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    rows.iter().enumerate().flat_map(|(i, row)| row.iter().enumerate().map(move |(j, p)| ([i, j], *p))).collect()
}

/// The panel's world net, read off the placed body (in a component, in the world's frame).
fn world_net(s: &Session) -> Vec<[f64; 3]> {
    let world = s.world_state().unwrap();
    let panel = world.bodies.iter().find(|b| b.name == "Panel").expect("the panel");
    crate::kernel::nets::face_net(&panel.body, 0, usize::MAX).unwrap().points
}

/// The panel and its Edit Face moved into a component turned a quarter turn about X keep their
/// place in the world: the edited net is where it was, so the edit's displacements turned with
/// the frame (moved unturned, (0, 4, 3) would be added along the component's own axes).
#[test]
fn an_edit_moved_into_a_turned_component_keeps_its_shape() {
    let mut s = Session::default();
    panel(&mut s);
    run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0.0, 4.0, 3.0]}]}));
    let before = world_net(&s);
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": placed, "translate": [0, 50, 0], "axis": [1, 0, 0], "angle": "90 deg", "capture": true, "move_grounded": true}),
    );
    run(&mut s, "component.move_features", json!({"features": features, "component": part}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "every feature still builds");
    let after = world_net(&s);
    assert_eq!(after.len(), before.len());
    for (k, (a, b)) in after.iter().zip(&before).enumerate() {
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9), "net point {k}: {a:?}, was {b:?}");
    }
}

/// Two placements of the panel, the copy 10 mm lower: both have a face through (0, 0, 5). Named,
/// the copy is the one picked, so the edit is made at the copy's point in the panel's own frame
/// (0, 0, 15), never at the first placement's (0, 0, 5).
#[test]
fn a_named_occurrence_keeps_the_pick_where_another_occurrence_coincides() {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
    panel(&mut s);
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [0, 0, -10]}))["occurrence"].as_u64().unwrap();
    let copy = s.occurrence_placement(&[second]).unwrap().bodies[0].world.clone();
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 5], "body": copy, "moves": [{"at": [1, 1], "by": [0.0, 4.0, 3.0]}]}));
    let pick = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::EditFace { face, .. } => Some(face.0),
        _ => None,
    });
    let pick = pick.expect("the Edit Face");
    assert!(pick.x.abs() < 1e-9 && pick.y.abs() < 1e-9 && (pick.z - 15.0).abs() < 1e-9, "picked on the copy: {pick:?}");
}

fn volume(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().volume
}

/// Edit Face on a cylinder, asked for: its side (radius 10, height 20) on its exact rational
/// form, every point of its top row moved out from the axis by half the radius. The side is a
/// cone's frustum to radius 15 and the top cap follows it in its plane: the volume is
/// pi h (r^2 + r R + R^2) / 3. The plain net read still refuses the analytic face, and undo
/// takes the edit back.
#[test]
fn a_cylinder_widened_at_its_top_is_a_frustum_with_its_cap_following() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let side = [10.0, 0.0, 10.0];
    let plain = s.execute("model.control_net", &json!({"body": "Can", "face": side}));
    assert!(plain.is_err(), "the plain read keeps refusing an analytic face");
    let moves: Vec<Value> = edit_points(&mut s, "Can", side)
        .into_iter()
        .filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9)
        .map(|(at, p)| json!({"at": at, "by": [0.5 * p[0], 0.5 * p[1], 0.0]}))
        .collect();
    assert!(moves.len() >= 3, "{moves:?}");
    let before = volume(&s, "Can");
    assert!((before - PI * 100.0 * 20.0).abs() < 1e-6 * before);
    run(&mut s, "surface.edit_face", json!({"face": side, "body": "Can", "moves": moves, "freeform": true}));
    let frustum = PI * 20.0 * (100.0 + 150.0 + 225.0) / 3.0;
    let v = volume(&s, "Can");
    assert!((v - frustum).abs() <= 1e-6 * frustum, "{v} {frustum}");
    assert_eq!(s.world_state().unwrap().body("Can").unwrap().body.face_count(), 3, "the same three faces");
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&s, "Can") - before).abs() < 1e-9 * before);
}

/// A box's flat top on its exact form, all its points raised by 2: the walls follow the top's
/// edges up in their own planes, and the box is 2 taller. The same top row of a cylinder lifted
/// off its flat cap is refused naming the plane that can't follow.
#[test]
fn a_box_top_raised_takes_its_walls_along_and_a_lifted_rim_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    let top = [5.0, 5.0, 10.0];
    let moves: Vec<Value> = edit_points(&mut s, "Box", top).into_iter().map(|(at, _)| json!({"at": at, "by": [0, 0, 2]})).collect();
    // Never converted behind the user's back: without Convert to freeform the plane is refused.
    let asked = refused(&mut s, json!({"face": top, "body": "Box", "moves": moves.clone()}));
    assert!(asked.contains("Convert to freeform") && asked.contains("not_spline"), "{asked}");
    run(&mut s, "surface.edit_face", json!({"face": top, "body": "Box", "moves": moves, "freeform": true}));
    let v = volume(&s, "Box");
    assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "{v}");

    let mut can = Session::default();
    run(&mut can, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let side = [10.0, 0.0, 10.0];
    let moves: Vec<Value> = edit_points(&mut can, "Can", side)
        .into_iter()
        .filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9 && p[1] > 5.0)
        .map(|(at, _)| json!({"at": at, "by": [0, 0, 3]}))
        .collect();
    let lifted = refused(&mut can, json!({"face": side, "body": "Can", "moves": moves, "freeform": true}));
    assert!(lifted.contains("plane"), "{lifted}");
}

/// A point a lock holds, a point past the net, moves that move nothing, and hostile parameters
/// are refused. Nothing is changed.
#[test]
fn locked_points_and_hostile_moves_are_refused() {
    let mut s = Session::default();
    panel(&mut s);
    let (_, before) = net(&mut s);
    let held = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"v_min": "g1", "u_min": "g1"}}));
    assert!(held.contains("lock"), "{held}");
    let past = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [40, 1], "by": [0, 1, 0]}]}));
    assert!(past.contains("outside the net"), "{past}");
    let still = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 0, 0]}]}));
    assert!(still.contains("move nothing"), "{still}");
    for p in [
        json!({"face": ON_PANEL}),
        json!({"face": ON_PANEL, "moves": []}),
        json!({"face": ON_PANEL, "moves": [{"at": [1], "by": [0, 1, 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, "x", 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [-1, 1], "by": [0, 1, 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"w_min": "g0"}}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"u_min": "g3"}}),
        json!({"face": "top", "moves": [{"at": [1, 1], "by": [0, 1, 0]}]}),
        json!({"moves": [{"at": [1, 1], "by": [0, 1, 0]}]}),
    ] {
        let _ = refused(&mut s, p);
    }
    assert_eq!(net(&mut s).1, before, "nothing changed");
}

/// Edit Face in Form mode: a box's top opens as a cage of its net; its points dragged up by 2
/// with Form mode's own drag, Finish adds the Edit Face (the walls follow: 1200 mm^3) and closes
/// the Form. The cage's topology stays the net's: a topology tool is refused. Cancel changes
/// nothing.
#[test]
fn form_mode_opens_a_face_s_net_and_finish_adds_the_edit() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    let top = [5.0, 5.0, 10.0];
    let asked = s.execute("form.edit_face", &json!({"face": top, "body": "Box"}));
    assert!(asked.is_err_and(|e| e.to_string().contains("Convert to freeform")), "a plane opens only through Convert to freeform");
    let opened = run(&mut s, "form.edit_face", json!({"face": top, "body": "Box", "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    assert!(points.len() >= 4 && points.iter().all(|p| (p[2] - 10.0).abs() < 1e-9), "{points:?}");
    let refused_tool = s.execute("form.prototype.topology", &json!({"tool": "subdivide", "faces": [0]}));
    assert!(refused_tool.is_err_and(|e| e.to_string().contains("control net")));
    // Make Circular repeats the cage round an axis: refused like Make Symmetric, straight away
    // and as a tool preview.
    let circular = s.execute("form.prototype.make_circular", &json!({"axis": 2, "sectors": 8}));
    assert!(circular.is_err_and(|e| e.to_string().contains("control net")));
    run(&mut s, "form.prototype.tool.begin", json!({}));
    let previewed = s.execute("form.prototype.tool.preview", &json!({"make_circular": {"axis": 2, "sectors": 8}}));
    assert!(previewed.is_err_and(|e| e.to_string().contains("control net")));
    // Finish with a tool preview open is refused, as Finish Form is, and leaves the session open.
    let finished = s.execute("form.prototype.commit", &json!({}));
    assert!(finished.is_err_and(|e| e.to_string().contains("apply or cancel the active Form tool")));
    assert!(s.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some()));
    run(&mut s, "form.prototype.tool.cancel", json!({}));
    let ids: Vec<usize> = (0..points.len()).collect();
    let raised: Vec<[f64; 3]> = points.iter().map(|p| [p[0], p[1], p[2] + 2.0]).collect();
    run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": raised}));
    run(&mut s, "form.prototype.commit", json!({}));
    assert!(s.forms_prototype.is_none(), "Finish closes the Form");
    let v = volume(&s, "Box");
    assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "{v}");
    assert!(s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::EditFace { .. })));

    let mut c = Session::default();
    run(&mut c, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    run(&mut c, "form.edit_face", json!({"face": top, "body": "Box", "freeform": true}));
    run(&mut c, "form.prototype.close", json!({}));
    assert_eq!(c.doc.features.len(), 1, "Cancel adds nothing");
    assert!((volume(&c, "Box") - 1000.0).abs() < 1e-9);
}

/// Edit Face in Form mode on a box inside a component whose placement is moved 50 mm along X and
/// turned 30 degrees about Z: opened from a world point on its shown top, the cage lies on the
/// shown top; its points raised 2 and Finish adds the Edit Face to that body (1200 mm^3), the
/// root body beside it unchanged.
#[test]
fn form_mode_edits_a_face_of_a_moved_and_turned_occurrence() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-40, -40, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
    let occurrence = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "space": "world", "translate": [50, 0, 0], "move_grounded": true}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": occurrence, "space": "world", "axis": [0, 0, 1], "angle": "30 deg", "origin": [50, 0, 0], "move_grounded": true}),
    );
    let frames = s.body_frames();
    let (shown, _, frame) = frames.iter().find(|(_, own, _)| own == "Box").expect("the placed box").clone();
    let top = solidcraft_doc::apply_point(&frame, solidcraft_kernel::api::record::Vec3::new(5.0, 5.0, 10.0));
    assert!((top.x - 50.0).abs() > 1.0, "the box is shown away from its own frame: {top:?}");
    let opened = run(&mut s, "form.edit_face", json!({"face": [top.x, top.y, top.z], "body": shown, "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    // The cage is on the shown top: each point is a corner of it, in the world.
    let corners: Vec<_> = [[0.0, 0.0], [10.0, 0.0], [0.0, 10.0], [10.0, 10.0]]
        .iter()
        .map(|[x, y]| solidcraft_doc::apply_point(&frame, solidcraft_kernel::api::record::Vec3::new(*x, *y, 10.0)))
        .collect();
    assert!(points.iter().all(|p| (p[2] - 10.0).abs() < 1e-9), "on the top's plane: {points:?}");
    let near_corner = points.iter().filter(|p| corners.iter().any(|c| (c.x - p[0]).abs() < 1e-9 && (c.y - p[1]).abs() < 1e-9)).count();
    assert_eq!(near_corner, 4, "the net's corners are the shown top's corners: {points:?}");
    let ids: Vec<usize> = (0..points.len()).collect();
    let raised: Vec<[f64; 3]> = points.iter().map(|p| [p[0], p[1], p[2] + 2.0]).collect();
    run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": raised}));
    run(&mut s, "form.prototype.commit", json!({}));
    assert!(s.forms_prototype.is_none(), "Finish closes the Form");
    let v = volume(&s, &shown);
    assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "{v}");
    assert!((volume(&s, "Other") - 1000.0).abs() < 1e-9, "the root body is unchanged");
}

/// Edit Face in Form mode on the second placement of a part placed twice, the copy 30 mm along X:
/// opened at the copy's top (named, and again unnamed), the cage lies on the copy's top (x 30 to
/// 40), not on the first placement's; its points raised 2 and Finish edits the part (1200 mm^3 in
/// both placements).
#[test]
fn form_mode_places_the_cage_on_the_placement_picked() {
    for named in [true, false] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [30, 0, 0]}));
        let copy = "Box (Part:2)";
        let mut p = json!({"face": [35, 5, 10], "freeform": true});
        if named {
            p["body"] = json!(copy);
        }
        let opened = run(&mut s, "form.edit_face", p);
        let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
        assert!(!points.is_empty());
        assert!(
            points.iter().all(|p| (30.0 - 1e-9..=40.0 + 1e-9).contains(&p[0]) && (p[2] - 10.0).abs() < 1e-9),
            "named={named}: the cage is on the copy's top: {points:?}"
        );
        for x in [30.0, 40.0] {
            assert!(points.iter().any(|p| (p[0] - x).abs() < 1e-9), "named={named}: a cage point at x {x}: {points:?}");
        }
        let ids: Vec<usize> = (0..points.len()).collect();
        let raised: Vec<[f64; 3]> = points.iter().map(|p| [p[0], p[1], p[2] + 2.0]).collect();
        run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": raised}));
        run(&mut s, "form.prototype.commit", json!({}));
        assert!(s.forms_prototype.is_none(), "Finish closes the Form");
        for body in ["Box", copy] {
            let v = volume(&s, body);
            assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "named={named} {body}: {v}");
        }
    }
}

/// A cylinder's side in Form mode: its seam twins are one cage point each, so the cage closes
/// round; the top row's points dragged out from the axis by half the radius make the frustum
/// (pi h (r^2 + r R + R^2) / 3), the cap following.
#[test]
fn form_mode_widens_a_cylinder_s_top_into_a_frustum() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let net_points = edit_points(&mut s, "Can", [10.0, 0.0, 10.0]).len();
    let opened = run(&mut s, "form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    assert!(points.len() < net_points, "the seam twins are one point: {} of {net_points}", points.len());
    let (ids, out): (Vec<usize>, Vec<[f64; 3]>) =
        points.iter().enumerate().filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9).map(|(i, p)| (i, [1.5 * p[0], 1.5 * p[1], p[2]])).unzip();
    run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": out}));
    run(&mut s, "form.prototype.commit", json!({}));
    let frustum = PI * 20.0 * (100.0 + 150.0 + 225.0) / 3.0;
    let v = volume(&s, "Can");
    assert!((v - frustum).abs() <= 1e-6 * frustum, "{v} {frustum}");
}

/// A cylinder's side in Form mode, every point scaled 1.5x out from the axis: a move of the whole
/// cage that is not rigid, kept as the Form's placement. The session stays an Edit Face through
/// it and through Undo and Redo, and Finish adds one Edit Face (no Form): the side at radius 15,
/// the caps following, pi 15^2 20.
#[test]
fn form_mode_keeps_the_edit_face_through_a_whole_cage_scale_and_its_undo() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let opened = run(&mut s, "form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    let ids: Vec<usize> = (0..points.len()).collect();
    let out: Vec<[f64; 3]> = points.iter().map(|p| [1.5 * p[0], 1.5 * p[1], p[2]]).collect();
    run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": out}));
    let editing = |s: &Session| s.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some());
    assert!(editing(&s), "a whole-cage scale keeps the Edit Face");
    run(&mut s, "form.prototype.undo", json!({}));
    assert!(editing(&s), "Undo keeps the Edit Face");
    run(&mut s, "form.prototype.redo", json!({}));
    assert!(editing(&s), "Redo keeps the Edit Face");
    run(&mut s, "form.prototype.commit", json!({}));
    assert!(s.forms_prototype.is_none(), "Finish closes the Form");
    assert!(s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::EditFace { .. })));
    assert!(!s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Form { .. })), "no ordinary Form");
    let cylinder = PI * 225.0 * 20.0;
    let v = volume(&s, "Can");
    assert!((v - cylinder).abs() <= 1e-6 * cylinder, "{v} {cylinder}");
}

/// A sheet lofted between two control-point cubics, `Skin`: the first at z = 0, the second at
/// z = 30, so its net is the two splines' points as given, 2 (u, the sections) x 4 (v).
fn skin(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Up"}));
    let a = cubic(s, "XY", "S1");
    run(s, "sketch.create", json!({"plane": "Up", "name": "S2"}));
    let b = run(s, "sketch.spline.control_point", json!({"points": [[0, 5], [10, -3], [20, 7], [30, 0]]}))["curves"][0].clone();
    run(s, "sketch.finish", json!({}));
    run(s, "surface.loft", json!({"sections": [{"sketch": "S1", "curves": [a]}, {"sketch": "S2", "curves": [b]}], "body_name": "Skin"}));
}

/// `Skin`'s net is `want`, point for point and in that order, its face's sense `same_sense`.
fn skin_is(s: &mut Session, want: &[Vec<[f64; 3]>], same_sense: bool) {
    let r = run(s, "model.control_net", json!({"body": "Skin", "face": {"index": 0}}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    assert_eq!(rows.len(), want.len(), "{r}");
    for (row, wanted) in rows.iter().zip(want) {
        assert_eq!(row.len(), wanted.len(), "{r}");
        assert!(row.iter().zip(wanted).all(|(&p, &w)| near(p, w)), "{row:?}, want {wanted:?}");
    }
    assert_eq!(r["same_sense"], json!(same_sense), "{r}");
}

/// #36719: an Edit Face leaves its face's u, v, and sense as they were, so a later one still
/// follows its face with the earlier one suppressed. The loft's net is the two splines; First
/// moves point (1, 1), (10, -3, 30), by 4 in y, Second point (0, 2), (20, -10, 0), by 1 in y.
#[test]
fn an_edit_face_keeps_the_face_s_directions_so_an_earlier_one_can_be_suppressed() {
    let mut s = Session::default();
    skin(&mut s);
    let mut low = vec![[0.0, 0.0, 0.0], [10.0, 10.0, 0.0], [20.0, -10.0, 0.0], [30.0, 0.0, 0.0]];
    let mut high = vec![[0.0, 5.0, 30.0], [10.0, -3.0, 30.0], [20.0, 7.0, 30.0], [30.0, 0.0, 30.0]];
    skin_is(&mut s, &[low.clone(), high.clone()], false);
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 0], "body": "Skin", "moves": [{"at": [1, 1], "by": [0, 4, 0]}], "name": "First"}));
    high[1] = [10.0, 1.0, 30.0];
    skin_is(&mut s, &[low.clone(), high.clone()], false);
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 0], "body": "Skin", "moves": [{"at": [0, 2], "by": [0, 1, 0]}], "name": "Second"}));
    low[2] = [20.0, -9.0, 0.0];
    skin_is(&mut s, &[low.clone(), high.clone()], false);
    run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
    high[1] = [10.0, -3.0, 30.0];
    skin_is(&mut s, &[low, high], false);
}

/// SolidCraft 0.69.0 saved `net-edits-lofted-0.69.0.sc` from [`skin`] with two Edit Faces and a
/// Rebuild Surface, made as its edits were: the first Edit Face handed the face back with u along
/// the splines, so the second moved point (2, 0), (20, -10, 0), by 1 in y, and the rebuild asked
/// for 2 cubic spans along u, the splines. None says it keeps the directions, so each rebuilds as
/// saved. One knot at 0.5 in a cubic with points P0..P3 makes P0, (P0 + P1) / 2, (P1 + P2) / 2,
/// (P2 + P3) / 2, P3: of (0, 0), (10, 10), (20, -9), (30, 0) at z = 0, and of (0, 5), (10, 1),
/// (20, 7), (30, 0) on the upper section.
#[test]
fn net_edits_saved_by_0_69_0_rebuild_in_the_directions_they_were_made_in() {
    let at = |z: f64| {
        [([0.0, 0.0], [0.0, 5.0]), ([5.0, 5.0], [5.0, 3.0]), ([15.0, 0.5], [15.0, 4.0]), ([25.0, -4.5], [25.0, 3.5]), ([30.0, 0.0], [30.0, 0.0])]
            .iter()
            .map(|(low, high)| vec![[low[0], low[1], 0.0], [high[0], high[1], z]])
            .collect::<Vec<_>>()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/net-edits-lofted-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    skin_is(&mut s, &at(30.0), true);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    // the upper section raised: the loft and the three edits are all built again
    run(&mut s, "timeline.edit", json!({"feature": "Up", "set": {"plane.distance": "35"}}));
    skin_is(&mut s, &at(35.0), true);
}

/// SolidCraft 0.69.0 saved `rebuild-then-edit-lofted-0.69.0.sc`: [`skin`], a Rebuild Surface to 2
/// cubic spans along the splines, which handed the face back with u along them, and an Edit Face
/// made on that face, moving point (2, 0), (15, 0, 0), by 1 in y. A redefine of the rebuild's
/// tolerance keeps the way it hands the face back, so the Edit Face still follows it.
/// One knot at 0.5 makes (0, 0), (5, 5), (15, 0), (25, -5), (30, 0) of the
/// lower spline and (0, 5), (5, 1), (15, 2), (25, 3.5), (30, 0) of the upper.
#[test]
fn a_rebuild_saved_by_0_69_0_keeps_its_directions_when_it_is_redefined() {
    let net: Vec<_> =
        [([0.0, 0.0], [0.0, 5.0]), ([5.0, 5.0], [5.0, 1.0]), ([15.0, 1.0], [15.0, 2.0]), ([25.0, -5.0], [25.0, 3.5]), ([30.0, 0.0], [30.0, 0.0])]
            .iter()
            .map(|(low, high)| vec![[low[0], low[1], 0.0], [high[0], high[1], 30.0]])
            .collect();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rebuild-then-edit-lofted-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    skin_is(&mut s, &net, true);
    let rebuild = json!({"body": "Skin", "faces": [[0, 0, 0]], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 2}, "tolerance": 0.02});
    run(&mut s, "timeline.redefine", json!({"feature": "Rebuild", "command": "surface.rebuild", "params": rebuild}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    skin_is(&mut s, &net, true);
}
