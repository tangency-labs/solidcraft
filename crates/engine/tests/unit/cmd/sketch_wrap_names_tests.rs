//! How a wrapped sketch finds its face and its place again when the model changes (#43476): by the
//! names it keeps, never by where they were picked. A pick that is gone fails the sketch and is named;
//! nothing nearby takes its place.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::FaceSurface;
use solidcraft_sketch::{Link, LinkSource, WrapPlace, WrapSide};

use super::tests::{NEAR, along, bar, flat, flat_on, near, pieces, run, sketch, wires};
use crate::Session;

const WRAP: &str = "sketch.wrap_to_face";

fn edit(s: &mut Session, feature: &str, set: Value) {
    run(s, "timeline.edit", json!({"feature": feature, "set": set}));
}

fn suppress(s: &mut Session, feature: &str, off: bool) {
    run(s, "timeline.suppress", json!({"features": [feature], "suppressed": off}));
}

/// A line from the sketch's origin, 5 along its X and 3 up.
fn line(s: &mut Session) {
    run(s, "sketch.line", json!({"points": [[0, 0], [5, 3]]}));
}

/// `Flat` with [`line`], and that wrapped in `Marks` as `p` says. Gives the 3D curve's id.
fn wrapped(s: &mut Session, p: Value) -> String {
    flat(s, line);
    wrap(s, p)
}

/// `Flat` wrapped in the open sketch `Marks`, which is then finished.
fn wrap(s: &mut Session, mut p: Value) -> String {
    p["source"] = json!("Flat");
    let r = run(s, WRAP, p);
    run(s, "sketch.finish", json!({}));
    let w = wires(&r);
    assert_eq!(w.len(), 1, "{r}");
    w[0].clone()
}

/// Where the 3D curve `wire` starts and ends: the sketch's origin, and its point (5, 3).
fn ends(s: &Session, wire: &str) -> [Vec3; 2] {
    assert_eq!(why(s), None);
    let all = pieces(s, wire);
    [all[0][0], all[all.len() - 1][1]]
}

#[track_caller]
fn starts_at(s: &Session, wire: &str, at: [f64; 3]) {
    let [start, _] = ends(s, wire);
    assert!(near(start, at.into()), "{start:?}, not {at:?}");
}

/// Why the sketch `Marks` fails.
fn why(s: &Session) -> Option<String> {
    let id = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    s.model.results.iter().find(|r| r.id == id).unwrap().error.clone()
}

fn link(s: &Session) -> Link {
    sketch(s, "Marks").links[0].clone()
}

fn place(s: &Session) -> WrapPlace {
    let LinkSource::WrappedOnFace { place, .. } = link(s).source else { panic!("a wrapped sketch") };
    *place
}

/// The sketch says each of `words`, and holds no curve anywhere else than where it was last: it fails.
#[track_caller]
fn fails_saying(s: &Session, words: &[&str]) {
    let said = why(s).expect("the sketch fails");
    for word in words {
        assert!(said.contains(word), "{said}: no `{word}`");
    }
}

/// A plate `Plate` with two posts of radius 10 joined to it: `A` on the Z axis and `B` 40 along X.
fn posts() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, -5], "length": 120, "width": 40, "height": 5, "body_name": "Plate"}));
    for (name, x) in [("A", 0), ("B", 40)] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 10, "height": 40, "base": [x, 0, 0], "operation": "join", "targets": ["Plate"], "name": name}),
        );
    }
    s
}

/// The post a wrap is on moves away, so that the other one is now nearest where the face was picked.
/// Found by that point, as a link on a face was, the wrap would go to the other post.
#[test]
fn a_wrap_stays_on_its_face_when_another_is_nearer() {
    let mut s = posts();
    let w = wrapped(&mut s, json!({"face": [10, 0, 30]}));
    starts_at(&s, &w, [10.0, 0.0, 20.0]);
    edit(&mut s, "A", json!({"base": [80, 0, 0]}));

    let st = s.model.state();
    let plate = &st.body("Plate").unwrap().body;
    let (_, nearest) = plate.nearest_face(Vec3::new(10.0, 0.0, 30.0)).unwrap();
    let Some(FaceSurface::Cylinder { origin, .. }) = solidcraft_kernel::face_surface(plate, nearest) else { panic!("a post") };
    assert!((origin.x - 40.0).abs() < 1e-9, "by the point, the old way, it is on `B`: {origin:?}");
    drop(st);

    starts_at(&s, &w, [90.0, 0.0, 20.0]);
    edit(&mut s, "A", json!({"base": [0, 0, 0]}));
    starts_at(&s, &w, [10.0, 0.0, 20.0]);
}

/// The post is taken away: the sketch fails, naming the pick, what made it and what to do, and the
/// wrap does not go to the post that is left. The post back, so is the wrap.
#[test]
fn a_face_that_is_gone_is_said_and_no_other_is_taken() {
    let mut s = posts();
    let w = wrapped(&mut s, json!({"face": [10, 0, 30]}));
    let first = along(&s, &w, 10);
    suppress(&mut s, "A", true);
    fails_saying(&s, &["the face the sketch wrapped round `Plate` lies on is gone (made by A)", "pick the face again"]);
    suppress(&mut s, "A", false);
    assert_eq!(why(&s), None);
    assert!(along(&s, &w, 10).iter().zip(&first).all(|(a, b)| a.dist(*b) < 1e-9));
}

