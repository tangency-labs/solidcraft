//! Amalgam Tag: labeling a tool design's bodies, and what the tag refuses.
use crate::Session;
use serde_json::{Value, json};
use solidcraft_doc::{AlignFrame, BodyName, FeatureKind};
use std::f64::consts::PI;

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap_or_else(|e| panic!("{command} {p}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    let features = s.doc.features.len();
    let e = match s.execute("solid.amalgam_tag", &p) {
        Ok(v) => panic!("{p} was accepted: {v}"),
        Err(e) => e.to_string(),
    };
    assert_eq!(s.doc.features.len(), features, "a refused tag leaves the timeline as it was ({p})");
    e
}

fn volume(s: &Session, body: &str) -> f64 {
    let b = s.model.state().body(body).map(|b| b.body.clone()).unwrap_or_else(|| panic!("no body {body}"));
    solidcraft_kernel::measure(&b).unwrap().volume
}

fn names(list: &[&str]) -> Vec<BodyName> {
    list.iter().map(|n| BodyName::from(*n)).collect()
}

/// A tool design: `Pocket` (20 x 20 x 6) to cut, `Boss` (10 x 10 x 12) to join, `Insert`
/// (8 x 8 x 8) to come in on its own, apart from each other.
fn tool() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 6, "body_name": "Pocket"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 12, "corner": [40, 0, 0], "body_name": "Boss", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [80, 0, 0], "body_name": "Insert", "operation": "new"}));
    s
}

fn tag_of(s: &Session, id: u64) -> (Vec<BodyName>, Vec<BodyName>, Vec<BodyName>) {
    match &s.doc.feature(id).unwrap().kind {
        FeatureKind::AmalgamTag { remove, add, new, .. } => (remove.clone(), add.clone(), new.clone()),
        k => panic!("not a tag: {k:?}"),
    }
}

/// The tag records each body under its role, takes the feature's name as its own, and leaves
/// every body as it was: the same bodies, the same volumes (2,400, 1,200 and 512 mm³).
#[test]
fn a_tag_labels_bodies_and_changes_no_geometry() {
    let mut s = tool();
    let r = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "add": ["Boss"], "new": ["Insert"], "name": "Hinge cup"}));
    let id = r["feature"].as_u64().unwrap();
    assert_eq!(tag_of(&s, id), (names(&["Pocket"]), names(&["Boss"]), names(&["Insert"])));
    assert_eq!(s.doc.feature(id).unwrap().name, "Hinge cup");
    assert!(s.model.result(id).unwrap().error.is_none());
    assert_eq!(s.model.state().bodies.len(), 3);
    for (body, v) in [("Pocket", 2400.0), ("Boss", 1200.0), ("Insert", 512.0)] {
        assert!((volume(&s, body) - v).abs() < 1e-6, "{body}: {} != {v}", volume(&s, body));
    }
    // A tag may use any of the roles alone, and a design may hold several tags.
    run(&mut s, "solid.amalgam_tag", json!({"new": "Insert", "name": "Insert only"}));
    assert_eq!(s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::AmalgamTag { .. })).count(), 2);
}

/// What a tag can't use is refused, naming it, and the timeline is left as it was.
#[test]
fn a_tag_refuses_what_it_cannot_use() {
    let mut s = tool();
    assert!(refused(&mut s, json!({})).contains("tag at least one body"));
    assert!(refused(&mut s, json!({"remove": []})).contains("tag at least one body"));
    assert!(refused(&mut s, json!({"remove": "Ghost"})).contains("`Ghost`"));
    let both = refused(&mut s, json!({"remove": "Pocket", "add": "Pocket"}));
    assert!(both.contains("`Pocket` is tagged both Remove and Add"), "{both}");
    let twice = refused(&mut s, json!({"new": ["Insert", "Insert"]}));
    assert!(twice.contains("`Insert` is tagged New twice"), "{twice}");
    assert!(refused(&mut s, json!({"new": "Insert", "sea": 1})).contains("`sea`"));
    // A surface body (an open tube) can't be cut or joined, but it can come in on its own.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [120, 0], "p1": [130, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Square", "distance": "10 mm", "name": "Tube", "body_name": "Tube"}));
    let open = refused(&mut s, json!({"remove": "Tube"}));
    assert!(open.contains("`Tube` does not enclose a volume: Remove bodies are cut"), "{open}");
    assert!(refused(&mut s, json!({"add": "Tube"})).contains("Add bodies are joined"));
    run(&mut s, "solid.amalgam_tag", json!({"new": "Tube"}));
}

/// A tagged body that is renamed keeps its role under its new name.
#[test]
fn a_tag_follows_a_renamed_body() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "add": "Boss"}))["feature"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Pocket", "name": "Cup bore"}));
    assert_eq!(tag_of(&s, id).0, names(&["Cup bore"]));
    assert!(s.model.result(id).unwrap().error.is_none());
}

/// A tag is saved with the design and comes back as it was.
#[test]
fn a_tag_is_saved_and_read_back() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "add": "Boss", "new": "Insert", "name": "Hinge cup"}))["feature"]
        .as_u64()
        .unwrap();
    let bytes = solidcraft_io::write_design(&s.doc).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(text.contains("\"type\":\"amalgam_tag\"") || text.contains("\"type\": \"amalgam_tag\""), "{text}");
    let back = solidcraft_io::read_design(&bytes).unwrap();
    let f = back.feature(id).unwrap();
    assert_eq!(f.name, "Hinge cup");
    assert!(matches!(&f.kind, FeatureKind::AmalgamTag { remove, add, new, seat: None }
        if *remove == names(&["Pocket"]) && *add == names(&["Boss"]) && *new == names(&["Insert"])));
}

/// The seat is the tool's origin, a frame found on the tool design: a sketch point, or a joint
/// origin picked on a body (here the center of `Boss`'s top, at (45, 5, 12)). A seat that isn't
/// there is refused, naming it.
#[test]
fn a_tag_takes_a_seat() {
    let mut s = tool();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Seat"}));
    run(&mut s, "sketch.point", json!({"point": [10, 10], "id": "o"}));
    run(&mut s, "sketch.finish", json!({}));
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "seat": {"sketch": "Seat", "point": "o"}}))["feature"].as_u64().unwrap();
    assert!(
        matches!(&s.doc.feature(id).unwrap().kind, FeatureKind::AmalgamTag { seat: Some(AlignFrame::SketchPoint { point, .. }), .. } if point == "o")
    );
    let on_face = run(&mut s, "solid.amalgam_tag", json!({"add": "Boss", "seat": {"face": [45, 5, 12]}}))["feature"].as_u64().unwrap();
    assert!(matches!(&s.doc.feature(on_face).unwrap().kind, FeatureKind::AmalgamTag { seat: Some(AlignFrame::Origin { .. }), .. }));
    assert!(s.model.result(on_face).unwrap().error.is_none());
    let missing = refused(&mut s, json!({"remove": "Pocket", "seat": {"sketch": "Seat", "point": "nowhere"}}));
    assert!(missing.contains("nowhere"), "{missing}");
}

