//! Each side of an Intersection Curve stays on the face it was picked on by that face's name: after
//! a change it does not go to another face that is nearer its point (#43569, #41226). A ring round
//! the Z axis, 70 mm outside and 25 mm inside, meets a slab from y = -5 to y = 0.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The ring, `t` thick, and the slab.
fn ring(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "t", "expression": "12 mm"}));
    run(s, "solid.cylinder", json!({"radius": 70, "height": "t", "base": [0, 0, 0], "body_name": "Ring", "name": "Outside"}));
    run(s, "solid.cylinder", json!({"radius": 25, "height": 200, "base": [0, 0, -20], "operation": "cut", "targets": ["Ring"], "name": "Bore"}));
    run(
        s,
        "solid.box",
        json!({"corner": [0, -5, -30], "length": 88, "width": 5, "height": 200, "body_name": "Slab", "name": "Slab", "operation": "new"}),
    );
}

/// The curve where `a` and `b` meet, in the finished sketch `S`.
fn curve(s: &mut Session, a: &Value, b: &Value) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(s, "sketch.intersection_curve", json!({"a": a, "b": b}));
    run(s, "sketch.finish", json!({}));
}

/// The ring's top, picked `off` from the bore.
fn top(off: f64) -> Value {
    json!({"face": [25.0 + off, 0, 12], "body": "Ring"})
}

fn thick(s: &mut Session, t: f64) {
    run(s, "parameters.change", json!({"name": "t", "expression": format!("{t} mm")}));
}

fn sketch_id(s: &Session) -> u64 {
    s.doc.find_feature("S").unwrap().id
}

/// The sketch's error, empty when it builds.
fn error(s: &Session) -> String {
    s.model.result(sketch_id(s)).unwrap().error.clone().unwrap_or_default()
}

/// The least and the greatest y and z of the 3D curves of the sketch.
#[track_caller]
fn span(s: &Session, what: &str) -> [[f64; 2]; 2] {
    assert_eq!(error(s), "", "{what}");
    let st = s.model.state();
    let sketch = &st.sketch(sketch_id(s)).unwrap().sketch;
    let points: Vec<_> = sketch.wires.iter().flat_map(|w| w.pts.iter()).collect();
    assert!(!points.is_empty(), "{what}: no curve");
    let over = |at: &dyn Fn(&cad_values::Vec3) -> f64| {
        [points.iter().map(|p| at(p)).fold(f64::INFINITY, f64::min), points.iter().map(|p| at(p)).fold(f64::NEG_INFINITY, f64::max)]
    };
    [over(&|p| p.y), over(&|p| p.z)]
}

/// Whether the curves lie on the ring's top, at `z`, and nowhere else.
#[track_caller]
fn on_top(s: &Session, z: f64, what: &str) {
    let [_, [lo, hi]] = span(s, what);
    assert!((lo - z).abs() < 1e-6 && (hi - z).abs() < 1e-6, "{what}: z from {lo} to {hi}, not {z}");
}

/// The design saved, the sides' saved names changed by `change`, and opened again.
fn reopened(s: &Session, change: impl Fn(&mut serde_json::Map<String, Value>)) -> Session {
    fn walk(v: &mut Value, found: &mut usize, change: &dyn Fn(&mut serde_json::Map<String, Value>)) {
        match v {
            Value::Object(o) => {
                if o.contains_key("side_faces") {
                    *found += 1;
                    change(o);
                }
                o.values_mut().for_each(|v| walk(v, found, change));
            }
            Value::Array(a) => a.iter_mut().for_each(|v| walk(v, found, change)),
            _ => {}
        }
    }
    let mut saved: Value = serde_json::from_str(s.doc.to_json().as_str()).unwrap();
    let mut found = 0;
    walk(&mut saved, &mut found, &change);
    assert_eq!(found, 1, "the link that saves its sides' faces");
    crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap())
}

/// The names saved for the sides' faces.
fn kept(s: &Session) -> [bool; 2] {
    s.doc.sketch(sketch_id(s)).unwrap().links[0].kept_sides().map(|name| name.is_some())
}