/// A wrap the design was saved with as lost already keeps its curves and says so, as a projection does
/// (#11675): the features after the sketch were built from them. Its face back, it is on it and lost no
/// more. One that is lost only now fails the sketch.
#[test]
fn a_wrap_saved_as_lost_keeps_its_curves() {
    let mut s = posts();
    let w = wrapped(&mut s, json!({"face": [10, 0, 30]}));
    let first = along(&s, &w, 10);
    let is_where_it_was = |s: &Session| along(s, &w, 10).iter().zip(&first).all(|(a, b)| a.dist(*b) < 1e-9);
    let id = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    let warning = |s: &Session| s.model.results.iter().find(|r| r.id == id).unwrap().warning.clone();
    suppress(&mut s, "A", true);
    fails_saying(&s, &["is gone (made by A)"]);

    s.doc_mut().sketch_mut(id).unwrap().links[0].lost = true;
    edit(&mut s, "B", json!({"height": 30}));
    assert_eq!(why(&s), None);
    assert!(is_where_it_was(&s) && link(&s).lost);
    let said = warning(&s).expect("it says so");
    assert!(said.contains("was lost already when the design was saved; last geometry retained"), "{said}");

    suppress(&mut s, "A", false);
    assert_eq!((why(&s), warning(&s)), (None, None));
    assert!(is_where_it_was(&s) && !link(&s).lost);
}

/// A cone made lower, so that a wrapped line 10 long up its side from z = 20 would run over the tip: the
/// sketch fails with the reason, and nothing is built from the curve it had. Shown, it still has that one.
/// The cone as it was gives the first curve again. A wrap saved as lost keeps its curve and says so.
#[test]
fn a_wrap_that_is_refused_on_a_rebuild_fails_its_sketch() {
    let mut s = crate::session();
    run(&mut s, "solid.cone", json!({"radius": 10, "height": 40, "name": "Tip", "body_name": "T"}));
    flat(&mut s, |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [0, 10]]}));
    });
    let w = wires(&run(&mut s, WRAP, json!({"source": "Flat", "face": [7.5, 0, 10]})))[0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let first = along(&s, &w, 10);
    // The side is √(10² + 40²) long for its 40 of height: the line ends 10 · 40 / √1700 higher.
    assert!((first.last().unwrap().z - (20.0 + 400.0 / 1700_f64.sqrt())).abs() < NEAR, "{first:?}");
    let is_where_it_was = |s: &Session| along(s, &w, 10).iter().zip(&first).all(|(a, b)| a.dist(*b) < 1e-9);

    // The tip is now 2 above the line's start, along the side √(10² + 22²) / 11 = 2.2.
    edit(&mut s, "Tip", json!({"height": 22}));
    let reason = why(&s).expect("the sketch fails");
    assert!(reason.contains("reaches the cone's tip"), "{reason}");
    let id = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    let shown = s.model.failed_sketch_shown(&s.doc, id).expect("it is still shown");
    let end = shown.sketch.wires[0].pts.last().copied().unwrap();
    assert!(shown.sketch.links[0].lost && end.dist(first[10]) < 1e-9, "{end:?}");
    edit(&mut s, "Tip", json!({"height": 40}));
    assert_eq!(why(&s), None);
    assert!(is_where_it_was(&s) && !link(&s).lost);

    s.doc_mut().sketch_mut(id).unwrap().links[0].lost = true;
    edit(&mut s, "Tip", json!({"height": 22}));
    assert_eq!(why(&s), None);
    assert!(is_where_it_was(&s) && link(&s).lost);
    let said = s.model.results.iter().find(|r| r.id == id).unwrap().warning.clone().expect("it says so");
    assert!(said.contains("was lost already when the design was saved; last geometry retained"), "{said}");
}

/// Placed by the rim of its face, the sketch goes up and down with it, and round the face it is still
/// where it faces. The rim cut in two gives the same height.
#[test]
fn a_wrap_follows_an_edge_round_its_face() {
    let mut s = crate::session();
    bar(&mut s);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-20, -2, 35], "length": 40, "width": 4, "height": 10, "operation": "cut", "targets": ["B"], "name": "Slot"}),
    );
    suppress(&mut s, "Slot", true);
    let w = wrapped(&mut s, json!({"face": [10, 0, 20], "anchor": {"edge": [0, 10, 40]}, "from": [0, 10]}));
    starts_at(&s, &w, [10.0, 0.0, 30.0]);
    edit(&mut s, "Bar", json!({"height": "50"}));
    starts_at(&s, &w, [10.0, 0.0, 40.0]);
    edit(&mut s, "Bar", json!({"height": "40"}));
    starts_at(&s, &w, [10.0, 0.0, 30.0]);
    suppress(&mut s, "Slot", false);
    starts_at(&s, &w, [10.0, 0.0, 30.0]);
}

/// The bar with the quarter x > 0, y > 0 cut away from top to bottom: its side has two straight
/// edges, and corners where they meet its ends.
fn quarter() -> Session {
    let mut s = crate::session();
    bar(&mut s);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 0, -5], "length": 30, "width": 30, "height": 80, "operation": "cut", "targets": ["B"], "name": "Quarter"}),
    );
    s
}

/// Placed by an edge along its face, the sketch goes round with it, level with its own origin.
#[test]
fn a_wrap_follows_an_edge_along_its_face() {
    let mut s = quarter();
    let w = wrapped(&mut s, json!({"face": [-10, 0, 20], "anchor": {"edge": [0, 10, 33]}}));
    starts_at(&s, &w, [0.0, 10.0, 20.0]);
    edit(&mut s, "Quarter", json!({"corner": [3, 3, -5]}));
    starts_at(&s, &w, [3.0, 91_f64.sqrt(), 20.0]);
    edit(&mut s, "Quarter", json!({"corner": [0, 0, -5]}));
    starts_at(&s, &w, [0.0, 10.0, 20.0]);
    suppress(&mut s, "Quarter", true);
    fails_saying(&s, &["the edge the sketch wrapped round `B` is placed by is gone", "Quarter", "pick another corner, edge or sketch point"]);
    suppress(&mut s, "Quarter", false);
    starts_at(&s, &w, [0.0, 10.0, 20.0]);
}