/// Editing uses the same role and seat checks as creating a tag, before it changes the
/// timeline. A valid role edit leaves the box volumes 20*20*6 and 10*10*12 unchanged.
#[test]
fn a_tag_edit_checks_roles_and_seat_before_it_changes_the_timeline() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket"}))["feature"].as_u64().unwrap();
    for (set, reason) in [
        (json!({"remove": []}), "tags no body"),
        (json!({"add": ["Pocket"]}), "both Remove and Add"),
        (json!({"remove": ["Ghost"]}), "Ghost"),
        (json!({"seat": {"type": "sketch_point", "sketch": 999999, "point": "missing"}}), "seat"),
    ] {
        let before = s.doc.to_json();
        let error = s.execute("timeline.edit", &json!({"feature": id, "set": set})).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
        assert_eq!(s.doc.to_json(), before, "a refused edit changes nothing");
    }
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"remove": [], "add": ["Boss"]}}));
    assert_eq!(tag_of(&s, id), (Vec::new(), names(&["Boss"]), Vec::new()));
    assert!(s.model.result(id).unwrap().error.is_none());
    assert!((volume(&s, "Pocket") - 2400.0).abs() < 1e-6);
    assert!((volume(&s, "Boss") - 1200.0).abs() < 1e-6);
}

/// A seat on another component is refused in an edit as it is in a new tag, for a sketch point
/// and for a joint origin.
#[test]
fn a_tag_edit_refuses_a_seat_on_another_component() {
    let mut s = tool();
    run(&mut s, "component.create", json!({"name": "Other"}));
    let occurrence = s.doc.occurrences.last().unwrap().id;
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Away"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [10, 10], "id": "o"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket"}))["feature"].as_u64().unwrap();
    let snap = solidcraft_doc::joints::Snap::Point { slot_faces: None, point: cad_values::Vec3::ZERO, z: None, x: None };
    let origin = Box::new(solidcraft_doc::joints::JointOrigin::new(occurrence, snap));
    for seat in [AlignFrame::SketchPoint { sketch: solidcraft_doc::SketchId(sketch), point: "o".into() }, AlignFrame::Origin { origin }] {
        let before = s.doc.to_json();
        let error = s.execute("timeline.edit", &json!({"feature": id, "set": {"seat": seat}})).unwrap_err().to_string();
        assert!(error.contains("another component"), "{error}");
        assert_eq!(s.doc.to_json(), before, "a refused edit changes nothing");
    }
}

/// A body name with spaces around it is found, as in every command that names bodies.
#[test]
fn a_tag_finds_a_body_named_with_spaces_around_it() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": " Pocket", "add": ["Boss "], "new": " Insert "}))["feature"].as_u64().unwrap();
    assert_eq!(tag_of(&s, id), (names(&["Pocket"]), names(&["Boss"]), names(&["Insert"])));
}

/// A file whose tagged body has gone still loads, and its tag names the missing body when
/// rebuilt. Loading a broken reference never silently tags another body.
#[test]
fn a_tag_reports_a_body_missing_from_a_saved_design() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket"}))["feature"].as_u64().unwrap();
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let tag = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
    tag["remove"] = json!(["Lost pocket"]);
    *s.doc_mut() = solidcraft_doc::Document::from_json(&serde_json::to_string(&saved).unwrap()).unwrap();
    s.refresh();
    let error = s.model.result(id).unwrap().error.as_ref().unwrap().to_string();
    assert!(error.contains("Lost pocket"), "{error}");
}

/// The additive tag format does not change an existing design's feature definitions. The
/// independent 7*11*3 mm box still encloses 231 mm³ after writing and opening it.
#[test]
fn a_design_without_a_tag_keeps_its_features_when_saved_and_opened() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 7, "width": 11, "height": 3, "body_name": "Plate"}));
    let before: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let bytes = solidcraft_io::write_design(&s.doc).unwrap();
    let doc = solidcraft_io::read_design(&bytes).unwrap();
    let after: Value = serde_json::from_str(&doc.to_json()).unwrap();
    assert_eq!(before["features"], after["features"]);
    assert!(!doc.features.iter().any(|f| matches!(f.kind, FeatureKind::AmalgamTag { .. })));
    *s.doc_mut() = doc;
    s.refresh();
    assert!((volume(&s, "Plate") - 231.0).abs() < 1e-6);
}

// ---- Placing a tool (solid.amalgamate) ----

/// A tool design saved at `path`: `Pocket`, a cylinder r6 from z -4 to 0 (cut), and `Boss`, a
/// cylinder r3 from z -4 to 6 standing in it (joined), tagged `Cup`; `Post`, a cylinder r2 from
/// z 2 to 7 (joined, clear of the surface), tagged `Stud`; and `Notch`, a 4 mm cube at
/// x 10..14, y -2..2, z -4..0, tagged `Notch` (cut only, off to one side, so turns show).
fn tool_design(path: &str) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -4], "radius": 6, "height": 4, "body_name": "Pocket"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -4], "radius": 3, "height": 10, "body_name": "Boss", "operation": "new"}));
    run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "add": "Boss", "name": "Cup"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 0, 2], "radius": 2, "height": 5, "body_name": "Post", "operation": "new"}));
    run(&mut s, "solid.amalgam_tag", json!({"add": "Post", "name": "Stud"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [10, -2, -4], "body_name": "Notch", "operation": "new"}));
    run(&mut s, "solid.amalgam_tag", json!({"remove": "Notch", "name": "Notch"}));
    run(&mut s, "file.save", json!({"path": path}));
}

/// Sketch `Seeds` on the plane z = 10 with a point at each of `points` (id, x, y).
fn seeds(s: &mut Session, points: &[(&str, f64, f64)]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Seeds"}));
    for (id, x, y) in points {
        run(s, "sketch.point", json!({"point": [x, y], "id": id}));
    }
    run(s, "sketch.finish", json!({}));
}

/// A 100 x 100 x 10 `Plate` and seed points `a` at (25, 25) and `b` at (75, 75) on its top.
fn target() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "Plate"}));
    seeds(&mut s, &[("a", 25.0, 25.0), ("b", 75.0, 75.0)]);
    s
}

fn seed(point: &str) -> Value {
    json!({"sketch": "Seeds", "point": point})
}

