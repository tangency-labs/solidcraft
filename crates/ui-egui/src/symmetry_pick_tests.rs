//! Constraint tool picks: the Symmetry tool's centre may be the origin point or an origin axis
//! (#1075); with three lines, the construction line between the other two is the symmetry line in
//! any pick order (#1796); two lines or circles and a point take the point as the centre, and two
//! circles and a line take the line, in any pick order (#24226); a model edge or another sketch's
//! curve is projected into the sketch first.
//! A constraint tool's pick may be a body's edge, a mirrored copy's too (#6348), and Collinear's or
//! Tangent's an origin axis (#15461).

use serde_json::json;
use solidcraft_engine::geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_values::Vec2;

use crate::scenario::Harness;

/// An XY sketch with points p (10, 5) and q (-12, -3), the Symmetry tool started and both picked.
fn two_points_picked() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.point", json!({"point":[10,5],"id":"p"})).unwrap();
    h.app.run("sketch.point", json!({"point":[-12,-3],"id":"q"})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.app.start("sketch.constraint.symmetry");
    for xy in [[10, 5], [-12, -3]] {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
    h
}

fn point(h: &Harness, id: &str) -> Vec2 {
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    sk.point(sk.resolve_point(id).unwrap()).unwrap()
}

#[test]
fn symmetry_about_the_origin_point() {
    let mut h = two_points_picked();
    let at = h.call("ui.at", json!({"sketch":[0,0]}))["result"].clone();
    h.step(&json!({ "click": at })).unwrap();
    assert!((point(&h, "p") + point(&h, "q")).len() < 1e-6, "{:?} {:?}", point(&h, "p"), point(&h, "q"));
}

#[test]
fn symmetry_about_an_origin_axis() {
    let mut h = two_points_picked();
    // On the Y axis, away from the origin point and from p and q.
    let at = h.call("ui.at", json!({"sketch":[0,6]}))["result"].clone();
    h.step(&json!({ "click": at })).unwrap();
    let (p, q) = (point(&h, "p"), point(&h, "q"));
    assert!((p.x + q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6, "mirrored in the Y axis: {p:?} {q:?}");
}

/// Two fixed lines and a construction line between them, off centre (#1796).
fn between_two_lines() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,20]],"ids":["left"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,20],[10,0]],"ids":["right"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[3,2],[3,18]],"ids":["mid"],"construction":true})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entities":["left","right"]})).unwrap();
    h.app.cam.distance = 80.0;
    h.settle();
    h
}

/// A 40 × 30 × 10 box (corner at the origin) and a sketch on its top face's plane holding
/// a line from (10, 10) to (20, 12), the camera looking down on it.
fn box_and_line() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,10],[20,12]]})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h
}

fn centred(h: &Harness) -> bool {
    [point(h, "mid.start"), point(h, "mid.end")].iter().all(|p| (p.x - 5.0).abs() < 1e-6)
}

#[test]
fn the_construction_line_is_the_symmetry_line_whatever_the_pick_order() {
    for order in [["mid", "left", "right"], ["left", "mid", "right"], ["left", "right", "mid"]] {
        let mut h = between_two_lines();
        h.app.start("sketch.constraint.symmetry");
        for id in order {
            let xy = match id {
                "left" => [0, 10],
                "right" => [10, 10],
                _ => [3, 10],
            };
            let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
            h.step(&json!({ "click": at })).unwrap();
        }
        assert!(centred(&h), "{order:?}: mid at {:?}", point(&h, "mid.start"));
    }
}

#[test]
fn three_selected_lines_take_the_construction_line_as_the_symmetry_line() {
    use solidcraft_engine::Sel::SketchCurve;
    let h = between_two_lines();
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let sel = |ids: [&str; 3]| ids.map(|id| SketchCurve { id: id.into(), sketch: None });
    for ids in [["mid", "left", "right"], ["right", "mid", "left"]] {
        let params = crate::tools::constraint_preselection("sketch.constraint.symmetry", &sel(ids), Some(sk)).unwrap();
        assert_eq!(params["line"], "mid", "{ids:?}");
    }
    // Without a construction line among them, the last one stays the symmetry line.
    let params = crate::tools::constraint_preselection("sketch.constraint.symmetry", &sel(["left", "right", "mid"]), None).unwrap();
    assert_eq!(params["line"], "mid");
}

/// The six orders three picks can come in.
const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];

/// Starts Symmetry and clicks the sketch at `points`, in that order.
fn pick_in_order(h: &mut Harness, points: &[[f64; 2]]) {
    h.app.start("sketch.constraint.symmetry");
    for xy in points {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
}

fn circle_radius(h: &Harness, id: &str) -> f64 {
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    match sk.curves.iter().find(|c| c.id == id).map(|c| &c.kind) {
        Some(solidcraft_engine::sketch::CurveKind::Circle { r, .. }) => *r,
        other => panic!("{id} is not a circle: {other:?}"),
    }
}

/// Lines `left` (x = -10) and `right` (x = 12) and the point `c` at (0, 10) between them.
fn two_lines_and_a_point() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-10,0],[-10,20]],"ids":["left"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[12,2],[12,22]],"ids":["right"]})).unwrap();
    h.app.run("sketch.point", json!({"point":[0,10],"id":"c"})).unwrap();
    h.app.cam.distance = 90.0;
    h.settle();
    h
}

/// True when each end of `left` has an end of `right` mirrored through `c`.
fn lines_mirrored_through_c(h: &Harness) -> bool {
    let c = point(h, "c");
    let right = [point(h, "right.start"), point(h, "right.end")];
    ["left.start", "left.end"].iter().all(|end| right.iter().any(|r| (point(h, end) + *r - c * 2.0).len() < 1e-6))
}

/// #24226: two lines and a point picked in any order take the point as the centre. Before, the
/// point worked only as the last pick; first or second, the command was refused.
#[test]
fn two_lines_and_a_point_take_the_point_as_the_centre_whatever_the_pick_order() {
    let at = [[-10.0, 10.0], [12.0, 12.0], [0.0, 10.0]];
    for order in ORDERS {
        let mut h = two_lines_and_a_point();
        pick_in_order(&mut h, &order.map(|i| at[i]));
        assert!(lines_mirrored_through_c(&h), "{order:?}: {:?}", h.app.status);
    }
}

/// #24226: with a construction line and a line, a picked point is still the centre: a point and
/// a line can't mirror each other, so the construction line can't be the symmetry line.
#[test]
fn a_construction_line_a_line_and_a_point_take_the_point_as_the_centre() {
    let mut h = two_lines_and_a_point();
    h.app.run("sketch.construction", json!({"curves":["left"],"value":true})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert!(sk.curves.iter().any(|c| c.id == "left" && c.construction));
    let ids = ["left", "right", "c"];
    for order in ORDERS {
        let sel = order.map(|i| match ids[i] {
            "c" => solidcraft_engine::Sel::SketchPoint { id: "c".into() },
            id => solidcraft_engine::Sel::SketchCurve { id: id.into(), sketch: None },
        });
        let params = crate::tools::constraint_preselection("sketch.constraint.symmetry", &sel, Some(sk)).unwrap();
        assert_eq!(params["line"], "c", "{order:?}");
    }
}

/// Circles `c1` at (-10, 5) radius 3 and `c2` at (12, 6) radius 4, and the origin shown.
fn two_circles() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[-10,5],"radius":3,"id":"c1"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[12,6],"radius":4,"id":"c2"})).unwrap();
    h.app.cam.distance = 90.0;
    h
}