/// Placed at a corner, picked as one or as a bare point there, the sketch goes where the corner goes.
#[test]
fn a_wrap_follows_a_corner() {
    for anchor in [json!({"vertex": [0, 10, 40]}), json!([0, 10, 40])] {
        let mut s = quarter();
        let w = wrapped(&mut s, json!({"face": [-10, 0, 20], "anchor": anchor, "from": [0, 10]}));
        starts_at(&s, &w, [0.0, 10.0, 30.0]);
        assert!(link(&s).vertex_name.is_some() && link(&s).edge_name.is_none());
        edit(&mut s, "Quarter", json!({"corner": [3, 3, -5]}));
        edit(&mut s, "Bar", json!({"height": "50"}));
        starts_at(&s, &w, [3.0, 91_f64.sqrt(), 40.0]);
        suppress(&mut s, "Quarter", true);
        fails_saying(&s, &["the corner the sketch wrapped round `B` is placed by is gone", "Quarter", "pick another corner, edge or sketch point"]);
        suppress(&mut s, "Quarter", false);
        starts_at(&s, &w, [3.0, 91_f64.sqrt(), 40.0]);
    }
}

/// Placed at a point of another sketch, it follows that point, and says so when it is deleted.
#[test]
fn a_wrap_follows_a_sketch_point() {
    let mut s = crate::session();
    bar(&mut s);
    let spot = |h: i32| json!({"origin": [0, 0, h], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(&mut s, "sketch.create", json!({"plane": spot(15), "name": "Spot"}));
    // Off the bar: the place is the nearest point of its side.
    run(&mut s, "sketch.point", json!({"point": [0, 25], "id": "here"}));
    run(&mut s, "sketch.finish", json!({}));
    let w = wrapped(&mut s, json!({"face": [10, 0, 20], "anchor": {"sketch": "Spot", "point": "here"}}));
    starts_at(&s, &w, [0.0, 10.0, 15.0]);
    run(&mut s, "sketch.redefine", json!({"sketch": "Spot", "plane": spot(25)}));
    starts_at(&s, &w, [0.0, 10.0, 25.0]);
    run(&mut s, "sketch.edit", json!({"sketch": "Spot"}));
    run(&mut s, "sketch.delete", json!({"entities": ["here"]}));
    run(&mut s, "sketch.finish", json!({}));
    fails_saying(&s, &["the sketch point the sketch wrapped round `B` is placed by is gone", "pick another corner, edge or sketch point"]);
}

/// A bare point on a 3D point of an earlier sketch, with no corner, edge or flat point there, is that point.
#[test]
fn a_bare_point_finds_a_3d_point() {
    let mut s = crate::session();
    bar(&mut s);
    run(&mut s, "sketch.create3d", json!({"name": "Spot"}));
    let here = run(&mut s, "sketch.point3d", json!({"point": [0, 25, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let w = wrapped(&mut s, json!({"face": [10, 0, 20], "anchor": [0, 25, 15]}));
    starts_at(&s, &w, [0.0, 10.0, 15.0]);
    let anchor = place(&s).anchor;
    assert!(matches!(anchor.as_deref(), Some(LinkSource::SketchPoint { .. })), "{anchor:?}, {here}");
}

/// A flat cut across the bar gives its side two straight edges between the same two faces, so their
/// names don't tell them apart: neither they nor their corners can place a wrap, and it says so.
#[test]
fn a_pick_no_name_tells_apart_is_refused() {
    let mut s = crate::session();
    bar(&mut s);
    run(&mut s, "solid.box", json!({"corner": [5, -20, -5], "length": 30, "width": 40, "height": 80, "operation": "cut", "targets": ["B"]}));
    flat(&mut s, line);
    let y = 75_f64.sqrt();
    for (anchor, says) in [
        (json!({"edge": [5, y, 20]}), "this edge of `B` can't be told from another one by its name"),
        (json!({"vertex": [5, y, 40]}), "this corner of `B` can't be told from another one by its name"),
    ] {
        let saved = s.doc.to_json();
        let e = s.execute(WRAP, &json!({"source": "Flat", "face": [-10, 0, 20], "anchor": anchor})).unwrap_err().to_string();
        assert!(e.contains(says), "{e}");
        assert_eq!(s.doc.to_json(), saved);
    }
}

/// The face cut in two is still the one face, whichever way round the wrap was made: the curves run
/// over the cut and are not past its edge.
#[test]
fn a_face_in_pieces_is_one_face() {
    for (cut_first, at) in [(false, 20), (true, 30), (true, 20)] {
        let mut s = crate::session();
        bar(&mut s);
        let plane = json!({"origin": [0, 0, 22], "normal": [0, 0, 1]});
        run(&mut s, "solid.split_face", json!({"faces": [[-10, 0, 30]], "body": "B", "plane": plane, "name": "Cut"}));
        suppress(&mut s, "Cut", !cut_first);
        flat(&mut s, line);
        let r = run(&mut s, WRAP, json!({"source": "Flat", "face": [-10, 0, at]}));
        assert_eq!(r["past_face"], json!(false), "cut first {cut_first}, at {at}: {r}");
        run(&mut s, "sketch.finish", json!({}));
        let w = wires(&r)[0].clone();
        for off in [cut_first, !cut_first] {
            starts_at(&s, &w, [10.0, 0.0, 20.0]);
            suppress(&mut s, "Cut", off);
        }
        starts_at(&s, &w, [10.0, 0.0, 20.0]);
    }
}

/// With nothing picked the place on the face is where the face looks the way the sketch does, level
/// with its origin. By hand, on the bar and on a cone whose radius is 30 at 0 and 10 at 40.
#[test]
fn without_an_anchor_the_sketch_lies_on_the_side_it_faces() {
    let up = |z: f64, r: f64| [r, 0.0, z];
    for (plane, bar_at, cone_at) in [
        (json!("YZ"), up(0.0, 10.0), up(0.0, 30.0)),
        (json!("XZ"), [0.0, 10.0, 0.0], [0.0, 30.0, 0.0]),
        // Lying flat it faces no side, and is laid so that its X runs to the right.
        (json!("XY"), [0.0, -10.0, 0.0], [0.0, -30.0, 0.0]),
        (json!({"origin": [5, 7, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}), [0.0, -10.0, 20.0], [0.0, -20.0, 20.0]),
        (json!({"origin": [5, 7, 20], "x_dir": [0, -1, 0], "y_dir": [0, 0, 1]}), up(20.0, -10.0), up(20.0, -20.0)),
    ] {
        for (cone, at) in [(false, bar_at), (true, cone_at)] {
            let mut s = crate::session();
            if cone {
                run(&mut s, "solid.cone", json!({"radius": 30, "top_radius": 10, "height": 40, "body_name": "B"}));
            } else {
                bar(&mut s);
            }
            flat_on(&mut s, plane.clone(), line);
            let w = wrap(&mut s, json!({"face": if cone { json!([0, 20, 20]) } else { json!([0, 10, 20]) }}));
            starts_at(&s, &w, at);
            let [start, end] = ends(&s, &w);
            assert!(end.z > start.z, "{plane}: its Y runs up the face");
        }
    }
}

/// `Flat` turned `degrees` back from upright about its Y axis, which lies along Y: its X, which ran up,
/// tips toward -X. It faces +X until it lies flat.
fn tipped(degrees: f64) -> Value {
    let (sin, cos) = degrees.to_radians().det_sin_cos();
    json!({"origin": [60, 0, 20], "x_dir": [-sin, 0, cos], "y_dir": [0, -1, 0]})
}

/// Which side a sketch is on is chosen when it is wrapped. Tilted through 45 degrees and past it, where a
/// new wrap would go by its other direction and lie a quarter round, it stays. Lying flat it faces no
/// side any more: it fails and asks for a pick, and edited, the choice is made again.
#[test]
fn a_tilted_sketch_stays_on_its_side() {
    let mut s = crate::session();
    bar(&mut s);
    flat_on(&mut s, tipped(0.0), line);
    let w = wrap(&mut s, json!({"face": [10, 0, 20]}));
    assert_eq!(place(&s).sense.side, WrapSide::Front);
    for degrees in [30.0, 44.0, 46.0, 60.0, 89.0] {
        run(&mut s, "sketch.redefine", json!({"sketch": "Flat", "plane": tipped(degrees)}));
        starts_at(&s, &w, [10.0, 0.0, 20.0]);
    }
    run(&mut s, "sketch.redefine", json!({"sketch": "Flat", "plane": tipped(90.0)}));
    fails_saying(&s, &["now faces along the face's axis, which gives no side", "pick a corner, an edge or a sketch point"]);
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    let id = link(&s).id;
    run(&mut s, WRAP, json!({"source": "Flat", "face": [10, 0, 20], "link": id}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(place(&s).sense.side, WrapSide::Right);
    starts_at(&s, &w, [0.0, 10.0, 20.0]);

    let mut s = crate::session();
    bar(&mut s);
    flat_on(&mut s, tipped(46.0), line);
    let w = wrap(&mut s, json!({"face": [10, 0, 20]}));
    starts_at(&s, &w, [0.0, 10.0, 20.0]);
}

/// A lying bar tilted a little either way: which way is up along it is chosen once, so the sketch does
/// not turn over. Worked out again it would, as the axis' sense goes by its Z first.
#[test]
fn a_lying_bar_keeps_its_way_up() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "axis": [1, 0, 0], "name": "Bar", "body_name": "B"}));
    flat_on(&mut s, json!({"origin": [20, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}), line);
    let w = wrap(&mut s, json!({"face": [20, 0, 10]}));
    starts_at(&s, &w, [20.0, 0.0, 10.0]);
    let [_, level] = ends(&s, &w);
    assert!((level.x - 23.0).abs() < NEAR, "{level:?}: its Y runs toward +X");
    for tilt in [0.02, -0.02] {
        edit(&mut s, "Bar", json!({"axis": [1, 0, tilt]}));
        let [_, end] = ends(&s, &w);
        assert!(end.dist(level) < 1.0, "tilted by {tilt}: {end:?}, from {level:?}");
        assert_eq!(cad_geom::flat_place::upward([1.0, 0.0, tilt])[0].signum(), tilt.signum(), "chosen again it would turn over");
    }
    edit(&mut s, "Bar", json!({"axis": [0, 0, 1]}));
    fails_saying(&s, &["has turned square to the way that was up", "edit the wrap to choose the way up again"]);
}

/// Edited with the picks it has, after the model has moved, a wrap keeps the face and the corner its names
/// find: the points it was picked at are now somewhere else. A new point is a new pick.
#[test]
fn an_edit_keeps_the_picks_that_were_not_changed() {
    let mut s = posts();
    let w = wrapped(&mut s, json!({"face": [10, 0, 30]}));
    edit(&mut s, "A", json!({"base": [80, 0, 0]}));
    let saved = link(&s);
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    let r = run(&mut s, WRAP, json!({"source": "Flat", "face": [10, 0, 30], "body": "Plate", "angle": 90, "link": saved.id}));
    assert_eq!(wires(&r), std::slice::from_ref(&w));
    starts_at(&s, &w, [90.0, 0.0, 20.0]);
    assert_eq!(link(&s).face_name, saved.face_name);
    let r = run(&mut s, WRAP, json!({"source": "Flat", "face": [50, 0, 30], "link": saved.id}));
    assert_eq!(wires(&r), std::slice::from_ref(&w));
    starts_at(&s, &w, [50.0, 0.0, 20.0]);
    assert_ne!(link(&s).face_name, saved.face_name);

    let mut s = quarter();
    let p = json!({"source": "Flat", "face": [-10, 0, 20], "anchor": [0, 10, 40], "from": [0, 10]});
    let w = wrapped(&mut s, p.clone());
    edit(&mut s, "Quarter", json!({"corner": [3, 3, -5]}));
    let saved = link(&s);
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    let mut again = p;
    (again["link"], again["flip"]) = (json!(saved.id), json!(true));
    run(&mut s, WRAP, again);
    starts_at(&s, &w, [3.0, 91_f64.sqrt(), 30.0]);
    assert_eq!(link(&s).vertex_name, saved.vertex_name);
}

/// The post a wrap is on becomes part of the plate, so its body is gone: its face is found on the plate.
#[test]
fn a_face_that_changes_its_body_is_found_there() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, -5], "length": 120, "width": 40, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "operation": "new", "name": "A", "body_name": "Post"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Post"], "operation": "join", "name": "Join"}));
    suppress(&mut s, "Join", true);
    let w = wrapped(&mut s, json!({"face": [10, 0, 30]}));
    suppress(&mut s, "Join", false);
    starts_at(&s, &w, [10.0, 0.0, 20.0]);
    let LinkSource::WrappedOnFace { body, .. } = link(&s).source else { panic!("a wrapped sketch") };
    assert_eq!(body, "Plate");
}

/// With the join undone the face, or the corner that places the wrap, is on a body of another component
/// again, which the wrap does not name. When that component moves, the wrap moves with it.
#[test]
fn a_wrap_follows_the_component_its_pick_went_to() {
    for (name, picks, before, after) in [
        ("Post", json!({"face": [10, 0, 35]}), [10.0, 0.0, 20.0], [40.0, 0.0, 20.0]),
        ("Block", json!({"face": [10, 0, 35], "anchor": {"vertex": [0, 15, 30]}}), [0.0, 10.0, 30.0], [0.0, 10.0, 25.0]),
    ] {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        if name == "Post" {
            run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "operation": "new", "body_name": "Post"}));
        } else {
            run(&mut s, "solid.box", json!({"corner": [0, 15, 0], "length": 10, "width": 5, "height": 30, "operation": "new", "body_name": "Block"}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-20, -20, -5], "length": 120, "width": 40, "height": 5, "operation": "new", "body_name": "Plate"}),
        );
        if name == "Block" {
            run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "operation": "join", "targets": ["Plate"]}));
        }
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": [name], "operation": "join", "name": "Join"}));
        let w = wrapped(&mut s, picks);
        starts_at(&s, &w, before);
        suppress(&mut s, "Join", true);
        starts_at(&s, &w, before);
        // The model finds it on the other body; the design names the one it was picked on.
        let marks = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
        let (found, kept) = (link(&s).source, s.doc.sketch(marks).unwrap().links[0].source.clone());
        assert!(found.bodies().contains(&name), "{found:?}");
        assert!(kept.bodies().iter().all(|body| *body == "Plate"), "{kept:?}");

        let by = if name == "Post" { [30, 0, 0] } else { [0, 0, -5] };
        run(&mut s, "occurrence.move", json!({"occurrence": "Part", "translate": by, "capture": true}));
        starts_at(&s, &w, after);
        let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        starts_at(&opened, &w, after);
    }
}

