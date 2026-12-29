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
    run(&mut s, WRAP, json!({"source": "Flat", "face": [10, 0, 20], "link": link(&s).id}));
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
    assert_eq!(wires(&r), [w.clone()]);
    starts_at(&s, &w, [90.0, 0.0, 20.0]);
    assert_eq!(link(&s).face_name, saved.face_name);
    let r = run(&mut s, WRAP, json!({"source": "Flat", "face": [50, 0, 30], "link": saved.id}));
    assert_eq!(wires(&r), [w.clone()]);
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