/// #24226: two circles and the origin point picked in any order are mirrored through the origin.
#[test]
fn two_circles_and_the_origin_point_take_the_origin_as_the_centre_whatever_the_pick_order() {
    // The top of each circle, and the origin.
    let at = [[-10.0, 8.0], [12.0, 10.0], [0.0, 0.0]];
    for order in ORDERS {
        let mut h = two_circles();
        h.settle();
        pick_in_order(&mut h, &order.map(|i| at[i]));
        let (a, b) = (point(&h, "c1.center"), point(&h, "c2.center"));
        assert!((a + b).len() < 1e-6, "{order:?}: centres {a:?} {b:?} ({:?})", h.app.status);
        assert!((circle_radius(&h, "c1") - circle_radius(&h, "c2")).abs() < 1e-6, "{order:?}: equal radii");
    }
}

/// #24226: two circles and a line (not a construction line) picked in any order are mirrored in
/// the line. Before, the line worked only as the last pick.
#[test]
fn two_circles_and_a_line_take_the_line_as_the_symmetry_line_whatever_the_pick_order() {
    let at = [[-10.0, 8.0], [12.0, 10.0], [0.0, 15.0]];
    for order in ORDERS {
        let mut h = two_circles();
        h.app.run("sketch.line", json!({"points":[[0,-10],[0,20]],"ids":["axis"]})).unwrap();
        h.settle();
        pick_in_order(&mut h, &order.map(|i| at[i]));
        let x = point(&h, "axis.start").x;
        assert!((point(&h, "axis.end").x - x).abs() < 1e-6, "{order:?}: the line stays upright");
        let (a, b) = (point(&h, "c1.center"), point(&h, "c2.center"));
        assert!((a.x + b.x - 2.0 * x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6, "{order:?}: centres {a:?} {b:?} about x = {x} ({:?})", h.app.status);
    }
}

/// #24226: an origin axis is taken as any pick, not only the third: it can only be the line the
/// other two mirror about.
#[test]
fn an_origin_axis_picked_first_is_the_symmetry_line() {
    let mut h = Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.point", json!({"point":[10,5],"id":"p"})).unwrap();
    h.app.run("sketch.point", json!({"point":[-12,-3],"id":"q"})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    // The Y axis away from the origin point, then p and q.
    pick_in_order(&mut h, &[[0.0, 6.0], [10.0, 5.0], [-12.0, -3.0]]);
    let (p, q) = (point(&h, "p"), point(&h, "q"));
    assert!((p.x + q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6, "mirrored in the Y axis: {p:?} {q:?} ({:?})", h.app.status);
}

/// Points p (10, 5) and q (-12, -3) in a sketch 10 above XY with its origin over (`x`, 0), the
/// origin shown and the camera over the middle of the picks.
fn two_points_above_the_origin(x: f64) -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("sketch.create", json!({"plane":{"origin":[x,0,10],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
    h.app.run("sketch.point", json!({"point":[10,5],"id":"p"})).unwrap();
    h.app.run("sketch.point", json!({"point":[-12,-3],"id":"q"})).unwrap();
    h.settle();
    h.app.cam.target = solidcraft_values::Vec3::new(x * 0.5, 0.0, 10.0);
    h.app.cam.distance = 120.0;
    h.settle();
    h
}

/// #24314: an origin axis outside the sketch's plane is clicked as any of the three picks, and the
/// points are mirrored in its projection. Before, the click was ignored. The Y axis is x = 0 in the
/// world, so x = -`x` in a sketch whose origin is over (`x`, 0). The point picked first stays, and
/// the other goes to its mirror image, (-2x - px, py).
#[test]
fn an_origin_axis_outside_the_sketch_plane_is_the_symmetry_line_whatever_the_pick_order() {
    for x in [0.0, 20.0] {
        for order in ORDERS {
            let mut h = two_points_above_the_origin(x);
            let before = [point(&h, "p"), point(&h, "q")];
            h.app.start("sketch.constraint.symmetry");
            for i in order {
                match i {
                    0 => click_sketch(&mut h, [10.0, 5.0]),
                    1 => click_sketch(&mut h, [-12.0, -3.0]),
                    // The Y axis, away from the origin.
                    _ => click_world(&mut h, [0.0, 6.0, 0.0]),
                }
            }
            let first = order.into_iter().find(|i| *i < 2).unwrap();
            let after = [point(&h, "p"), point(&h, "q")];
            let (kept, moved) = (after[first], after[1 - first]);
            let mirrored = Vec2::new(-2.0 * x - before[first].x, before[first].y);
            assert!((kept - before[first]).len() < 1e-6, "{x} {order:?}: the first point stays: {after:?} ({:?})", h.app.status);
            assert!((moved - mirrored).len() < 1e-6, "{x} {order:?}: {moved:?}, expected {mirrored:?} ({:?})", h.app.status);
        }
    }
}

/// #24314: the axis square to the sketch, clicked in the browser, is seen end on: the points are
/// symmetric about where it meets the sketch, as Coincident takes it. The Z axis meets the sketch
/// at (-20, 0), so p (10, 5) stays and q goes to (2 * -20 - 10, -5).
#[test]
fn symmetry_about_the_origin_axis_square_to_the_sketch_is_about_its_point() {
    let mut h = two_points_above_the_origin(20.0);
    h.app.start("sketch.constraint.symmetry");
    click_sketch(&mut h, [10.0, 5.0]);
    click_sketch(&mut h, [-12.0, -3.0]);
    assert!(super::pick_axis_from_browser(&mut h.app, "Z"), "the tool takes the axis");
    let (p, q) = (point(&h, "p"), point(&h, "q"));
    assert!((p - Vec2::new(10.0, 5.0)).len() < 1e-6, "p stays: {p:?} ({:?})", h.app.status);
    assert!((q - Vec2::new(-50.0, -5.0)).len() < 1e-6, "q is p turned about the axis: {q:?} ({:?})", h.app.status);
}

/// #24314: a point and an origin axis outside the sketch's plane, selected before the tool starts,
/// are its first two picks. The Y axis is x = 0 in the sketch, so q goes to (-10, 5).
#[test]
fn a_selected_point_and_an_axis_outside_the_sketch_plane_start_symmetry() {
    use solidcraft_engine::Sel;
    let mut h = two_points_above_the_origin(0.0);
    h.app.session.selection = vec![Sel::SketchPoint { id: "p".into() }, Sel::Axis { name: "Y".into(), feature: None }];
    h.app.start("sketch.constraint.symmetry");
    assert_eq!(held_picks(&h), 2, "the selection is held: {:?}", h.app.status);
    click_sketch(&mut h, [-12.0, -3.0]);
    let (p, q) = (point(&h, "p"), point(&h, "q"));
    assert!((p - Vec2::new(10.0, 5.0)).len() < 1e-6, "p stays: {p:?} ({:?})", h.app.status);
    assert!((q - Vec2::new(-10.0, 5.0)).len() < 1e-6, "q is mirrored in the Y axis: {q:?} ({:?})", h.app.status);
}

/// #24314: a body's edge straight above an origin axis stays the pick, so the symmetry follows the
/// edge. The box's top edge at x = 0 covers the Y axis seen from the top.
#[test]
fn a_body_edge_over_an_origin_axis_stays_the_symmetry_pick() {
    let mut h = Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    h.app.run("sketch.point", json!({"point":[10,5],"id":"p"})).unwrap();
    h.app.run("sketch.point", json!({"point":[-12,-3],"id":"q"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    h.app.cam.target = solidcraft_values::Vec3::new(0.0, 6.0, 10.0);
    h.app.cam.distance = 120.0;
    h.settle();
    let (edge, axis) = (h.at(&json!({"world":[0.0, 6.0, 10.0]})).unwrap(), h.at(&json!({"world":[0.0, 6.0, 0.0]})).unwrap());
    assert!((edge[0] - axis[0]).det_hypot(edge[1] - axis[1]) < 2.0, "the edge covers the axis: {edge:?} {axis:?}");
    h.app.start("sketch.constraint.symmetry");
    click_sketch(&mut h, [10.0, 5.0]);
    click_sketch(&mut h, [-12.0, -3.0]);
    click_world(&mut h, [0.0, 6.0, 10.0]);
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let sources: Vec<_> = sk.links.iter().map(|l| &l.source).collect();
    assert!(matches!(sources.as_slice(), [solidcraft_engine::sketch::LinkSource::Edge { .. }]), "{sources:?} ({:?})", h.app.status);
    let (p, q) = (point(&h, "p"), point(&h, "q"));
    assert!((p.x + q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6, "mirrored in the edge: {p:?} {q:?}");
}

/// Picks whose kinds leave more than one way of giving the roles keep the rule from before #24226:
/// three points take the last as the centre.
#[test]
fn three_points_keep_the_last_pick_as_the_centre() {
    use solidcraft_engine::Sel::SketchPoint;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    for (id, xy) in [("p", [10, 5]), ("q", [-12, -3]), ("m", [0, 1])] {
        h.app.run("sketch.point", json!({"point":xy,"id":id})).unwrap();
    }
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    for ids in [["p", "q", "m"], ["m", "p", "q"]] {
        let sel = ids.map(|id| SketchPoint { id: id.into() });
        let params = crate::tools::constraint_preselection("sketch.constraint.symmetry", &sel, Some(sk)).unwrap();
        assert_eq!((params["a"].clone(), params["b"].clone(), params["line"].clone()), (json!(ids[0]), json!(ids[1]), json!(ids[2])));
    }
}

/// A plate from x = 20 to 120 (y 0..50, 20 thick) mirrored about YZ, a sketch on its top with the
/// plate's top face projected, and a line at x = -100 over the copy, whose outer top edge is at
/// x = -120 and not in the sketch. Collinear: the line, then that edge. The click on the edge
/// projects it, and the line goes onto it, in one undo step (#6348).
#[test]
fn collinear_with_an_edge_of_a_mirrored_body_projects_the_edge() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[20,0],"p1":[120,50]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":"20 mm"})).unwrap();
    h.app.run("solid.mirror", json!({"bodies":["Body1"],"plane":"YZ"})).unwrap();
    h.app.run("sketch.create", json!({"plane":{"face":[70,25,20]},"name":"Top"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-100,10],[-100,40]],"ids":["side"]})).unwrap();
    h.app.cam.target = solidcraft_values::Vec3::new(-60.0, 25.0, 20.0);
    h.app.cam.distance = 300.0;
    h.settle();
    let sketch = h.app.session.active_sketch.unwrap();
    let links = |h: &Harness| h.app.session.doc.sketch(sketch).unwrap().links.len();
    assert_eq!(links(&h), 1, "the plate's top face only");
    h.app.start("sketch.constraint.collinear");
    let line = h.call("ui.at", json!({"sketch":[-100,25]}))["result"].clone();
    h.step(&json!({ "click": line })).unwrap();
    let edge = h.call("ui.at", json!({"world":[-120,25,20]}))["result"].clone();
    h.step(&json!({ "click": edge })).unwrap();
    assert_eq!(links(&h), 2, "the copy's edge is projected");
    let (a, b) = (point(&h, "side.start"), point(&h, "side.end"));
    assert!((a.x + 120.0).abs() < 1e-6 && (b.x + 120.0).abs() < 1e-6, "on the copy's edge: {a:?} {b:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(links(&h), 1, "undone with the constraint");
    assert!((point(&h, "side.start").x + 100.0).abs() < 1e-6);
}

/// #15461: with the Collinear tool running, a line and then the X axis are clicked: the line lands
/// on the axis, as it does with the sketch's own `x` given to the command.
#[test]
fn collinear_with_a_clicked_origin_axis() {
    let mut h = Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[5,8],[25,11]],"infer":false,"connect":false})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.app.start("sketch.constraint.collinear");
    // The line's middle, then the X axis (drawn from the origin along +x) away from the origin
    // point and the line.
    for xy in [[15.0, 9.5], [6.0, 0.0]] {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
    let (a, b) = (point(&h, "l1.start"), point(&h, "l1.end"));
    assert!(a.y.abs() < 1e-6 && b.y.abs() < 1e-6, "on the X axis: {a:?} {b:?} ({:?})", h.app.status);
}

/// A 40 x 30 x 20 box and a sketch above it, 30 up, with a point q. The Coincident tool picking q
/// and then the box's top edge at x = 40 at its middle ties q to that middle (#17920); picked
/// elsewhere along the edge, q only goes onto the edge.
#[test]
fn coincident_with_a_body_edge_at_its_middle_takes_the_middle() {
    for (at_middle, y) in [(true, 15.0), (false, 5.0)] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","offset":"30 mm"})).unwrap();
        h.app.run("sketch.point", json!({"point":[20,45],"id":"q"})).unwrap();
        h.app.cam.target = solidcraft_values::Vec3::new(20.0, 20.0, 20.0);
        h.app.cam.distance = 200.0;
        h.settle();
        h.app.start("sketch.constraint.coincident");
        let q = h.call("ui.at", json!({"sketch":[20,45]}))["result"].clone();
        h.step(&json!({ "click": q })).unwrap();
        let edge = h.call("ui.at", json!({"world":[40.0, y, 20.0]}))["result"].clone();
        h.step(&json!({ "click": edge })).unwrap();
        let q = point(&h, "q");
        assert!((q.x - 40.0).abs() < 1e-6, "middle {at_middle}: q at {q:?} is on the edge ({:?})", h.app.status);
        assert_eq!((q.y - 15.0).abs() < 1e-6, at_middle, "middle {at_middle}: q at {q:?}");
    }
}

fn click_sketch(h: &mut Harness, at: [f64; 2]) {
    let at = h.call("ui.at", json!({ "sketch": at }))["result"].clone();
    h.step(&json!({ "click": at })).unwrap();
}

fn click_world(h: &mut Harness, at: [f64; 3]) {
    let at = h.call("ui.at", json!({ "world": at }))["result"].clone();
    h.step(&json!({ "click": at })).unwrap();
}

#[test]
fn coincident_onto_a_model_edge_projects_the_edge_first() {
    let mut h = box_and_line();
    h.app.start("sketch.constraint.coincident");
    let end = h.call("ui.at", json!({"sketch":[20,12]}))["result"].clone();
    h.step(&json!({ "click": end })).unwrap();
    // The box's top edge along y = 0, away from its corners.
    click_world(&mut h, [30.0, 0.0, 10.0]);
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sk.links.len(), 1, "the edge was projected: {:?}", h.app.status);
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::PointOnCurve { .. })),
        "the end is on the projected edge: {:?}",
        h.app.status
    );
    let line = sk.curves.iter().find(|c| c.link.is_none()).unwrap().id.clone();
    let end = point(&h, &format!("{line}.end"));
    assert!(end.y.abs() < 1e-6, "{end:?}");
}

/// Both sketches contain c1: clicking the foreign circle must project it and constrain the
/// projection, never the active sketch's same-id curve (#23472; the collision #12897 reports).
#[test]
fn another_sketchs_curve_is_projected_even_when_ids_collide() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":10})).unwrap();
    h.app.finish_sketch();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    // Both sketches contain c1, at different places.
    h.app.run("sketch.circle.center", json!({"center":[35,-20],"radius":3})).unwrap();
    let receiver_line = h.app.run("sketch.line", json!({"points":[[20,20],[30,25]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.cam.distance = 120.0;
    h.settle();
    h.app.start("sketch.constraint.tangent");
    let line = h.call("ui.at", json!({"sketch":[25,22.5]}))["result"].clone();
    h.step(&json!({ "click": line })).unwrap();
    let circle = h.call("ui.at", json!({"sketch":[-10,0]}))["result"].clone();
    h.step(&json!({ "click": circle })).unwrap();
    let status = h.app.status.as_ref().expect("the pick says what it projected");
    assert_eq!(status.0, tr!(h.app, "sketch.projected_curve"), "the status names the projection");
    assert!(!status.2, "the projection note is not an error");
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert_eq!(sk.links.len(), 1, "the foreign circle is projected: {:?}", h.app.status);
    let projected = sk.link_curves(&sk.links[0].id)[0];
    let local = sk.curve_index("c1").unwrap();
    assert_ne!(projected, local, "the projection has its own identity, not the local c1's");
    let receiver = sk.curve_index(&receiver_line).unwrap();
    // The tangent runs between the receiver's line and the projection of the clicked
    // circle — never the active sketch's own same-id circle.
    assert!(
        sk.constraints.iter().any(|c| match c.kind {
            solidcraft_engine::sketch::ConstraintKind::Tangent { a, b } => (a == receiver && b == projected) || (a == projected && b == receiver),
            _ => false,
        }),
        "tangent to the projection: {:?}",
        h.app.status
    );
    // The click is one undo step (#28355): the constraint and the projection go together,
    // and no projection is left behind without its constraint.
    let constraints = sk.constraints.len();
    h.app.run("edit.undo", json!({})).unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert!(sk.links.is_empty(), "the projection is undone with the constraint: {:?}", sk.links.len());
    assert_eq!(sk.constraints.len(), constraints - 1, "the constraint is undone");
}

/// Fix/UnFix has a hint of its own, which names the box (#11663): the generic one offers to
/// project model edges, which Fix never does.
#[test]
fn fix_shows_its_own_hint() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.start("sketch.constraint.fix");
    assert_eq!(h.app.status.as_ref().unwrap().0, tr!(h.app, "sketch.hint.constraint.fix"));
}

/// The axis wins a click it shares with a foreign curve: sketch A's line lies exactly on the
/// X axis, and Collinear's second pick lands on it. The constraint goes to the axis, and A's
/// line is never projected — the accepted axis-shadow residue of the design, pinned here.
#[test]
fn the_axis_wins_a_click_it_shares_with_a_foreign_curve() {
    let mut h = Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,0],[20,0]],"infer":false,"connect":false})).unwrap();
    h.app.finish_sketch();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[5,8],[25,11]],"infer":false,"connect":false})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.app.start("sketch.constraint.collinear");
    // The receiver line's middle, then a point A's line and the X axis both cover.
    for xy in [[15.0, 9.5], [6.0, 0.0]] {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert!(
        sk.links.iter().all(|l| matches!(l.source, solidcraft_engine::sketch::LinkSource::SketchAxis { .. })),
        "the foreign line on the axis is not projected: {:?}",
        sk.links.iter().map(|l| &l.source).collect::<Vec<_>>()
    );
    let (a, b) = (point(&h, "l1.start"), point(&h, "l1.end"));
    assert!(a.y.abs() < 1e-6 && b.y.abs() < 1e-6, "collinear with the X axis: {a:?} {b:?} ({:?})", h.app.status);
}

