//! A curve made on a face (Helix, Isoparametric Curve, Project to Surface) stays on that face by
//! its name: with the face moved away or gone, it does not go to another face that is nearer its
//! point (#43569). A plate holds two posts of radius 8, `A` about x = 0 and `B` about x = 30.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

const CURVES: [&str; 3] = ["sketch.helix", "sketch.isoparametric_curve", "sketch.project_to_surface"];

/// The plate with its posts, and the line Project to Surface projects, in front of both.
fn posts(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [-20, 0, -5], "length": 140, "width": 40, "height": 5, "body_name": "Plate", "name": "Base"}));
    for (name, x) in [("A", 0), ("B", 30)] {
        run(s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [x, 20, 0], "operation": "join", "targets": ["Plate"], "name": name}));
    }
    // Up in this plane is -z: the line runs at z = 15.
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Source"}));
    run(s, "sketch.line", json!({"points": [[-30, -15], [130, -15]]}));
    run(s, "sketch.finish", json!({}));
}

/// Make the curve `cmd` makes on the post about `x`, in the sketch being edited; its link.
fn draw(s: &mut Session, cmd: &str, x: i32) -> String {
    let p = match cmd {
        "sketch.helix" => json!({"face": [x + 8, 20, 15], "turns": 2}),
        "sketch.isoparametric_curve" => json!({"face": [x + 8, 20, 15], "direction": "u"}),
        _ => json!({"face": [x, 12, 15], "curves": [{"sketch": "Source", "curve": "l1"}]}),
    };
    let r = run(s, cmd, p);
    let made = if r["links"].is_array() { &r["links"][0] } else { &r };
    made["link"].as_str().unwrap_or_else(|| panic!("{cmd}: {r}")).to_string()
}

/// [`posts`] with the curve `cmd` makes on post `A`, in the finished sketch `S`.
fn on_a(cmd: &str) -> Session {
    let mut s = crate::session();
    on_a_in(&mut s, cmd);
    s
}

fn on_a_in(s: &mut Session, cmd: &str) {
    posts(s);
    run(s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    draw(s, cmd, 0);
    run(s, "sketch.finish", json!({}));
    built(s, cmd);
}

fn built(s: &Session, what: &str) {
    let failed: Vec<_> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| (&r.name, &r.error)).collect();
    assert!(failed.is_empty(), "{what}: {failed:?}");
}

fn feature(s: &Session, name: &str) -> u64 {
    s.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}")).id
}

/// The points of the 3D curves of sketch `id` as the model has them.
fn points(s: &Session, id: u64) -> Vec<[f64; 3]> {
    let st = s.model.state();
    let sketch = &st.sketch(id).unwrap().sketch;
    sketch.wires.iter().flat_map(|w| w.pts.iter().map(|p| [p.x, p.y, p.z])).collect()
}

/// Whether the curves of sketch `id` go round the post about `x`, from side to side of it.
#[track_caller]
fn round_post(s: &Session, id: u64, x: f64, what: &str) {
    let pts = points(s, id);
    let lo = pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let hi = pts.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    assert!((lo - (x - 8.0)).abs() < 0.1 && (hi - (x + 8.0)).abs() < 0.1, "{what}: x from {lo} to {hi}, not about {x}");
}

fn move_post(s: &mut Session, post: &str, x: i32) {
    run(s, "timeline.edit", json!({"feature": post, "set": {"base": [x, 20, 0]}}));
}