fn bodies(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

/// At each seed the pocket (r6, 4 deep: 144π) is cut first, then the boss (r3, 10 tall: 90π)
/// joined standing on the pocket's floor: the plate loses 54π a seed and stays one body. Joined
/// first, the boss's foot would be cut away with the pocket and the rest float free.
#[test]
fn amalgamate_cuts_then_joins_at_every_seed() {
    let dir = crate::tests::Folder::new("amalgamate-cup");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    let p = json!({"path": file, "tag": "Cup", "seeds": [seed("a"), seed("b")], "remove_from": "Plate", "add_to": "Plate"});
    let id = run(&mut s, "solid.amalgamate", p)["feature"].as_u64().unwrap();
    assert!(s.model.result(id).unwrap().error.is_none());
    assert_eq!(bodies(&s), ["Plate"]);
    let want = 100_000.0 - 2.0 * 54.0 * PI;
    assert!((volume(&s, "Plate") - want).abs() < 1e-3, "{} != {want}", volume(&s, "Plate"));
    // The tool is kept in the design: it builds the same without the tool's file.
    drop(dir);
    let doc = solidcraft_io::read_design(&solidcraft_io::write_design(&s.doc).unwrap()).unwrap();
    let opened = Session::opened(doc, None);
    assert!((volume(&opened, "Plate") - want).abs() < 1e-3);
}

/// An Add copy that touches none of the bodies named for it is not refused: it comes in as a
/// body of its own, as a join with a tool apart from its target makes it. `Post` (r2, 5 tall:
/// 20π) floats 2 mm above the plate at `a`; the plate keeps its 100,000 mm³.
#[test]
fn an_add_copy_that_touches_nothing_comes_in_on_its_own() {
    let dir = crate::tests::Folder::new("amalgamate-apart");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    let id =
        run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Stud", "seeds": [seed("a")], "add_to": "Plate"}))["feature"].as_u64().unwrap();
    assert!(s.model.result(id).unwrap().error.is_none());
    let names = bodies(&s);
    assert_eq!(names.len(), 2, "{names:?}");
    assert!((volume(&s, "Plate") - 100_000.0).abs() < 1e-6);
    let post = names.iter().find(|n| *n != "Plate").unwrap();
    assert!((volume(&s, post) - 20.0 * PI).abs() < 1e-6, "{}", volume(&s, post));
}

/// Quarter turns and the flip apply to every copy alike. The notch sits 10..14 mm along the
/// tool's x: unturned it cuts `East` (x 56..70), a quarter turn puts it along y into `North`
/// (y 56..70), and turned over it is above both (64 mm³ each time it cuts).
#[test]
fn turns_and_flip_turn_every_copy() {
    let dir = crate::tests::Folder::new("amalgamate-turns");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let place = |turns: u32, flip: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 14, "width": 10, "height": 10, "corner": [56, 44, 0], "body_name": "East"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 14, "height": 10, "corner": [44, 56, 0], "body_name": "North", "operation": "new"}));
        seeds(&mut s, &[("c", 50.0, 50.0)]);
        let p = json!({"path": file, "tag": "Notch", "seeds": [seed("c")], "turns": turns, "flip": flip, "remove_from": ["East", "North"]});
        run(&mut s, "solid.amalgamate", p);
        (volume(&s, "East") - 1400.0, volume(&s, "North") - 1400.0)
    };
    // Each target is 14*10*10 = 1400 mm³; the 4³ notch removes 64 only
    // when it lies over that target. Flipping puts it entirely above z10.
    for (turns, flip, expected) in [
        (0, false, (-64.0, 0.0)),
        (1, false, (0.0, -64.0)),
        (2, false, (0.0, 0.0)),
        (3, false, (0.0, 0.0)),
        (0, true, (0.0, 0.0)),
        (1, true, (0.0, 0.0)),
        (2, true, (0.0, 0.0)),
        (3, true, (0.0, 0.0)),
    ] {
        let got = place(turns, flip);
        assert!((got.0 - expected.0).abs() < 1e-6 && (got.1 - expected.1).abs() < 1e-6, "{turns}, {flip}: {got:?}");
    }
}

/// Each copy's faces are named after its seed: the names at `b` are the same whether or not
/// there is a copy at `a`, and no name is shared between the two copies.
#[test]
fn copies_are_named_after_their_seeds() {
    let dir = crate::tests::Folder::new("amalgamate-names");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let names = |at: Vec<Value>| {
        let mut s = target();
        run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Cup", "seeds": at, "remove_from": "Plate", "add_to": "Plate"}));
        let st = s.model.state();
        let plate = st.body("Plate").unwrap();
        let mut placed: Vec<String> = solidcraft_doc::naming::face_names(plate).iter().filter(|n| n.contains(":at:")).cloned().collect();
        placed.sort();
        placed
    };
    let both = names(vec![seed("a"), seed("b")]);
    let only_b = names(vec![seed("b")]);
    assert!(!only_b.is_empty());
    assert!(only_b.iter().all(|n| both.contains(n)), "{only_b:?} not all in {both:?}");
    let mut unique = both.clone();
    unique.dedup();
    assert_eq!(unique.len(), both.len(), "{both:?}");
    assert_eq!(both.len(), 2 * only_b.len());
}

/// Face identities need no geometry: numbered aliases at one seed belong to one tool
/// body, while carried face names stay unchanged. Reordering either list changes none.
#[test]
fn copy_face_aliases_distinguish_tool_bodies_even_without_carried_names() {
    use solidcraft_doc::amalgam::copy_roles;
    let first = copy_roles("seed:b", "First", &[], 6);
    let second = copy_roles("seed:b", "Second", &[], 6);
    assert!(first.iter().flatten().all(|name| !second.iter().flatten().any(|other| other == name)));
    let carried = vec!["First:top".into()];
    let named = copy_roles("seed:b", "First", &carried, 6);
    assert_eq!(named[0][1], first[0][0]);
    assert!(named[0][0].contains(":link:"));
    let other_seed = copy_roles("seed:a", "First", &[], 6);
    assert!(first.iter().flatten().all(|name| !other_seed.iter().flatten().any(|other| other == name)));
    assert_eq!(copy_roles("seed:b", "First", &[], 6), first);
}

/// What Amalgamate can't place is refused, naming it: a role without its targets (never
/// skipped), targets for a role the tool hasn't, a seed found by nothing named, the same seed
/// twice, a tag that isn't there and a design with no tag.
#[test]
fn amalgamate_refuses_what_it_cannot_place() {
    let dir = crate::tests::Folder::new("amalgamate-refusals");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let plain = dir.path("plain.sc");
    let mut p = Session::default();
    run(&mut p, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut p, "file.save", json!({"path": plain}));
    let mut s = target();
    let mut refused = |p: Value| {
        let before = s.doc.to_json();
        let e = s.execute("solid.amalgamate", &p).err().unwrap_or_else(|| panic!("{p} was accepted")).to_string();
        assert_eq!(s.doc.to_json(), before, "{p}");
        // A refusal leaves the original 100*100*10 plate unchanged.
        assert!((volume(&s, "Plate") - 100_000.0).abs() < 1e-6);
        e
    };
    let skip = refused(json!({"path": file, "tag": "Cup", "seeds": [seed("a")], "add_to": "Plate"}));
    assert!(skip.contains("the tool has Remove bodies: name the bodies they are cut from in `remove_from`"), "{skip}");
    let skip_add = refused(json!({"path": file, "tag": "Cup", "seeds": [seed("a")], "remove_from": "Plate"}));
    assert!(skip_add.contains("the tool has Add bodies: name the bodies they are joined into in `add_to`"), "{skip_add}");
    let extra = refused(json!({"path": file, "tag": "Notch", "seeds": [seed("a")], "remove_from": "Plate", "add_to": "Plate"}));
    assert!(extra.contains("the tool has no Add bodies: leave `add_to` out"), "{extra}");
    let bare = refused(json!({"path": file, "seeds": [{"point": [50, 50, 10]}], "remove_from": "Plate"}));
    assert!(bare.contains("a bare point is not a seed"), "{bare}");
    let twice = refused(json!({"path": file, "seeds": [seed("a"), seed("a")], "remove_from": "Plate"}));
    assert!(twice.contains("`seeds[1]` is at the same place as an earlier seed"), "{twice}");
    let missing = refused(json!({"path": file, "tag": "Hinge", "seeds": [seed("a")], "remove_from": "Plate"}));
    assert!(missing.contains("no Amalgam Tag named `Hinge` (it has `Cup`, `Stud`, `Notch`)"), "{missing}");
    assert!(refused(json!({"path": plain, "seeds": [seed("a")], "remove_from": "Plate"})).contains("has no Amalgam Tag"));
    assert!(refused(json!({"path": file, "seeds": [seed("a")], "remove_from": "Plate", "turns": 4})).contains("turns"));
}