/// Re-picking a curve the sketch already holds a projection of uses that projection (#28355):
/// with the projected copy hidden, the click reaches the foreign curve again; it is not
/// projected a second time, and the constraint is tied to the copy that is there.
#[test]
fn repicking_an_already_projected_curve_uses_its_projection() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-10,-10],[-10,10]],"infer":false})).unwrap();
    h.app.finish_sketch();
    let source = h.app.session.doc.features.last().unwrap().id;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[20,20],[60,40]],"infer":false})).unwrap();
    // Project the foreign line once, then hide the copy so the click reaches the original.
    h.app.run("sketch.project", json!({"refs":[{"sketch":source,"curve":"l1"}]})).unwrap();
    h.app.run("sketch.options", json!({"show_projected":false})).unwrap();
    h.app.cam.distance = 160.0;
    h.settle();
    let active = h.app.session.active_sketch.unwrap();
    let constraints = |h: &Harness| h.app.session.doc.sketch(active).unwrap().constraints.len();
    let before = constraints(&h);
    h.app.start("sketch.constraint.parallel");
    let line = h.call("ui.at", json!({"sketch":[40,30]}))["result"].clone();
    h.step(&json!({ "click": line })).unwrap();
    let foreign = h.call("ui.at", json!({"sketch":[-10,0]}))["result"].clone();
    h.step(&json!({ "click": foreign })).unwrap();
    assert!(h.app.status.as_ref().is_none_or(|status| !status.0.contains("already projected")), "{:?}", h.app.status);
    let sk = h.app.session.doc.sketch(active).unwrap();
    assert_eq!(sk.links.len(), 1, "no second link");
    assert_eq!(constraints(&h), before + 1, "the constraint is made: {:?}", h.app.status);
    // The drawn line is parallel to the copy now: vertical, as the foreign line is.
    let (a, b) = (point(&h, "l1.start"), point(&h, "l1.end"));
    assert!((a.x - b.x).abs() < 1e-6, "parallel to the copy: {a:?} {b:?}");
    // A frozen projection does not follow its source, so the pick projects the source as it is
    // now. Here the source has not moved: that is refused as already there, and the frozen
    // copy, which still lies on the source, is the pick.
    let link = h.app.session.doc.sketch(active).unwrap().links[0].id.clone();
    h.app.run("sketch.freeze_link", json!({"link":link})).unwrap();
    h.app.run("sketch.line", json!({"points":[[20,-30],[60,-10]],"infer":false,"connect":false})).unwrap();
    h.settle();
    let before = constraints(&h);
    h.app.start("sketch.constraint.parallel");
    let line = h.call("ui.at", json!({"sketch":[40,-20]}))["result"].clone();
    h.step(&json!({ "click": line })).unwrap();
    let foreign = h.call("ui.at", json!({"sketch":[-10,0]}))["result"].clone();
    h.step(&json!({ "click": foreign })).unwrap();
    assert_eq!(h.app.session.doc.sketch(active).unwrap().links.len(), 1, "still one link");
    assert_eq!(constraints(&h), before + 1, "the frozen copy is picked: {:?}", h.app.status);
}