/// The design of `s` saved, its links changed by `change`, and opened again.
fn reopened(s: &Session, change: impl Fn(&mut serde_json::Map<String, Value>)) -> Session {
    fn links(v: &mut Value, change: &dyn Fn(&mut serde_json::Map<String, Value>)) {
        match v {
            Value::Object(o) => {
                for (key, v) in o.iter_mut() {
                    if key == "links"
                        && let Value::Array(links) = v
                    {
                        links.iter_mut().filter_map(Value::as_object_mut).for_each(change);
                    } else {
                        links(v, change);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|v| links(v, change)),
            _ => {}
        }
    }
    let mut saved: Value = serde_json::from_str(s.doc.to_json().as_str()).unwrap();
    links(&mut saved, &change);
    crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap())
}

/// The curve `cmd` makes goes with its post: near, past the other post and back, and after the
/// design was saved and opened again.
fn follows_its_face(cmd: &str) {
    let mut s = on_a(cmd);
    let id = feature(&s, "S");
    round_post(&s, id, 0.0, cmd);
    for x in [5, 80, 0] {
        move_post(&mut s, "A", x);
        built(&s, cmd);
        round_post(&s, id, f64::from(x), cmd);
    }
    let mut s = reopened(&s, |_| {});
    move_post(&mut s, "A", 80);
    built(&s, cmd);
    round_post(&s, id, 80.0, cmd);
}

#[test]
fn a_helix_follows_its_face_past_another_one() {
    follows_its_face("sketch.helix");
}

#[test]
fn an_isoparametric_curve_follows_its_face_past_another_one() {
    follows_its_face("sketch.isoparametric_curve");
}

#[test]
fn a_curve_projected_to_a_face_follows_it_past_another_one() {
    follows_its_face("sketch.project_to_surface");
}

/// With its post suppressed, the sketch names the curve `cmd` made as lost; with the post back, the
/// curve is on it again.
fn says_its_face_is_gone(cmd: &str) {
    let mut s = on_a(cmd);
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": true}));
    let said = s.model.results.iter().find(|r| r.name == "S").and_then(|r| r.error.clone());
    let said = said.unwrap_or_else(|| panic!("{cmd}: nothing said"));
    assert!(solidcraft_doc::mentions_lost_projection(&said), "{cmd}: {said}");
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": false}));
    built(&s, cmd);
    round_post(&s, feature(&s, "S"), 0.0, cmd);
}

#[test]
fn a_helix_whose_face_is_gone_says_so() {
    says_its_face_is_gone("sketch.helix");
}

#[test]
fn an_isoparametric_curve_whose_face_is_gone_says_so() {
    says_its_face_is_gone("sketch.isoparametric_curve");
}

#[test]
fn a_curve_projected_to_a_face_that_is_gone_says_so() {
    says_its_face_is_gone("sketch.project_to_surface");
}

/// The height of post `A` set to `height`.
fn post_height(s: &mut Session, height: i32) {
    run(s, "timeline.edit", json!({"feature": "A", "set": {"height": height}}));
}

/// A line up the side of a post stays where it was picked round it when the post gets shorter than
/// the pick is high, or just as high, and higher again. Picked at two opposite places, so a point of
/// the face that is not the nearest to the pick can't be right for both.
#[test]
fn a_line_up_a_face_stays_at_its_angle_when_the_face_ends_below_the_pick() {
    for side in [1.0, -1.0] {
        let (x, y) = (4.8 * side, 20.0 + 6.4 * side);
        let mut s = crate::session();
        posts(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.isoparametric_curve", json!({"face": [x, y, 20], "direction": "v"}));
        run(&mut s, "sketch.finish", json!({}));
        let id = feature(&s, "S");
        for height in [30, 15, 20, 30] {
            post_height(&mut s, height);
            built(&s, "a line up the post");
            let pts = points(&s, id);
            assert!(!pts.is_empty());
            for p in pts {
                assert!((p[0] - x).abs() < 1e-3 && (p[1] - y).abs() < 1e-3, "picked at {x}, {y}, post {height} high: {p:?}");
            }
        }
    }
}

/// A line round a post picked just below its top edge stays at that height when the sketch is built
/// again: the pick is on the face, however near an edge.
#[test]
fn a_line_round_a_face_picked_near_its_edge_stays_at_its_height() {
    let mut s = crate::session();
    posts(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.isoparametric_curve", json!({"face": [4.8, 26.4, 29.9], "direction": "u"}));
    run(&mut s, "sketch.finish", json!({}));
    let id = feature(&s, "S");
    for x in [0, 5, 0] {
        move_post(&mut s, "A", x);
        built(&s, "a line round the post");
        let pts = points(&s, id);
        assert!(!pts.is_empty());
        for p in pts {
            assert!((p[2] - 29.9).abs() < 1e-6, "post at {x}: {p:?}");
        }
    }
}

/// A curve projected to one side of a post from a sketch through its middle stays on that side when
/// the post gets shorter than the pick is high, or just as high, and higher again.
#[test]
fn a_projected_curve_stays_on_its_side_when_the_face_ends_below_the_pick() {
    for side in [1.0, -1.0] {
        let mut s = crate::session();
        posts(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 20, "name": "Middle"}));
        run(&mut s, "sketch.line", json!({"points": [[-30, -10], [130, -10]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        let pick = json!([0, 20.0 + 8.0 * side, 20]);
        run(&mut s, "sketch.project_to_surface", json!({"face": pick, "curves": [{"sketch": "Middle", "curve": "l1"}]}));
        run(&mut s, "sketch.finish", json!({}));
        let id = feature(&s, "S");
        for height in [30, 15, 20, 30] {
            post_height(&mut s, height);
            built(&s, "a projected curve");
            let pts = points(&s, id);
            let far = pts.iter().map(|p| (p[1] - 20.0) * side).fold(f64::NEG_INFINITY, f64::max);
            let near = pts.iter().map(|p| (p[1] - 20.0) * side).fold(f64::INFINITY, f64::min);
            assert!((far - 8.0).abs() < 0.1 && near > -0.1, "side {side}, post {height} high: {near} to {far} from the middle");
        }
    }
}

/// A plate with two ribs of one size, `Rib0` and `Rib1`, its midsurface `Mid`, and in a sketch each a
/// line on the sheets picked at `picks`.
fn lines_on_sheets(picks: &[(&str, [f64; 3])]) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 130, "width": 60, "height": 3, "body_name": "P", "name": "Plate"}));
    for (name, x) in [("Rib0", 15), ("Rib1", 30)] {
        let rib = json!({"corner": [x, 0, 3], "length": 2, "width": 25, "height": 20, "operation": "join", "targets": ["P"], "name": name});
        run(&mut s, "solid.box", rib);
    }
    run(&mut s, "surface.midsurface", json!({"body": "P", "body_name": "Mid", "max_thickness": 7}));
    for (name, pick) in picks {
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": name}));
        run(&mut s, "sketch.isoparametric_curve", json!({"face": pick, "direction": "u"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    built(&s, "as drawn");
    let wrong = off_their_sheets(&s, picks);
    assert!(wrong.is_empty(), "as drawn: {wrong:?}");
    s
}

/// What is wrong with the lines of [`lines_on_sheets`]: each is built, and straight along one axis
/// through its pick, so its two other coordinates are the pick's.
fn off_their_sheets(s: &Session, picks: &[(&str, [f64; 3])]) -> Vec<String> {
    let mut wrong = Vec::new();
    for (name, pick) in picks {
        if let Some(said) = s.model.results.iter().find(|r| r.name == *name).and_then(|r| r.error.clone()) {
            wrong.push(said);
            continue;
        }
        let pts = points(s, feature(s, name));
        let held = (0..3).filter(|&i| pts.iter().all(|p| (p[i] - pick[i]).abs() < 1e-6)).count();
        if pts.is_empty() || held != 2 {
            wrong.push(format!("{name} from {:?} to {:?}", pts.first(), pts.last()));
        }
    }
    wrong
}

/// The name of the sheet of `Mid` at `pick`.
fn sheet(s: &Session, pick: [f64; 3]) -> String {
    let st = s.model.state();
    solidcraft_doc::naming::face_name_at_body(st.body("Mid").unwrap(), Vec3::new(pick[0], pick[1], pick[2])).unwrap()
}

/// The sheets of a Midsurface are named by their number in the kernel's order, which an edit can
/// change (#39192). The number is no lasting name, so a line on a sheet goes by its point and stays
/// where it is.
#[test]
fn a_line_on_a_midsurface_sheet_stays_on_it_when_the_sheets_trade_numbers() {
    let picks = [("OnRib0", [16.0, 12.0, 14.0]), ("OnRib1", [31.0, 20.0, 14.0]), ("OnPlate", [100.0, 40.0, 1.5])];
    let (mut wrong, mut traded) = (Vec::new(), Vec::new());
    for (of, key, value) in [("Rib0", "height", 25), ("Rib1", "height", 25), ("Rib0", "width", 40), ("Rib1", "width", 40), ("Plate", "length", 110)] {
        let mut s = lines_on_sheets(&picks);
        let before = picks.map(|(_, pick)| sheet(&s, pick));
        run(&mut s, "timeline.edit", json!({"feature": of, "set": {key: value}}));
        built(&s, of);
        let after = picks.map(|(_, pick)| sheet(&s, pick));
        if after != before {
            traded.push(format!("{of} {key} {value}: {before:?} to {after:?}"));
        }
        wrong.extend(off_their_sheets(&s, &picks).into_iter().map(|w| format!("{of} {key} {value}: {w}")));
    }
    assert!(!traded.is_empty(), "no edit gave a sheet another number");
    assert!(wrong.is_empty(), "{wrong:#?}, numbers: {traded:#?}");
}

/// The face of an offset sheet is named after the sheet it was made from, and so by that one's
/// number too: a line on it stays as well.
#[test]
fn a_line_on_an_offset_midsurface_sheet_stays_on_it_when_the_sheets_trade_numbers() {
    let mut s = lines_on_sheets(&[]);
    run(&mut s, "surface.offset", json!({"faces": [[16, 12, 14]], "distance": 5, "body_name": "Off"}));
    let off = |s: &Session| {
        let st = s.model.state();
        let body = st.body("Off").unwrap();
        (body.body.face_centroid(0).unwrap().unwrap().1.x, solidcraft_doc::naming::face_names(body)[0].clone())
    };
    let (x, before) = off(&s);
    let picks = [("OnOff", [x, 12.0, 14.0])];
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "OnOff"}));
    run(&mut s, "sketch.isoparametric_curve", json!({"face": picks[0].1, "direction": "u"}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(off_their_sheets(&s, &picks), Vec::<String>::new(), "as drawn");
    run(&mut s, "timeline.edit", json!({"feature": "Rib0", "set": {"height": 25}}));
    built(&s, "Rib0 higher");
    let (now, after) = off(&s);
    assert!((now - x).abs() < 1e-6 && after != before, "the offset is where it was, under another number: {x} {before}, {now} {after}");
    assert_eq!(off_their_sheets(&s, &picks), Vec::<String>::new(), "{before} to {after}");
}

/// The faces of an imported body are named by their numbers in the file, which stay: a helix on one
/// follows it, here to where the other post was.
#[test]
fn a_helix_on_an_imported_body_follows_its_face() {
    let dir = std::env::temp_dir().join(format!("solidcraft-curve-face-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("posts.step");
    let mut made = crate::session();
    posts(&mut made);
    run(&mut made, "file.export_step", json!({"path": path.to_str().unwrap()}));
    let mut s = crate::session();
    run(&mut s, "file.insert_step", json!({"path": path.to_str().unwrap()}));
    std::fs::remove_dir_all(&dir).unwrap();
    let body = s.model.state().bodies[0].name.to_string();
    run(&mut s, "parameters.add", json!({"name": "Shift", "value": "1"}));
    run(&mut s, "solid.move", json!({"bodies": [body], "translate": ["Shift", 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    draw(&mut s, "sketch.helix", 1);
    run(&mut s, "sketch.finish", json!({}));
    let id = feature(&s, "S");
    round_post(&s, id, 1.0, "as drawn");
    run(&mut s, "parameters.change", json!({"name": "Shift", "value": "-29"}));
    built(&s, "moved");
    round_post(&s, id, -29.0, "moved");
}

#[test]
fn a_pipe_along_a_helix_goes_with_the_helixs_face() {
    let mut s = on_a("sketch.helix");
    let wire = {
        let st = s.model.state();
        st.sketch(feature(&s, "S")).unwrap().sketch.wires[0].id.clone()
    };
    run(&mut s, "solid.pipe", json!({"path_sketch": "S", "path": [wire], "diameter": 2, "operation": "new", "name": "Coil"}));
    move_post(&mut s, "A", 80);
    built(&s, "pipe");
    let st = s.model.state();
    let coil = st.bodies.iter().find(|b| b.name != "Plate").unwrap();
    let bounds = coil.mesh().bounds();
    assert!((bounds.min.x - 71.0).abs() < 0.2 && (bounds.max.x - 89.0).abs() < 0.2, "{bounds:?}");
}

/// A helix put on another post by an edit keeps to that post, not to the one it was on.
#[test]
fn a_helix_edited_onto_another_face_follows_that_face() {
    let mut s = on_a("sketch.helix");
    let id = feature(&s, "S");
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    let link = s.model.state().sketch(id).unwrap().sketch.links[0].id.clone();
    run(&mut s, "sketch.helix", json!({"face": [38, 20, 15], "turns": 2, "link": link}));
    run(&mut s, "sketch.finish", json!({}));
    round_post(&s, id, 30.0, "edited");
    move_post(&mut s, "B", 90);
    built(&s, "edited");
    round_post(&s, id, 90.0, "edited, then moved");
}

/// A design saved without the face's name builds as it did, its curve on the face nearest the
/// point. An edit of the sketch gives the curve the name, and it follows from then on.
#[test]
fn a_curve_saved_without_its_faces_name_builds_as_before_and_gets_it_by_an_edit() {
    let unnamed = |link: &mut serde_json::Map<String, Value>| {
        link.remove("face_name");
        link.remove("face_name_at");
    };
    for cmd in CURVES {
        let s = on_a(cmd);
        let id = feature(&s, "S");
        let mut old = reopened(&s, unnamed);
        built(&old, cmd);
        assert_eq!(points(&old, id), points(&s, id), "{cmd}: the curve of an older design changed");
        assert!(!old.doc.to_json().as_str().contains("face_name_at"), "{cmd}: opening an older design changed it");
        run(&mut old, "sketch.edit", json!({"sketch": "S"}));
        run(&mut old, "sketch.point", json!({"point": [1, 1]}));
        run(&mut old, "sketch.finish", json!({}));
        move_post(&mut old, "A", 80);
        built(&old, cmd);
        round_post(&old, id, 80.0, cmd);
    }
}

/// An older version that puts the curve on another face saves the new point and keeps the name it
/// does not know: the point decides, not the name left over.
#[test]
fn a_name_left_over_from_another_point_does_not_count() {
    let s = on_a("sketch.helix");
    let id = feature(&s, "S");
    let moved = reopened(&s, |link| {
        let source = link.get_mut("source").unwrap();
        let mut on_b = source.to_string();
        // The point of the helix's face, wherever the source keeps it.
        let at = find_at(source).unwrap().to_string();
        on_b = on_b.replacen(&format!("\"at\":{at}"), "\"at\":[38.0,20.0,15.0]", 1);
        *source = serde_json::from_str(&on_b).unwrap();
    });
    built(&moved, "left over");
    round_post(&moved, id, 30.0, "left over");
}

fn find_at(v: &Value) -> Option<&Value> {
    let o = v.as_object()?;
    o.get("at").or_else(|| o.values().find_map(find_at))
}

/// The curve of a component's copy (Paste New) is on the copy's post: it goes with that one, and
/// the first component's stays.
#[test]
fn the_curve_of_a_copied_component_follows_the_copys_face() {
    for cmd in CURVES {
        let mut s = crate::session();
        let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
        on_a_in(&mut s, cmd);
        let of = |s: &Session, component: u64| -> Vec<u64> { s.doc.features.iter().filter(|f| f.component == component).map(|f| f.id).collect() };
        let first = of(&s, part);
        let (id, post) = (feature(&s, "S"), feature(&s, "A"));
        let copy = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}))["component"].as_u64().unwrap();
        built(&s, cmd);
        let copies = of(&s, copy);
        assert_eq!(copies.len(), first.len(), "{cmd}");
        let copy_of = |of: u64| copies[first.iter().position(|f| *f == of).unwrap()];
        run(&mut s, "timeline.edit", json!({"feature": copy_of(post), "set": {"base": [80, 20, 0]}}));
        built(&s, cmd);
        round_post(&s, copy_of(id), 80.0, cmd);
        round_post(&s, id, 0.0, cmd);
    }
}

/// Three helices, each on another copy of a post in a 2 by 2 grid, stay on their copies when either
/// count changes, and go with them when the grid's spacing does (the copies' names: #39109).
#[test]
fn a_helix_on_a_copy_of_a_grid_stays_on_that_copy_when_a_count_changes() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, -5], "length": 300, "width": 300, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [0, 0, 0], "operation": "join", "targets": ["Plate"], "name": "Post"}));
    for name in ["along", "across"] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": "2", "unit": ""}));
    }
    let grid = json!({"features": ["Post"], "dir1": [1, 0, 0], "count1": "along", "spacing1": 30, "dir2": [0, 1, 0], "count2": "across", "spacing2": 30, "name": "Grid"});
    run(&mut s, "solid.pattern.rectangular", grid);
    let copies = [("Right", [1, 0]), ("Behind", [0, 1]), ("Across", [1, 1])];
    for (name, [i, j]) in copies {
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": name}));
        run(&mut s, "sketch.helix", json!({"face": [i * 30 + 8, j * 30, 15], "turns": 2}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let check = |s: &Session, step: f64, when: &str| {
        built(s, when);
        for (name, at) in copies {
            let pts = points(s, feature(s, name));
            for (axis, place) in at.into_iter().enumerate() {
                let lo = pts.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
                let hi = pts.iter().map(|p| p[axis]).fold(f64::NEG_INFINITY, f64::max);
                let middle = f64::from(place) * step;
                assert!((lo - (middle - 8.0)).abs() < 0.1 && (hi - (middle + 8.0)).abs() < 0.1, "{name}, {when}: axis {axis} from {lo} to {hi}");
            }
        }
    };
    check(&s, 30.0, "as drawn");
    for (name, count) in [("across", 3), ("along", 3), ("across", 2), ("along", 2)] {
        run(&mut s, "parameters.change", json!({"name": name, "expression": count.to_string()}));
        check(&s, 30.0, &format!("{name} = {count}"));
    }
    // Each copy to where another one was, or past it.
    run(&mut s, "timeline.edit", json!({"feature": "Grid", "set": {"pattern.spacing1": "60", "pattern.spacing2": "60"}}));
    check(&s, 60.0, "twice as far apart");
}

/// A folder of its own for the files of a test.
fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-curve-face-{}-{}", name.replace('.', "-"), std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Extract to File and Break Link give the faces of a part other names. The curve `cmd` makes on the part,
/// in a sketch outside it, takes them: both commands go through, and the curve stays on its post and goes
/// with it when that is moved.
fn goes_through_extract_and_break_link(cmd: &str) {
    let dir = folder(cmd);
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"corner": [-20, 0, -5], "length": 140, "width": 40, "height": 5, "body_name": "Plate", "name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [0, 20, 0], "operation": "join", "targets": ["Plate"], "name": "A"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Source"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, -15], [130, -15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    draw(&mut s, cmd, 0);
    run(&mut s, "sketch.finish", json!({}));
    let id = feature(&s, "S");
    let named = |s: &Session| s.doc.sketch(id).unwrap().links[0].kept_face().is_some();
    assert!(named(&s), "{cmd}");
    run(&mut s, "component.extract", json!({"component": "Part", "path": dir.join("part.sc")}));
    built(&s, cmd);
    round_post(&s, id, 0.0, &format!("{cmd}: linked"));
    assert!(named(&s), "{cmd}: linked");
    let out = run(&mut s, "component.break_link", json!({"component": "Part"}));
    assert_eq!(out["history"], true, "{cmd}: {out}");
    built(&s, cmd);
    round_post(&s, id, 0.0, &format!("{cmd}: unlinked"));
    assert!(named(&s), "{cmd}: unlinked");
    move_post(&mut s, "A", 5);
    built(&s, cmd);
    round_post(&s, id, 5.0, &format!("{cmd}: moved"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_helix_on_a_part_goes_through_extract_and_break_link() {
    goes_through_extract_and_break_link("sketch.helix");
}

#[test]
fn an_isoparametric_curve_on_a_part_goes_through_extract_and_break_link() {
    goes_through_extract_and_break_link("sketch.isoparametric_curve");
}

#[test]
fn a_curve_projected_to_a_part_goes_through_extract_and_break_link() {
    goes_through_extract_and_break_link("sketch.project_to_surface");
}

/// A chamfer this design cuts on a linked block is not there for a moment while Break Link brings the
/// block's history in. A curve on it stays on it, and does not take the name of a face beside it.
#[test]
fn a_curve_on_a_chamfer_of_a_linked_body_stays_on_it_through_break_link() {
    let dir = folder("chamfer");
    let file = dir.join("block.sc");
    let mut block = crate::session();
    run(&mut block, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut block, "file.save", json!({"path": file}));
    let mut s = crate::session();
    run(&mut s, "component.insert_design", json!({"path": file, "name": "A", "translate": [100, 0, 0]}));
    run(&mut s, "solid.chamfer", json!({"edges": [[120, 0, 20]], "distance": 2}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.isoparametric_curve", json!({"face": [120, 1, 19], "direction": "v"}));
    run(&mut s, "sketch.finish", json!({}));
    let id = feature(&s, "S");
    // From (0, 18) to (2, 20) in y and z, across the chamfer.
    let across = |s: &Session, what: &str| {
        let pts = points(s, id);
        assert!(pts.len() > 1, "{what}: {pts:?}");
        assert!(pts.iter().all(|p| (p[2] - p[1] - 18.0).abs() < 1e-6 && p[1] > -1e-6 && p[1] < 2.0 + 1e-6), "{what}: {pts:?}");
    };
    across(&s, "linked");
    let out = run(&mut s, "component.break_link", json!({"component": "A"}));
    assert_eq!(out["history"], true, "{out}");
    built(&s, "unlinked");
    across(&s, "unlinked");
    assert!(s.doc.sketch(id).unwrap().links[0].kept_face().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The wall of a part is made lower than the point a curve was picked at, so the nearest point of the wall
/// is on the edge it shares with the top. Extract to File keeps the curve on the wall, from z = 0 to 10.
#[test]
fn a_curve_on_a_wall_lower_than_its_point_stays_on_it_through_extract() {
    let dir = folder("wall");
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[20, 0], [0, 14], [-20, 0], [0, -14], [20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": "30", "name": "Up", "body_name": "Blob"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.isoparametric_curve", json!({"face": [20, 0, 15], "direction": "v"}));
    run(&mut s, "sketch.finish", json!({}));
    let id = feature(&s, "S");
    let upright = |s: &Session, top: f64, what: &str| {
        let z: Vec<f64> = points(s, id).iter().map(|p| p[2]).collect();
        let (lo, hi) = (z.iter().copied().fold(f64::INFINITY, f64::min), z.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        assert!(lo.abs() < 1e-6 && (hi - top).abs() < 1e-6, "{what}: z from {lo} to {hi}, not 0 to {top}");
    };
    upright(&s, 30.0, "drawn");
    run(&mut s, "timeline.edit", json!({"feature": "Up", "set": {"extent.distance": "10"}}));
    upright(&s, 10.0, "lower");
    run(&mut s, "component.extract", json!({"component": "Part", "path": dir.join("part.sc")}));
    built(&s, "linked");
    upright(&s, 10.0, "linked");
    let _ = std::fs::remove_dir_all(&dir);
}