/// Edited with the picks as they were made, on a body that is joined to another since: they are kept, given
/// with that body or as a bare point.
#[test]
fn an_edit_keeps_a_pick_whose_body_was_joined() {
    for bare in [false, true] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-20, -20, -5], "length": 120, "width": 40, "height": 5, "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"corner": [-5, 15, 0], "length": 10, "width": 5, "height": 30, "operation": "new", "body_name": "Block"}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "operation": "new", "name": "A", "body_name": "Post"}));
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Post", "Block"], "operation": "join", "name": "Join"}));
        suppress(&mut s, "Join", true);
        let w = wrapped(&mut s, json!({"face": [10, 0, 35], "body": "Post", "anchor": {"vertex": [5, 15, 30], "body": "Block"}}));
        let (first, saved) = (along(&s, &w, 5), link(&s));
        suppress(&mut s, "Join", false);
        run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
        let anchor = if bare { json!([5, 15, 30]) } else { json!({"vertex": [5, 15, 30], "body": "Block"}) };
        let r = run(&mut s, WRAP, json!({"source": "Flat", "face": [10, 0, 35], "body": "Post", "anchor": anchor, "link": saved.id}));
        assert_eq!(wires(&r), std::slice::from_ref(&w));
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(why(&s), None);
        let now = link(&s);
        assert_eq!(now.source.bodies(), ["Plate"]);
        assert_eq!((&now.face_name, &now.vertex_name), (&saved.face_name, &saved.vertex_name));
        assert!(along(&s, &w, 5).iter().zip(&first).all(|(a, b)| a.dist(*b) < 1e-6), "{bare}");
    }
}