/// A click that hits both a body's edge and a foreign sketch's curve takes the edge: the
/// model reference is the command's to project, and the foreign curve is never projected.
#[test]
fn a_model_edge_wins_a_click_it_shares_with_a_foreign_curve() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":10,"height":10,"corner":[-10,5,0]})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    // Directly under the box's top-front edge (y = 5, z = 10), seen from the top.
    h.app.run("sketch.line", json!({"points":[[-10,5],[10,5]],"infer":false,"connect":false})).unwrap();
    h.app.finish_sketch();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,3]],"infer":false,"connect":false})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 160.0;
    h.settle();
    h.app.start("sketch.constraint.collinear");
    let line = h.call("ui.at", json!({"sketch":[10,1.5]}))["result"].clone();
    h.step(&json!({ "click": line })).unwrap();
    let shared = h.call("ui.at", json!({"sketch":[-5,5]}))["result"].clone();
    h.step(&json!({ "click": shared })).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert!(
        sk.links.iter().all(|l| matches!(l.source, solidcraft_engine::sketch::LinkSource::Edge { .. })),
        "the body's edge is the reference, not the foreign curve: {:?}",
        sk.links.iter().map(|l| &l.source).collect::<Vec<_>>()
    );
    let (a, b) = (point(&h, "l1.start"), point(&h, "l1.end"));
    assert!((a.y - 5.0).abs() < 1e-6 && (b.y - 5.0).abs() < 1e-6, "collinear with the edge at y = 5: {a:?} {b:?} ({:?})", h.app.status);
}