/// A direct face/edge pick has no allowed place identity. A circle centre at (25,25,10)
/// is the same place as sketch point a: the cup removes 144π and adds 90π mm³ there.
#[test]
fn amalgamate_refuses_direct_faces_and_edges_but_builds_at_circle_centres() {
    let dir = crate::tests::Folder::new("amalgamate-place-kinds");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    for place in [json!({"face": [50,50,10]}), json!({"edge": [0,50,10]})] {
        let before = s.doc.to_json();
        let error = s
            .execute("solid.amalgamate", &json!({"path": file, "tag": "Cup", "seeds": [place], "remove_from": "Plate", "add_to": "Plate"}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("sketch point") && error.contains("circle centre") && error.contains("joint origin"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert!((volume(&s, "Plate") - 100_000.0).abs() < 1e-6);
    }
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0,0,10], "x_dir": [1,0,0], "y_dir": [0,1,0]}, "name": "Round place"}));
    run(&mut s, "sketch.circle.center", json!({"center": [25,25], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.amalgamate",
        json!({"path": file, "tag": "Cup", "seeds": [{"sketch": "Round place", "curve": "c1"}], "remove_from": "Plate", "add_to": "Plate"}),
    );
    assert!((volume(&s, "Plate") - (100_000.0 - 54.0 * PI)).abs() < 1e-3);
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
}

#[test]
fn amalgamate_refuses_bad_sources_without_changing_the_timeline() {
    let dir = crate::tests::Folder::new("amalgamate-sources");
    let broken = dir.path("broken.sc");
    std::fs::write(&broken, b"not a design").unwrap();
    let missing = dir.path("missing.sc");
    let new_tool = dir.path("new.sc");
    let mut tool = Session::default();
    run(&mut tool, "solid.box", json!({"length": 9, "width": 5, "height": 3, "body_name": "New insert"}));
    run(&mut tool, "solid.amalgam_tag", json!({"new": "New insert"}));
    run(&mut tool, "file.save", json!({"path": new_tool}));
    let mut s = target();
    for (path, reason) in [(broken, ""), (missing, ""), (new_tool, "New bodies")] {
        let before = s.doc.to_json();
        let error = s.execute("solid.amalgamate", &json!({"path": path, "seeds": [seed("a")]})).unwrap_err().to_string();
        assert!(!error.is_empty() && error.contains(reason), "{error}");
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn pattern_and_mirror_refuse_amalgamate_features_with_a_reason() {
    let dir = crate::tests::Folder::new("amalgamate-repeat");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    let id = run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Cup", "seeds": [seed("a")], "remove_from": "Plate", "add_to": "Plate"}))["feature"]
        .as_u64()
        .unwrap();
    for (command, params) in [
        ("solid.pattern.rectangular", json!({"features": [id], "dir1": [1,0,0], "count1": 2, "spacing1": 13})),
        ("solid.mirror", json!({"features": [id], "plane": "YZ"})),
    ] {
        let before = s.doc.to_json();
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("Amalgamate") && error.contains("seeds"), "{error}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// The file may change while an already placed tool remains frozen. The old cup still
/// removes 54π mm³, even after replacing its file with an unrelated 9*5*3 mm³ New tool.
#[test]
fn editing_a_tool_file_does_not_change_existing_amalgamates_on_rebuild() {
    let dir = crate::tests::Folder::new("amalgamate-frozen");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Cup", "seeds": [seed("a")], "remove_from": "Plate", "add_to": "Plate"}));
    let mut changed = Session::default();
    run(&mut changed, "solid.box", json!({"length":9,"width":5,"height":3,"body_name":"New insert"}));
    run(&mut changed, "solid.amalgam_tag", json!({"new":"New insert"}));
    run(&mut changed, "file.save", json!({"path":file}));
    let reopened = Session::opened(solidcraft_io::read_design(&solidcraft_io::write_design(&s.doc).unwrap()).unwrap(), None);
    assert!((volume(&reopened, "Plate") - (100_000.0 - 54.0 * PI)).abs() < 1e-3);
}

/// A saved joint origin is followed by id. Changing its point moves the 20π mm³ free post
/// by 13 mm in x, retaining the copy's names. A sketch origin and a between-faces origin
/// are both resolvable seeds, rather than coordinates frozen at creation.
#[test]
fn amalgamate_follows_saved_origins_and_accepts_between_faces() {
    let dir = crate::tests::Folder::new("amalgamate-origin-seeds");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    let origin = run(&mut s, "joint.origin", json!({"sketch":"Seeds","point":"a","name":"Seat"}))["id"].as_u64().unwrap();
    let id = run(&mut s, "solid.amalgamate", json!({"path":file,"tag":"Stud","seeds":["Seat"],"add_to":"Plate"}))["feature"].as_u64().unwrap();
    assert!(s.model.result(id).unwrap().error.is_none());
    // Detached Add material is split from the join target: it keeps that body's
    // producing feature and frame, so select the free post rather than its producer.
    let copy = s.model.state().bodies.iter().find(|b| b.name != "Plate").unwrap().clone();
    assert!((volume(&s, &copy.name) - 20.0 * PI).abs() < 1e-6);
    let old = solidcraft_doc::naming::face_names(&copy).as_ref().clone();
    let old_bounds = solidcraft_kernel::measure(&copy.body).unwrap().bbox;
    let named = s.doc_mut().assembly.origins.iter_mut().find(|o| o.id == origin).unwrap();
    named.name = "Moved seat".into();
    named.origin.snap = solidcraft_doc::joints::Snap::Point {
        slot_faces: None,
        point: cad_values::Vec3::new(38.0, 25.0, 10.0),
        z: Some(cad_values::Vec3::Z),
        x: Some(cad_values::Vec3::X),
    };
    s.refresh();
    let moved = s.model.state().bodies.iter().find(|b| b.name != "Plate").unwrap().clone();
    assert_eq!(solidcraft_doc::naming::face_names(&moved).as_ref(), &old);
    let new_bounds = solidcraft_kernel::measure(&moved.body).unwrap().bbox;
    assert!((new_bounds.min.x - old_bounds.min.x - 13.0).abs() < 1e-6);
    let mid = run(&mut s, "joint.origin", json!({"name":"Mid","faces":[[80,20,0],[80,20,10]]}))["id"].as_u64().unwrap();
    run(&mut s, "solid.amalgamate", json!({"path":file,"tag":"Notch","seeds":[mid],"remove_from":"Plate"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
}

/// The tool links a middle design, which links a 7 x 5 x 3 cutter. Both links omit their
/// bodies when saved, so placement must read the complete chain. Its translations (11,0,0)
/// and (0,7,0), followed by seed (25,25,10), put the cutter at x32.5..39.5,
/// y29.5..34.5, z7..10. The 9 x 7 x 10 target loses exactly 7*5*3=105 mm³.
#[test]
fn amalgamate_reads_a_tools_nested_links_and_their_placements() {
    let dir = crate::tests::Folder::new("amalgamate-nested-links");
    let leaf_file = dir.path("leaf.sc");
    let middle_file = dir.path("middle.sc");
    let tool_file = dir.path("tool.sc");
    let mut leaf = Session::default();
    run(&mut leaf, "solid.box", json!({"length": 7, "width": 5, "height": 3, "corner": [-3.5, -2.5, -3], "body_name": "Cutter"}));
    run(&mut leaf, "file.save", json!({"path": leaf_file}));
    let mut middle = Session::default();
    run(&mut middle, "component.insert_design", json!({"path": leaf_file, "name": "Inner", "translate": [11, 0, 0]}));
    run(&mut middle, "file.save", json!({"path": middle_file, "linked_bodies": false}));
    let mut tool = Session::default();
    run(&mut tool, "component.insert_design", json!({"path": middle_file, "name": "Middle", "translate": [0, 7, 0]}));
    let cutter = tool.model.state().bodies.first().unwrap().name.clone();
    run(&mut tool, "solid.amalgam_tag", json!({"remove": cutter, "name": "Nested cutter"}));
    run(&mut tool, "file.save", json!({"path": tool_file, "linked_bodies": false}));

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 9, "width": 7, "height": 10, "corner": [31.5, 28.5, 0], "body_name": "Plate"}));
    seeds(&mut s, &[("a", 25.0, 25.0)]);
    run(&mut s, "solid.amalgamate", json!({"path": tool_file, "seeds": [seed("a")], "remove_from": "Plate"}));
    assert!((volume(&s, "Plate") - (9.0 * 7.0 * 10.0 - 105.0)).abs() < 1e-6);
    assert!(s.model.results.iter().all(|result| result.error.is_none()));
}

/// The source's saved row cuts 7*5*3=105 mm³; its Deep row cuts 7*5*6=210 mm³.
/// Selecting the row by either its name or its id builds the same tool and keeps the
/// stable row identity. Reading the selected tool never changes the saved source.
#[test]
fn amalgamate_uses_the_tools_configuration_by_name_or_id() {
    let dir = crate::tests::Folder::new("amalgamate-configured-tool");
    let file = dir.path("tool.sc");
    let mut tool = Session::default();
    run(&mut tool, "parameters.add", json!({"name": "Depth", "expression": "3 mm"}));
    run(&mut tool, "solid.box", json!({"length": 7, "width": 5, "height": "Depth", "corner": [-3.5, -2.5, "-Depth"], "body_name": "Cutter"}));
    run(&mut tool, "solid.amalgam_tag", json!({"remove": "Cutter"}));
    run(&mut tool, "config.configure", json!({"params": ["Depth"]}));
    run(&mut tool, "config.row", json!({"name": "Default", "rename": "Shallow"}));
    run(&mut tool, "config.row", json!({"name": "Deep", "values": {"Depth": "6 mm"}}));
    run(&mut tool, "config.activate", json!({"row": "Shallow"}));
    run(&mut tool, "file.save", json!({"path": file}));
    let row = tool.doc.configs.rows.iter().find(|row| row.name == "Deep").unwrap().id;
    let identity = tool.doc.configs.row_identity(row);
    let original = std::fs::read(&file).unwrap();
    for (selection, removed, expected_row) in [(None, 105.0, None), (Some(json!("Deep")), 210.0, Some(row)), (Some(json!(row)), 210.0, Some(row))] {
        let mut s = target();
        let mut params = json!({"path": file, "seeds": [seed("a")], "remove_from": "Plate"});
        if let Some(selection) = selection {
            params["configuration"] = selection;
        }
        let id = run(&mut s, "solid.amalgamate", params)["feature"].as_u64().unwrap();
        assert!((volume(&s, "Plate") - (100_000.0 - removed)).abs() < 1e-6);
        let FeatureKind::Amalgamate { tool, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not an Amalgamate") };
        assert_eq!(tool.source.configuration, expected_row);
        assert_eq!(tool.source.configuration_identity, expected_row.and(identity));
    }
    assert_eq!(std::fs::read(&file).unwrap(), original);
    let mut s = target();
    let before = s.doc.to_json();
    let error = s
        .execute("solid.amalgamate", &json!({"path": file, "configuration": "Unknown", "seeds": [seed("a")], "remove_from": "Plate"}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("Unknown") && error.contains("configuration"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// The source tool links the destination design. Placing it there would close a circle,
/// even though both files separately open and the tool has a usable tag. The same common
/// link reader also refuses using the destination file itself as a tool.
#[test]
fn amalgamate_refuses_direct_and_nested_link_circles_without_changing_the_timeline() {
    let dir = crate::tests::Folder::new("amalgamate-link-circles");
    let destination = dir.path("destination.sc");
    let tool_file = dir.path("tool.sc");
    let mut s = target();
    run(&mut s, "file.save", json!({"path": destination}));
    let mut tool = Session::default();
    run(&mut tool, "component.insert_design", json!({"path": destination, "name": "Destination"}));
    run(&mut tool, "solid.box", json!({"length": 7, "width": 5, "height": 3, "corner": [-3.5, -2.5, -3], "body_name": "Cutter", "operation": "new"}));
    run(&mut tool, "solid.amalgam_tag", json!({"remove": "Cutter"}));
    run(&mut tool, "file.save", json!({"path": tool_file}));
    for file in [&destination, &tool_file] {
        let before = s.doc.to_json();
        let error = s.execute("solid.amalgamate", &json!({"path": file, "seeds": [seed("a")], "remove_from": "Plate"})).unwrap_err();
        assert!(matches!(&error, crate::EngineError::LinkCycle { .. }), "{error}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// One 4*4*4 cutter spans z6..10. It cuts 4*4*1 = 16 mm³ from the lower
/// 20*20*7 target and 4*4*2 = 32 mm³ from the upper 20*20*2 target (z8..10).
/// The third, unselected 20*20*2 body at z11 stays at 800 mm³.
#[test]
fn one_remove_copy_cuts_each_of_two_targets_and_leaves_the_other_body_alone() {
    let dir = crate::tests::Folder::new("amalgamate-two-targets");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 7, "body_name": "Lower"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 2, "corner": [0, 0, 8], "body_name": "Upper", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 2, "corner": [0, 0, 11], "body_name": "Other", "operation": "new"}));
    seeds(&mut s, &[("a", 0.0, 10.0)]);
    run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Notch", "seeds": [seed("a")], "remove_from": ["Lower", "Upper"]}));
    for (name, expected) in [("Lower", 2800.0 - 16.0), ("Upper", 800.0 - 32.0), ("Other", 800.0)] {
        assert!((volume(&s, name) - expected).abs() < 1e-6, "{name}: {}", volume(&s, name));
    }
    assert_eq!(bodies(&s), ["Lower", "Upper", "Other"]);
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
}

/// Moving just sketch point a by (13,0) moves its 4³ = 64 mm³ pocket by 13 mm,
/// retaining its face names and the 100000-64 mm³ plate volume. The before/after
/// states have the same pocket depth and width, with x35..39 becoming x48..52.
#[test]
fn an_amalgamate_copy_follows_its_sketch_point_without_renaming_its_faces() {
    let dir = crate::tests::Folder::new("amalgamate-moving-sketch");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    let id = run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Notch", "seeds": [seed("a")], "remove_from": "Plate"}))["feature"]
        .as_u64()
        .unwrap();
    let old = s.model.state().body("Plate").unwrap().clone();
    let old_faces = solidcraft_doc::naming::face_names(&old);
    assert!((volume(&s, "Plate") - 99936.0).abs() < 1e-6);
    run(&mut s, "sketch.edit", json!({"sketch": "Seeds"}));
    run(&mut s, "sketch.move", json!({"entities": ["a"], "translate": [13, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.model.result(id).unwrap().error.is_none());
    let state = s.model.state();
    let moved = state.body("Plate").unwrap();
    let new_faces = solidcraft_doc::naming::face_names(moved);
    let old_names: Vec<_> = old_faces.iter().filter(|name| name.contains(":at:")).collect();
    let new_names: Vec<_> = new_faces.iter().filter(|name| name.contains(":at:")).collect();
    assert!(!old_names.is_empty());
    assert_eq!(old_names.len(), new_names.len());
    assert!(old_names.iter().all(|name| new_names.contains(name)));
    let bounds = |body: &solidcraft_doc::ModelBody, faces: &[String]| {
        body.body
            .faces(1e-4)
            .unwrap()
            .into_iter()
            .filter(|face| faces[face.index].contains(":at:"))
            .map(|face| face.centroid.x)
            .fold(f64::INFINITY, f64::min)
    };
    assert!((bounds(moved, &new_faces) - bounds(&old, &old_faces) - 13.0).abs() < 1e-6);
    assert!((volume(&s, "Plate") - 99936.0).abs() < 1e-6);
}

/// Each pocket removes 4³ = 64 mm³. A radius 1 fillet on one vertical concave
/// pocket corner restores (1² - pi*1²/4)*4 = 4-pi mm³. Inserting a before b
/// therefore changes 100000-64+(4-pi) to 100000-128+(4-pi), with b's round intact.
#[test]
fn inserting_an_earlier_seed_keeps_a_later_fillet_on_the_second_copy() {
    let dir = crate::tests::Folder::new("amalgamate-insert-seed");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    let id = run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Notch", "seeds": [seed("b")], "remove_from": "Plate"}))["feature"]
        .as_u64()
        .unwrap();
    let round = run(&mut s, "solid.fillet", json!({"body": "Plate", "edges": [[85, 73, 8]], "radius": 1}))["feature"].as_u64().unwrap();
    let edges = s.doc.feature(round).unwrap().edge_names.clone();
    assert!(edges.iter().all(|name| !name.is_empty()));
    assert!((volume(&s, "Plate") - (100_000.0 - 64.0 + 4.0 - PI)).abs() < 1e-3);
    let FeatureKind::Amalgamate { seeds, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not an Amalgamate") };
    let mut places = seeds.clone();
    let sketch = s.doc.features.iter().find(|f| f.name == "Seeds").unwrap().id;
    places.insert(
        0,
        solidcraft_doc::amalgam::AmalgamSeed::Frame {
            frame: AlignFrame::SketchPoint { sketch: solidcraft_doc::SketchId(sketch), point: "a".into() },
            name: String::new(),
        },
    );
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"seeds": places}}));
    assert!(s.model.result(round).unwrap().error.is_none(), "{:?}", s.model.result(round).unwrap());
    assert_eq!(s.doc.feature(round).unwrap().edge_names, edges);
    assert!((volume(&s, "Plate") - (100_000.0 - 128.0 + 4.0 - PI)).abs() < 1e-3);
    // The same named edge and both pockets survive saving and reopening.
    let reopened = Session::opened(solidcraft_io::read_design(&solidcraft_io::write_design(&s.doc).unwrap()).unwrap(), None);
    assert!(reopened.model.result(round).unwrap().error.is_none());
    assert!((volume(&reopened, "Plate") - (100_000.0 - 128.0 + 4.0 - PI)).abs() < 1e-3);
}

/// One cutter with a 7 x 5 footprint and a configurable depth, constrained to 2..9 mm.
/// The saved row is 3 mm deep and the other row is 7 mm, so explicit values must override
/// the selected row rather than being overwritten when that row is activated.
fn sized_amalgam_tool(path: &str) -> Session {
    let mut tool = Session::default();
    run(&mut tool, "parameters.add", json!({"name": "Depth", "expression": "3 mm"}));
    run(
        &mut tool,
        "solid.box",
        json!({"length": 7, "width": 5, "height": "Depth", "corner": [-3.5, -2.5, "-Depth"], "body_name": "Cutter", "name": "Cutter blank"}),
    );
    run(&mut tool, "solid.amalgam_tag", json!({"remove": "Cutter", "name": "Sized cutter"}));
    run(&mut tool, "config.configure", json!({"params": ["Depth"]}));
    run(&mut tool, "config.row", json!({"name": "Default", "rename": "Shallow"}));
    run(&mut tool, "config.row", json!({"name": "Deep", "values": {"Depth": "7 mm"}}));
    run(
        &mut tool,
        "config.rule",
        json!({"rule": {"id": "depth-range", "name": "Cutter depth range", "condition": {"type": "always"}, "effect": {"type": "parameter_range", "parameter": "Depth", "minimum": "2 mm", "maximum": "9 mm"}}}),
    );
    run(&mut tool, "config.activate", json!({"row": "Shallow"}));
    run(&mut tool, "file.save", json!({"path": path}));
    tool
}

fn saved_amalgam_parameters(s: &Session, id: u64) -> std::collections::BTreeMap<String, String> {
    match &s.doc.feature(id).unwrap().kind {
        FeatureKind::Amalgamate { tool, .. } => tool.source.parameters.clone(),
        _ => panic!("not an Amalgamate"),
    }
}

/// The two non-overlapping cutters remove 7*5*4=140 and 7*5*6=210 mm³ from a
/// 100,000 mm³ plate. Both override the selected 7 mm row, keep their distinct values,
/// and rebuild to the same 99,650 mm³ after saving and opening without the source file.
#[test]
fn amalgamates_keep_distinct_parameter_values_on_top_of_a_configuration_after_reopening() {
    let dir = crate::tests::Folder::new("amalgamate-two-sizes");
    let file = dir.path("tool.sc");
    let tool = sized_amalgam_tool(&file);
    let row = tool.doc.configs.rows.iter().find(|row| row.name == "Deep").unwrap().id;
    let mut s = target();
    let first = run(
        &mut s,
        "solid.amalgamate",
        json!({"path": file, "configuration": "Deep", "parameters": {"Depth": 4}, "seeds": [seed("a")], "remove_from": "Plate"}),
    )["feature"]
        .as_u64()
        .unwrap();
    let second = run(
        &mut s,
        "solid.amalgamate",
        json!({"path": file, "configuration": row, "parameters": {"Depth": "6 mm"}, "seeds": [seed("b")], "remove_from": "Plate"}),
    )["feature"]
        .as_u64()
        .unwrap();
    assert!((volume(&s, "Plate") - 99_650.0).abs() < 1e-6);
    assert_eq!(saved_amalgam_parameters(&s, first).get("Depth").map(String::as_str), Some("4"));
    assert_eq!(saved_amalgam_parameters(&s, second).get("Depth").map(String::as_str), Some("6 mm"));
    let bytes = solidcraft_io::write_design(&s.doc).unwrap();
    drop(dir);
    let opened = Session::opened(solidcraft_io::read_design(&bytes).unwrap(), None);
    assert!((volume(&opened, "Plate") - 99_650.0).abs() < 1e-6);
    assert_eq!(saved_amalgam_parameters(&opened, first), saved_amalgam_parameters(&s, first));
    assert_eq!(saved_amalgam_parameters(&opened, second), saved_amalgam_parameters(&s, second));
    assert!(opened.model.results.iter().all(|result| result.error.is_none()));
}

/// Unknown names and values outside the tool's own 2..9 mm rule are refused before
/// either a new placement or an edit changes the timeline or the embedded tool records.
#[test]
fn amalgamate_parameter_errors_name_the_value_and_leave_the_design_unchanged() {
    let dir = crate::tests::Folder::new("amalgamate-parameter-errors");
    let file = dir.path("tool.sc");
    sized_amalgam_tool(&file);
    let mut s = target();
    let id = run(&mut s, "solid.amalgamate", json!({"path": file, "parameters": {"Depth": "4 mm"}, "seeds": [seed("a")], "remove_from": "Plate"}))["feature"].as_u64().unwrap();
    for (values, parameter) in [(json!({"Unknown": "4 mm"}), "Unknown"), (json!({"Depth": "1 mm"}), "Depth"), (json!({"Depth": "11 mm"}), "Depth")] {
        for (command, params) in [
            ("solid.amalgamate", json!({"path": file, "parameters": values, "seeds": [seed("b")], "remove_from": "Plate"})),
            ("timeline.edit", json!({"feature": id, "set": {"parameters": values}})),
        ] {
            let before = s.doc.to_json();
            let error = s.execute(command, &params).unwrap_err().to_string();
            assert!(error.contains(parameter), "{command}: {error}");
            if parameter == "Depth" {
                assert!(error.contains("Cutter depth range"), "{error}");
            }
            assert_eq!(s.doc.to_json(), before, "{command}: {params}");
        }
    }
}

/// Editing values reads the source again. The 7 x 5 cutter removes 7*5*4=140 mm³, then
/// 7*5*5=175. Stored-map and dotted edits read it too, taking 140 and 70 mm³ at depths 4 and 2.
#[test]
fn editing_amalgamate_parameters_rereads_the_tool_and_refuses_a_missing_file() {
    let dir = crate::tests::Folder::new("amalgamate-edit-size");
    let file = dir.path("tool.sc");
    sized_amalgam_tool(&file);
    let mut s = target();
    let id = run(&mut s, "solid.amalgamate", json!({"path": file, "parameters": {"Depth": "4 mm"}, "seeds": [seed("a")], "remove_from": "Plate"}))["feature"].as_u64().unwrap();
    assert!((volume(&s, "Plate") - (100_000.0 - 140.0)).abs() < 1e-6);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"parameters": {"Depth": "5 mm"}}}));
    assert!((volume(&s, "Plate") - (100_000.0 - 175.0)).abs() < 1e-6);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"tool": {"source": {"parameters": {"Depth": "4 mm"}}}}}));
    assert!((volume(&s, "Plate") - (100_000.0 - 140.0)).abs() < 1e-6);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"tool.source.parameters.Depth": "2 mm"}}));
    assert!((volume(&s, "Plate") - (100_000.0 - 70.0)).abs() < 1e-6);
    drop(dir);
    let before = s.doc.to_json();
    let error = s.execute("timeline.edit", &json!({"feature": id, "set": {"parameters": {"Depth": "3 mm"}}})).unwrap_err().to_string();
    assert!(!error.is_empty() && error.contains("tool.sc"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert!((volume(&s, "Plate") - (100_000.0 - 70.0)).abs() < 1e-6);
}

/// The path only says where to look. A 7 x 5 cutter placed 4 mm deep removes 7*5*4=140 mm³ and
/// keeps doing so when its size is changed while the file holds the tool made 9 mm wide, or another
/// design with a tag and a parameter of the same names. With the tool as it was placed back in the
/// file, saved again, the size changes: 7*5*6=210 mm³.
#[test]
fn changing_a_placed_tools_size_never_reads_another_revision_or_another_design() {
    let dir = crate::tests::Folder::new("amalgamate-other-revision");
    let file = dir.path("tool.sc");
    let mut tool = sized_amalgam_tool(&file);
    let mut s = target();
    let id = run(&mut s, "solid.amalgamate", json!({"path": file, "parameters": {"Depth": "4 mm"}, "seeds": [seed("a")], "remove_from": "Plate"}))["feature"].as_u64().unwrap();
    let before = s.doc.to_json();
    let deeper = json!({"feature": id, "set": {"parameters": {"Depth": "6 mm"}}});
    let kept = |s: &mut Session| {
        let error = s.execute("timeline.edit", &deeper).unwrap_err().to_string();
        assert!(error.contains("tool.sc") && error.contains("has changed since this tool was placed, or is another design"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert!((volume(s, "Plate") - (100_000.0 - 140.0)).abs() < 1e-6);
    };
    run(&mut tool, "timeline.edit", json!({"feature": "Cutter blank", "set": {"length": "9 mm"}}));
    run(&mut tool, "file.save", json!({"path": file, "overwrite": true}));
    kept(&mut s);

    let mut other = Session::default();
    run(&mut other, "parameters.add", json!({"name": "Depth", "expression": "3 mm"}));
    run(&mut other, "solid.cylinder", json!({"base": [0, 0, "-Depth"], "radius": 8, "height": "Depth", "body_name": "Cutter"}));
    run(&mut other, "solid.amalgam_tag", json!({"remove": "Cutter", "name": "Sized cutter"}));
    run(&mut other, "file.save", json!({"path": file, "overwrite": true}));
    kept(&mut s);

    run(&mut tool, "edit.undo", json!({}));
    run(&mut tool, "file.save", json!({"path": file, "overwrite": true}));
    run(&mut s, "timeline.edit", deeper);
    assert!((volume(&s, "Plate") - (100_000.0 - 210.0)).abs() < 1e-6);
}

/// Taking a parameter out of the map gives the tool's own value back, also where the map is
/// named with dots: 7*5*4=140 mm³ at 4 mm, 7*5*5=175 at 5 mm, and 7*5*3=105 at the tool's own 3 mm.
#[test]
fn a_parameter_taken_out_of_an_amalgamate_goes_back_to_the_tools_own_value() {
    let dir = crate::tests::Folder::new("amalgamate-clear-size");
    let file = dir.path("tool.sc");
    sized_amalgam_tool(&file);
    let mut s = target();
    let id = run(&mut s, "solid.amalgamate", json!({"path": file, "parameters": {"Depth": "4 mm"}, "seeds": [seed("a")], "remove_from": "Plate"}))["feature"].as_u64().unwrap();
    for set in [json!({"parameters": {}}), json!({"tool.source": {"parameters": {}}}), json!({"tool": {"source.parameters": {}}})] {
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"tool.source": {"parameters": {"Depth": "5 mm"}}}}));
        assert!((volume(&s, "Plate") - (100_000.0 - 175.0)).abs() < 1e-6);
        run(&mut s, "timeline.edit", json!({"feature": id, "set": set}));
        assert!(saved_amalgam_parameters(&s, id).is_empty(), "{set}");
        assert!((volume(&s, "Plate") - (100_000.0 - 105.0)).abs() < 1e-6, "{set}");
    }
}