/// A pin cuts a plate and is kept, then no longer: the hole's wall has the name of the pin's side, but
/// looks the other way, so it is not the face picked. Joined to a block instead, the pin's side is found
/// there, past the hole's wall.
#[test]
fn a_wrap_does_not_go_from_a_pin_to_the_hole_it_cut() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "operation": "new", "body_name": "Pin"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 40], "length": 40, "width": 40, "height": 5, "operation": "new", "body_name": "Block"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "name": "Cut"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Pin"], "operation": "join", "name": "Join"}));
    suppress(&mut s, "Join", true);
    let w = wrapped(&mut s, json!({"face": [10, 0, 30], "body": "Pin"}));
    starts_at(&s, &w, [10.0, 0.0, 20.0]);
    assert!(!place(&s).sense.inward);
    let name = link(&s).face_name.unwrap();
    let on = |s: &Session| -> Vec<String> {
        let st = s.model.state();
        let has = |b: &&solidcraft_doc::ModelBody| solidcraft_doc::naming::face_names(b).contains(&name);
        st.bodies.iter().filter(has).map(|b| b.name.clone()).collect()
    };

    suppress(&mut s, "Join", false);
    let mut both = on(&s);
    both.sort();
    assert_eq!(both, ["Block", "Plate"]);
    starts_at(&s, &w, [10.0, 0.0, 20.0]);
    assert_eq!(link(&s).source.bodies(), ["Block"]);
    suppress(&mut s, "Join", true);

    edit(&mut s, "Cut", json!({"keep_tools": false}));
    assert_eq!(on(&s), ["Plate"], "only the hole's wall is left with the name");
    fails_saying(&s, &["the face the sketch wrapped round `", "lies on is gone", "pick the face again"]);
    edit(&mut s, "Cut", json!({"keep_tools": true}));
    starts_at(&s, &w, [10.0, 0.0, 20.0]);

    // The wall picked itself is one that looks inward.
    let id = link(&s).id;
    run(&mut s, "sketch.edit", json!({"sketch": "Marks"}));
    run(&mut s, WRAP, json!({"source": "Flat", "face": [10, 0, 5], "body": "Plate", "link": id}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(place(&s).sense.inward);
    assert_eq!(why(&s), None);
}

/// Another face is another choice of the side: from an upright bar to one that lies nearly the way the
/// sketch faces, an edited wrap is laid as a new one is.
#[test]
fn another_face_chooses_the_side_again() {
    let mut s = crate::session();
    bar(&mut s);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 10, "height": 40, "base": [0, 60, 20], "axis": [1, 0, 0.05], "operation": "new", "body_name": "Lying"}),
    );
    flat(&mut s, line);
    let first = run(&mut s, WRAP, json!({"source": "Flat", "face": [10, 0, 20], "body": "B"}));
    let there = json!({"source": "Flat", "face": [20, 60, 31], "body": "Lying"});
    let side = |s: &Session, i: usize| {
        let LinkSource::WrappedOnFace { place, .. } = &s.doc.sketch(s.active_sketch.unwrap()).unwrap().links[i].source else {
            panic!("a wrapped sketch")
        };
        place.sense.side
    };
    assert_eq!(side(&s, 0), WrapSide::Front);
    let mut moved = there.clone();
    moved["link"] = first["link"].clone();
    run(&mut s, WRAP, moved);
    run(&mut s, WRAP, there);
    assert_eq!((side(&s, 0), side(&s, 1)), (WrapSide::Right, WrapSide::Right));
}