/// A foreign curve on a parallel, offset plane projects through the click too: seen from
/// the top, the curve at z = 20 covers the same screen point as its place on the active
/// sketch's plane, and the projection drops it straight down.
#[test]
fn a_foreign_curve_on_a_parallel_plane_projects_through_the_click() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","offset":20})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-10,0],[-10,20]],"infer":false,"connect":false})).unwrap();
    h.app.finish_sketch();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,3]],"infer":false,"connect":false})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 160.0;
    h.settle();
    h.app.start("sketch.constraint.collinear");
    let line = h.call("ui.at", json!({"sketch":[10,1.5]}))["result"].clone();
    h.step(&json!({ "click": line })).unwrap();
    let foreign = h.call("ui.at", json!({"sketch":[-10,10]}))["result"].clone();
    h.step(&json!({ "click": foreign })).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert_eq!(sk.links.len(), 1, "the offset-plane curve is projected: {:?}", h.app.status);
    assert!(matches!(sk.links[0].source, solidcraft_engine::sketch::LinkSource::SketchCurve { .. }));
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Collinear { .. })),
        "collinear with the projection: {:?}",
        h.app.status
    );
}

/// #24334: two points and the Y axis selected in the view, in any order, then the Symmetry
/// button: the points are mirrored in the axis at once. Before, nothing was applied and the tool
/// started without picks, though a selected line in place of the axis was taken.
#[test]
fn two_points_and_a_selected_origin_axis_apply_symmetry_at_once() {
    // p, q, and the Y axis away from the origin point.
    let at = [[10.0, 5.0], [-12.0, -3.0], [0.0, 6.0]];
    for order in ORDERS {
        let mut h = Harness::new();
        h.app.set_origin_shown(true);
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.point", json!({"point":[10,5],"id":"p"})).unwrap();
        h.app.run("sketch.point", json!({"point":[-12,-3],"id":"q"})).unwrap();
        h.app.cam.distance = 120.0;
        h.settle();
        for (n, i) in order.iter().enumerate() {
            let xy = at[*i];
            let spot = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
            h.step(&json!({ "click": spot, "shift": n > 0 })).unwrap();
        }
        assert!(
            h.app.session.selection.contains(&solidcraft_engine::Sel::Axis { name: "Y".into(), feature: None }),
            "{order:?}: {:?}",
            h.app.session.selection
        );
        assert_eq!(h.app.session.selection.len(), 3, "{order:?}: {:?}", h.app.session.selection);
        h.step(&json!({ "start": "sketch.constraint.symmetry" })).unwrap();
        let (p, q) = (point(&h, "p"), point(&h, "q"));
        assert!((p.x + q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6, "{order:?}: mirrored in the Y axis: {p:?} {q:?} ({:?})", h.app.status);
        assert!(h.app.tool.is_none(), "{order:?}: no tool is left waiting for picks");
    }
}

/// #24314: the same in a sketch away from the axis, as on a face: the points are mirrored in the
/// axis's projection at once. Before, the tool started empty and the selection was lost. The Y axis
/// is x = -`x` in a sketch whose origin is over (`x`, 0), so the points' x add up to -2 `x`.
#[test]
fn two_points_and_a_selected_origin_axis_outside_the_sketch_plane_apply_symmetry_at_once() {
    use solidcraft_engine::Sel;
    for x in [0.0, 20.0] {
        for order in ORDERS {
            let mut h = two_points_above_the_origin(x);
            // p, q, and the Y axis away from the origin point.
            let at = [json!({"sketch":[10, 5]}), json!({"sketch":[-12, -3]}), json!({"world":[0, 6, 0]})];
            for (n, i) in order.iter().enumerate() {
                let spot = h.call("ui.at", at[*i].clone())["result"].clone();
                h.step(&json!({ "click": spot, "shift": n > 0 })).unwrap();
            }
            let selection = &h.app.session.selection;
            assert!(selection.len() == 3 && selection.contains(&Sel::Axis { name: "Y".into(), feature: None }), "{x} {order:?}: {selection:?}");
            h.step(&json!({ "start": "sketch.constraint.symmetry" })).unwrap();
            let (p, q) = (point(&h, "p"), point(&h, "q"));
            assert!((p.x + q.x + 2.0 * x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6, "{x} {order:?}: {p:?} {q:?} ({:?})", h.app.status);
            assert!(h.app.tool.is_none(), "{x} {order:?}: no tool is left waiting for picks");
        }
    }
}

/// A point, another sketch's line and a line of this sketch: the point is the centre the two
/// lines mirror through, as with two lines of this sketch. The other sketch's line goes to the
/// command as a reference (#28355), and its kind still takes part in choosing the roles; read as
/// unknown, the last line became the symmetry line and the command refused the point and line.
#[test]
fn a_point_another_sketchs_line_and_a_line_take_the_point_as_the_centre() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-10,0],[-10,20]]})).unwrap();
    h.app.finish_sketch();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[12,2],[12,22]],"ids":["right"]})).unwrap();
    h.app.run("sketch.point", json!({"point":[0,10],"id":"c"})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let before = h.app.session.doc.sketch(sid).unwrap().constraints.len();
    pick_in_order(&mut h, &[[0., 10.], [-10., 14.], [12., 16.]]);
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "the constraint is made: {:?}", h.app.status);
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert_eq!(sk.links.len(), 1, "the other sketch's line is projected");
    assert!(sk.constraints.len() > before, "the symmetry is made: {:?}", h.app.status);
}