/// The issue's change, 0.03 mm with a pick beside the bore, and larger ones with picks further away,
/// the face picked first or second: the curve stays on the top.
#[test]
fn a_flat_face_beside_a_bore_keeps_its_curve_at_any_thickness() {
    let slab = json!({"body": "Slab"});
    for off in [0.12, 2.0, 20.0] {
        for first in [true, false] {
            let mut s = crate::session();
            ring(&mut s);
            let top = top(off);
            if first {
                curve(&mut s, &top, &slab)
            } else {
                curve(&mut s, &slab, &top)
            }
            assert_eq!(kept(&s), [first, !first]);
            on_top(&s, 12.0, "as picked");
            for t in [12.03, 16.0, 60.0, 3.0, 12.0] {
                thick(&mut s, t);
                on_top(&s, t, &format!("{off} mm from the bore, picked first: {first}, {t} mm thick"));
            }
            let mut s = reopened(&s, |_| {});
            thick(&mut s, 60.0);
            on_top(&s, 60.0, &format!("{off} mm from the bore, picked first: {first}, opened again"));
        }
    }
}

/// Both sides are faces, and each goes with its own body: the ring's top up, the slab's front along.
#[test]
fn both_picked_faces_are_followed() {
    let mut s = crate::session();
    ring(&mut s);
    curve(&mut s, &top(2.0), &json!({"face": [40, -5, 10], "body": "Slab"}));
    assert_eq!(kept(&s), [true, true]);
    for (t, y) in [(12.0, -5.0), (60.0, -5.0), (60.0, 15.0), (12.0, 15.0), (12.0, -5.0)] {
        thick(&mut s, t);
        run(&mut s, "timeline.edit", json!({"feature": "Slab", "set": {"corner": [0, y, -30]}}));
        let what = format!("{t} mm thick, slab from y = {y}");
        on_top(&s, t, &what);
        let [[lo, hi], _] = span(&s, &what);
        assert!((lo - y).abs() < 1e-6 && (hi - y).abs() < 1e-6, "{what}: y from {lo} to {hi}");
    }
}

/// A curve on the bore's wall is lost with the bore: the sketch says so, and takes no other face.
/// The curve is back with the bore.
#[test]
fn a_curve_whose_face_is_gone_says_so() {
    let mut s = crate::session();
    ring(&mut s);
    curve(&mut s, &json!({"face": [25, 0, 6], "body": "Ring"}), &json!({"body": "Slab"}));
    let before = span(&s, "as picked");
    run(&mut s, "timeline.suppress", json!({"feature": "Bore", "suppressed": true}));
    let said = error(&s);
    assert!(said.contains("is lost") && said.contains("Bore"), "{said}");
    run(&mut s, "timeline.suppress", json!({"feature": "Bore", "suppressed": false}));
    assert_eq!(span(&s, "with the bore again"), before);
}

/// A design saved without the names is built by its points, as before. An edit of the sketch saves
/// the name of the face the curve is on by then, and from then on it stays there.
#[test]
fn a_curve_saved_without_names_builds_by_its_point_and_gets_them_by_an_edit() {
    let mut s = crate::session();
    ring(&mut s);
    curve(&mut s, &top(2.0), &json!({"body": "Slab"}));
    let mut s = reopened(&s, |link| {
        link.remove("side_faces");
    });
    assert_eq!(kept(&s), [false, false]);
    on_top(&s, 12.0, "opened again");
    thick(&mut s, 60.0);
    let [_, [lo, hi]] = span(&s, "60 mm thick");
    assert!(hi - lo > 59.0, "by its point it is on the bore's wall, as before: z from {lo} to {hi}");
    thick(&mut s, 12.0);
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.point", json!({"point": [1, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(kept(&s), [true, false]);
    thick(&mut s, 60.0);
    on_top(&s, 60.0, "after the edit");
}