/// Saved and opened again, a wrap placed by a corner still follows it, and the file keeps the names and
/// the choices.
#[test]
fn names_and_choices_are_saved() {
    let mut s = quarter();
    let w = wrapped(&mut s, json!({"face": [-10, 0, 20], "anchor": {"vertex": [0, 10, 40]}, "from": [0, 10]}));
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    again.refresh();
    assert_eq!((link(&again).source, link(&again).face_name, link(&again).vertex_name), (link(&s).source, link(&s).face_name, link(&s).vertex_name));
    assert_eq!(place(&again).sense, place(&s).sense);
    edit(&mut again, "Quarter", json!({"corner": [3, 3, -5]}));
    starts_at(&again, &w, [3.0, 91_f64.sqrt(), 30.0]);
}

/// Two texts of the same words: their outlines have ids of their own, and other words in the first
/// change none of the second's.
#[test]
fn two_texts_of_the_same_words_stay_apart() {
    let mut s = crate::session();
    bar(&mut s);
    let mut texts = Vec::new();
    flat(&mut s, |s| {
        for x in [0, 20] {
            texts.push(run(s, "sketch.text", json!({"text": "LI", "at": [x, 0], "height": 5}))["link"].clone());
        }
    });
    let r = run(&mut s, WRAP, json!({"source": "Flat", "face": [10, 0, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let was = wires(&r);
    assert_eq!(was.len(), 4, "{r}");
    let second: Vec<_> = was[2..].iter().map(|w| along(&s, w, 5)).collect();
    // The first text ends before x = 10, which is y = 8.4; the second starts at x = 20, past y = 9.
    assert!(second.iter().flatten().all(|p| p.y > 4.0 && p.x < 0.0), "{second:?}");
    run(&mut s, "sketch.edit", json!({"sketch": "Flat"}));
    run(&mut s, "sketch.edit_text", json!({"link": texts[0], "text": "TIT"}));
    run(&mut s, "sketch.finish", json!({}));
    let now: Vec<String> = sketch(&s, "Marks").wires.iter().map(|w| w.id.clone()).collect();
    assert_eq!(now.len(), 5, "{now:?}");
    assert!(was.iter().all(|id| now.contains(id)), "{was:?} in {now:?}");
    for (id, points) in was[2..].iter().zip(&second) {
        assert!(along(&s, id, 5).iter().zip(points).all(|(a, b)| a.dist(*b) < 1e-9), "{id} is another outline now");
    }
}

/// Another sketch wrapped by the same link has other curves, whatever their ids: every 3D curve is new.
#[test]
fn another_sketch_takes_no_ids() {
    let mut s = crate::session();
    bar(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Other"}));
    line(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    flat(&mut s, line);
    let first = run(&mut s, WRAP, json!({"source": "Flat", "face": [10, 0, 20]}));
    let then = run(&mut s, WRAP, json!({"source": "Other", "face": [10, 0, 20], "link": first["link"]}));
    assert_eq!(first["link"], then["link"]);
    assert_eq!((wires(&first).len(), wires(&then).len()), (1, 1));
    assert_ne!(wires(&first), wires(&then));
}

/// The drawn points of the first 3D curve of sketch `id`.
fn drawn(s: &Session, id: u64) -> Vec<Vec3> {
    s.model.state().sketch(id).unwrap().sketch.wires[0].pts.clone()
}

/// `now` is `was`, moved by the vector given.
fn moved_by(now: &[Vec3], was: &[Vec3]) -> Vec3 {
    assert_eq!(now.len(), was.len());
    let by = now[0] - was[0];
    assert!(now.iter().zip(was).all(|(a, b)| (*a - *b).dist(by) < 1e-6), "{now:?} is not {was:?} moved");
    by
}

/// What made a pick is deleted: the sketch says so, its saved curves stay as they were, and Undo
/// brings the wrap back where it was. Redo loses it again.
#[test]
fn undo_brings_a_lost_pick_back() {
    let on_a_post = (posts(), "A", json!({"face": [10, 0, 30]}), "the face the sketch");
    let by_a_corner = (quarter(), "Quarter", json!({"face": [-10, 0, 20], "anchor": {"vertex": [0, 10, 40]}}), "the corner the sketch");
    let by_an_edge = (quarter(), "Quarter", json!({"face": [-10, 0, 20], "anchor": {"edge": [0, 10, 33]}}), "the edge the sketch");
    for (mut s, made_by, p, says) in [on_a_post, by_a_corner, by_an_edge] {
        let w = wrapped(&mut s, p);
        let id = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
        let saved = |s: &Session| s.doc.sketch(id).unwrap().wires[0].pts.clone();
        // As saved: a sketch that fails is not in the model.
        let names = |s: &Session| {
            let link = &s.doc.sketch(id).unwrap().links[0];
            (link.face_name.clone(), link.edge_name.clone(), link.vertex_name.clone())
        };
        let (first, stored, kept) = (along(&s, &w, 10), saved(&s), names(&s));
        let back = |s: &Session| {
            assert_eq!(why(s), None);
            assert!(along(s, &w, 10).iter().zip(&first).all(|(a, b)| a.dist(*b) < 1e-9), "{says}");
        };
        run(&mut s, "timeline.delete", json!({"feature": made_by}));
        fails_saying(&s, &[says, "is gone"]);
        assert_eq!(saved(&s), stored, "{says}: no curve moves");
        assert_eq!(names(&s), kept);
        run(&mut s, "edit.undo", json!({}));
        back(&s);
        run(&mut s, "edit.redo", json!({}));
        fails_saying(&s, &[says, "is gone"]);
        run(&mut s, "edit.undo", json!({}));
        back(&s);
    }
}

/// A wrap on a copy a pattern made stays on that copy when the spacing changes, though the first body
/// is then nearest where it was picked.
#[test]
fn a_wrap_follows_its_copy_in_a_pattern() {
    let mut s = crate::session();
    bar(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["B"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40, "name": "Row"}));
    let w = wrapped(&mut s, json!({"face": [50, 0, 30]}));
    starts_at(&s, &w, [50.0, 0.0, 20.0]);
    edit(&mut s, "Row", json!({"pattern.spacing1": "200"}));
    starts_at(&s, &w, [210.0, 0.0, 20.0]);
    edit(&mut s, "Row", json!({"pattern.count1": "4"}));
    starts_at(&s, &w, [210.0, 0.0, 20.0]);
    suppress(&mut s, "Row", true);
    fails_saying(&s, &["the face the sketch wrapped round", "is gone"]);
    suppress(&mut s, "Row", false);
    edit(&mut s, "Row", json!({"pattern.count1": "3", "pattern.spacing1": "40"}));
    starts_at(&s, &w, [50.0, 0.0, 20.0]);
}

/// The same on a mirrored copy: the bar goes away from the plane, and its copy the other way.
#[test]
fn a_wrap_follows_a_mirrored_copy() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [20, 0, 0], "name": "Bar", "body_name": "B"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["B"], "plane": "YZ", "name": "Mirror"}));
    let w = wrapped(&mut s, json!({"face": [-30, 0, 30]}));
    starts_at(&s, &w, [-10.0, 0.0, 20.0]);
    edit(&mut s, "Bar", json!({"base": [70, 0, 0]}));
    starts_at(&s, &w, [-60.0, 0.0, 20.0]);
}

/// Bodies renamed: the wrap finds the face on the one and the corner on the other as before.
#[test]
fn renamed_bodies_keep_the_wrap() {
    let mut s = crate::session();
    bar(&mut s);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 15, 0], "length": 10, "width": 10, "height": 30, "operation": "new", "name": "Post", "body_name": "P"}),
    );
    let w = wrapped(&mut s, json!({"face": [10, 0, 20], "anchor": {"vertex": [0, 15, 30], "body": "P"}}));
    starts_at(&s, &w, [0.0, 10.0, 30.0]);
    for (body, name) in [("B", "Jar"), ("P", "Mark")] {
        run(&mut s, "body.rename", json!({"body": body, "name": name}));
    }
    assert_eq!(link(&s).source.bodies(), ["Jar", "Mark"]);
    edit(&mut s, "Post", json!({"height": "25"}));
    starts_at(&s, &w, [0.0, 10.0, 25.0]);
}