/// The tool's file is found from wherever the design is saved to next: 7*5*4=140 mm³ removed,
/// then 175 after an edit in the design saved into another folder.
#[test]
fn an_amalgamate_finds_its_tool_after_the_design_is_saved_elsewhere() {
    let (dir, elsewhere) = (crate::tests::Folder::new("amalgamate-save-as"), crate::tests::Folder::new("amalgamate-save-as-elsewhere"));
    let file = dir.path("tool.sc");
    sized_amalgam_tool(&file);
    let mut s = target();
    run(&mut s, "file.save", json!({"path": dir.path("part.sc")}));
    let id = run(&mut s, "solid.amalgamate", json!({"path": file, "parameters": {"Depth": "4 mm"}, "seeds": [seed("a")], "remove_from": "Plate"}))["feature"].as_u64().unwrap();
    run(&mut s, "file.save", json!({"path": elsewhere.path("part.sc")}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"parameters": {"Depth": "5 mm"}}}));
    assert!((volume(&s, "Plate") - (100_000.0 - 175.0)).abs() < 1e-6);
}

/// A seat whose x runs along its z gives no frame to place the tool in, so the tag refuses it.
#[test]
fn a_tag_refuses_a_seat_whose_axes_run_together() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket"}))["feature"].as_u64().unwrap();
    let z = Some(cad_values::Vec3::Z);
    let snap = solidcraft_doc::joints::Snap::Point { slot_faces: None, point: cad_values::Vec3::ZERO, z, x: z };
    let seat = AlignFrame::Origin { origin: Box::new(solidcraft_doc::joints::JointOrigin::new(0, snap)) };
    let before = s.doc.to_json();
    let error = s.execute("timeline.edit", &json!({"feature": id, "set": {"seat": seat}})).unwrap_err().to_string();
    assert!(error.contains("seat"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// `Part`, moved 100 mm along x, holds a 40 x 10 x 10 bar, x 100..140 where it is shown. A slot
/// 4 mm wide at x 118..122 cuts it in two (4*10*10 = 400 mm³), and a 4 x 4 x 5 lug (80 mm³) stands
/// on each side of the slot: each half becomes 18*10*10 + 80 = 1,880 mm³, in one piece.
#[test]
fn an_amalgamate_joins_both_halves_of_a_moved_body_it_cuts_in_two() {
    let dir = crate::tests::Folder::new("amalgamate-split-moved");
    let file = dir.path("tool.sc");
    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"length": 4, "width": 30, "height": 30, "corner": [-2, -15, -15], "body_name": "Slot"}));
    for (name, x) in [("Left", -6), ("Right", 2)] {
        run(&mut t, "solid.box", json!({"length": 4, "width": 4, "height": 5, "corner": [x, -2, 0], "operation": "new", "body_name": name}));
    }
    run(&mut t, "solid.amalgam_tag", json!({"remove": "Slot", "add": ["Left", "Right"], "name": "Lugs"}));
    run(&mut t, "file.save", json!({"path": file}));
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "body_name": "Bar"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    seeds(&mut s, &[("a", 120.0, 5.0)]);
    let id =
        run(&mut s, "solid.amalgamate", json!({"path": file, "seeds": [seed("a")], "remove_from": "*", "add_to": "*"}))["feature"].as_u64().unwrap();
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id).unwrap());
    assert_eq!(bodies(&s).len(), 2, "{:?}", bodies(&s));
    for body in &s.model.state().bodies {
        assert_eq!(body.body.shell_count(), 1, "{}", body.name);
        assert!((volume(&s, &body.name) - 1_880.0).abs() < 1e-6, "{}: {}", body.name, volume(&s, &body.name));
    }
}