/// The layout of #30210: `l` and `r` either side of the construction line `mid`, `r` ending on a
/// circle that is not symmetric about it, so the two have different lengths and their ends cannot
/// mirror.
fn two_lines_ending_on_a_circle() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let circle = h.app.run("sketch.circle.center", json!({"center":[10,0],"radius":50})).unwrap()["curves"][0].clone();
    h.app.run("sketch.line", json!({"points":[[-20,0],[-20,40]],"ids":["l"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[20,0],[20,49]],"ids":["r"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,-10],[0,65]],"ids":["mid"],"construction":true})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entities":[circle, "l", "mid", "r.start"]})).unwrap();
    h.app.run("sketch.constraint.coincident", json!({"a":"r.end","b":circle})).unwrap();
    h.app.cam.distance = 300.0;
    h.settle();
    h
}

/// #30210: Symmetric mirrors two lines whose ends cannot mirror as lines, and says so. The status
/// line has to carry that, from the tool and from a selection alike: the user asked for a
/// symmetry and got the weaker one, with the ends left free.
fn assert_lines_mirrored_and_said_so(h: &Harness, how: &str) {
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let mirrored = sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::SymmetricLines { .. }));
    assert!(mirrored, "{how}: the lines are mirrored ({:?})", h.app.status);
    let said = solidcraft_ui_text::format_with_shared_english("sketch.symmetry_lines_mirrored", &[]);
    assert!(said.contains("ends"), "the message has its English text: {said}");
    let status = h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error));
    assert_eq!(status, Some((said.as_str(), false)), "{how}: the status line says the lines were mirrored instead");
}

#[test]
fn the_symmetric_tool_says_when_it_mirrored_the_lines_instead_of_their_ends() {
    let mut h = two_lines_ending_on_a_circle();
    h.step(&json!({ "start": "sketch.constraint.symmetry" })).unwrap();
    for xy in [[-20.0, 20.0], [20.0, 25.0], [0.0, 60.0]] {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
    h.frames(2);
    assert_lines_mirrored_and_said_so(&h, "the tool");
}

#[test]
fn symmetric_on_a_selection_says_when_it_mirrored_the_lines_instead_of_their_ends() {
    use solidcraft_engine::Sel::SketchCurve;
    let mut h = two_lines_ending_on_a_circle();
    h.app.session.selection = ["l", "r", "mid"].map(|id| SketchCurve { id: id.into(), sketch: None }).to_vec();
    h.step(&json!({ "start": "sketch.constraint.symmetry" })).unwrap();
    assert!(h.app.tool.is_none(), "the selection is taken whole: no tool is left waiting for picks");
    assert_lines_mirrored_and_said_so(&h, "a selection");
}

/// #30210: the note reaches the status line in the user's language.
#[test]
fn symmetric_says_it_mirrored_the_lines_in_the_users_language() {
    use solidcraft_engine::Sel::SketchCurve;
    let mut h = two_lines_ending_on_a_circle();
    h.app.preferences.language = "pl".into();
    let _language = solidcraft_ui_text::scope("pl");
    let polish = solidcraft_ui_text::tr_by_id("sketch.symmetry_lines_mirrored").to_owned();
    assert!(polish.starts_with("Końce"), "the Polish catalog has the message: {polish}");
    h.app.session.selection = ["l", "r", "mid"].map(|id| SketchCurve { id: id.into(), sketch: None }).to_vec();
    h.step(&json!({ "start": "sketch.constraint.symmetry" })).unwrap();
    let status = h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error));
    assert_eq!(status, Some((polish.as_str(), false)));
}

/// #28169: while a multi-pick constraint waits for its next pick, each curve or point picked so
/// far carries a small number in the order it was picked, and the numbers go when the constraint
/// is placed or cancelled. The highlight itself landed in #17330; what was missing is which pick
/// is which.
#[test]
fn pending_constraint_picks_are_numbered_in_pick_order_and_clear_when_placed() {
    let mut h = two_points_picked();
    h.frames(2);
    assert!(crate::scenario::rect_of("viewport:constraint_pick:1").is_some(), "the first pick is numbered");
    assert!(crate::scenario::rect_of("viewport:constraint_pick:2").is_some(), "the second pick is numbered");
    assert!(crate::scenario::rect_of("viewport:constraint_pick:3").is_none(), "only the picks taken so far are numbered");
    // Each number sits on the entity it belongs to, in the order the picks were made.
    for (n, xy) in [(1, [10.0, 5.0]), (2, [-12.0, -3.0])] {
        let want = h.at(&json!({ "sketch": xy })).unwrap();
        let r = crate::scenario::rect_of(&format!("viewport:constraint_pick:{n}")).unwrap();
        let got = [f64::from(r.center().x), f64::from(r.center().y)];
        assert!((got[0] - want[0]).det_hypot(got[1] - want[1]) < 40.0, "number {n} belongs to the point at {xy:?}: {got:?} vs {want:?}");
    }
    // The third pick places Symmetry, and the numbers go with it.
    let at = h.call("ui.at", json!({"sketch":[0,0]}))["result"].clone();
    h.step(&json!({ "click": at })).unwrap();
    h.frames(2);
    for n in 1..=3 {
        assert!(crate::scenario::rect_of(&format!("viewport:constraint_pick:{n}")).is_none(), "number {n} goes once the constraint is placed");
    }
}

/// #28169: the numbering is not Symmetry's own. A two-pick constraint waits only once — after its
/// first pick — and is numbered there too; Escape cancels and clears it.
#[test]
fn pending_picks_are_numbered_for_a_two_pick_constraint_as_well() {
    let mut h = between_two_lines();
    h.app.start("sketch.constraint.equal");
    h.frames(2);
    assert!(crate::scenario::rect_of("viewport:constraint_pick:1").is_none(), "nothing is numbered before the first pick");
    let first = h.call("ui.at", json!({"sketch":[3,10]}))["result"].clone();
    h.step(&json!({ "click": first })).unwrap();
    h.frames(2);
    assert!(crate::scenario::rect_of("viewport:constraint_pick:2").is_none(), "the pick not yet made is not numbered");
    // On the curve it belongs to, at its middle, where a one-curve constraint's glyph goes.
    let r = crate::scenario::rect_of("viewport:constraint_pick:1").expect("the first pick is numbered while the tool waits");
    let want = h.at(&json!({"sketch":[3.0, 10.0]})).unwrap();
    let got = [f64::from(r.center().x), f64::from(r.center().y)];
    assert!((got[0] - want[0]).det_hypot(got[1] - want[1]) < 40.0, "the number sits on the middle of the curve picked: {got:?} vs {want:?}");
    h.step(&json!({ "key": "Escape" })).unwrap();
    h.frames(2);
    assert!(crate::scenario::rect_of("viewport:constraint_pick:1").is_none(), "cancelling clears the numbers");
}

/// The centre of pick `n`'s number on screen, which must be there.
fn number_centre(n: usize) -> [f64; 2] {
    let r = crate::scenario::rect_of(&format!("viewport:constraint_pick:{n}")).unwrap_or_else(|| panic!("pick {n} is numbered"));
    [f64::from(r.center().x), f64::from(r.center().y)]
}