/// A design saved with faces that name no body keeps its curve when the sketch is edited while its part is
/// shown 3 mm higher and the move is not captured: the slab's bottom is nearest the saved point there, and
/// is not taken for the top.
#[test]
fn a_curve_saved_without_its_bodies_stays_in_an_edit_with_a_move_pending() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [50, 10, 0], "operation": "new", "body_name": "Rod"}));
    run(&mut s, "solid.box", json!({"corner": [40, 0, 5], "length": 20, "width": 20, "height": 2, "operation": "new", "body_name": "Slab"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    curve(&mut s, &json!({"face": [55, 10, 9], "body": "Rod"}), &json!({"face": [42, 2, 7], "body": "Slab"}));
    edit_saved_without_bodies(&s, &json!([0, 0, 3]));
}

/// The same with the slab's part moved away from the rod: a plate that stays is the nearest then, and is not
/// taken for the slab.
#[test]
fn a_curve_saved_without_its_bodies_does_not_go_to_a_body_that_stays() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [50, 10, 0], "operation": "new", "body_name": "Rod"}));
    run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 20, "width": 20, "height": 2, "operation": "new", "body_name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [40, 0, 5], "length": 20, "width": 20, "height": 2, "operation": "new", "body_name": "Slab"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    curve(&mut s, &json!({"face": [55, 10, 9], "body": "Rod"}), &json!({"face": [42, 2, 7], "body": "Slab"}));
    edit_saved_without_bodies(&s, &json!([100, 0, 0]));
}

/// The design of `s` saved without the names and bodies of its curve's sides, `Part` shown moved by `by` and
/// the sketch edited: the curve's sides stay as they are saved, and it stays at z = 7.
#[track_caller]
fn edit_saved_without_bodies(s: &Session, by: &Value) {
    let mut s = reopened(s, |link| {
        link.remove("side_faces");
        for side in ["a", "b"] {
            link["source"][side]["body"] = json!("");
        }
    });
    on_top(&s, 7.0, "opened again");
    let source = |s: &Session| s.doc.sketch(sketch_id(s)).unwrap().links[0].source.clone();
    let saved = source(&s);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": by, "capture": false}));
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.point", json!({"point": [1, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!((source(&s), kept(&s)), (saved, [false, false]));
    on_top(&s, 7.0, "after the edit");
}

/// An older version that moves a side's point leaves the name as it was: such a name does not count.
#[test]
fn a_name_left_over_from_another_point_does_not_count() {
    let mut s = crate::session();
    ring(&mut s);
    curve(&mut s, &top(2.0), &json!({"body": "Slab"}));
    let s = reopened(&s, |link| {
        let at = &mut link["source"]["a"]["at"];
        let was = at.clone();
        // On the bore's wall now, with the top's name.
        *at = match &was {
            Value::Array(_) => json!([25.0, 0.0, 6.0]),
            _ => json!({"x": 25.0, "y": 0.0, "z": 6.0}),
        };
        assert_ne!(*at, was);
    });
    assert_eq!(kept(&s), [false, false]);
    let [_, [lo, hi]] = span(&s, "opened again");
    assert!(hi - lo > 11.0, "on the bore's wall: z from {lo} to {hi}");
}

/// The curve of a component's copy (Paste New) is on the copy's faces.
#[test]
fn the_curve_of_a_copied_component_follows_the_copys_faces() {
    let mut s = crate::session();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    ring(&mut s);
    curve(&mut s, &top(2.0), &json!({"face": [40, -5, 10], "body": "Slab"}));
    let of = |s: &Session, component: u64| -> Vec<u64> { s.doc.features.iter().filter(|f| f.component == component).map(|f| f.id).collect() };
    let first = of(&s, part);
    let copy = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 300, 0]}))["component"].as_u64().unwrap();
    let copies = of(&s, copy);
    assert_eq!(copies.len(), first.len());
    let copy_of = |name: &str| copies[first.iter().position(|f| *f == s.doc.find_feature(name).unwrap().id).unwrap()];
    let (outside, sketch) = (copy_of("Outside"), copy_of("S"));
    assert!(s.doc.sketch(sketch).unwrap().links[0].kept_sides().iter().all(Option::is_some));
    run(&mut s, "timeline.edit", json!({"feature": outside, "set": {"height": "60"}}));
    on_top(&s, 12.0, "the first component's");
    let r = s.model.result(sketch).unwrap();
    assert!(r.error.is_none(), "{:?}", r.error);
    let st = s.model.state();
    let z: Vec<f64> = st.sketch(sketch).unwrap().sketch.wires.iter().flat_map(|w| w.pts.iter().map(|p| p.z)).collect();
    assert!(!z.is_empty() && z.iter().all(|z| (z - 60.0).abs() < 1e-6), "the copy's: {z:?}");
}