/// A seed on the second placement of a part follows that placement: 13 mm further along x, the
/// 4 mm notch it cuts (64 mm³) goes with it, though the part's first placement stays.
#[test]
fn an_amalgamate_follows_the_second_placement_its_seed_is_on() {
    let dir = crate::tests::Folder::new("amalgamate-second-placement");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = target();
    let part = run(&mut s, "component.create", json!({"name": "Locator", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": part, "translate": [25, 25, 10]}))["occurrence"].as_u64().unwrap();
    let origin =
        run(&mut s, "joint.origin", json!({"name": "Spot", "occurrence": second, "point": [25, 25, 10], "z": [0, 0, 1], "x": [1, 0, 0]}))["id"]
            .as_u64()
            .unwrap();
    assert_eq!(s.doc.assembly.origins.iter().find(|o| o.id == origin).unwrap().origin.occurrence, second);
    run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Notch", "seeds": [origin], "remove_from": "Plate"}));
    let notch = |s: &Session| {
        let state = s.model.state();
        let plate = state.body("Plate").unwrap();
        let faces = solidcraft_doc::naming::face_names(plate);
        let cut = plate.body.faces(1e-4).unwrap().into_iter().filter(|face| faces[face.index].contains(":at:"));
        cut.map(|face| face.centroid.x).fold(f64::INFINITY, f64::min)
    };
    let before = notch(&s);
    s.doc_mut().occurrences.iter_mut().find(|o| o.id == second).unwrap().transform[3][0] += 13.0;
    s.refresh();
    assert!((notch(&s) - before - 13.0).abs() < 1e-6, "{} -> {}", before, notch(&s));
    assert!((volume(&s, "Plate") - 99_936.0).abs() < 1e-6);
}

/// An independent copy of a part keeps what was made on its placed tool: the 1 mm round on an
/// edge of the 4 mm notch, so both plates measure 100000 - 64 + (4 - pi) mm³. The copy's seat is
/// on the copy, and a place added to it with the original's key gets a name of its own.
#[test]
fn a_copied_part_keeps_the_round_on_its_placed_tool() {
    let dir = crate::tests::Folder::new("amalgamate-copied-part");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
    let original = s.doc.occurrences.last().unwrap().id;
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "Plate"}));
    seeds(&mut s, &[("a", 25.0, 25.0), ("b", 75.0, 75.0)]);
    let placed = run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Notch", "seeds": [seed("b")], "remove_from": "Plate"}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "solid.fillet", json!({"body": "Plate", "edges": [[85, 73, 8]], "radius": 1}));
    run(&mut s, "solid.amalgam_tag", json!({"add": "Plate", "seat": {"face": [5, 50, 10]}}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copied = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 200, 0]}));
    let (new, occurrence) = (copied["component"].as_u64().unwrap(), copied["occurrence"].as_u64().unwrap());
    assert_ne!(occurrence, original);
    let want = 100_000.0 - 64.0 + 4.0 - PI;
    let check = |s: &Session| {
        for f in &s.doc.features {
            assert!(s.model.result(f.id).is_none_or(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id));
        }
        for body in &s.model.state().bodies {
            assert!((volume(s, &body.name) - want).abs() < 1e-3, "{}: {}", body.name, volume(s, &body.name));
        }
        assert_eq!(bodies(s).len(), 2);
    };
    check(&s);
    check(&Session::opened(solidcraft_io::read_design(&solidcraft_io::write_design(&s.doc).unwrap()).unwrap(), None));
    let seat = s.doc.features.iter().filter(|f| f.component == new).find_map(|f| match &f.kind {
        FeatureKind::AmalgamTag { seat: Some(AlignFrame::Origin { origin }), .. } => Some(origin.occurrence),
        _ => None,
    });
    assert_eq!(seat, Some(occurrence));
    let of = |s: &Session, component: u64| {
        let f = s.doc.features.iter().find(|f| f.component == component && matches!(f.kind, FeatureKind::Amalgamate { .. })).unwrap();
        let FeatureKind::Amalgamate { seeds, .. } = &f.kind else { panic!("not an Amalgamate") };
        (f.id, seeds.clone())
    };
    let (theirs, ours) = (of(&s, part), of(&s, new));
    assert_eq!(theirs.0, placed);
    assert_ne!(theirs.1[0].key().unwrap(), ours.1[0].key().unwrap());
    assert_eq!(theirs.1[0].copy_name().unwrap(), ours.1[0].copy_name().unwrap());
    let mut both = [theirs.1[0].clone(), ours.1[0].clone()];
    solidcraft_doc::amalgam::keep_copy_names(&ours.1, &mut both);
    assert_eq!(both[1], ours.1[0]);
    assert_ne!(both[0].copy_name().unwrap(), both[1].copy_name().unwrap());
}