fn held_picks(h: &Harness) -> usize {
    h.app.tool.as_ref().map_or(0, |t| t.picks.len())
}

/// #28169: an origin axis pick (#15461) is numbered on the axis, where the view shows it, and not
/// on the origin point, which is a pick of its own.
#[test]
fn an_origin_axis_pick_is_numbered_on_the_axis_clear_of_the_origin_point() {
    let mut h = Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.point", json!({"point":[10,5],"id":"p"})).unwrap();
    h.app.run("sketch.point", json!({"point":[-12,-3],"id":"q"})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.app.start("sketch.constraint.symmetry");
    // The Y axis away from the origin point, then p: two picks, Symmetry still waiting for a third.
    for xy in [[0.0, 6.0], [10.0, 5.0]] {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
    h.frames(2);
    assert_eq!(held_picks(&h), 2, "the axis and the point are both held as picks");
    let (one, two) = (number_centre(1), number_centre(2));
    // Off the axis as the view shows it, whichever way the view turns the sketch.
    let (origin, up) = (h.at(&json!({"sketch":[0.0, 0.0]})).unwrap(), h.at(&json!({"sketch":[0.0, 30.0]})).unwrap());
    let axis = [up[0] - origin[0], up[1] - origin[1]];
    let off = ((one[0] - origin[0]) * axis[1] - (one[1] - origin[1]) * axis[0]).abs() / axis[0].det_hypot(axis[1]);
    assert!(off < 25.0, "1 is on the Y axis: {one:?} is {off} px off the line from {origin:?} to {up:?}");
    assert!((one[0] - origin[0]).det_hypot(one[1] - origin[1]) > 60.0, "1 is clear of the origin point, a pick of its own: {one:?} vs {origin:?}");
    let p = h.at(&json!({"sketch":[10.0, 5.0]})).unwrap();
    assert!((two[0] - p[0]).det_hypot(two[1] - p[1]) < 40.0, "2 is beside the point picked second: {two:?} vs {p:?}");
}

/// #28169: a body's edge picked for a constraint (#6348) is numbered where it was picked, beside
/// the highlight ring it already has there.
#[test]
fn a_body_edge_pick_is_numbered_where_it_was_picked() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":"30 mm"})).unwrap();
    h.app.run("sketch.point", json!({"point":[20,45],"id":"q"})).unwrap();
    h.app.cam.target = solidcraft_values::Vec3::new(20.0, 20.0, 20.0);
    h.app.cam.distance = 200.0;
    h.settle();
    // The box's top edge at x = 40, away from its middle (y = 15) and at it, picked first:
    // Coincident waits for q.
    for y in [5.0, 15.0] {
        h.app.start("sketch.constraint.coincident");
        click_world(&mut h, [40.0, y, 20.0]);
        h.frames(2);
        assert_eq!(held_picks(&h), 1, "the edge is held as the first pick: {:?}", h.app.status);
        // Beside the place on the edge the pick holds, which is where its highlight ring is drawn.
        let pick: serde_json::Value = serde_json::from_str(&h.app.tool.as_ref().unwrap().picks[0]).unwrap();
        assert_eq!(pick.get("midpoint").is_some(), y == 15.0, "{pick}");
        let edge = pick.get("midpoint").unwrap_or(&pick)["edge"].clone();
        let want = h.call("ui.at", json!({ "world": edge }))["result"].clone();
        let want = [want[0].as_f64().unwrap(), want[1].as_f64().unwrap()];
        let one = number_centre(1);
        assert!((one[0] - want[0]).det_hypot(one[1] - want[1]) < 40.0, "1 is beside the edge where it was picked: {one:?} vs {want:?} ({pick})");
    }
}

/// #28169: a pick the view no longer shows suppresses the numbers for the whole set. Numbering only
/// the picks in view would leave a 2 on screen with no 1, which reads worse than no numbers at all.
#[test]
fn a_pick_out_of_view_suppresses_the_numbers_rather_than_leaving_a_gap() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.point", json!({"point":[2,1],"id":"p"})).unwrap();
    h.app.run("sketch.point", json!({"point":[20,-15],"id":"q"})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.app.start("sketch.constraint.symmetry");
    for xy in [[2.0, 1.0], [20.0, -15.0]] {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
    h.frames(2);
    assert_eq!(held_picks(&h), 2, "both points are held as picks");
    let _both_in_view = (number_centre(1), number_centre(2));
    // Zoom in on the origin: p stays in view, q leaves it, and the tool keeps both picks.
    h.app.cam.distance = 25.0;
    h.frames(2);
    assert_eq!(held_picks(&h), 2, "a camera move keeps the picks");
    for n in 1..=2 {
        let r = crate::scenario::rect_of(&format!("viewport:constraint_pick:{n}"));
        assert!(r.is_none(), "q is out of view, so neither pick is numbered: {n} was at {r:?}");
    }
}

/// #28169: a pick's number keeps off the constraint glyph the picked curve already carries. A
/// glyph sits to one side of its curve's middle, which side depending on the way the curve was
/// drawn, so "under the pick" is the glyph's own place for half of all curves.
#[test]
fn a_picks_number_keeps_off_the_glyph_its_curve_carries() {
    // `left` and `right` are both fixed and drawn opposite ways, so their Fix glyphs sit on opposite sides.
    for (line, x) in [("left", 0.0), ("right", 10.0)] {
        let mut h = between_two_lines();
        h.app.start("sketch.constraint.equal");
        let at = h.call("ui.at", json!({"sketch":[x, 10.0]}))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
        h.frames(2);
        assert_eq!(held_picks(&h), 1, "{line} is held as the first pick");
        let r = crate::scenario::rect_of("viewport:constraint_pick:1").unwrap_or_else(|| panic!("{line} is numbered"));
        assert!(crate::sketch_tools::clear_of_glyphs(r), "{line}'s number at {r:?} covers a constraint glyph");
    }
}

/// #28169: a pick's number goes under the pick, else over it, else beside it, taking the first
/// place that is free and wholly in view, and nowhere when none is: a number half out of view or
/// on top of a glyph misreads.
#[test]
fn a_picks_number_takes_the_first_free_place_around_the_pick_or_none() {
    let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 200.0));
    // Where the number's middle is from the pick: [right, down].
    let spot = |x: f32, y: f32, taken: &dyn Fn(egui::Rect) -> bool| {
        super::chip_spot(egui::pos2(x, y), 1, view, taken).map(|r| [r.center().x - x, r.center().y - y])
    };
    let (under, over, right, left) = ([0.0, 16.0], [0.0, -16.0], [20.0, 0.0], [-20.0, 0.0]);
    assert_eq!(spot(100.0, 100.0, &|_| false), Some(under));
    assert_eq!(spot(100.0, 100.0, &|r| r.center().y > 100.0), Some(over), "under is taken");
    assert_eq!(spot(100.0, 100.0, &|r| r.center().y != 100.0), Some(right), "under and over are taken");
    assert_eq!(spot(100.0, 100.0, &|r| r.center().x >= 100.0), Some(left), "only the left is free");
    assert_eq!(spot(100.0, 100.0, &|_| true), None, "every place is taken");
    assert_eq!(spot(100.0, 182.0, &|_| false), Some(over), "under has its middle in view, but runs out of the bottom edge");
    assert_eq!(spot(199.0, 100.0, &|_| false), Some(left), "only the left is wholly in view");
}