/// A plate with a hole cut by a pin that is kept, both in the component `Part`: the pin's side and the
/// hole's wall have the same name, each on its own body. The sketch is wrapped round the pin and placed
/// by the hole's rim, at z = 10. Gives the component and the wrapped sketch.
fn pin_in_a_plate() -> (Session, u64, u64) {
    let mut s = crate::session();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": part}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "operation": "new", "body_name": "Pin"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "keep_tools": true}));
    let w = wrapped(&mut s, json!({"face": [10, 0, 30], "body": "Pin", "anchor": {"edge": [0, 10, 10], "body": "Plate"}}));
    starts_at(&s, &w, [10.0, 0.0, 10.0]);
    let marks = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    (s, part, marks)
}

/// A component copied with its wrap: the copy reads the copied face, on its body, and the copied edge,
/// on another one, and has the same curves.
#[test]
fn a_copied_component_wraps_round_its_own_bodies() {
    let (mut s, part, marks) = pin_in_a_plate();
    let old = link(&s);
    let r = run(&mut s, "component.paste_new", json!({"component": part, "translate": [100, 0, 0]}));
    let new = r["component"].as_u64().unwrap();
    let copies: Vec<u64> = s.doc.features.iter().filter(|f| f.component == new).map(|f| f.id).collect();
    let copy = *copies.iter().find(|id| s.doc.sketch(**id).is_ok_and(|sk| !sk.wires.is_empty())).unwrap();
    assert_eq!(s.model.result(copy).unwrap().error, None);
    let made = s.doc.sketch(copy).unwrap().links[0].clone();
    let (was, now) = (old.source.bodies(), made.source.bodies());
    assert_eq!((was.len(), now.len()), (2, 2), "{was:?} {now:?}");
    assert!(now.iter().all(|body| !was.contains(body)), "{was:?} {now:?}");
    assert!(made.face_name != old.face_name && made.edge_name != old.edge_name, "{made:?}");
    let LinkSource::WrappedOnFace { sketch, .. } = made.source else { panic!("a wrapped sketch") };
    assert!(copies.contains(&sketch));
    let by = moved_by(&drawn(&s, copy), &drawn(&s, marks));
    // Each in its own component's frame: where the copy stands is its placement's.
    assert!(near(by, Vec3::ZERO), "{by:?}");
}