/// A folder of its own for the files of a test.
fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-curve-sides-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A rod about (50, 10) through a slab from z = 5 to 7, both in component `Part`. With `inside`, the rod is
/// in a component of its own in there, 30 mm from where it was drawn.
fn rod_and_slab(s: &mut Session, inside: bool) {
    run(s, "component.create", json!({"name": "Part"}));
    let slab = json!({"corner": [40, 0, 5], "length": 20, "width": 20, "height": 2, "body_name": "Slab", "name": "Floor", "operation": "new"});
    run(s, "solid.box", slab);
    if inside {
        run(s, "component.create", json!({"name": "Sub", "parent": "Part"}));
    }
    let base = json!([if inside { 20 } else { 50 }, 10, 0]);
    run(s, "solid.cylinder", json!({"base": base, "diameter": 10, "height": 20, "body_name": "Rod", "name": "Post", "operation": "new"}));
    run(s, "component.activate", json!({"component": 0}));
    if inside {
        run(s, "occurrence.move", json!({"occurrence": "Sub:1", "translate": [30, 0, 0]}));
    }
}

/// The curve where the rod's side meets the slab's top, in a sketch outside the part.
fn round_the_rod(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.intersection_curve", json!({"a": {"face": [55, 10, 9], "body": "Rod"}, "b": {"face": [42, 2, 7], "body": "Slab"}}));
    run(s, "sketch.finish", json!({}));
}

/// Extract to File and Break Link give the faces of a part other names, and the curve of a sketch outside
/// takes them: both commands go through as they did before curves kept names, and the curve is on the same
/// faces. Also drawn on the part behind its link, and with the rod in a part inside the part.
#[test]
fn an_intersection_curve_on_a_part_goes_through_extract_and_break_link() {
    for (inside, behind) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("inside {inside}, drawn behind the link {behind}");
        let dir = folder("extract");
        let mut s = crate::session();
        rod_and_slab(&mut s, inside);
        if !behind {
            round_the_rod(&mut s);
            on_top(&s, 7.0, &what);
        }
        run(&mut s, "component.extract", json!({"component": "Part", "path": dir.join("part.sc")}));
        if behind {
            round_the_rod(&mut s);
        }
        on_top(&s, 7.0, &format!("{what}: linked"));
        assert_eq!(kept(&s), [true, true], "{what}: linked");
        let out = run(&mut s, "component.break_link", json!({"component": "Part"}));
        assert_eq!(out["history"], true, "{what}: {out}");
        on_top(&s, 7.0, &format!("{what}: unlinked"));
        assert_eq!(kept(&s), [true, true], "{what}: unlinked");
        // The slab's top, by its name: 4 mm higher the point is nearer to other faces.
        run(&mut s, "timeline.edit", json!({"feature": "Floor", "set": {"height": "6"}}));
        on_top(&s, 11.0, &format!("{what}: thicker"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Replace with Link leaves no body of the part's own, so the curve is lost, as before curves kept names.
/// The names must not make the command refuse.
#[test]
fn replace_with_link_takes_a_part_that_an_intersection_curve_is_on() {
    let dir = folder("replace");
    let file = dir.join("part.sc");
    let mut s = crate::session();
    rod_and_slab(&mut s, false);
    run(&mut s, "component.extract", json!({"component": "Part", "path": file}));
    run(&mut s, "component.break_link", json!({"component": "Part"}));
    round_the_rod(&mut s);
    run(&mut s, "component.replace_with_link", json!({"component": "Part", "path": file}));
    assert_eq!(error(&s), "");
    assert_eq!(kept(&s), [false, false]);
    let _ = std::fs::remove_dir_all(&dir);
}