/// #28169: two picked curves with one middle (crossing lines) keep both numbers readable.
#[test]
fn the_numbers_of_two_picks_with_one_middle_do_not_cover_each_other() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,-10],[20,10]],"ids":["rising"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,10],[20,-10]],"ids":["falling"]})).unwrap();
    h.settle();
    h.app.start("sketch.constraint.symmetry");
    for xy in [[-10.0, -5.0], [-10.0, 5.0]] {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
    h.frames(2);
    assert_eq!(held_picks(&h), 2, "both lines are held as picks");
    let [one, two] =
        [1, 2].map(|n| crate::scenario::rect_of(&format!("viewport:constraint_pick:{n}")).unwrap_or_else(|| panic!("pick {n} is numbered")));
    assert!(!one.intersects(two), "1 at {one:?} and 2 at {two:?} cover each other");
}

/// Starts `tool` and clicks the sketch at `points`, in that order; the picks it then holds are drawn.
fn hold(h: &mut Harness, tool: &'static str, points: &[[f64; 2]]) {
    h.app.start(tool);
    for xy in points {
        let at = h.call("ui.at", json!({ "sketch": xy }))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
    }
    h.frames(2);
}

/// Pick `n`'s number is beside the place `xy` of the sketch.
fn assert_numbered_at(h: &mut Harness, n: usize, xy: [f64; 2]) {
    let (got, want) = (number_centre(n), h.at(&json!({ "sketch": xy })).unwrap());
    assert!((got[0] - want[0]).det_hypot(got[1] - want[1]) < 40.0, "{n} is beside the pick at {xy:?}: {got:?} vs {want:?}");
}

fn numbered(n: usize) -> bool {
    crate::scenario::rect_of(&format!("viewport:constraint_pick:{n}")).is_some()
}

/// #28169: Horizontal and Vertical wait for a second point as the other constraints do, and number
/// the first; the number goes when the second point places the constraint.
#[test]
fn horizontal_and_vertical_number_the_point_they_hold() {
    for tool in ["sketch.constraint.horizontal", "sketch.constraint.vertical", "sketch.constraint.horizontal_vertical"] {
        let mut h = two_points_picked();
        hold(&mut h, tool, &[[10.0, 5.0]]);
        assert_numbered_at(&mut h, 1, [10.0, 5.0]);
        assert!(!numbered(2), "{tool}: the pick not yet made is not numbered");
        let at = h.call("ui.at", json!({"sketch":[-12, -3]}))["result"].clone();
        h.step(&json!({ "click": at })).unwrap();
        h.frames(2);
        assert!(!numbered(1), "{tool}: the number goes once the constraint is placed");
    }
}

/// #28169: a line's middle held as a point is numbered there: Horizontal's with Shift held, and
/// Coincident's (#26244).
#[test]
fn a_lines_middle_held_as_a_point_is_numbered_there() {
    let mut h = between_two_lines();
    h.app.start("sketch.constraint.horizontal");
    let at = h.call("ui.at", json!({"sketch":[3, 10]}))["result"].clone();
    h.step(&json!({ "click": at, "shift": true })).unwrap();
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().unwrap().point_picks, [json!({"midpoint":"mid"})]);
    assert_numbered_at(&mut h, 1, [3.0, 10.0]);

    let mut h = between_two_lines();
    hold(&mut h, "sketch.constraint.coincident", &[[3.0, 10.0]]);
    assert_eq!(h.app.tool.as_ref().unwrap().picks, [json!({"midpoint":"mid"}).to_string()]);
    assert_numbered_at(&mut h, 1, [3.0, 10.0]);
}

/// #28169: an infinite construction line's middle is held and numbered as any line's is.
#[test]
fn an_infinite_lines_middle_is_numbered_there() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.construction_line", json!({"at":[5, 0], "through":[15, 10]})).unwrap();
    h.app.cam.distance = 80.0;
    h.settle();
    let far = {
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        sk.curves.iter().find(|c| c.infinite).expect("the line is infinite").id.clone()
    };
    let middle = (point(&h, &format!("{far}.start")) + point(&h, &format!("{far}.end"))) * 0.5;
    h.app.start("sketch.constraint.vertical");
    let at = h.call("ui.at", json!({"sketch":[middle.x, middle.y]}))["result"].clone();
    h.step(&json!({ "click": at, "shift": true })).unwrap();
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().unwrap().point_picks, [json!({ "midpoint": far })]);
    assert_numbered_at(&mut h, 1, [middle.x, middle.y]);
}

/// #28169: Curvature, Constrainer and Polygon number their picks too, and Escape clears the
/// numbers. A dimension's pick is not numbered.
#[test]
fn curvature_constrainer_and_polygon_number_their_picks() {
    let lines = [[0.0, 14.0], [10.0, 14.0]];
    for (tool, held) in [("sketch.constraint.curvature", 1), ("sketch.constrainer", 2), ("sketch.constraint.polygon", 2)] {
        let mut h = between_two_lines();
        hold(&mut h, tool, &lines[..held]);
        assert_eq!(held_picks(&h), held, "{tool}: {:?}", h.app.status);
        for (n, line) in (1..).zip(&lines[..held]) {
            assert_numbered_at(&mut h, n, [line[0], 10.0]);
        }
        assert!(!numbered(held + 1), "{tool}: only the picks taken so far are numbered");
        h.step(&json!({ "key": "Escape" })).unwrap();
        h.frames(2);
        assert!(!numbered(1), "{tool}: Escape clears the numbers");
    }
    let mut h = two_points_picked();
    hold(&mut h, "sketch.dimension", &[[10.0, 5.0]]);
    assert_eq!(held_picks(&h), 1, "the dimension holds the point");
    assert!(!numbered(1), "a dimension's pick is not numbered");
}

/// #28169: Constrainer takes any number of picks, so a number can have two digits: it takes a wider
/// place, and points just far enough apart for one digit still have numbers that do not overlap.
#[test]
fn two_digit_numbers_of_close_picks_do_not_cover_each_other() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.cam.distance = 160.0;
    h.settle();
    // 19 px apart: wider than a one-digit number, narrower than a two-digit one.
    let (a, b) = (h.at(&json!({"sketch":[0.0, 0.0]})).unwrap(), h.at(&json!({"sketch":[10.0, 0.0]})).unwrap());
    let step = 190.0 / (b[0] - a[0]).abs();
    let points: Vec<[f64; 2]> = (0..12).map(|i| [(f64::from(i) - 6.0) * step, 5.0]).collect();
    for p in &points {
        h.app.run("sketch.point", json!({ "point": p })).unwrap();
    }
    h.settle();
    hold(&mut h, "sketch.constrainer", &points);
    assert_eq!(held_picks(&h), 12, "{:?}", h.app.status);
    let chips: Vec<_> = (1..=12).map(|n| crate::scenario::rect_of(&format!("viewport:constraint_pick:{n}")).unwrap()).collect();
    for (i, one) in chips.iter().enumerate() {
        assert!(chips[i + 1..].iter().all(|other| !one.intersects(*other)), "{} is covered by a later number: {chips:?}", i + 1);
    }
}