/// Pasted in its own design a wrap still reads what the first one does, as every sketch link, also when
/// its sketch is copied with it. Into another design only sketches can be pasted, so its face is not
/// there: it is refused, as a projection is, and nothing changes.
#[test]
fn a_pasted_wrap_finds_its_picks() {
    let mut s = quarter();
    let w = wrapped(&mut s, json!({"face": [-10, 0, 20], "anchor": {"vertex": [0, 10, 40]}}));
    let marks = s.doc.features.iter().find(|f| f.name == "Marks").unwrap().id;
    let mut copies = Vec::new();
    for features in [json!(["Marks"]), json!(["Flat", "Marks"])] {
        run(&mut s, "timeline.copy", json!({"features": features}));
        let r = run(&mut s, "timeline.paste", json!({}));
        copies.push(r["pasted"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap());
    }
    edit(&mut s, "Quarter", json!({"corner": [3, 3, -5]}));
    starts_at(&s, &w, [3.0, 91_f64.sqrt(), 40.0]);
    for copy in copies {
        assert_eq!(s.model.result(copy).unwrap().error, None);
        assert!(near(moved_by(&drawn(&s, copy), &drawn(&s, marks)), Vec3::ZERO));
    }

    // One with a bar of the same name and ids does not take it either.
    let mut other = quarter();
    other.foreign_copy = s.foreign_copy.clone();
    let saved = other.doc.to_json();
    let e = other.execute("timeline.paste", &json!({"from_design": true})).unwrap_err().to_string();
    assert!(e.contains("external projected geometry"), "{e}");
    assert_eq!(other.doc.to_json(), saved);
}

/// A place that came to lie on the face's axis says so of the wrap there is, and to edit it.
#[test]
fn a_sketch_point_moved_to_the_axis_asks_for_another() {
    let mut s = crate::session();
    bar(&mut s);
    let spot = |x: i32| json!({"origin": [x, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(&mut s, "sketch.create", json!({"plane": spot(25), "name": "Spot"}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "here"}));
    run(&mut s, "sketch.finish", json!({}));
    let w = wrapped(&mut s, json!({"face": [10, 0, 20], "anchor": {"sketch": "Spot", "point": "here"}}));
    starts_at(&s, &w, [10.0, 0.0, 15.0]);
    run(&mut s, "sketch.redefine", json!({"sketch": "Spot", "plane": spot(0)}));
    fails_saying(&s, &["the sketch point the sketch wrapped round `B` is placed by is on the face's axis: edit the wrap and pick a corner"]);
}

/// The design written as a script and played again: the same names, choices and curves, which follow
/// the model as the first ones do.
#[test]
fn a_replayed_script_keeps_the_picks() {
    let mut s = quarter();
    let w = wrapped(&mut s, json!({"face": [-10, 0, 20], "anchor": {"edge": [0, 10, 33]}, "angle": 20}));
    let script = run(&mut s, "timeline.export_script", json!({}))["script"].clone();
    let mut again = crate::session();
    again.run_script(&script).unwrap_or_else(|e| panic!("{e}: {script:#}"));
    assert_eq!(link(&again), link(&s));
    for corner in [json!([3, 3, -5]), json!([0, 0, -5])] {
        for s in [&mut s, &mut again] {
            edit(s, "Quarter", json!({"corner": corner}));
            assert_eq!(why(s), None);
        }
        assert!(along(&again, &w, 10).iter().zip(along(&s, &w, 10)).all(|(a, b)| a.dist(b) < 1e-9), "{corner}");
    }
}