/// Removing a body's history keeps the sketch a suppressed Amalgamate finds its place in: turned
/// on again, it still cuts its 64 mm³ from the 20 x 20 x 10 block.
#[test]
fn removing_history_keeps_the_sketch_a_suppressed_amalgamate_is_placed_by() {
    let dir = crate::tests::Folder::new("amalgamate-shared-sketch");
    let file = dir.path("tool.sc");
    tool_design(&file);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Seeds"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [120, 20]}));
    run(&mut s, "sketch.point", json!({"point": [25, 25], "id": "a"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Seeds", "distance": 5, "operation": "new", "body_name": "Pad"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [30, 15, -10], "operation": "new", "body_name": "Block"}));
    let spot = run(&mut s, "joint.origin", json!({"sketch": "Seeds", "point": "a", "name": "Spot"}))["id"].as_u64().unwrap();
    let id =
        run(&mut s, "solid.amalgamate", json!({"path": file, "tag": "Notch", "seeds": [spot], "remove_from": "Block"}))["feature"].as_u64().unwrap();
    assert!((volume(&s, "Block") - 3_936.0).abs() < 1e-6);
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": true}));
    run(&mut s, "body.remove_history", json!({"body": "Pad"}));
    assert!(s.doc.features.iter().any(|f| f.name == "Seeds"));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id).unwrap());
    assert!((volume(&s, "Block") - 3_936.0).abs() < 1e-6);
}
