// Exact occurrence workflows through the same commands used by the Browser.
use std::sync::Arc;

use crate::Session;
use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap()
}
fn created(s: &mut Session, name: &str) -> (u64, u64) {
    let c = run(s, "component.create", json!({"name": name, "grounded": false}));
    (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap())
}
fn near(value: &Value, expected: f64) {
    assert!((value.as_f64().unwrap() - expected).abs() < 1e-6, "{value} != {expected}");
}

/// Nested and repeated placements each keep their own Origin: the same item under different
/// paths resolves at its own placement, folders and items follow the browser's eyes, and the
/// saved state round-trips, undoes and prunes with the placements (#7313).
#[test]
fn component_origins_keep_nested_copies_and_visibility_separate() {
    use crate::origins;
    use cad_values::Vec3;
    let mut s = Session::default();
    let (parent, first) = created(&mut s, "Assembly");
    run(&mut s, "occurrence.move", json!({"occurrence":first,"translate":[100,0,0]}));
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "occurrence.move", json!({"occurrence":child,"translate":[20,0,0]}));
    run(&mut s, "component.activate", json!({"component":0}));
    let second = run(&mut s, "occurrence.copy", json!({"component":parent,"translate":[50,0,0]}))["occurrence"].as_u64().unwrap();
    let (one, two) = (vec![first, child], vec![second, child]);
    assert!(s.origin_plane(&origins::key(&one, "XY")).unwrap().origin.dist(Vec3::new(120., 0., 0.)) < 1e-8);
    assert!(s.origin_plane(&origins::key(&two, "XY")).unwrap().origin.dist(Vec3::new(170., 0., 0.)) < 1e-8);
    assert!(s.shown_component_origins().is_empty());
    run(&mut s, "browser.visibility", json!({"tree_folders":[origins::folder(&two)],"visible":true}));
    assert!(s.folder_hidden(&origins::folder(&one)));
    assert!(!s.folder_hidden(&origins::folder(&two)));
    assert_eq!(s.visibility.origin_hidden, None);
    assert_eq!(s.shown_component_origins().len(), 7);
    run(&mut s, "browser.visibility", json!({"items":[origins::key(&two,"X")],"visible":false}));
    assert_eq!(s.shown_component_origins().len(), 6);
    assert!(s.construction_visible("X"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.shown_component_origins().len(), 7);
    run(&mut s, "edit.redo", json!({}));
    let mut saved = (*s.doc).clone();
    saved.visibility = s.visibility.clone();
    let reopened = Session::new(serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap());
    assert_eq!(reopened.visibility, s.visibility);
    assert_eq!(reopened.shown_component_origins().len(), 6);
    run(&mut s, "browser.visibility", json!({"paths":[[second]],"visible":false}));
    assert!(s.shown_component_origins().is_empty(), "a hidden parent hides its origin too");
    let before = s.visibility.clone();
    assert!(s.execute("browser.visibility", &json!({"tree_folders":[origins::folder(&one),"o:999999/origin"],"visible":true})).is_err());
    assert_eq!(s.visibility, before, "invalid batches must be atomic");
    for invalid in ["o:/origin", "o:0/origin", "o:01/origin", "c0/origin"] {
        assert!(s.execute("browser.visibility", &json!({"tree_folders":[invalid],"visible":true})).is_err(), "{invalid}");
    }
    let folded = run(&mut s, "browser.expand_all", json!({"path":one}));
    assert!(folded["closed_by_default"].as_array().unwrap().contains(&json!(origins::folder(&one))));
    run(&mut s, "occurrence.move", json!({"occurrence":child,"translate":[10,0,0],"capture":false}));
    assert!(s.origin_plane(&origins::key(&one, "XY")).unwrap().origin.dist(Vec3::new(130., 0., 0.)) < 1e-8);
}

/// A component origin pick lands on the geometry as it is placed: a sketch on the datum
/// follows the component, and axis and plane references resolve at the placement in the
/// reading component's frame, whoever authors them (#7313).
#[test]
fn component_origin_picks_use_world_geometry_and_follow_the_placement() {
    use crate::origins;
    use cad_values::Vec3;
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    let (component, occurrence) = created(&mut s, "Part");
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[20,30,40],"axis":[1,0,0],"angle":"90 deg"}));
    let plane = origins::key(&[occurrence], "XY");
    let expected = Vec3::new(20., 30., 40.);
    assert!(s.origin_plane(&plane).unwrap().origin.dist(expected) < 1e-8);
    assert!(s.origin_plane(&plane).unwrap().normal().dist(-Vec3::Y) < 1e-8);
    s.selection = vec![crate::Sel::Plane { name: plane.clone(), feature: None }];
    run(&mut s, "view.normal_to", json!({}));
    let camera = s.camera.unwrap();
    assert!(camera.target.dist(expected) < 1e-8);
    assert!(camera.back().dot(Vec3::Y).abs() > 1. - 1e-8);
    for author in [0, component] {
        run(&mut s, "component.activate", json!({"component":author}));
        let sketch = run(&mut s, "sketch.create", json!({"plane":plane}))["sketch"].as_u64().unwrap();
        let state = s.world_state().unwrap();
        let actual = state.sketch(sketch).unwrap().plane;
        assert!(actual.origin.dist(expected) < 1e-8, "author {author}: {actual:?}");
        assert!(actual.normal().dist(-Vec3::Y) < 1e-8);
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "construct.point.vertex", json!({"point":{"construct_point":origins::key(&[occurrence],"O")},"name":"Origin copy"}));
    let point = crate::view::construction_points(&s).into_iter().find(|(_, n, _)| n == "Origin copy").unwrap().2;
    assert!(point.dist(expected) < 1e-8);
    run(&mut s, "construct.plane.at_angle", json!({"base":plane,"axis":origins::key(&[occurrence],"X"),"angle":"90 deg","name":"Turned"}));
    let turned = crate::view::construction_planes(&s).into_iter().find(|(_, n, _)| n == "Turned").unwrap().2;
    assert!(turned.origin.dist(expected) < 1e-8);
    assert!(turned.normal().dot(Vec3::Z).abs() > 1. - 1e-8);
    run(&mut s, "component.activate", json!({"component":component}));
    run(&mut s, "construct.plane.perpendicular", json!({"plane":plane,"line":{"axis":origins::key(&[occurrence],"X")},"name":"Perpendicular"}));
    let perpendicular = crate::view::construction_planes(&s).into_iter().find(|(_, n, _)| n.ends_with("Perpendicular")).unwrap().2;
    assert!(perpendicular.origin.dist(expected) < 1e-8);
    assert!(perpendicular.normal().dot(Vec3::Z).abs() > 1. - 1e-8);
}

/// The cascade rule (the #9791 rule for construction geometry, applied to datums): a hidden
/// placement hides its Origin folder and its items regardless of their own eyes; showing it
/// again restores the saved per-item state.
#[test]
fn hidden_placement_hides_its_origin_and_restores_it() {
    use crate::origins;
    let mut s = Session::default();
    let (_, occurrence) = created(&mut s, "Part");
    // The origin shown, one item hidden by itself: the saved per-item state to keep.
    run(&mut s, "browser.visibility", json!({"tree_folders":[origins::folder(&[occurrence])],"visible":true}));
    run(&mut s, "browser.visibility", json!({"items":[origins::key(&[occurrence],"X")],"visible":false}));
    assert_eq!(s.shown_component_origins().len(), 6);
    assert!(s.construction_visible(&origins::key(&[occurrence], "Y")));
    assert!(!s.construction_visible(&origins::key(&[occurrence], "X")));
    // Hiding the placement hides its origin too, whatever the items' own eyes say.
    run(&mut s, "browser.visibility", json!({"paths":[[occurrence]],"visible":false}));
    assert!(s.shown_component_origins().is_empty(), "a hidden placement hides its origin");
    assert!(!s.construction_visible(&origins::key(&[occurrence], "Y")));
    assert!(!s.construction_visible(&origins::key(&[occurrence], "X")));
    // Showing it again restores the saved eyes: X stays hidden, the other six are back.
    run(&mut s, "browser.visibility", json!({"paths":[[occurrence]],"visible":true}));
    assert_eq!(s.shown_component_origins().len(), 6);
    assert!(s.construction_visible(&origins::key(&[occurrence], "Y")));
    assert!(!s.construction_visible(&origins::key(&[occurrence], "X")));
    assert_eq!(s.visibility.shown_component_origins, vec![vec![occurrence]], "the placement stays shown by name");
}

/// #33539: showing a placement shows the bodies hidden one by one under it too. Hiding a body
/// stores its world name in `hidden_bodies`, and showing the component used to clear only the
/// hidden occurrences, so a body hidden by its own eye under a shown component stayed hidden —
/// saved and reopened that way, with no show short of unisolate to bring it back.
#[test]
fn showing_a_placement_shows_the_bodies_hidden_under_it() {
    let mut s = Session::default();
    let (component, _first) = created(&mut s, "Part");
    run(&mut s, "component.activate", json!({"component": component}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [50, 0, 0]}))["occurrence"].as_u64().unwrap();

    // The body under the first placement keeps its name; the copy's gets the occurrence's, the
    // copy being `Part:2`.
    let placed = "Box (Part:2)";
    assert!(s.body_visible("Box") && s.body_visible(placed) && s.body_visible("Root"), "all three start shown");

    // The issue's saved state: the body under the copy hidden by its own eye, the placement
    // shown, and a root body hidden by its own eye beside it.
    run(&mut s, "browser.visibility", json!({"items": [placed], "visible": false}));
    run(&mut s, "browser.visibility", json!({"items": ["Root"], "visible": false}));
    assert_eq!(s.visibility.hidden_bodies, vec![placed.to_string(), "Root".to_string()]);
    assert!(s.visibility.hidden_occurrences.is_empty());

    // Saving and reopening keeps the hide, as the issue reports.
    let mut saved = (*s.doc).clone();
    saved.visibility = s.visibility.clone();
    let mut s = Session::new(serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap());
    assert!(!s.body_visible(placed), "the hide survives the reopen");

    // Showing the component shows the body hidden under it too (#33539) — and only that one.
    run(&mut s, "browser.visibility", json!({"paths": [[second]], "visible": true}));
    assert!(s.body_visible(placed), "the body under the shown placement is shown again");
    assert_eq!(s.visibility.hidden_bodies, vec!["Root".to_string()], "the other hide stays");
    assert!(s.body_visible("Box"), "the first placement's body is untouched");
}

/// #42537: hiding a component and showing it again leaves the bodies hidden one by one under it
/// hidden, with other work active, under a parent, and beside another placement of the same part.
#[test]
fn hiding_and_showing_a_component_leaves_its_bodies_as_they_were() {
    for outer_parent in [false, true] {
        let mut s = Session::default();
        let (_, assembly) = created(&mut s, "Assembly");
        let (_, part) = created(&mut s, "Part");
        for n in 1..=5 {
            run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"corner":[n * 3,0,0],"body_name":format!("Body{n}")}));
        }
        let (_, child) = created(&mut s, "Child");
        run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Child body"}));
        run(&mut s, "component.activate", json!({"component":0}));
        let copy = run(&mut s, "occurrence.copy", json!({"occurrence":assembly,"translate":[50,0,0]}))["occurrence"].as_u64().unwrap();
        let (other, _) = created(&mut s, "Other");
        run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Other body"}));
        let copy_bodies = s.occurrence_bodies(&[copy, part], false).unwrap();
        assert_eq!(copy_bodies.len(), 5);
        let copy_hidden = copy_bodies[0].clone();
        run(&mut s, "browser.visibility", json!({"items":["Body1","Body2",copy_hidden],"visible":false}));
        run(&mut s, "browser.visibility", json!({"paths":[[assembly,part,child]],"visible":false}));
        let before = s.visibility.clone();
        let path = if outer_parent { vec![assembly] } else { vec![assembly, part] };
        let bodies = s.occurrence_bodies(&path, true).unwrap();
        let drawn = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), s.body_visible(&b.name))).collect::<Vec<_>>();
        let original_drawn = drawn(&s);

        // By hand: five bodies, two hidden. Hide changes one parent flag, so all five
        // disappear and the two body flags stay set. The other copy keeps one of five hidden.
        assert_eq!(s.active_component, other);
        run(&mut s, "browser.visibility", json!({"paths":[path],"visible":false}));
        assert_eq!(s.visibility.hidden_bodies, before.hidden_bodies);
        assert!(s.occurrence_hidden(&[assembly, part, child]));
        assert!(bodies.iter().all(|name| !s.body_visible(name)));
        for name in &copy_bodies {
            assert_eq!(s.body_visible(name), *name != copy_hidden, "the other copy: {name}");
        }
        assert!(s.body_visible("Other body"));
        let hidden = s.visibility.clone();
        let hidden_drawn = drawn(&s);

        // The existing file representation preserves both lists and effective drawing state.
        let mut saved = (*s.doc).clone();
        saved.visibility = hidden.clone();
        let reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_json_checked().unwrap()).unwrap());
        assert_eq!(reopened.visibility, hidden);
        assert_eq!(drawn(&reopened), hidden_drawn);

        run(&mut s, "component.activate", json!({"component":0}));
        let out = run(&mut s, "browser.visibility", json!({"paths":[path],"visible":true}));
        // One setting changes, the hide of the component itself: everything is as before it.
        assert_eq!(out["changed"], 1);
        assert_eq!(s.visibility, before);
        assert_eq!(drawn(&s), original_drawn);
        assert!(!s.body_visible("Body1") && !s.body_visible("Body2") && s.body_visible("Body3"));
        assert!(!s.body_visible("Child body"));
        let shown_drawn = drawn(&s);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility, hidden);
        assert_eq!(drawn(&s), hidden_drawn);
        assert_eq!(s.active_component, 0, "undoing visibility does not change the active work");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(drawn(&s), shown_drawn);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility, before);
        assert_eq!(drawn(&s), original_drawn);

        // Shown while it isn't hidden itself, it shows the bodies hidden under it (#33539).
        run(&mut s, "browser.visibility", json!({"paths":[path],"visible":true}));
        assert_eq!(s.visibility.hidden_bodies, std::slice::from_ref(&copy_hidden));
        // With every body under it hidden one by one, hiding and showing it brings them back:
        // otherwise Show would change nothing on the screen.
        run(&mut s, "browser.visibility", json!({"items":bodies,"visible":false}));
        run(&mut s, "browser.visibility", json!({"paths":[path],"visible":false}));
        run(&mut s, "browser.visibility", json!({"paths":[path],"visible":true}));
        assert_eq!(s.visibility.hidden_bodies, std::slice::from_ref(&copy_hidden));

        // Show All is explicitly recursive, including the independently hidden child and copy.
        run(&mut s, "browser.show_all", json!({}));
        assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.hidden_occurrences.is_empty());
        assert!(s.world_state().unwrap().bodies.iter().all(|b| s.body_visible(&b.name)));
    }
}

/// The same as above, but the hidden body is under a linked subassembly's first placement
/// (`structure: true`, its components kept) rather than a local copy: #33539's own case, whose
/// `hidden_bodies` entry is the linked design's bare body name, not a placement-suffixed one
/// (review on #33584).
#[test]
fn showing_a_linked_placement_shows_the_bodies_hidden_under_it() {
    let dir = std::env::temp_dir().join(format!("solidcraft-33539-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.solidcraft");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Box"}));
    run(&mut part, "file.save", json!({"path": path.to_str().unwrap()}));

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Root"}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": path.to_str().unwrap(), "structure": true}));
    let occurrence = inserted["occurrence"].as_u64().expect("the first placement's occurrence id");
    let bodies: Vec<String> = serde_json::from_value(inserted["bodies"].clone()).unwrap();
    let placed = bodies.first().expect("the linked design's body").clone();
    assert_eq!(placed, "Box", "the first placement keeps the linked design's own body name");
    assert!(s.body_visible(&placed) && s.body_visible("Root"), "both start shown");

    // The issue's saved state: the linked body hidden by its own eye, the placement shown, and
    // a root body hidden beside it.
    run(&mut s, "browser.visibility", json!({"items": [placed.clone()], "visible": false}));
    run(&mut s, "browser.visibility", json!({"items": ["Root"], "visible": false}));
    assert_eq!(s.visibility.hidden_bodies, vec![placed.clone(), "Root".to_string()]);
    assert!(s.visibility.hidden_occurrences.is_empty());

    // Saving and reopening keeps the hide, as the issue reports.
    let mut saved = (*s.doc).clone();
    saved.visibility = s.visibility.clone();
    let mut s = Session::new(serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap());
    assert!(!s.body_visible(&placed), "the hide survives the reopen");

    // Showing the linked placement shows the body hidden under it too (#33539) — and only that one.
    run(&mut s, "browser.visibility", json!({"paths": [[occurrence]], "visible": true}));
    assert!(s.body_visible(&placed), "the linked placement's body is shown again");
    assert_eq!(s.visibility.hidden_bodies, vec!["Root".to_string()], "the other hide stays");
}

/// A placement that is gone cannot be cleared by hand (browser.visibility refuses a path that
/// no longer resolves), so its shown Origin prunes like hidden_occurrences, and undo brings
/// the placement and its shown folder back (#7313).
#[test]
fn deleting_a_placement_prunes_its_shown_origin_and_undo_restores_it() {
    use crate::origins;
    let mut s = Session::default();
    let (component, occurrence) = created(&mut s, "Part");
    run(&mut s, "browser.visibility", json!({"tree_folders":[origins::folder(&[occurrence])],"visible":true}));
    assert_eq!(s.shown_component_origins().len(), 7);
    // A deleted placement's folder cannot be cleared by hand any more: browser.visibility refuses
    // a path that no longer resolves, whichever eye it sets. The stale folder prunes the way
    // hidden_occurrences does.
    run(&mut s, "component.delete", json!({"component": component}));
    assert!(s.shown_component_origins().is_empty(), "the deleted placement's shown origin is pruned");
    // Undo brings the placement back with its saved eyes.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.shown_component_origins().len(), 7, "undo restores the shown origin with the placement");
}

/// A bare component origin datum key in a construct reference names its item: O the point, X an
/// axis, XY a plane (through the plane resolver). Before, only the `{axis}`/`{construct_point}`
/// forms read the datums, and the bare shorthand refused `o:2/4/origin/O` as "no plane" (#7313).
#[test]
fn bare_datum_keys_name_their_item_in_construct_refs() {
    use crate::origins;
    use solidcraft_doc::construct::{AxisDef, DatumItem, GeoRef};
    use solidcraft_doc::{FeatureKind, PlaneRef};
    let mut s = Session::default();
    let (parent, first) = created(&mut s, "Parent");
    run(&mut s, "component.create", json!({"name": "Child", "parent": "Parent"}));
    let child = s.doc.occurrences.iter().find(|o| o.parent == parent).unwrap().id;
    let path = vec![first, child];
    run(&mut s, "component.activate", json!({"component": parent}));
    run(&mut s, "construct.axis.two_points", json!({"a": origins::key(&path, "O"), "b": {"point": [12, 0, 0]}, "name": "From O"}));
    run(&mut s, "construct.axis.edge", json!({"edge": origins::key(&path, "X"), "name": "On X"}));
    run(&mut s, "sketch.create", json!({"plane": origins::key(&path, "XY"), "name": "On the datum"}));
    // A closure cannot name the output lifetime here (two reference params), so a nested fn
    // ties the returned kind to the session it is read from.
    fn saved<'a>(s: &'a Session, name: &str) -> &'a FeatureKind {
        s.doc.features.iter().find(|f| f.name == name).map(|f| &f.kind).unwrap()
    }
    match saved(&s, "From O") {
        FeatureKind::ConstructionAxis { def, .. } => match def {
            AxisDef::TwoPoints { a, .. } => match a {
                GeoRef::Datum { datum } => {
                    assert_eq!(datum.path, path, "the datum names the nested placement");
                    assert_eq!(datum.item, DatumItem::O);
                }
                other => panic!("expected the O datum, got {other:?}"),
            },
            other => panic!("expected two points, got {other:?}"),
        },
        other => panic!("expected a construction axis, got {other:?}"),
    }
    match saved(&s, "On X") {
        FeatureKind::ConstructionAxis { def, .. } => match def {
            AxisDef::Edge { edge } => match edge {
                GeoRef::Datum { datum } => assert_eq!(datum.item, DatumItem::X),
                other => panic!("expected the X datum, got {other:?}"),
            },
            other => panic!("expected an edge line, got {other:?}"),
        },
        other => panic!("expected a construction axis, got {other:?}"),
    }
    match saved(&s, "On the datum") {
        FeatureKind::Sketch { plane, .. } => match plane {
            PlaneRef::Datum { datum } => {
                assert_eq!(datum.path, path);
                assert_eq!(datum.item, DatumItem::XY);
            }
            other => panic!("expected the XY datum, got {other:?}"),
        },
        other => panic!("expected a sketch, got {other:?}"),
    }
}

/// A new component holds no bodies of its own: creating one changes nothing in the design and
/// rejects body-taking parameters, so its Origin starts empty like the design's own (#7313).
#[test]
fn ambiguous_component_names_are_refused_without_changing_the_session() {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name":"A","activate":false}))["component"].as_u64().unwrap();
    let second = run(&mut s, "component.create", json!({"name":"A","activate":false}))["component"].as_u64().unwrap();
    // A placement with that name must not hide an ambiguous component lookup.
    s.doc_mut().occurrences.first_mut().unwrap().name = "A".into();
    run(&mut s, "component.create", json!({"name":"Temporary","activate":false}));
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.redo.is_empty(), "exercise refusal with an existing redo step");
    let commands = [
        ("component.delete", json!({"component":"A"})),
        ("component.delete", json!({"components":[second, "A"]})),
        ("component.rename", json!({"component":"A","name":"Changed"})),
        ("component.activate", json!({"component":"A"})),
        ("component.create", json!({"name":"Child","parent":"A"})),
        ("component.metadata.set", json!({"component":"A","description":"Changed"})),
        ("component.break_link", json!({"component":"A"})),
        ("selection.delete", json!({"components":["A"]})),
        ("assembly.bom", json!({"component":"A"})),
        ("config.column", json!({"component_appearance":"A"})),
        ("appearance.chain", json!({"target":{"component":"A"}})),
        ("appearance.assign", json!({"components":["A"],"appearance":"ABS - Red"})),
        ("appearance.replace", json!({"from":"ABS - Red","to":"ABS - Blue","scope":{"components":["A"]}})),
        ("parts.resize", json!({"component":"A","size":"M6"})),
        ("solid.pattern.rectangular", json!({"components":["A"],"dir1":[1,0,0],"count1":2,"spacing1":10})),
    ];
    for (command, params) in commands {
        let doc = s.doc.clone();
        let undo = s.undo.len();
        let redo = s.redo.len();
        let error = s.execute(command, &params).unwrap_err();
        assert!(matches!(&error, crate::EngineError::BadParams { .. }), "{command}: {error}");
        let message = error.to_string();
        for expected in ["ambiguous component `A`", &first.to_string(), &second.to_string(), "numeric component ID"] {
            assert!(message.contains(expected), "{command}: {message}");
        }
        assert_eq!(s.doc, doc, "{command} changed the document");
        assert_eq!(s.undo.len(), undo, "{command} changed undo");
        assert_eq!(s.redo.len(), redo, "{command} changed redo");
        assert_eq!(s.active_component, 0, "{command} changed the active component");
        assert!(s.active_occurrence_path.is_none(), "{command} changed the active placement");
    }
    run(&mut s, "component.delete", json!({"component":second}));
    assert!(s.doc.components.iter().any(|component| component.id == first));
    assert!(!s.doc.components.iter().any(|component| component.id == second));
    run(&mut s, "component.rename", json!({"component":"A","name":"Unique"}));
    assert_eq!(s.doc.find_component("Unique"), Some(first));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.find_component("A"), Some(first));
}

#[test]
fn component_ids_take_priority_over_numeric_names_and_survive_reopen() {
    let mut s = Session::default();
    let named = run(&mut s, "component.create", json!({"name":"3","activate":false}))["component"].as_u64().unwrap();
    let target = run(&mut s, "component.create", json!({"name":"Target","activate":false}))["component"].as_u64().unwrap();
    assert_eq!(target, 3);
    let zero_name = run(&mut s, "component.create", json!({"name":"03","activate":false}))["component"].as_u64().unwrap();
    for key in [json!(target), json!(target.to_string())] {
        run(&mut s, "component.activate", json!({"component":key}));
        assert_eq!(s.active_component, target);
    }
    run(&mut s, "component.activate", json!({"component":"03"}));
    assert_eq!(s.active_component, zero_name);
    let mut reopened = Session::opened(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), None);
    run(&mut reopened, "component.rename", json!({"component":target.to_string(),"name":"Renamed"}));
    assert_eq!(reopened.doc.components.iter().find(|component| component.id == named).unwrap().name, "3");
    assert_eq!(reopened.doc.find_component("Renamed"), Some(target));
}

#[test]
fn component_create_rejects_bodies_without_changing_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Body1"}));
    let doc = s.doc.clone();
    let active_path = s.active_occurrence_path.clone();
    let error = s.execute("component.create", &json!({"name":"Part","bodies":["Body1"]})).unwrap_err();
    assert!(matches!(&error, crate::EngineError::BadParams { cmd, .. } if cmd == "component.create"));
    let msg = error.to_string();
    for expected in ["bodies", "name, parent, parent_path, activate", "component.move_bodies", "component.from_bodies"] {
        assert!(msg.contains(expected), "{msg}");
    }
    assert_eq!(s.doc, doc);
    assert_eq!(s.active_component, 0);
    assert_eq!(s.active_occurrence_path, active_path);
    assert_eq!(s.doc.model_body_component(s.model.state().body("Body1").unwrap()), 0);
}

#[test]
fn component_create_rejects_unknown_keys_and_accepts_documented_keys() {
    let mut s = Session::default();
    let (parent, occurrence) = created(&mut s, "Parent");
    let params = json!({"name":"Child","parent":parent,"parent_path":[occurrence],"activate":false});
    let mut invalid = params.clone();
    invalid["activte"] = json!(true);
    let doc = s.doc.clone();
    let error = s.execute("component.create", &invalid).unwrap_err().to_string();
    assert!(error.contains("activte"), "{error}");
    assert!(error.contains("name, parent, parent_path, activate"), "{error}");
    assert_eq!(s.doc, doc);
    assert_eq!(s.active_component, parent);
    assert_eq!(s.active_occurrence_path, Some(vec![occurrence]));
    let child = run(&mut s, "component.create", params);
    assert_eq!(child["name"], "Child");
    assert_eq!(child["parent"], parent);
    assert_eq!(s.active_component, parent);
    assert_eq!(s.active_occurrence_path, Some(vec![occurrence]));
}

/// The viewport asks whether every body is shown several times a frame. While no body is
/// hidden (hidden joints hide none), the answers build no index of the hidden items; hiding a
/// copy still hides it.
#[test]
fn asking_whether_bodies_are_shown_builds_nothing_while_no_body_is_hidden() {
    use crate::occurrences::visibility_work;
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Knob");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Knob"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    let name = |s: &Session, path: &[u64]| s.occurrence_placement(path).unwrap().bodies[0].world.clone();
    s.visibility.hidden_joints = (1_000..1_100).collect();
    visibility_work::built_take();
    for _ in 0..3 {
        assert!(s.body_visible(&name(&s, &[first])) && s.body_visible(&name(&s, &[second])));
    }
    assert_eq!(visibility_work::built_take(), 0, "no index is built to answer that nothing is hidden");
    let hidden = name(&s, &[second]);
    run(&mut s, "browser.visibility", json!({"items": [hidden], "visible": false}));
    assert!(s.body_visible(&name(&s, &[first])));
    assert!(!s.body_visible(&name(&s, &[second])), "a hidden copy is still hidden");
}

/// A component pattern puts its copies back where it places them, so a move of one is refused
/// rather than reported as made; its seed still moves, and the copies with it.
#[test]
fn a_pattern_copy_is_not_moved_on_its_own() {
    let mut s = Session::default();
    let (_, seed) = created(&mut s, "Pin");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}));
    let copy = s.doc.occurrences.iter().find(|o| o.id != seed).unwrap().id;
    let at = |s: &Session, id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform[3]).unwrap();
    for capture in [true, false] {
        let params = json!({"occurrence": copy, "translate": [0, 5, 0], "capture": capture});
        let why = s.execute("occurrence.move", &params).unwrap_err().to_string();
        assert!(why.contains("is a copy a pattern places: move Pin:1 instead"), "{why}");
        assert_eq!(at(&s, copy)[1], 0.0);
    }
    for (cmd, params) in [
        ("occurrence.drag", json!({"occurrence": copy, "at": [30, 0, 0], "point": [30, 5, 0]})),
        ("occurrence.align", json!({"occurrences": [copy], "from": [30, 0, 0], "to": [30, 5, 0]})),
    ] {
        let why = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(why.contains("is a copy a pattern places: move Pin:1 instead"), "{cmd}: {why}");
        assert_eq!(at(&s, copy)[1], 0.0);
    }
    // Chosen together with its seed, a copy goes where the seed takes it.
    run(&mut s, "occurrence.align", json!({"occurrences": [seed, copy], "from": [0, 0, 0], "to": [0, 0, 7]}));
    assert_eq!((at(&s, seed)[2], at(&s, copy)[2]), (7.0, 7.0));
    run(&mut s, "occurrence.move", json!({"occurrence": seed, "translate": [0, 5, 0]}));
    assert_eq!((at(&s, copy)[0], at(&s, copy)[1]), (30.0, 5.0));
    // A joint holds a copy only while it is not suppressed.
    run(&mut s, "joint.as_built", json!({"type": "rigid", "name": "Hold", "a": copy, "b": seed}));
    run(&mut s, "joint.edit", json!({"joint": "Hold", "suppressed": true}));
    let params = json!({"occurrence": copy, "translate": [0, 5, 0]});
    let why = s.execute("occurrence.move", &params).unwrap_err().to_string();
    assert!(why.contains("is a copy a pattern places"), "{why}");
    run(&mut s, "joint.delete", json!({"joint": "Hold"}));
    // A placement the pattern didn't make still moves.
    run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [0, 50, 0]}));
    let own = s.doc.occurrences.iter().map(|o| o.id).max().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": own, "translate": [0, 5, 0]}));
}

/// In a two-way pattern a copy is placed from another copy: the refusal names the occurrence that
/// can be moved, and a copy goes along with it though the copies between are not chosen.
#[test]
fn a_copy_of_a_pattern_copy_answers_to_the_original() {
    let mut s = Session::default();
    let (_, seed) = created(&mut s, "Pin");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let two_ways = json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30, "dir2": [0, 1, 0], "count2": 2, "spacing2": 30});
    run(&mut s, "solid.pattern.rectangular", two_ways);
    let at = |s: &Session, id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform[3]).unwrap();
    let far = s.doc.occurrences.iter().map(|o| o.id).find(|&id| (at(&s, id)[0], at(&s, id)[1]) == (30.0, 30.0)).unwrap();
    let why = s.execute("occurrence.move", &json!({"occurrence": far, "translate": [0, 0, 5]})).unwrap_err().to_string();
    assert!(why.contains("move Pin:1 instead"), "{why}");
    let paths = vec![vec![seed], vec![far]];
    assert_eq!(s.without_carried_copies(paths), vec![vec![seed]]);
    assert_eq!(s.without_carried_copies(vec![vec![far]]), vec![vec![far]]);
    run(&mut s, "occurrence.align", json!({"occurrences": [seed, far], "from": [0, 0, 0], "to": [0, 0, 7]}));
    assert_eq!((at(&s, seed)[2], at(&s, far)[2]), (7.0, 7.0));
}

/// A copy welded to its seed is dragged with it, so dragging the copy moves it: not refused.
#[test]
fn a_pattern_copy_welded_to_its_seed_drags_with_it() {
    let mut s = Session::default();
    let (_, seed) = created(&mut s, "Pin");
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 4, "corner": [0, 0, 0], "body_name": "Lap"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [3, 0, 4], "count1": 2, "spacing1": 5}));
    let copy = s.doc.occurrences.iter().find(|o| o.id != seed).unwrap().id;
    let world = s.world_state().unwrap();
    let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let index =
            (0..body.face_count()).find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let other = world.bodies.iter().find(|b| b.name != "Lap").unwrap().name.clone();
    let line = [face("Lap", [0.0, 0.0, 1.0], [20.0, 10.0, 4.0]), face(&other, [-1.0, 0.0, 0.0], [3.0, 10.0, 6.0])];
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 2}, "picks": {"line": line}}));
    run(&mut s, "occurrence.drag", json!({"occurrence": copy, "at": [0, 0, 0], "point": [0, 5, 0]}));
    let at = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform[3][1]).unwrap();
    assert_eq!((at(seed), at(copy)), (5.0, 5.0));
}

/// A grounded base, a bar joined to it at the origin by a joint of type `joint` about or along z, and a rib
/// fillet-welded onto the bar's top. `bar_in`, `rib_in`: the component each is made in, itself in the
/// design at no turn and no shift.
fn a_part_welded_to_a_jointed_one(joint: &str, bar_in: Option<&str>, rib_in: Option<&str>) -> Session {
    let mut s = Session::default();
    let parts =
        [("Base", [-150, -150, -5], [300, 300, 5], None), ("Bar", [-5, -5, 0], [70, 10, 8], bar_in), ("Rib", [20, -1, 8], [230, 2, 20], rib_in)];
    for (name, corner, [length, width, height], holder) in parts {
        if let Some(holder) = holder {
            created(&mut s, holder);
        }
        created(&mut s, name);
        run(&mut s, "solid.box", json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": name}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    let at = json!({"occurrence": "Base:1", "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": joint, "a": "Base:1", "b": "Bar:1", "at": at, "name": "Joint"}));
    let world = s.world_state().unwrap();
    let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
        let body = &world.body(name).unwrap().body;
        let index =
            (0..body.face_count()).find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let line = [face("Bar", [0.0, 0.0, 1.0], [35.0, -3.0, 8.0]), face("Rib", [0.0, -1.0, 0.0], [35.0, -1.0, 18.0])];
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 1}, "picks": {"line": line}}));
    s
}

fn occurrence_id(s: &Session, name: &str) -> u64 {
    s.doc.occurrences.iter().find(|o| o.name == name).unwrap_or_else(|| panic!("no {name}")).id
}

/// Every occurrence's placement in its parent, by name.
fn placements(s: &Session) -> Vec<(String, solidcraft_doc::Mat)> {
    s.doc.occurrences.iter().map(|o| (o.name.clone(), o.transform)).collect()
}

/// Where the origin of occurrence `name` is in the world.
fn origin_of(s: &Session, name: &str) -> [f64; 3] {
    let m = solidcraft_doc::joints::occurrence_world(&s.doc, occurrence_id(s, name));
    [m[3][0], m[3][1], m[3][2]]
}

fn assert_at(s: &Session, name: &str, want: [f64; 3], why: &str) {
    let got = origin_of(s, name);
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{why}: {name} at {got:?}, not {want:?}");
}

/// A move or a turn the joint of a part refuses leaves every part where it was, to the bit, the part welded to
/// it too, given once or twice (#45332). The welded part used to end the move's amount away the other way.
#[test]
fn a_refused_move_leaves_a_part_welded_to_the_moved_one_where_it_was() {
    let moves = [
        json!({"translate": [0, 0, 30]}),
        json!({"translate": [0, 0, 30], "space": "world"}),
        json!({"axis": [1, 0, 0], "angle": "20 deg"}),
        json!({"axis": [0, 0, 1], "angle": "20 deg", "origin": [40, 7, 0]}),
        json!({"to": {"position": [3, 4, 5]}}),
    ];
    for joint in ["revolute", "slider"] {
        let mut s = a_part_welded_to_a_jointed_one(joint, None, None);
        let before = placements(&s);
        for how in &moves {
            for time in ["once", "twice"] {
                let mut p = how.clone();
                p["occurrence"] = json!("Bar:1");
                let reply = run(&mut s, "occurrence.move", p);
                assert_eq!(reply["reverted"], true, "{joint} {how}: {reply}");
                assert_eq!(placements(&s), before, "{joint} {how} {time}");
            }
        }
        run(&mut s, "occurrence.align", json!({"occurrence": "Bar:1", "from": [0, 0, 0], "to": [0, 0, 30]}));
        assert_eq!(placements(&s), before, "{joint}: aligned");
    }
}

/// The same where the joint has turned the parts, which the welded part then stands turned with.
#[test]
fn a_refused_move_of_a_turned_part_leaves_the_part_welded_to_it_where_it_was() {
    let mut s = a_part_welded_to_a_jointed_one("revolute", None, None);
    run(&mut s, "joint.drive", json!({"joint": "Joint", "value": "37 deg"}));
    let before = placements(&s);
    for _ in 0..2 {
        let reply = run(&mut s, "occurrence.move", json!({"occurrence": "Bar:1", "translate": [0, 0, 30]}));
        assert_eq!(reply["reverted"], true, "{reply}");
        assert_eq!(placements(&s), before);
    }
}

/// The same with either of the two parts inside a component: moved by its path, and where the component of
/// the jointed part is moved, which goes and leaves that part where its joint holds it.
#[test]
fn a_refused_move_leaves_a_welded_part_inside_a_component_where_it_was() {
    let mut s = a_part_welded_to_a_jointed_one("revolute", None, Some("Frame"));
    let before = placements(&s);
    for _ in 0..2 {
        let reply = run(&mut s, "occurrence.move", json!({"occurrence": "Bar:1", "translate": [0, 0, 30]}));
        assert_eq!(reply["reverted"], true, "{reply}");
        assert_eq!(placements(&s), before, "the rib is in a component");
    }

    let mut s = a_part_welded_to_a_jointed_one("revolute", Some("Frame"), None);
    let before = placements(&s);
    let (frame, bar) = (occurrence_id(&s, "Frame:1"), occurrence_id(&s, "Bar:1"));
    for how in [json!({"translate": [0, 0, 30]}), json!({"axis": [1, 0, 0], "angle": "20 deg"})] {
        for space in ["local", "world"] {
            let mut p = how.clone();
            (p["occurrence"], p["path"], p["space"]) = (json!(bar), json!([frame, bar]), json!(space));
            let reply = run(&mut s, "occurrence.move", p);
            assert_eq!(reply["reverted"], true, "{how} {space}: {reply}");
            assert_eq!(placements(&s), before, "{how} {space}: the bar is in a component");
        }
    }
    let reply = run(&mut s, "occurrence.move", json!({"occurrence": frame, "translate": [0, 0, 30]}));
    assert!(reply["reverted"].is_null(), "{reply}");
    assert_at(&s, "Frame:1", [0.0, 0.0, 30.0], "the component goes");
    assert_at(&s, "Bar:1", [0.0; 3], "its joint holds it");
    assert_at(&s, "Rib:1", [0.0; 3], "nothing moved it");
}

/// A Capture Position whose move the joints put back leaves the welded part where it was, then and each time the
/// timeline is worked out again: it went further away with each.
#[test]
fn a_captured_move_the_joints_put_back_leaves_a_welded_part_where_it_was() {
    for explicit in [false, true] {
        let mut s = a_part_welded_to_a_jointed_one("revolute", None, None);
        let before = placements(&s);
        let bar = occurrence_id(&s, "Bar:1");
        let moves = if explicit {
            json!({"moves": [{"occurrence": bar, "translate": ["0 mm", "0 mm", "30 mm"]}]})
        } else {
            run(&mut s, "occurrence.move", json!({"occurrence": bar, "translate": [0, 0, 30], "capture": false}));
            json!({})
        };
        let reply = run(&mut s, "component.capture_position", moves);
        assert_eq!(reply["reverted"], json!(["Bar:1"]), "{reply}");
        assert_eq!(placements(&s), before, "explicit {explicit}: captured");
        created(&mut s, "Other");
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [900, 0, 0], "body_name": "Other"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        assert_eq!(placements(&s)[..3], before, "explicit {explicit}: a part added");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(placements(&s)[..3], before, "explicit {explicit}: undone and redone");
        let mut opened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        assert_eq!(placements(&opened)[..3], before, "explicit {explicit}: opened again");
        run(&mut opened, "parameters.add", json!({"name": "gap", "expression": "1 mm"}));
        assert_eq!(placements(&opened)[..3], before, "explicit {explicit}: opened and changed");
        run(&mut opened, "edit.undo", json!({}));
        assert_eq!(placements(&opened)[..3], before, "explicit {explicit}: opened, changed and undone");
    }
}

/// A joint made after a captured move holds from its own marker on, or from that move's when nothing is between
/// the two: up to there no joint puts the moved part back, and a part welded to it keeps to where the move left
/// it when the joint, changed since, takes both to another place.
#[test]
fn a_joint_from_a_later_marker_takes_a_welded_part_from_where_the_captured_move_left_it() {
    for (kind, between) in [("slider", true), ("slider", false), ("revolute", true), ("revolute", false)] {
        let mut s = a_part_welded_to_a_jointed_one("revolute", None, None);
        run(&mut s, "joint.delete", json!({"joint": "Joint"}));
        let (bar, rib) = (occurrence_id(&s, "Bar:1"), occurrence_id(&s, "Rib:1"));
        run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": bar, "translate": ["0 mm", "0 mm", "20 mm"]}]}));
        if between {
            created(&mut s, "Other");
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [900, 0, 0], "body_name": "Other"}));
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        let side = |part: &str, z: i32| json!({"occurrence": part, "point": [0, 0, z], "z": [0, 0, 1], "x": [1, 0, 0]});
        let joint =
            json!({"type": kind, "name": "Late", "a": side("Base:1", 0), "b": side("Bar:1", 20), "flip": true, "offset": 15, "capture": true});
        let made = run(&mut s, "joint.create", joint);
        assert!(made["marker"].is_u64(), "{made}");
        let markers = s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. })).count();
        assert_eq!(markers, if between { 2 } else { 1 });
        run(&mut s, "joint.edit", json!({"joint": "Late", "offset": 10}));

        // Both parts start the timeline where they were drawn: the bar goes to 20, the joint's marker takes the
        // bar to 15 and the rib to -5, and the joint now takes them 5 further.
        let mut doc = (*s.doc).clone();
        for o in doc.occurrences.iter_mut().filter(|o| [bar, rib].contains(&o.id)) {
            o.base_transform = Some(solidcraft_doc::IDENTITY);
        }
        let mut model = solidcraft_doc::Model::default();
        model.evaluate(&doc);
        let z = |id: u64| model.resolved_occurrences()[&id][3][2];
        assert!((z(bar) - 10.0).abs() < 1e-6 && (z(rib) + 10.0).abs() < 1e-6, "{kind}, a part between {between}: bar {}, rib {}", z(bar), z(rib));
    }
}

/// A part whose move follows a parameter, which its joint puts back at each value.
#[test]
fn a_move_by_a_parameter_the_joints_put_back_leaves_a_welded_part_where_it_was() {
    let mut s = a_part_welded_to_a_jointed_one("revolute", None, None);
    let before = placements(&s);
    run(&mut s, "parameters.add", json!({"name": "lift", "expression": "0 mm"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Bar:1", "translate": [0, 0, "lift"]}));
    for lift in ["30 mm", "50 mm"] {
        run(&mut s, "parameters.change", json!({"name": "lift", "expression": lift}));
        assert_eq!(placements(&s), before, "lift {lift}");
    }
}

/// A design opened from its file is solved first by the command that moves a part in it: a move its joint
/// refuses leaves the welded part where the file has it.
#[test]
fn a_refused_move_in_a_design_just_opened_leaves_a_welded_part_where_it_was() {
    let s = a_part_welded_to_a_jointed_one("revolute", None, None);
    let mut opened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    let before = placements(&opened);
    let reply = run(&mut opened, "occurrence.move", json!({"occurrence": "Bar:1", "translate": [0, 0, 30]}));
    assert_eq!(reply["reverted"], true, "{reply}");
    assert_eq!(placements(&opened), before);
}

/// What the joints allow still carries a welded part: a drive of the slider, a reach, a move of the base the
/// slider is on, and a drag of two welded parts joined to nothing else.
#[test]
fn a_welded_part_still_goes_with_the_one_a_joint_lets_move() {
    let mut s = a_part_welded_to_a_jointed_one("slider", None, None);
    run(&mut s, "joint.drive", json!({"joint": "Joint", "value": 20}));
    assert_at(&s, "Rib:1", [0.0, 0.0, 20.0], "driven");
    run(&mut s, "joint.reach", json!({"occurrence": "Bar:1", "at": [65, 0, 24], "point": [65, 0, 34]}));
    assert_at(&s, "Bar:1", [0.0, 0.0, 30.0], "reached");
    assert_at(&s, "Rib:1", [0.0, 0.0, 30.0], "reached");
    run(&mut s, "occurrence.move", json!({"occurrence": "Base:1", "translate": [7, 0, 0], "move_grounded": true}));
    assert_at(&s, "Bar:1", [7.0, 0.0, 30.0], "with its base");
    assert_at(&s, "Rib:1", [7.0, 0.0, 30.0], "with its base");
    run(&mut s, "joint.delete", json!({"joint": "Joint"}));
    run(&mut s, "occurrence.drag", json!({"occurrence": "Bar:1", "at": [0, 0, 0], "point": [0, 5, 0]}));
    assert_at(&s, "Bar:1", [7.0, 5.0, 30.0], "dragged");
    assert_at(&s, "Rib:1", [7.0, 5.0, 30.0], "dragged");
}

/// A copy of a placement is marked as its source is: a body hidden, locked or drawn see-through
/// under the source is so under the copy (#25107 did the hide only).
#[test]
fn a_copied_placement_keeps_its_bodys_lock_and_opacity_as_it_keeps_its_hide() {
    for command in ["occurrence.copy", "component.paste_new"] {
        let mut s = Session::default();
        let (component, first) = created(&mut s, "Knob");
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cap"}));
        let name = |s: &Session, path: &[u64]| s.occurrence_placement(path).unwrap().bodies[0].world.clone();
        let source = name(&s, &[first]);
        run(&mut s, "browser.visibility", json!({"items": [source.clone()], "visible": false}));
        s.visibility.locked_bodies.push(source.clone());
        run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": [source.clone()]}));
        let copy = run(&mut s, command, json!({"component": component, "occurrence": first, "translate": [20, 0, 0]}));
        let copied = copy["occurrence"].as_u64().unwrap();
        let shown = name(&s, &[copied]);
        assert_ne!(shown, source, "{command}");
        assert!(!s.body_visible(&shown), "{command}: the copy of a hidden body is hidden");
        assert_eq!(s.visibility.locked_bodies, [source.clone(), shown.clone()], "{command}: the copy of a locked body is locked");
        assert_eq!(s.visibility.opacity.body(&shown), 40, "{command}: the copy of a see-through body is as see-through");
        assert_eq!(s.visibility.opacity.body(&source), 40, "{command}");
    }
}

/// A copy made from the placement `path` names takes that placement's marks, not those of the
/// first placement of the parent: the first placement's body is hidden, locked and see-through,
/// the second's is plain, and a copy from the second is plain.
#[test]
fn a_copy_from_a_later_placement_takes_that_placements_marks() {
    let mut s = Session::default();
    let (parent_component, first_parent) = created(&mut s, "Parent");
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cap"}));
    let second_parent =
        run(&mut s, "occurrence.copy", json!({"component": parent_component, "translate": [50, 0, 0]}))["occurrence"].as_u64().unwrap();
    let name = |s: &Session, path: &[u64]| s.occurrence_placement(path).unwrap().bodies[0].world.clone();
    let (marked, plain) = (name(&s, &[first_parent, child]), name(&s, &[second_parent, child]));
    assert_ne!(marked, plain);
    run(&mut s, "browser.visibility", json!({"items": [marked.clone()], "visible": false}));
    s.visibility.locked_bodies.push(marked.clone());
    run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": [marked.clone()]}));
    let copy = run(&mut s, "occurrence.copy", json!({"occurrence": child, "path": [second_parent, child], "translate": [0, 20, 0]}));
    let copied = copy["occurrence"].as_u64().unwrap();
    let shown = name(&s, &[first_parent, copied]);
    assert!(s.body_visible(&shown), "the copy of a plain placement is shown");
    assert!(!s.visibility.locked_bodies.contains(&shown), "the copy of a plain placement is not locked: {:?}", s.visibility.locked_bodies);
    assert_eq!(s.visibility.opacity.body(&shown), s.visibility.opacity.body(&plain), "the copy is as see-through as its source");
}

#[test]
fn body_and_component_renames_keep_hidden_copies_through_history() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Knob");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Knob"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    let name = |s: &Session, path: &[u64]| s.occurrence_placement(path).unwrap().bodies[0].world.clone();
    let hidden = name(&s, &[second]);
    run(&mut s, "browser.visibility", json!({"items": [hidden], "visible": false}));
    for (command, params) in [
        ("body.rename", json!({"body": "Knob", "name": "Grip"})),
        ("component.rename", json!({"component": component, "name": "Dial"})),
        ("edit.undo", json!({})),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
        ("edit.redo", json!({})),
        ("occurrence.rename", json!({"occurrence": second, "name": "Spare"})),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
    ] {
        run(&mut s, command, params);
        assert!(s.body_visible(&name(&s, &[first])), "{command}: the first copy stays visible");
        assert!(!s.body_visible(&name(&s, &[second])), "{command}: the hidden copy stays hidden");
        assert_eq!(s.visibility.hidden_bodies, [name(&s, &[second])], "no stale names after {command}");
    }
}

#[test]
fn a_component_rename_keeps_a_locked_copy_locked() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Knob");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Knob"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    let name = |s: &Session, path: &[u64]| s.occurrence_placement(path).unwrap().bodies[0].world.clone();
    let copy = name(&s, &[second]);
    s.visibility.locked_bodies.push(copy);
    run(&mut s, "component.rename", json!({"component": component, "name": "Dial"}));
    assert_eq!(s.visibility.locked_bodies, [name(&s, &[second])], "the copy is still locked, under its new name");
    assert!(!s.visibility.locked_bodies.contains(&name(&s, &[first])), "the first copy was never locked");
}

#[test]
fn renaming_a_parent_preserves_hidden_nested_copies_with_ambiguous_labels() {
    let mut s = Session::default();
    let (parent, first_parent) = created(&mut s, "Assembly");
    let (_, child) = created(&mut s, "Knob");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Knob"}));
    let second_parent = run(&mut s, "occurrence.copy", json!({"component": parent, "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    let name = |s: &Session, path: &[u64]| s.occurrence_placement(path).unwrap().bodies[0].world.clone();
    let hidden = name(&s, &[second_parent, child]);
    run(&mut s, "browser.visibility", json!({"items": [hidden], "visible": false}));
    for (command, params) in [
        ("component.rename", json!({"component": parent, "name": "Assembly/Other"})),
        ("body.rename", json!({"body": "Knob", "name": "Grip (@occ[custom])"})),
        ("edit.undo", json!({})),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
        ("edit.redo", json!({})),
    ] {
        run(&mut s, command, params);
        assert!(s.body_visible(&name(&s, &[first_parent, child])), "{command}");
        assert!(!s.body_visible(&name(&s, &[second_parent, child])), "{command}");
        assert_eq!(s.visibility.hidden_bodies, [name(&s, &[second_parent, child])]);
    }
}

#[test]
fn body_rename_reusing_hidden_names_preserves_each_copy() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Part");
    let retired = run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Retired"}))["feature"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10, 0, 0], "body_name": "Visible"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    let name = |s: &Session, source: &str, path: &[u64]| {
        s.occurrence_placement(path).unwrap().bodies.iter().find(|b| b.source == source).unwrap().world.clone()
    };
    let retired_names = [name(&s, "Retired", &[first]), name(&s, "Retired", &[second])];
    run(&mut s, "browser.visibility", json!({"items": retired_names, "visible": false}));
    run(&mut s, "timeline.delete", json!({"feature": retired}));
    let hidden = name(&s, "Visible", &[second]);
    run(&mut s, "browser.visibility", json!({"items": [hidden], "visible": false}));
    let before = s.visibility.clone();
    for (command, params, source) in [
        ("body.rename", json!({"body": "Visible", "name": "Retired"}), "Retired"),
        ("edit.undo", json!({}), "Visible"),
        ("edit.redo", json!({}), "Retired"),
    ] {
        run(&mut s, command, params);
        assert!(s.body_visible(&name(&s, source, &[first])), "{command}: the first copy stays visible");
        assert!(!s.body_visible(&name(&s, source, &[second])), "{command}: the second copy stays hidden");
        if command == "edit.undo" {
            assert_eq!(s.visibility, before);
        } else {
            assert_eq!(s.visibility.hidden_bodies, [name(&s, source, &[second])]);
        }
    }
}

/// The world name of a placed body as `Document::world_body_name` worked it out before
/// `WorldNames` (each name scanning the whole design), kept to prove the two agree.
fn world_name_by_scanning(doc: &crate::doc::Document, st: &crate::doc::ModelState, source: &str, component: u64, path: &[u64]) -> String {
    if path == doc.first_path(component) {
        return source.to_string();
    }
    let names: Vec<&str> = path.iter().filter_map(|id| doc.occurrences.iter().find(|o| o.id == *id)).map(|o| o.name.as_str()).collect();
    let candidate = format!("{source} ({})", names.join("/"));
    let mut counts = std::collections::BTreeMap::from([(0, 1usize)]);
    for name in &names {
        let mut next = std::collections::BTreeMap::<u64, usize>::new();
        for o in doc.occurrences.iter().filter(|o| o.name == *name) {
            if let Some(count) = counts.get(&o.parent) {
                let n = next.entry(o.component).or_default();
                *n = (*n + count).min(2);
            }
        }
        counts = next;
    }
    let ambiguous = counts.get(&component).copied().unwrap_or(0) > 1;
    let reserved =
        doc.occurrences.iter().any(|o| o.name.contains('/') || o.name.contains("@occ[")) || st.bodies.iter().any(|b| b.name.contains("@occ["));
    if !ambiguous && !reserved && st.body(&candidate).is_none() {
        return candidate;
    }
    let ids = path.iter().map(u64::to_string).collect::<Vec<_>>().join("/");
    let mut key = format!("{}@occ[{ids}]", serde_json::to_string(source).unwrap());
    while st.body(&key).is_some() {
        key.push('#');
    }
    key
}

/// Naming every placed body at once (`WorldNames`) gives each the name naming it alone did:
/// nested copies, copies whose labels collide, a body named like a label, and names with a
/// slash or the fallback key's marker.
#[test]
fn placed_body_names_match_naming_each_body_alone() {
    let mut s = Session::default();
    let (parent, _) = created(&mut s, "Assembly");
    let (knob, _) = created(&mut s, "Knob");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Knob"}));
    run(&mut s, "occurrence.copy", json!({"component": parent, "translate": [20, 0, 0]}));
    run(&mut s, "occurrence.copy", json!({"component": knob, "translate": [0, 20, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Knob (Assembly/Knob)"}));
    let check = |s: &Session, step: &str| {
        let st = s.model.state();
        let names = crate::doc::WorldNames::new(&s.doc, &st);
        let mut seen = 0;
        for (component, path, _) in s.doc.placements() {
            for b in st.bodies.iter().filter(|b| s.doc.model_body_component(b) == component) {
                assert_eq!(names.name(&b.name, component, &path), world_name_by_scanning(&s.doc, &st, &b.name, component, &path), "{step}: {path:?}");
                seen += 1;
            }
        }
        assert!(seen >= 5, "{step}: every placement is named ({seen})");
    };
    check(&s, "copies");
    run(&mut s, "component.rename", json!({"component": parent, "name": "Knob"}));
    check(&s, "a parent named like its child");
    run(&mut s, "component.rename", json!({"component": parent, "name": "Assembly/Other"}));
    check(&s, "a slash");
    run(&mut s, "body.rename", json!({"body": "Knob", "name": "Grip (@occ[custom])"}));
    check(&s, "the fallback marker");
}

/// A copy adds a placement, not geometry: it must keep the evaluated model instead of paying
/// for every unrelated body in the design (#1147).
#[test]
fn copying_a_placement_keeps_the_evaluated_model() {
    let mut s = Session::default();
    for i in 0..8 {
        run(
            &mut s,
            "solid.box",
            json!({
                "length": 1,
                "width": 1,
                "height": 1,
                "operation": "new",
                "body_name": format!("L{i}"),
                "corner": [100 + 2 * (i % 4), 100 + 2 * (i / 4), 0],
            }),
        );
    }
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1, "operation": "new", "body_name": "M"}));
    let (component, _) = created(&mut s, "C");
    run(&mut s, "component.move_bodies", json!({"bodies": ["M"], "component": component}));
    let state = s.model.state();
    let evaluations = s.evaluation_count();
    run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}));
    assert!(Arc::ptr_eq(&state, &s.model.state()), "a copy must keep the evaluated model");
    assert_eq!(s.evaluation_count(), evaluations, "a copy must not evaluate the timeline");
}

#[test]
fn instance_copy_uses_selected_source_transform() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Block");
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [30,0,0]}));
    let third = run(&mut s, "occurrence.copy", json!({"occurrence": second, "translate": [5,0,0]}))["occurrence"].as_u64().unwrap();
    let placement = s.doc.occurrences.iter().find(|o| o.id == third).unwrap();
    assert!((placement.transform[3][0] - 55.0).abs() < 1e-6);
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == first).unwrap().transform[3][0], 0.0);
}

#[test]
fn instance_world_move_under_rotated_parent_uses_selected_path() {
    let mut s = Session::default();
    let (_, parent) = created(&mut s, "Parent");
    run(&mut s, "occurrence.move", json!({"occurrence": parent, "axis": [0,0,1], "angle": "90 deg"}));
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    run(&mut s, "occurrence.move", json!({"occurrence": child, "path": [parent, child], "space": "world", "translate": [10,0,0]}));
    let result = run(&mut s, "occurrence.properties", json!({"occurrence": child, "path": [parent,child]}));
    near(&result["total"]["center_of_mass"][0], 9.5);
    near(&result["total"]["center_of_mass"][1], 0.5);
}

#[test]
fn instance_authoring_at_second_placement_keeps_definition_shared() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Block");
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": component, "occurrence": second, "path": [second]}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [20,0,0], "operation": "new"}));
    for (occurrence, x) in [(first, 1.0), (second, 21.0)] {
        let result = run(&mut s, "occurrence.properties", json!({"occurrence": occurrence, "path": [occurrence]}));
        near(&result["total"]["center_of_mass"][0], x);
    }
}

#[test]
fn instance_selection_survives_rename_move_capture_and_serde() {
    let mut s = Session::default();
    let (component, _) = created(&mut s, "Block");
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20,0,0]}))["occurrence"].as_u64().unwrap();
    let selected = json!({"type": "occurrence", "path": [second]});
    run(&mut s, "select.set", json!({"items": [selected]}));
    run(&mut s, "component.rename", json!({"component": component, "name": "Renamed"}));
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [5,0,0], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    assert_eq!(serde_json::to_value(&s.selection).unwrap(), json!([selected]));
    let roundtrip: Vec<crate::Sel> = serde_json::from_value(json!([selected])).unwrap();
    assert_eq!(roundtrip, s.selection);
}

#[test]
fn component_rename_carries_into_placement_names() {
    // #1665: the browser row shows the placement's name, so a rename has to reach it.
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Block");
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20,0,0]}))["occurrence"].as_u64().unwrap();
    let third = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [40,0,0]}))["occurrence"].as_u64().unwrap();
    let name = |s: &Session, id: u64| s.doc.occurrences.iter().find(|o| o.id == id).unwrap().name.clone();
    assert_eq!(name(&s, second), "Block:2");
    // A placement named otherwise (an import's own name) keeps it.
    s.doc_mut().occurrences.iter_mut().find(|o| o.id == third).unwrap().name = "Blockade:3".into();
    run(&mut s, "component.rename", json!({"component": component, "name": "box"}));
    assert_eq!([name(&s, first), name(&s, second), name(&s, third)], ["box:1", "box:2", "Blockade:3"]);
    assert_eq!(run(&mut s, "component.list", json!({}))["components"][0]["children"][0]["name"], "box:1");
}

/// #33891: `occurrence.rename` names one placement, as an import can, which `component.rename`
/// then leaves alone, until it is named after its component again.
#[test]
fn occurrence_rename_names_one_placement() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Block");
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20,0,0]}))["occurrence"].as_u64().unwrap();
    let names = |s: &Session| [first, second].map(|id| s.doc.occurrences.iter().find(|o| o.id == id).unwrap().name.clone());
    assert!(!s.occurrence_has_own_name(second));
    let reply = run(&mut s, "occurrence.rename", json!({"occurrence": "Block:2", "name": "  Left foot "}));
    assert_eq!((reply["occurrence"].as_u64(), reply["name"].as_str()), (Some(second), Some("Left foot")));
    assert_eq!(names(&s), ["Block:1", "Left foot"]);
    assert_eq!(s.doc.components.iter().find(|c| c.id == component).unwrap().name, "Block", "the part keeps its name");
    assert!(s.occurrence_has_own_name(second) && !s.occurrence_has_own_name(first));
    run(&mut s, "component.rename", json!({"component": component, "name": "Foot"}));
    assert_eq!(names(&s), ["Foot:1", "Left foot"]);
    // A name another placement has would find the wrong one.
    assert_eq!(run(&mut s, "occurrence.rename", json!({"occurrence": first, "name": "Left foot"}))["name"], "Left foot (2)");
    assert_eq!(
        run(&mut s, "occurrence.rename", json!({"occurrence": second, "name": "Left foot"}))["name"],
        "Left foot",
        "its own name is not taken"
    );
    // Named after its component it follows the component again.
    run(&mut s, "occurrence.rename", json!({"occurrence": second, "name": "Foot:7"}));
    run(&mut s, "component.rename", json!({"component": component, "name": "Pad"}));
    assert_eq!(names(&s)[1], "Pad:7");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s)[1], "Left foot");
    for bad in [
        json!({"occurrence": second, "name": "  "}),
        json!({"occurrence": second, "name": "x".repeat(129)}),
        json!({"occurrence": second}),
        json!({"name": "A"}),
    ] {
        assert!(s.execute("occurrence.rename", &bad).is_err(), "{bad}");
    }
    assert_eq!(names(&s)[1], "Left foot");
}

/// #33891: a new name never takes over what already finds something else: an id, also one given
/// out later, the design's `root` and `0`, or the name of a component that is placed once.
#[test]
fn occurrence_rename_leaves_ids_and_component_names_alone() {
    let mut s = Session::default();
    let (plate, first) = created(&mut s, "Plate");
    let (_, pin) = created(&mut s, "Pin");
    let find =
        |s: &mut Session, key: Value| run(s, "occurrence.ground", json!({"occurrence": key, "grounded": false}))["occurrence"].as_u64().unwrap();
    let next = s.doc.next_id;
    for name in ["root", "ROOT", "0", "007", &pin.to_string(), &next.to_string()] {
        let error = s.execute("occurrence.rename", &json!({"occurrence": first, "name": name})).unwrap_err().to_string();
        assert!(error.contains("commands read it as an id"), "{name}: {error}");
    }
    let copy = run(&mut s, "occurrence.copy", json!({"component": plate}))["occurrence"].as_u64().unwrap();
    assert_eq!(find(&mut s, json!(copy)), copy);
    // `Pin` finds the only pin, and still does.
    assert_eq!(run(&mut s, "occurrence.rename", json!({"occurrence": first, "name": "Pin"}))["name"], "Pin (2)");
    assert_eq!(find(&mut s, json!("Pin")), pin);
    // Its own component's name is free to use, and a number an import gave may stay.
    assert_eq!(run(&mut s, "occurrence.rename", json!({"occurrence": pin, "name": "Pin"}))["name"], "Pin");
    s.doc_mut().occurrences.iter_mut().find(|o| o.id == copy).unwrap().name = "12345".into();
    assert_eq!(run(&mut s, "occurrence.rename", json!({"occurrence": copy, "name": "12345"}))["name"], "12345");
}

/// A component renamed to a name another part has already must not take that part's placement
/// names: commands find a placement by its name, so each placement keeps a name of its own, as a
/// part renamed in its linked design does and as a new placement does.
#[test]
fn component_rename_to_a_name_another_part_has_keeps_placement_names_apart() {
    let mut s = Session::default();
    let (nut, nut_first) = created(&mut s, "Nut");
    let (washer, washer_first) = created(&mut s, "Washer");
    let washer_second = run(&mut s, "occurrence.copy", json!({"component": washer, "translate": [20,0,0]}))["occurrence"].as_u64().unwrap();
    let name = |s: &Session, id: u64| s.doc.occurrences.iter().find(|o| o.id == id).unwrap().name.clone();
    run(&mut s, "component.rename", json!({"component": washer, "name": "Nut"}));
    let mut names: Vec<String> = s.doc.occurrences.iter().map(|o| o.name.clone()).collect();
    let all = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all, "every placement has a name of its own: {names:?}");
    assert_eq!(name(&s, nut_first), "Nut:1", "the part that had the name keeps its placement name");
    assert_eq!([name(&s, washer_first), name(&s, washer_second)], ["Nut:2", "Nut:3"]);
    // Each placement is still found by its name.
    for (id, name) in [(nut_first, "Nut:1"), (washer_first, "Nut:2"), (washer_second, "Nut:3")] {
        assert_eq!(crate::cmd::component::occurrence(&s, &json!({"occurrence": name}), "test").unwrap(), id);
    }
    assert!(s.doc.components.iter().any(|c| c.id == nut));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!([name(&s, washer_first), name(&s, washer_second)], ["Washer:1", "Washer:2"]);
}

#[test]
fn instance_selection_delete_removes_only_selected_instance() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "select.set", json!({"items": [{"type": "occurrence", "path": [second]}]}));
    let items = s.selection.clone();
    run(&mut s, "selection.delete", json!({"items": items}));
    assert!(s.doc.occurrences.iter().any(|o| o.id == first));
    assert!(!s.doc.occurrences.iter().any(|o| o.id == second));
    assert_eq!(s.world_state().unwrap().bodies.len(), 1);
    assert!(s.doc.components.iter().any(|c| c.id == component));
}

#[test]
fn world_move_includes_pending_parent_and_leaf_and_shared_scope() {
    let mut s = Session::default();
    let (parent_component, parent) = created(&mut s, "Parent");
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "occurrence.move", json!({"occurrence":parent,"axis":[0,0,1],"angle":"90 deg","translate":[3,0,0],"capture":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":child,"translate":[2,0,0],"capture":false}));
    let before = s.occurrence_placement(&[parent, child]).unwrap().world;
    run(&mut s, "occurrence.move", json!({"occurrence":child,"path":[parent,child],"space":"world","translate":[10,0,0],"capture":false}));
    let after = s.occurrence_placement(&[parent, child]).unwrap().world;
    assert!((after[3][0] - before[3][0] - 10.0).abs() < 1e-8);
    assert!((after[3][1] - before[3][1]).abs() < 1e-8);
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence":child,"path":[parent,child],"space":"world","axis":[0,0,1],"angle":"90 deg","origin":[0,0,0],"capture":false}),
    );
    let rotated = s.occurrence_placement(&[parent, child]).unwrap().world;
    assert!((rotated[3][0] + after[3][1]).abs() < 1e-8);
    assert!((rotated[3][1] - after[3][0]).abs() < 1e-8);
    run(&mut s, "component.activate", json!({"component":parent_component}));
    let second_parent = run(&mut s, "occurrence.copy", json!({"occurrence":parent,"translate":[30,0,0]}))["occurrence"].as_u64().unwrap();
    assert_eq!(s.occurrence_scope_count(&[second_parent, child]).unwrap(), 2);
    assert!(s.execute("occurrence.move", &json!({"occurrence":child,"space":"world","translate":[1,0,0]})).is_err());
}

/// A chain with the given number of copies at each level, and one path to its last child.
fn nested_scope(copies: &[usize]) -> (Session, Vec<u64>) {
    let mut s = Session::default();
    let doc = s.doc_mut();
    let mut parent = 0;
    let mut path = Vec::new();
    for &n in copies {
        let child = doc.add_component(None, parent).unwrap();
        path.push(doc.occurrences.last().unwrap().id);
        for _ in 1..n {
            doc.add_occurrence(child, parent, solidcraft_doc::IDENTITY).unwrap();
        }
        parent = child;
    }
    (s, path)
}

#[test]
fn occurrence_scope_counts_shared_children_past_the_display_limit() {
    // Move and Delete ask whether the count exceeds one. An error loses that warning.
    for n in [1, 2] {
        let (s, path) = nested_scope(&[10, 10, 10, 10, 10, 10, n, 1]);
        assert_eq!(s.occurrence_scope_count(&path).unwrap(), n * 1_000_000);
        assert_eq!(s.occurrence_id_scope_count(path[0]).unwrap(), 1);
    }
}

#[test]
fn occurrence_scope_counts_paths_at_different_depths_and_each_matching_record() {
    let (mut s, path) = nested_scope(&[2, 2, 1]);
    let id = path[2];
    let child = s.doc.occurrences.last().unwrap().clone();
    s.doc_mut().add_occurrence(child.parent, 0, solidcraft_doc::IDENTITY).unwrap();
    assert_eq!(s.occurrence_id_scope_count(id).unwrap(), 5); // 2 x 2, and one direct placement.
    s.doc_mut().occurrences.push(child);
    assert_eq!(s.occurrence_id_scope_count(id).unwrap(), 10);
    s.doc_mut().occurrences.iter_mut().filter(|o| o.id == id).for_each(|o| o.parent = u64::MAX);
    assert_eq!(s.occurrence_id_scope_count(id).unwrap(), 0);
    assert!(s.occurrence_id_scope_count(u64::MAX).is_err());
}

#[test]
fn occurrence_scope_saturates_only_shared_counts_and_keeps_the_depth_limit() {
    let (mut s, path) = nested_scope(&[3; solidcraft_doc::MAX_PLACEMENT_DEPTH]);
    // Each last occurrence is placed 3^63 times. Even a small count elsewhere stays exact.
    assert_eq!(s.occurrence_id_scope_count(*path.last().unwrap()).unwrap(), usize::MAX);
    assert_eq!(s.occurrence_id_scope_count(path[0]).unwrap(), 1);
    let leaf = s.doc.occurrences.last().unwrap().component;
    s.doc_mut().add_component(None, leaf).unwrap();
    assert!(s.occurrence_id_scope_count(path[0]).is_err());
    let (mut cyclic, path) = nested_scope(&[1, 1]);
    let parent = cyclic.doc.occurrences[0].component;
    cyclic.doc_mut().occurrences[1].component = parent;
    assert!(cyclic.occurrence_id_scope_count(path[0]).is_err());
}

#[test]
fn invalid_paths_are_atomic_for_session_state() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Part");
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":component,"occurrence":second,"path":[second]}));
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[5,0,0],"capture":false}));
    run(&mut s, "browser.visibility", json!({"visible":false,"paths":[[second]]}));
    let pending = s.pending_moves.clone();
    let active = s.active_occurrence_path.clone();
    let vis = s.visibility.clone();
    let doc = s.doc.clone();
    for (cmd, p) in [
        ("occurrence.move", json!({"occurrence":second,"path":[first],"space":"world","translate":[10,0,0]})),
        ("occurrence.move", json!({"occurrence":second,"space":17,"translate":[10,0,0]})),
        ("component.activate", json!({"component":component,"occurrence":second,"path":[first,second]})),
        ("browser.visibility", json!({"visible":true,"paths":[[second],[9999]]})),
        ("select.set", json!({"items":[{"type":"occurrence","path":[first,second]}]})),
        ("occurrence.copy", json!({"occurrence":second,"path":[first]})),
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd}");
        assert_eq!(s.pending_moves, pending);
        assert_eq!(s.active_occurrence_path, active);
        assert_eq!(s.visibility, vis);
        assert_eq!(s.doc, doc);
    }
}

#[test]
fn exact_visibility_isolate_rename_and_async_accept() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first,"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    let first_body = s.occurrence_bodies(&[first], true).unwrap()[0].clone();
    let second_body = s.occurrence_bodies(&[second], true).unwrap()[0].clone();
    run(&mut s, "browser.visibility", json!({"visible":false,"paths":[[second]]}));
    assert!(s.body_visible(&first_body));
    assert!(!s.body_visible(&second_body));
    let mut scratch = s.scratch();
    assert_eq!(scratch.visibility, s.visibility);
    run(&mut scratch, "component.rename", json!({"component":component,"name":"Changed"}));
    s.accept_computed(scratch).unwrap();
    assert!(!s.occurrence_visible(&[second]));
    run(&mut s, "browser.visibility", json!({"visible":true,"paths":[[second]],"isolate":true}));
    assert!(!s.body_visible(&first_body));
    assert!(s.body_visible(&second_body));
    run(&mut s, "browser.visibility", json!({"visible":true,"folder":"bodies"}));
    assert!(s.body_visible(&first_body));
    assert!(s.body_visible(&second_body));
}

#[test]
fn synthesized_name_collision_keeps_source_and_instance_separate() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1}));
    let root = s.model.state().bodies[0].name.clone();
    let (_, first) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first,"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    let candidate = s.occurrence_bodies(&[second], false).unwrap()[0].clone();
    run(&mut s, "body.rename", json!({"body":root,"name":candidate}));
    let instance = s.occurrence_bodies(&[second], false).unwrap()[0].clone();
    assert_ne!(instance, candidate);
    let frames = s.doc.body_frames(&s.model.state());
    let world = s.world_state().unwrap();
    assert!(frames.iter().all(|(name, _, _, _)| world.body(name).is_some()));
    assert_eq!(world.bodies.len(), world.bodies.iter().map(|b| &b.name).collect::<std::collections::BTreeSet<_>>().len());
    run(&mut s, "browser.visibility", json!({"visible":false,"paths":[[second]]}));
    assert!(s.body_visible(&candidate));
    assert!(!s.body_visible(&instance));
    let source = s.occurrence_placement(&[second]).unwrap().bodies[0].source.clone();
    run(&mut s, "material.assign", json!({"bodies":[instance],"material":"Brass"}));
    assert_eq!(s.doc.materials.get(&source).map(String::as_str), Some("Brass"));
    assert!(!s.doc.materials.contains_key(&candidate));
}

#[test]
fn duplicate_nested_labels_use_full_path_and_reopen_undo_preserve_placements() {
    let mut s = Session::default();
    let (parent_component, parent) = created(&mut s, "Parent");
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1}));
    let parent2 = s.doc_mut().add_occurrence(parent_component, 0, solidcraft_doc::IDENTITY).unwrap();
    let parent3 = s.doc_mut().add_occurrence(parent_component, 0, solidcraft_doc::IDENTITY).unwrap();
    for o in s.doc_mut().occurrences.iter_mut().filter(|o| o.id == parent2 || o.id == parent3) {
        o.name = "Same".into();
    }
    s.refresh();
    let a = s.occurrence_bodies(&[parent2, child], false).unwrap()[0].clone();
    let b = s.occurrence_bodies(&[parent3, child], false).unwrap()[0].clone();
    assert_ne!(a, b);
    let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    assert_eq!(reopened.occurrence_bodies(&[parent2, child], false).unwrap()[0], a);
    assert_eq!(reopened.occurrence_bodies(&[parent3, child], false).unwrap()[0], b);
    run(&mut reopened, "selection.delete", json!({"occurrences":[parent3]}));
    assert!(reopened.occurrence_placement(&[parent3, child]).is_err());
    run(&mut reopened, "edit.undo", json!({}));
    assert!(reopened.occurrence_placement(&[parent3, child]).is_ok());
    assert!(reopened.occurrence_placement(&[parent, child]).is_ok());
}

#[test]
fn compact_duplicated_assembly_exact_resolution_and_expansion_limit() {
    let mut s = Session::default();
    let mut parent = 0;
    let mut path = Vec::new();
    for i in 0..18 {
        let component = s.doc_mut().add_component(Some(&format!("Level{i}")), parent).unwrap();
        let occurrence = s.doc.occurrence_of(component).unwrap().id;
        path.push(occurrence);
        s.doc_mut().add_occurrence(component, parent, solidcraft_doc::IDENTITY).unwrap();
        parent = component;
    }
    assert!(s.occurrence_placement(&path).is_ok());
    let top = [path[0]];
    assert!(s.occurrence_bodies(&top, true).is_err());
    assert!(s.execute("select.set", &json!({"items":[{"type":"occurrence","path":top}]})).is_err());
    assert!(s.selection.is_empty());
}

#[test]
fn identity_instances_map_world_keys_to_shared_sources() {
    let mut s = Session::default();
    let (_, first) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first}))["occurrence"].as_u64().unwrap();
    let placement = s.occurrence_placement(&[second]).unwrap();
    let body = &placement.bodies[0];
    assert_ne!(body.source, body.world);
    run(&mut s, "material.assign", json!({"bodies":[body.world],"material":"Brass"}));
    assert_eq!(s.doc.materials.get(&body.source).map(String::as_str), Some("Brass"));
}

#[test]
fn dialog_baseline_move_preserves_other_pending_positions_without_drift() {
    let mut s = Session::default();
    let (_, first) = created(&mut s, "Part");
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first,"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":first,"translate":[5,0,0],"capture":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[3,0,0],"capture":false}));
    let baseline = s.occurrence_placement(&[second]).unwrap().local;
    for offset in [10.0, 15.0, 0.0] {
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence":second,"path":[second],"space":"world","base_transform":baseline,"translate":[offset,0,0],"capture":false}),
        );
        assert_eq!(s.pending_moves.get(&first).unwrap()[3][0], 5.0);
        assert_eq!(s.pending_moves.get(&second).unwrap()[3][0], 23.0 + offset);
    }
    let pending = s.pending_moves.clone();
    assert!(s.execute("occurrence.move", &json!({"occurrence":second,"base_transform":[[0,0,0,0],[0,0,0,0],[0,0,0,0],[0,0,0,1]]})).is_err());
    assert_eq!(s.pending_moves, pending);
    for base in [
        [[2.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
        [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
    ] {
        assert!(s.execute("occurrence.move", &json!({"occurrence":second,"base_transform":base})).is_err());
        assert_eq!(s.pending_moves, pending);
    }
    assert!(s.execute("component.revert_position", &json!({"occurrences":[second,9999]})).is_err());
    assert_eq!(s.pending_moves, pending);
    run(&mut s, "component.revert_position", json!({"occurrences":[second]}));
    assert!(!s.pending_moves.contains_key(&second));
    assert_eq!(s.pending_moves.get(&first).unwrap()[3][0], 5.0);
}

#[test]
fn hostile_moves_copies_and_reused_ids_do_not_leak_state() {
    let mut s = Session::default();
    let (_, first) = created(&mut s, "Part");
    run(&mut s, "occurrence.move", json!({"occurrence":first,"translate":[10,0,0],"capture":false}));
    let pending = s.pending_moves.clone();
    let doc = s.doc.clone();
    for (cmd, p) in [
        ("occurrence.move", json!({"occurrence":first,"origin":[1e308,0,0],"angle":"180 deg"})),
        ("occurrence.move", json!({"occurrence":first,"translate":[1e9,0,0],"capture":false})),
        ("occurrence.move", json!({"occurrence":first,"translate":[1,2]})),
        ("occurrence.move", json!({"occurrence":first,"angle":false})),
        ("occurrence.move", json!({"occurrence":first,"axis":[1e308,0,0],"angle":"90 deg"})),
        ("occurrence.move", json!({"occurrence":first,"axis":[0,0,0],"angle":"90 deg"})),
        ("occurrence.copy", json!({"occurrence":first,"translate":[1e9,0,0]})),
        ("occurrence.copy", json!({"occurrence":first,"translate":"oops"})),
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd}");
        assert_eq!(s.pending_moves, pending);
        assert_eq!(s.doc, doc);
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(s.pending_moves.is_empty());
    let (_, other) = created(&mut s, "Other");
    assert_ne!(first, other, "an occurrence made after an undo takes a new id (#28014)");
    assert_eq!(s.occurrence_placement(&[other]).unwrap().world[3][0], 0.0);
    run(&mut s, "occurrence.move", json!({"occurrence":other,"translate":[20,0,0],"capture":false}));
    run(&mut s, "component.capture_position", json!({}));
    assert!(s.pending_moves.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.pending_moves.get(&other).unwrap()[3][0], 20.0);
    assert_eq!(s.doc.occurrences.iter().find(|occurrence| occurrence.id == other).unwrap().transform[3][0], 0.0);
    assert_eq!(s.occurrence_placement(&[other]).unwrap().world[3][0], 20.0);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.pending_moves.is_empty());
    assert_eq!(s.doc.occurrences.iter().find(|occurrence| occurrence.id == other).unwrap().transform[3][0], 20.0);
}

#[test]
fn isolate_nested_child_hides_ancestor_material_and_sibling() {
    let mut s = Session::default();
    let (_, parent) = created(&mut s, "Parent");
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
    let (child_component, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1}));
    let parent_component = s.doc.occurrences.iter().find(|o| o.id == child).unwrap().parent;
    let sibling = s
        .doc_mut()
        .add_occurrence(
            child_component,
            parent_component,
            solidcraft_doc::rigid(cad_values::Vec3::new(20.0, 0.0, 0.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0),
        )
        .unwrap();
    s.refresh();
    run(&mut s, "browser.visibility", json!({"visible":true,"paths":[[parent,child]],"isolate":true}));
    for (path, expected) in [(vec![parent], false), (vec![parent, child], true), (vec![parent, sibling], false)] {
        let body = s.occurrence_bodies(&path, false).unwrap()[0].clone();
        assert_eq!(s.body_visible(&body), expected);
    }
}

/// #7896: isolating a body hides its own component's other bodies one by one and every other
/// placement as a placement, so the Browser row of a component shows it is off and its eye
/// brings it back. A second placement of the body's own component is another placement.
/// #7896: isolating a body inside a hidden Bodies folder or group shows that folder and group
/// again, so the body is visible; the folder's other bodies stay hidden.
#[test]
fn isolate_shows_the_hidden_folder_and_group_a_picked_body_is_in() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Kept"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[20,0,0],"body_name":"Other","operation":"new"}));
    let group = run(&mut s, "browser.group", json!({"folder": "bodies", "items": ["Kept"], "name": "Held"}));
    let group = group["group"].as_u64().or_else(|| group["id"].as_u64()).expect("the group's id");
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies", format!("c0/g{group}")], "visible": false}));
    assert!(!s.body_visible("Kept") && !s.body_visible("Other"));
    run(&mut s, "browser.visibility", json!({"items": ["Kept"], "visible": true, "isolate": true}));
    assert!(s.body_visible("Kept"), "the picked body shows: {:?}", s.visibility.hidden_folders);
    assert!(!s.body_visible("Other"), "the folder's other body stays hidden");
    assert!(s.visibility.hidden_folders.is_empty(), "{:?}", s.visibility.hidden_folders);
}

#[test]
fn isolate_bodies_hides_other_components_as_components() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[-20,0,0],"body_name":"Root"}));
    let comp = |s: &mut Session, name: &str| {
        let c = run(s, "component.create", json!({"name": name, "parent": "root", "grounded": false}));
        c["occurrence"].as_u64().unwrap()
    };
    let a = comp(&mut s, "CompA");
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"BoxA"}));
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[0,0,20],"body_name":"BoxA2"}));
    let b = comp(&mut s, "CompB");
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[20,0,0],"body_name":"BoxB1"}));
    run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[40,0,0],"body_name":"BoxB2"}));
    let a2 = run(&mut s, "occurrence.copy", json!({"occurrence":a,"translate":[0,40,0]}))["occurrence"].as_u64().unwrap();
    let in_a = s.occurrence_bodies(&[a], false).unwrap();
    let (box_a, box_a2) = (in_a.iter().find(|n| !n.contains("BoxA2")).unwrap().clone(), in_a.iter().find(|n| n.contains("BoxA2")).unwrap().clone());

    let out = run(&mut s, "browser.visibility", json!({"visible":true,"items":[box_a],"isolate":true}));
    assert_eq!(out["isolated"], json!([box_a]));
    let mut occurrences = s.visibility.hidden_occurrences.clone();
    occurrences.sort();
    let mut others = vec![vec![b], vec![a2]];
    others.sort();
    assert_eq!(occurrences, others, "CompB and CompA's other placement go as placements");
    let mut bodies = s.visibility.hidden_bodies.clone();
    bodies.sort();
    assert_eq!(bodies, vec![box_a2.clone(), "Root".to_string()], "only bodies beside BoxA go one by one");
    assert!(s.body_visible(&box_a) && !s.body_visible(&box_a2) && !s.body_visible("Root"));
    for name in s.occurrence_bodies(&[b], false).unwrap().iter().chain(&s.occurrence_bodies(&[a2], false).unwrap()) {
        assert!(!s.body_visible(name), "{name}");
    }
    // CompB's eye brings it back whole.
    run(&mut s, "browser.visibility", json!({"visible":true,"paths":[[b]]}));
    assert!(s.occurrence_bodies(&[b], false).unwrap().iter().all(|n| s.body_visible(n)));

    // Isolating a root body hides every placement as a placement and no body one by one.
    run(&mut s, "browser.visibility", json!({"visible":true,"items":["Root"],"isolate":true}));
    let mut occurrences = s.visibility.hidden_occurrences.clone();
    occurrences.sort();
    let mut all = vec![vec![a], vec![b], vec![a2]];
    all.sort();
    assert_eq!(occurrences, all);
    assert!(s.visibility.hidden_bodies.is_empty() && s.body_visible("Root"), "{:?}", s.visibility.hidden_bodies);

    // Only bodies isolate, and only shown; a refusal changes nothing.
    let before = s.visibility.clone();
    for p in [
        json!({"visible":false,"items":["Root"],"isolate":true}),
        json!({"visible":true,"items":["XY"],"isolate":true}),
        json!({"visible":true,"items":["Nope"],"isolate":true}),
        json!({"visible":true,"folder":"bodies","isolate":true}),
    ] {
        assert!(s.execute("browser.visibility", &p).is_err(), "{p}");
    }
    assert_eq!(s.visibility, before);
}

/// #17864: isolating a sketch or a construction item hides the others in that Browser folder of
/// its component. Bodies, the other folder, other components and origin items stay as they are.
#[test]
fn isolate_keeps_to_the_folder_of_a_sketch_or_construction_item() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    let draw = |s: &mut Session, part: &str| {
        for i in 1..=3 {
            run(s, "sketch.create", json!({"plane":"XY","name":format!("{part} sketch {i}")}));
            run(s, "sketch.circle.center", json!({"center":[30 * i,0],"radius":5}));
            run(s, "sketch.finish", json!({}));
            run(s, "construct.plane.offset", json!({"base":"XY","offset":i,"name":format!("{part} plane {i}")}));
        }
    };
    draw(&mut s, "Root");
    let (_, _) = created(&mut s, "Part");
    draw(&mut s, "Part");
    run(&mut s, "component.activate", json!({"component":0}));
    let id = |s: &Session, name: &str| s.doc.find_feature(name).unwrap().id;
    let hidden = |s: &Session| -> Vec<String> {
        let names = ["Root", "Part"]
            .iter()
            .flat_map(|part| ["sketch", "plane"].iter().flat_map(move |kind| (1..=3).map(move |i| format!("{part} {kind} {i}"))));
        names.filter(|n| if n.contains("sketch") { !crate::view::sketch_shown(s, id(s, n)) } else { !s.construction_visible(n) }).collect()
    };
    assert!(hidden(&s).is_empty());
    let start = s.visibility.clone();
    for (kept, others) in [
        ("Root sketch 2", ["Root sketch 1", "Root sketch 3"]),
        ("Part sketch 1", ["Part sketch 2", "Part sketch 3"]),
        ("Root plane 3", ["Root plane 1", "Root plane 2"]),
        ("Part plane 2", ["Part plane 1", "Part plane 3"]),
    ] {
        for key in [json!(kept), json!(id(&s, kept))] {
            run(&mut s, "browser.visibility", json!({"items":[key],"visible":true,"isolate":true}));
            assert_eq!(hidden(&s), others, "{key}");
            assert!(s.body_visible("Block") && s.visibility.hidden_occurrences.is_empty() && s.visibility.before_isolate.is_none());
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.visibility, start, "one step takes it back");
        }
    }

    // Two are kept together, also when they were hidden, with the folder and the group round them.
    let first = id(&s, "Root sketch 1").to_string();
    let group = run(&mut s, "browser.group", json!({"folder":"sketches","items":[first],"name":"Held"}));
    let group = group["group"].as_u64().unwrap();
    run(&mut s, "browser.visibility", json!({"tree_folders":["c0/sketches",format!("c0/g{group}"),"c0/construction"],"visible":false}));
    run(&mut s, "browser.visibility", json!({"items":["Root sketch 1"],"visible":false}));
    run(&mut s, "browser.visibility", json!({"items":["Root sketch 1","Root sketch 3"],"visible":true,"isolate":true}));
    assert_eq!(hidden(&s), ["Root sketch 2", "Root plane 1", "Root plane 2", "Root plane 3"]);

    // A sketch an extrude uses is not drawn, and is not hidden by its own eye either.
    run(&mut s, "solid.extrude", json!({"sketch":"Root sketch 1","distance":5,"operation":"new"}));
    run(&mut s, "browser.visibility", json!({"items":["Root sketch 3"],"visible":true,"isolate":true}));
    assert!(!s.visibility.hidden_sketches.contains(&id(&s, "Root sketch 1")));

    let before = s.visibility.clone();
    for items in [json!(["Root sketch 1", "Root plane 1"]), json!(["Root sketch 1", "Block"]), json!(["XY"]), json!([])] {
        let p = json!({"visible":true,"items":items,"isolate":true});
        assert!(s.execute("browser.visibility", &p).is_err(), "{p}");
    }
    assert_eq!(s.visibility, before);
}

#[test]
fn context_new_child_uses_inactive_parent_placement() {
    let mut s = Session::default();
    let (parent_component, parent) = created(&mut s, "Parent");
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":parent,"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":0}));
    let child =
        run(&mut s, "component.create", json!({"parent":parent_component,"parent_path":[second],"name":"Child"}))["occurrence"].as_u64().unwrap();
    assert_eq!(s.active_occurrence_path, Some(vec![second, child]));
    assert_eq!(s.active_component_frame()[3][0], 20.0);
    let doc = s.doc.clone();
    let active = s.active_occurrence_path.clone();
    assert!(s.execute("component.create", &json!({"parent":parent_component,"parent_path":[999],"name":"Invalid"})).is_err());
    assert_eq!(s.doc, doc);
    assert_eq!(s.active_occurrence_path, active);
}

#[test]
fn paste_new_uses_selected_pending_placement() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first,"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[30,0,0],"capture":false}));
    let copied =
        run(&mut s, "component.paste_new", json!({"component":component,"occurrence":second,"path":[second],"translate":[5,0,0]}))["component"]
            .as_u64()
            .unwrap();
    assert_eq!(s.doc.occurrence_of(copied).unwrap().transform[3][0], 55.0);
    let result = run(&mut s, "component.properties", json!({"component":copied}));
    near(&result["total"]["center_of_mass"][0], 55.5);
    let result = run(&mut s, "occurrence.properties", json!({"occurrence":first,"path":[first]}));
    near(&result["total"]["center_of_mass"][0], 0.5);
}

#[test]
fn instance_styles_follow_source_identity_after_collision_rename_and_pending_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1}));
    let root = s.model.state().bodies[0].name.clone();
    let (component, first) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first,"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    let candidate = s.occurrence_bodies(&[second], false).unwrap()[0].clone();
    run(&mut s, "body.rename", json!({"body":root,"name":candidate}));
    let instance = s.occurrence_bodies(&[second], false).unwrap()[0].clone();
    let source = s.occurrence_placement(&[second]).unwrap().bodies[0].source.clone();
    run(&mut s, "material.assign", json!({"bodies":[instance],"material":"Brass"}));
    let world = s.world_state().unwrap();
    assert_eq!(s.doc.body_color(world.body(&instance).unwrap()), s.doc.body_color(world.body(&source).unwrap()));
    run(&mut s, "appearance.assign", json!({"components":[component.to_string()],"color":"#0000ff","opacity":0.7}));
    assert_eq!(s.doc.body_color(s.world_state().unwrap().body(&instance).unwrap()), Some([0.0, 0.0, 1.0]));
    run(&mut s, "appearance.assign", json!({"bodies":[instance],"color":"#ff0000","opacity":0.5}));
    run(&mut s, "appearance.assign", json!({"faces":[{"body":instance,"point":[21,1,2]}],"color":"#00ff00","opacity":0.4}));
    // Exercise the point-based face fallback as well as persistent face-name matching.
    for face in &mut s.doc_mut().appearances.faces {
        face.name = None;
    }
    run(&mut s, "body.rename", json!({"body":source,"name":"Shared Renamed"}));
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[5,0,0],"capture":false}));
    let world = s.world_state().unwrap();
    for id in [first, second] {
        let bodyname = s.occurrence_bodies(&[id], false).unwrap()[0].clone();
        let body = world.body(&bodyname).unwrap();
        assert_eq!(body.definition_name(), "Shared Renamed");
        assert_eq!(body.component, component);
        let look = s.doc.model_body_look(body).unwrap();
        assert_eq!(look.color, [255, 0, 0]);
        assert_eq!(look.opacity, 0.5);
        assert!(s.doc.face_colors(body).iter().any(|(_, l)| l.color == [0, 255, 0] && l.opacity == 0.4));
        let measured = run(&mut s, "inspect.measure", json!({"bodies":[bodyname]}));
        assert_eq!(measured["bodies"][0]["material"], "Brass");
        assert!((measured["bodies"][0]["mass_g"].as_f64().unwrap() - 0.068).abs() < 1e-8);
    }
    let definition = s.model.state();
    assert_eq!(solidcraft_kernel::measure(&definition.body("Shared Renamed").unwrap().body).unwrap().bbox.min, cad_values::Vec3::ZERO);
    let painted = s.doc.painted(&world);
    let secondname = s.occurrence_bodies(&[second], false).unwrap()[0].clone();
    let body = painted.body(&secondname).unwrap();
    assert_eq!(body.body.color(), Some([1.0, 0.0, 0.0]));
    assert!(body.body.paint().unwrap().faces.iter().any(|f| f.color == [0.0, 1.0, 0.0]));
    let bytes = solidcraft_io::export(&painted, &[secondname], solidcraft_io::Format::STEP, "InstanceStyles").unwrap();
    let imported = solidcraft_kernel::step_import(&String::from_utf8(bytes).unwrap()).unwrap();
    assert_eq!(imported.bodies.len(), 1);
    assert_eq!(imported.bodies[0].body.color(), Some([1.0, 0.0, 0.0]));
    assert!(imported.bodies[0].body.paint().unwrap().faces.iter().any(|f| f.color == [0.0, 1.0, 0.0]));
}

/// A design file path in a fresh temporary folder (removed by the caller).
fn temp_design(tag: &str, ext: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-visibility-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("design.{ext}")).to_string_lossy().to_string();
    (dir, path)
}

/// #531: hiding a placement and a body is saved with the design and comes back when it opens.
/// Each hide is an undo step of its own (#2219, so undoing a later feature still leaves it
/// hidden), the design then has unsaved changes, and showing it again is saved the same way.
#[test]
fn hidden_placements_and_bodies_are_saved_with_the_design() {
    let (dir, path) = temp_design("saved", "solidcraft");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":4,"width":4,"height":4,"body_name":"Base"}));
    let (component, first) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first,"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "file.save", json!({"path": path}));
    assert!(!s.is_dirty());

    let undo = s.undo.len();
    run(&mut s, "browser.visibility", json!({"visible":false,"paths":[[second]]}));
    run(&mut s, "browser.visibility", json!({"visible":false,"items":["Base"]}));
    assert_eq!(s.undo.len(), undo + 2, "each hide is one undo step");
    assert!(s.is_dirty(), "hiding leaves the design with unsaved changes");
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"corner":[50,0,0],"operation":"new","body_name":"Later"}));
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.body_visible("Base") && !s.occurrence_visible(&[second]), "undo keeps the hiding");

    run(&mut s, "file.save", json!({}));
    assert!(!s.is_dirty());
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(!s.body_visible("Base"), "the hidden body stays hidden");
    assert!(!s.occurrence_visible(&[second]), "the hidden placement stays hidden");
    assert!(s.occurrence_visible(&[first]));
    assert!(s.doc.components.iter().any(|c| c.id == component));
    assert!(!s.is_dirty(), "an opened design has no unsaved changes");
    assert!(s.undo.is_empty());

    run(&mut s, "browser.visibility", json!({"visible":true,"folder":"bodies"}));
    assert!(s.is_dirty());
    run(&mut s, "file.save", json!({}));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(s.body_visible("Base") && s.occurrence_visible(&[second]), "showing again is saved too");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #531: designs saved before visibility was kept (no `visibility` in the file) open with
/// everything shown, and a design with nothing hidden saves exactly as before.
#[test]
fn designs_without_saved_visibility_open_unchanged() {
    let (dir, path) = temp_design("legacy", "json");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":4,"width":4,"height":4,"body_name":"Base"}));
    let mut legacy: Value = serde_json::from_slice(&solidcraft_io::write_design(&s.doc).unwrap()).unwrap();
    assert!(legacy.get("visibility").is_none(), "nothing hidden: no visibility in the file");
    legacy["format"] = json!("solidcraft/15");
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();

    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(s.body_visible("Base"));
    assert_eq!(s.visibility, crate::Visibility::default());
    assert!(!s.is_dirty());
    run(&mut s, "file.save", json!({}));
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(saved.get("visibility").is_none());

    run(&mut s, "browser.visibility", json!({"visible":false,"items":["Base"]}));
    run(&mut s, "file.save", json!({}));
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["visibility"]["hidden_bodies"], json!(["Base"]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Command names for linking another design are a proposal (#533); adjust them to the real API.
const INSERT_DESIGN: &str = "component.insert_design";
const UPDATE_LINKS: &str = "component.update_links";

fn saved_box_design(path: &std::path::Path, height: f64) {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path}));
}

#[test]
fn a_linked_design_brings_its_bodies_in_and_follows_edits_to_the_part_file() {
    let dir = std::env::temp_dir().join(format!("solidcraft-linked-design-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("plate.solidcraft");
    // Given a part saved in its own design: a 10 x 20 x 30 plate.
    saved_box_design(&part, 30.0);
    // When an assembly inserts it as a linked component, the plate's body is in the assembly.
    let mut assembly = Session::default();
    let inserted = assembly.execute(INSERT_DESIGN, &json!({"path": part, "translate": [50, 0, 0]}));
    let inserted = inserted.unwrap_or_else(|e| panic!("{INSERT_DESIGN}: {e}"));
    let occurrence = inserted["occurrence"].as_u64().unwrap_or_else(|| panic!("no occurrence in {inserted}"));
    let measured = run(&mut assembly, "occurrence.properties", json!({"occurrence": occurrence, "path": [occurrence]}));
    near(&measured["total"]["volume_mm3"], 6000.0);
    near(&measured["total"]["center_of_mass"][0], 55.0);
    // When the part is edited (30 -> 45 tall) and saved again, updating the links follows it.
    saved_box_design(&part, 45.0);
    run(&mut assembly, UPDATE_LINKS, json!({}));
    let measured = run(&mut assembly, "occurrence.properties", json!({"occurrence": occurrence, "path": [occurrence]}));
    near(&measured["total"]["volume_mm3"], 9000.0);
    near(&measured["total"]["center_of_mass"][0], 55.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #5679: a linked part's bodies come from its design file, so a cut or join from the top level
/// on a sketch on its face is refused with the reason, and the plate stays as the file has it.
#[test]
fn a_cut_or_join_from_the_top_level_into_a_linked_part_is_refused() {
    let dir = std::env::temp_dir().join(format!("solidcraft-linked-cut-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("plate.solidcraft");
    saved_box_design(&part, 30.0);
    let mut s = Session::default();
    run(&mut s, INSERT_DESIGN, json!({"path": part, "translate": [50, 0, 0]}));
    let _ = std::fs::remove_dir_all(&dir);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [55, 10, 30]}, "project_edges": false}));
    let plane = s
        .doc
        .features
        .iter()
        .rev()
        .find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { plane, .. }, .. } => Some(*plane),
            _ => None,
        })
        .unwrap();
    let c = plane.to_local(cad_values::Vec3::new(55.0, 10.0, 30.0));
    run(&mut s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    let features = s.doc.features.len();
    for (operation, distance) in [("cut", -5), ("join", 5)] {
        let refused = s.execute("solid.extrude", &json!({"distance": distance, "operation": operation})).unwrap_err().to_string();
        assert!(refused.contains("`Plate`") && refused.contains("linked to a design file"), "{operation}: {refused}");
    }
    assert_eq!(s.doc.features.len(), features);
    let volume = run(&mut s, "inspect.measure", json!({"bodies": ["Plate"]}))["total"]["volume_mm3"].clone();
    near(&volume, 6000.0);
}

/// #5679 for a revolve from a fixed face, which keeps no attachment: a cut or join from the top
/// level into the linked part's face is refused the same way, and the plate stays.
#[test]
fn a_fixed_face_revolve_from_the_top_level_into_a_linked_part_is_refused() {
    let dir = std::env::temp_dir().join(format!("solidcraft-linked-revolve-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("plate.solidcraft");
    saved_box_design(&part, 30.0);
    let mut s = Session::default();
    run(&mut s, INSERT_DESIGN, json!({"path": part, "translate": [50, 0, 0]}));
    let _ = std::fs::remove_dir_all(&dir);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let features = s.doc.features.len();
    for operation in ["cut", "join"] {
        let refused = s
            .execute(
                "solid.revolve",
                &json!({"face": [55, 10, 30], "fixed": true, "axis": {"origin": [50, 0, 30], "dir": [0, 1, 0]},
                        "angle": "180 deg", "direction": "symmetric", "operation": operation}),
            )
            .unwrap_err()
            .to_string();
        assert!(refused.contains("`Plate`") && refused.contains("linked to a design file"), "{operation}: {refused}");
    }
    assert_eq!(s.doc.features.len(), features);
    let volume = run(&mut s, "inspect.measure", json!({"bodies": ["Plate"]}))["total"]["volume_mm3"].clone();
    near(&volume, 6000.0);
}

/// A fixed-face cut from a linked sibling's face changes only the active component's bodies, so
/// the link does not refuse it.
#[test]
fn a_fixed_face_revolve_cut_from_a_linked_siblings_face_cuts_the_active_component() {
    let dir = std::env::temp_dir().join(format!("solidcraft-linked-sibling-revolve-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("plate.solidcraft");
    saved_box_design(&part, 30.0);
    let mut s = Session::default();
    run(&mut s, INSERT_DESIGN, json!({"path": part, "translate": [50, 0, 0]}));
    let _ = std::fs::remove_dir_all(&dir);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "A", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 25, "body_name": "Base"}));
    run(
        &mut s,
        "solid.revolve",
        json!({"face": [55, 10, 30], "fixed": true, "axis": {"origin": [50, 0, 30], "dir": [0, 1, 0]},
               "angle": "180 deg", "direction": "symmetric", "operation": "cut"}),
    );
    let base = run(&mut s, "inspect.measure", json!({"bodies": ["Base"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(base < 100.0 * 20.0 * 25.0 - 1.0, "Base was not cut: {base}");
    let plate = run(&mut s, "inspect.measure", json!({"bodies": ["Plate"]}))["total"]["volume_mm3"].clone();
    near(&plate, 6000.0);
}

/// The compact list counts what a component holds and leaves out identity transforms; the full
/// list stays as it was.
#[test]
fn compact_component_list_counts_and_skips_identity_transforms() {
    let mut s = Session::default();
    let (component, first) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    let full = run(&mut s, "component.list", json!({}));
    let block = |l: &Value| l["components"].as_array().unwrap().iter().find(|c| c["id"] == component).unwrap().clone();
    assert_eq!(block(&full)["bodies"], json!(["Cube"]));
    assert!(block(&full)["occurrences"].as_array().unwrap().iter().all(|o| o["transform"].is_array()));
    let compact = run(&mut s, "component.list", json!({"compact": true}));
    let b = block(&compact);
    assert_eq!((&b["bodies"], &b["features"], &b["sketches"]), (&json!(1), &json!(1), &json!(0)), "{b}");
    let placed = |id: u64| b["occurrences"].as_array().unwrap().iter().find(|o| o["id"] == id).unwrap().clone();
    assert!(placed(first).get("transform").is_none(), "{b}");
    assert_eq!(placed(second)["transform"][3][0], 20.0, "{b}");
    let root = compact["components"].as_array().unwrap().iter().find(|c| c["id"] == 0).unwrap().clone();
    assert_eq!(root["children"], json!([first, second]), "{root}");
    // Body names on request.
    assert_eq!(block(&run(&mut s, "component.list", json!({"compact": true, "bodies": true})))["bodies"], json!(["Cube"]));
}

/// Each component lists only what it holds, in timeline order: its bodies, features and
/// sketches, its own occurrences and the occurrences inside it, through nested components.
#[test]
fn component_list_gives_each_component_only_its_own_contents() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "name": "Base", "body_name": "Base"}));
    let (arm, arm_first) = created(&mut s, "Arm");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arm sketch"}));
    run(&mut s, "solid.box", json!({"corner": [0, 20, 0], "length": 2, "width": 2, "height": 2, "name": "Lug", "body_name": "Lug"}));
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "parent": arm, "parent_path": [arm_first]}));
    let (pin, pin_first) = (pin["component"].as_u64().unwrap(), pin["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"corner": [0, 40, 0], "length": 1, "width": 1, "height": 1, "name": "Shank", "body_name": "Shank"}));
    run(&mut s, "solid.box", json!({"corner": [0, 50, 0], "length": 1, "width": 1, "height": 1, "name": "Head", "body_name": "Head"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let arm_second = run(&mut s, "occurrence.copy", json!({"component": arm, "translate": [30, 0, 0]}))["occurrence"].as_u64().unwrap();
    let list = run(&mut s, "component.list", json!({}));
    let of = |id: u64| list["components"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    let ids = |v: &Value| v.as_array().unwrap().iter().map(|o| o["id"].as_u64().unwrap()).collect::<Vec<_>>();
    let (root, arm_node, pin_node) = (of(0), of(arm), of(pin));
    assert_eq!((&root["bodies"], &root["features"], &root["sketches"]), (&json!(["Base"]), &json!(["Base"]), &json!([])), "{root}");
    assert_eq!(ids(&root["children"]), vec![arm_first, arm_second], "{root}");
    assert_eq!(
        (&arm_node["bodies"], &arm_node["features"], &arm_node["sketches"]),
        (&json!(["Lug"]), &json!(["Lug"]), &json!(["Arm sketch"])),
        "{arm_node}"
    );
    assert_eq!((ids(&arm_node["occurrences"]), ids(&arm_node["children"])), (vec![arm_first, arm_second], vec![pin_first]), "{arm_node}");
    assert_eq!((&pin_node["bodies"], &pin_node["features"]), (&json!(["Shank", "Head"]), &json!(["Shank", "Head"])), "{pin_node}");
    assert_eq!((ids(&pin_node["occurrences"]), ids(&pin_node["children"])), (vec![pin_first], vec![]), "{pin_node}");
}

/// A script's 3x4 placement matrix (rotation rows, then the translation column) moves an
/// occurrence exactly as the same turn and move given as an axis, an angle and a translation.
#[test]
fn matrix_move_turns_a_quarter_and_moves() {
    let mut s = Session::default();
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1}));
    // 90 degrees about Z, then (10, 20, 30): (x, y, z) goes to (10 - y, 20 + x, 30 + z).
    let r = run(&mut s, "occurrence.move", json!({"occurrence": occ, "matrix": [0, -1, 0, 10, 1, 0, 0, 20, 0, 0, 1, 30]}));
    let t = &r["transform"];
    for (col, expected) in [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [10.0, 20.0, 30.0, 1.0]].iter().enumerate() {
        for (row, x) in expected.iter().enumerate() {
            near(&t[col][row], *x);
        }
    }
    // The box's centre (1, 0.5, 0.5) lands at (9.5, 21, 30.5).
    let props = run(&mut s, "occurrence.properties", json!({"occurrence": occ}));
    for (i, x) in [9.5, 21.0, 30.5].into_iter().enumerate() {
        near(&props["total"]["center_of_mass"][i], x);
    }
    // The same as axis/angle/translate, and the 4x4 form as rows says the same.
    let mut other = Session::default();
    let (_, o2) = created(&mut other, "Block");
    let r2 = run(&mut other, "occurrence.move", json!({"occurrence": o2, "axis": [0, 0, 1], "angle": "90 deg", "translate": [10, 20, 30]}));
    let mut rows = Session::default();
    let (_, o3) = created(&mut rows, "Block");
    let r3 = run(&mut rows, "occurrence.move", json!({"occurrence": o3, "matrix": [[0, -1, 0, 10], [1, 0, 0, 20], [0, 0, 1, 30], [0, 0, 0, 1]]}));
    for col in 0..4 {
        for row in 0..4 {
            near(&r2["transform"][col][row], t[col][row].as_f64().unwrap());
            near(&r3["transform"][col][row], t[col][row].as_f64().unwrap());
        }
    }
}

/// #3223, #2872: a STEP assembly whose part sits two levels down, each level placed, opened and
/// stood up. With the imported root active, as Open leaves it, or the top level, a circle sketched
/// on the part's top face cuts it through, reads as a Cut dragged in and a Join dragged out, and
/// joins it in one piece instead of starting a body of the active component's own.
#[test]
fn a_stood_up_nested_step_part_is_cut_and_joined_from_its_face() {
    let dir = std::env::temp_dir().join(format!("solidcraft-nested-stood-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("nested.step");
    let mut src = Session::default();
    let (_, carrier) = created(&mut src, "Carrier");
    let (part, nested) = created(&mut src, "Nested Part");
    run(&mut src, "solid.box", json!({"length": 40, "width": 24, "height": 10, "body_name": "NestedBlock"}));
    run(&mut src, "occurrence.move", json!({"occurrence": carrier, "translate": [12, 7, 5], "axis": [0, 0, 1], "angle": "30 deg"}));
    run(&mut src, "occurrence.move", json!({"occurrence": nested, "translate": [3, 11, 2], "axis": [0, 1, 0], "angle": "20 deg"}));
    // The middle of the top face, in the file's frame: the imported root's.
    let top = solidcraft_doc::apply_point(&src.doc.component_transform(part), cad_values::Vec3::new(20.0, 12.0, 10.0));
    run(&mut src, "file.export", json!({"path": path, "format": "step"}));

    // #5679: the same from the top level, where the part is two moved and turned levels down
    // (#5678 was this cut silently doing nothing; `auto` read it as a new body).
    for top_level in [false, true] {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path, "up": "y"}));
        let at = solidcraft_doc::apply_point(&s.doc.component_transform(s.active_component), top);
        if top_level {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        // The sketch is in the active component's frame: the imported root's, or the world's.
        let local = if top_level { at } else { top };
        run(&mut s, "sketch.create", json!({"plane": {"face": [at.x, at.y, at.z]}, "project_edges": false}));
        let centre = s
            .doc
            .features
            .iter()
            .rev()
            .find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { plane, .. }, .. } => Some(plane.to_local(local)),
                _ => None,
            })
            .unwrap();
        run(&mut s, "sketch.circle.center", json!({"center": [centre.x, centre.y], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(crate::auto_operation(&s, &json!({"distance": -5})).unwrap(), Some("cut"), "top level {top_level}");
        assert_eq!(crate::auto_operation(&s, &json!({"distance": 5})).unwrap(), Some("join"), "top level {top_level}");
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["NestedBlock"]}))["total"]["volume_mm3"].as_f64().unwrap();
        let block = 40.0 * 24.0 * 10.0;
        let hole = std::f64::consts::PI * 3.0 * 3.0;

        // The circle is measured as faceted: within a thousandth of what it removes or adds.
        for operation in ["cut", "auto"] {
            run(&mut s, "solid.extrude", json!({"distance": -20, "operation": operation}));
            assert!((block - volume(&mut s) - hole * 10.0).abs() < 1e-3 * hole * 10.0, "{top_level} {operation}: {}", volume(&mut s));
            run(&mut s, "edit.undo", json!({}));
        }
        for operation in ["join", "auto"] {
            run(&mut s, "solid.extrude", json!({"distance": 5, "operation": operation}));
            let st = s.model.state();
            assert_eq!(st.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["NestedBlock"], "{top_level} {operation}");
            assert_eq!(st.body("NestedBlock").map(|b| b.body.shell_count()), Some(1), "{top_level} {operation}");
            assert!((volume(&mut s) - block - hole * 5.0).abs() < 1e-3 * hole * 5.0, "{top_level} {operation}: {}", volume(&mut s));
            run(&mut s, "edit.undo", json!({}));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A rotation that is one only up to rounding is orthonormalised; a scale, a shear or a mirror
/// is refused with the reason, and the occurrence stays where it was.
#[test]
fn matrix_move_orthonormalises_rounding_and_refuses_what_is_not_rigid() {
    let mut s = Session::default();
    let (_, occ) = created(&mut s, "Block");
    let (sin, cos) = 30f64.to_radians().det_sin_cos();
    let e = 3e-10;
    let nearly = json!([cos + e, -sin, 0, 5, sin, cos - e, e, 0, 0, -e, 1.0 + e, 0]);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": occ, "matrix": nearly, "space": "world"}));
    let m: solidcraft_doc::Mat = serde_json::from_value(r["transform"].clone()).unwrap();
    for i in 0..3 {
        for j in 0..3 {
            let dot: f64 = (0..3).map(|k| m[i][k] * m[j][k]).sum();
            assert!((dot - f64::from(u8::from(i == j))).abs() < 1e-15, "column {i}·{j} = {dot}");
        }
    }
    assert!((m[0][0] - cos).abs() < 1e-9 && (m[0][1] - sin).abs() < 1e-9 && (m[3][0] - 5.0).abs() < 1e-12, "{m:?}");

    let before = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().transform;
    let refused = |s: &mut Session, p: Value| s.execute("occurrence.move", &p).unwrap_err().to_string();
    let scaled = refused(&mut s, json!({"occurrence": occ, "matrix": [1.001, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]}));
    assert!(scaled.contains("not rigid") && scaled.contains("2.00"), "{scaled}");
    let sheared = refused(&mut s, json!({"occurrence": occ, "matrix": [1, 0.01, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]}));
    assert!(sheared.contains("not rigid"), "{sheared}");
    let mirrored = refused(&mut s, json!({"occurrence": occ, "matrix": [-1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]}));
    assert!(mirrored.contains("solid.mirror"), "{mirrored}");
    let projective = refused(&mut s, json!({"occurrence": occ, "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0.5, 0, 0, 1]}));
    assert!(projective.contains("fourth row"), "{projective}");
    // A looser tolerance is the caller's to ask for, up to 1e-3.
    let rounded = json!([0.866, -0.5, 0, 0, 0.5, 0.866, 0, 0, 0, 0, 1, 0]);
    assert!(refused(&mut s, json!({"occurrence": occ, "matrix": rounded})).contains("not rigid"));
    for p in [
        json!({"occurrence": occ, "matrix": rounded, "tolerance": 1}),
        json!({"occurrence": occ, "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], "translate": [1, 0, 0]}),
        json!({"occurrence": occ, "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0], "translate": [1, 0, 0]}),
        json!({"occurrence": occ, "matrix": [1, 0, 0, 1e12, 0, 1, 0, 0, 0, 0, 1, 0]}),
        json!({"occurrence": occ, "matrix": [[1, 0, 0, 0], [0, 1, 0, 0]]}),
        json!({"occurrence": occ, "matrix": "identity"}),
        json!({"occurrence": occ, "matrix": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}),
    ] {
        assert!(s.execute("occurrence.move", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().transform, before);
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "matrix": rounded, "tolerance": 1e-3}));
}

/// #3383: a combine across components meets the tool where it is shown, not where its numbers
/// would be in the target's own frame. The plate in a component turned a quarter about X sits at
/// y -10..0, z -20..20; the boss in the root overlaps it by 10 x 5 x 5. The reverse (a peg in the
/// turned component cut from a root plate) removes 10 x 10 x 5 of it, not 10 x 10 x 10.
#[test]
fn combine_across_a_turned_occurrence_meets_the_tool_where_it_is_shown() {
    let volume = |s: &Session, name: &str| s.model.state().body(name).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).unwrap_or(0.0);
    let turned = |s: &mut Session, body: Value| {
        created(s, "Part");
        run(s, "solid.box", body);
        run(s, "component.activate", json!({"component": "root"}));
        run(s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg"}));
        run(s, "component.capture_position", json!({}));
    };
    let mut s = Session::default();
    turned(&mut s, json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, -25], "operation": "new", "body_name": "Boss"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Boss"]}));
    assert_eq!(s.model.state().body("Plate").map(|b| b.body.shell_count()), Some(1));
    let want = 40.0 * 40.0 * 10.0 + 10.0 * 10.0 * 10.0 - 10.0 * 5.0 * 5.0;
    assert!((volume(&s, "Plate") - want).abs() < 1e-6 * want, "{} vs {want}", volume(&s, "Plate"));

    let mut s = Session::default();
    turned(&mut s, json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, 0], "body_name": "Peg"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "operation": "new", "body_name": "Base"}));
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Peg"], "operation": "cut"}));
    let want = 40.0 * 40.0 * 10.0 - 10.0 * 10.0 * 5.0;
    assert!((volume(&s, "Base") - want).abs() < 1e-6 * want, "{} vs {want}", volume(&s, "Base"));
}

/// A second placement added before an existing Combine must survive editing the Combine (#31404).
#[test]
fn editing_combine_consumes_only_the_original_tool_placement() {
    for later in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60,"width":40,"height":10,"body_name":"Base"}));
        let tool = run(
            &mut s,
            "solid.box",
            json!({"length":20,"width":20,"height":5,"corner":[5,5,5],"operation":"new_component","component_name":"Part","body_name":"Tool"}),
        );
        let params = json!({"target":"Base","tools":["Tool"],"operation":"cut","keep_tools":false});
        let combine = run(&mut s, "solid.combine", params.clone())["feature"].as_u64().unwrap();
        if later {
            // The later feature already owns the name the copy would normally take.
            run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[100,100,0],"operation":"new","body_name":"Tool (2)"}));
        }
        run(&mut s, "timeline.roll_to", json!({"feature":tool["feature"]}));
        // Only a copy made for the edit can use the part at this point in history.
        let error = s.execute("component.paste_new", &json!({"component":"Part"})).unwrap_err();
        assert!(error.to_string().contains("move the timeline marker to the end"), "{error}");
        let copy = run(&mut s, "occurrence.copy", json!({"component":"Part","translate":[40,0,0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "timeline.roll_to", json!({"position":"end"}));
        run(&mut s, "timeline.redefine", json!({"feature":combine,"command":"solid.combine","params":params}));

        let state = s.model.state();
        let copied = if later { "Tool (3)" } else { "Tool (2)" };
        assert!(s.model.state_before(combine).body(copied).is_some());
        assert!(state.body(copied).is_none());
        assert_eq!(state.body("Tool (2)").is_some(), later);
        assert_eq!(state.bodies.len(), if later { 3 } else { 2 });
        assert!(s.model.result(combine).unwrap().error.is_none());
        let base = solidcraft_kernel::measure(&state.body("Base").unwrap().body).unwrap();
        near(&json!(base.volume), 60.0 * 40.0 * 10.0 - 20.0 * 20.0 * 5.0);
        let frames = s.doc.body_frames_with_source(&state);
        let tools: Vec<_> = frames.iter().filter(|f| f.1 == "Tool").collect();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].3, [copy]);
        near(&json!(tools[0].4[3][0]), 40.0);
    }
}

/// #20040: a combine with tools from several placements of one component cuts at each of them,
/// not at the component's first placement. Drill holds a 10 x 10 x 5 bit; its copies at x, y 20
/// and 60 each take 500 from the top of a 100 x 100 x 10 board, the first placement (at the
/// corner) none. Renaming the component keeps both holes; moving one copy off the board takes its
/// hole with it.
#[test]
fn combine_with_tools_of_several_placements_cuts_at_each() {
    let volume = |s: &Session| s.model.state().body("Board").map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).unwrap_or(0.0);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "Board"}));
    created(&mut s, "Drill");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-50, -50, 5], "body_name": "Bit"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Drill", "translate": [70, 70, 0]}));
    run(&mut s, "occurrence.copy", json!({"component": "Drill", "translate": [110, 110, 0]}));
    let r = run(&mut s, "solid.combine", json!({"target": "Board", "tools": ["Bit (Drill:2)", "Bit (Drill:3)"], "operation": "cut"}));
    near(&json!(volume(&s)), 100_000.0 - 2.0 * 500.0);
    // A placement's tool is not taken away: that would take the bit from every placement.
    let warning = s.model.result(r["feature"].as_u64().unwrap()).unwrap().warning.clone().unwrap_or_default();
    assert!(warning.contains("`Bit (Drill:2)` is kept: it is a placement of `Bit`"), "{warning}");
    // Renaming the component renames its placements (`Tool:2`); the combine follows them.
    run(&mut s, "component.rename", json!({"component": "Drill", "name": "Tool"}));
    near(&json!(volume(&s)), 100_000.0 - 2.0 * 500.0);
    // So it does when one placement gets a name of its own (#33891).
    run(&mut s, "occurrence.rename", json!({"occurrence": "Tool:2", "name": "Upper hole"}));
    near(&json!(volume(&s)), 100_000.0 - 2.0 * 500.0);
    run(&mut s, "occurrence.move", json!({"occurrence": "Tool:3", "space": "world", "translate": [100, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    near(&json!(volume(&s)), 100_000.0 - 500.0);
}

/// #3383: a feature joining into a body of another, placed component draws its tool where the
/// tool is shown, as Combine does. Part is moved 100 mm along x, so its 10 mm cubes sit at x 100..110
/// and 120..130; a box and an extrude drawn from the root over each add 4 x 4 x 5 to it in one
/// piece, not a separate lump 100 mm further on. A through-all cut is as long as the target is
/// far where it is shown.
#[test]
fn joins_into_a_moved_occurrence_meet_the_tool_where_it_is_shown() {
    let volume = |s: &Session, name: &str| s.model.state().body(name).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).unwrap_or(0.0);
    let mut s = Session::default();
    created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "B"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 15, "corner": [103, 3, 0], "operation": "join", "targets": ["A"]}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [123, 3], "p1": [127, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 15, "operation": "join", "targets": ["B"]}));
    let want = 10.0 * 10.0 * 10.0 + 4.0 * 4.0 * 5.0;
    for b in ["A", "B"] {
        assert_eq!(s.model.state().body(b).map(|b| b.body.shell_count()), Some(1), "{b}");
        assert!((volume(&s, b) - want).abs() < 1e-6 * want, "{b}: {} vs {want}", volume(&s, b));
    }

    // Through all reaches the target where it is shown: Part moved 100 mm along x and up, a cut
    // drawn on the root's XY plane goes 100 mm up through its cube, not 10 mm.
    let mut s = Session::default();
    created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "C"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 100]}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [103, 3], "p1": [107, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"through_all": true, "operation": "cut", "targets": ["C"]}));
    let want = 10.0 * 10.0 * 10.0 - 4.0 * 4.0 * 10.0;
    assert!((volume(&s, "C") - want).abs() < 1e-6 * want, "C: {} vs {want}", volume(&s, "C"));
}

#[test]
fn component_delete_removes_joints_to_its_occurrences_and_undo_restores_them() {
    let mut s = Session::default();
    for (name, corner) in [("Arm", [20, -2, -2]), ("Kept", [-2, 20, -2])] {
        run(&mut s, "component.activate", json!({"component": 0}));
        created(&mut s, name);
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": corner}));
    }
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": "Arm", "point": [0,0,0]}, "name": "Pivot"}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": "Kept", "point": [0,0,0]}, "name": "Held"}),
    );
    let arm = s.doc.find_component("Arm").unwrap();
    let before = s.doc.clone();

    let reply = run(&mut s, "component.delete", json!({"component": "Arm"}));
    let features: Vec<u64> = before.features.iter().filter(|f| f.component == arm).map(|f| f.id).collect();
    assert_eq!(reply, json!({"deleted": [arm], "features": features}));
    let joints: Vec<&str> = s.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(joints, ["Held"]);
    run(&mut s, "joint.list", json!({}));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before);
}

/// The stood-up nested STEP part of `a_stood_up_nested_step_part_is_cut_and_joined_from_its_face`,
/// opened with its imported root active, and a sketch on the part's top face. Returns the
/// session, the sketch, the middle of the top face in the root's frame, the face's outward
/// normal and that middle in the sketch's coordinates.
fn nested_part_face_sketch() -> (Session, u64, cad_values::Vec3, cad_values::Vec3, cad_values::Vec2) {
    let dir = std::env::temp_dir().join(format!("solidcraft-nested-scope-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("nested.step");
    let mut src = Session::default();
    let (_, carrier) = created(&mut src, "Carrier");
    let (part, nested) = created(&mut src, "Nested Part");
    run(&mut src, "solid.box", json!({"length": 40, "width": 24, "height": 10, "body_name": "NestedBlock"}));
    run(&mut src, "occurrence.move", json!({"occurrence": carrier, "translate": [12, 7, 5], "axis": [0, 0, 1], "angle": "30 deg"}));
    run(&mut src, "occurrence.move", json!({"occurrence": nested, "translate": [3, 11, 2], "axis": [0, 1, 0], "angle": "20 deg"}));
    let top = solidcraft_doc::apply_point(&src.doc.component_transform(part), cad_values::Vec3::new(20.0, 12.0, 10.0));
    run(&mut src, "file.export", json!({"path": path, "format": "step"}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path, "up": "y"}));
    let _ = std::fs::remove_dir_all(&dir);
    let at = solidcraft_doc::apply_point(&s.doc.component_transform(s.active_component), top);
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [at.x, at.y, at.z]}, "project_edges": false}))["sketch"].as_u64().unwrap();
    let Some(solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { plane, .. }, .. }) =
        s.doc.feature(sketch).map(|f| &f.kind)
    else {
        panic!("a sketch on the face")
    };
    let (normal, centre) = (plane.normal(), plane.to_local(top));
    (s, sketch, top, normal, centre)
}

/// After a feature from the nested part's face: still one body, in one piece, `change` mm³
/// bigger than the 40 × 24 × 10 block (within a thousandth: round profiles are faceted).
fn assert_block_changed_by(s: &mut Session, change: f64) {
    let st = s.model.state();
    assert_eq!(st.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["NestedBlock"]);
    assert_eq!(st.body("NestedBlock").map(|b| b.body.shell_count()), Some(1));
    let volume = run(s, "inspect.measure", json!({"bodies": ["NestedBlock"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 9600.0 - change).abs() < 1e-3 * change.abs(), "{volume}");
}

/// #3223 for Revolve: a ring revolved about a line on the nested part's face, with the imported
/// root active, joins the part (the half above the face) instead of starting a body of its own.
#[test]
fn a_revolve_from_a_nested_step_parts_face_joins_it() {
    let (mut s, _, _, _, c) = nested_part_face_sketch();
    let axis = run(&mut s, "sketch.line", json!({"points": [[c.x, c.y - 5.0], [c.x, c.y + 5.0]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [c.x + 1.0, c.y - 2.0], "p1": [c.x + 3.0, c.y + 2.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": axis, "angle": "360 deg", "operation": "join"}));
    assert_block_changed_by(&mut s, std::f64::consts::PI * (9.0 - 1.0) * 4.0 / 2.0);
}

/// The tools that turn about a construction axis.
const TURNING_TOOLS: [&str; 4] = ["solid.revolve", "surface.revolve", "solid.coil", "solid.pattern.circular"];

/// A root construction axis `Pole` along Z at x = 100, and a part placed at the origin and at
/// x = 100, active in its second placement: (session, part, first placement, second placement).
fn pole_and_part_in_its_second_placement() -> (Session, u64, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [100, 0, 0]}, "b": {"point": [100, 0, 10]}, "name": "Pole"}));
    let made = run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
    let (part, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [100, 0, 0], "move_grounded": true}));
    run(&mut s, "component.activate", json!({"component": part, "occurrence": second}));
    (s, part, first, second)
}

/// What `tool` works on, `x` to `x` + 10 mm from the active component's Z axis: a square of 10 mm in
/// the XZ plane, for a pattern a body of the same name extruded 5 mm from it.
fn draw(s: &mut Session, tool: &str, name: &str, x: i32) {
    let sketch = if tool == "solid.pattern.circular" { format!("{name} square") } else { name.into() };
    let sketch = run(s, "sketch.create", json!({"plane": "XZ", "name": sketch}))["sketch"].clone();
    run(s, "sketch.line", json!({"points": [[x, 0], [x + 10, 0], [x + 10, 10], [x, 10], [x, 0]]}));
    run(s, "sketch.finish", json!({}));
    if tool == "solid.pattern.circular" {
        run(s, "solid.extrude", json!({"sketch": sketch, "distance": 5, "operation": "new", "name": name, "body_name": name}));
    }
}

/// A profile 10 to 20 mm from the active component's Z axis turned about the axis `Pole` with
/// `tool` as the feature `Turn`.
fn turn_about_pole(s: &mut Session, tool: &str) {
    draw(s, tool, "Profile", 10);
    run(s, tool, turn_params(tool, "Profile", "Pole"));
}

/// `Turn`: `tool` with what was drawn as `of` about `axis`.
fn turn_params(tool: &str, of: &str, axis: &str) -> Value {
    match tool {
        "solid.coil" => json!({"sketch": of, "axis": axis, "pitch": 15, "revolutions": 2, "operation": "new", "name": "Turn"}),
        "surface.revolve" => json!({"sketch": of, "axis": axis, "angle": "360 deg", "name": "Turn"}),
        "solid.pattern.circular" => json!({"bodies": [of], "axis": axis, "count": 4, "name": "Turn"}),
        _ => json!({"sketch": of, "axis": axis, "angle": "360 deg", "operation": "new", "name": "Turn"}),
    }
}

/// Edits `Turn` to `params` in the placement that is active.
fn edit_turn(s: &mut Session, tool: &str, params: Value) {
    run(s, "timeline.redefine", json!({"feature": "Turn", "command": tool, "params": params}));
}

/// How far the measured `bodies` reach along the world axis `axis`, 0 to 2: the least and the most.
fn reach(bodies: &[Value], axis: usize) -> [f64; 2] {
    let end = |end: &str| bodies.iter().map(move |b| b["bbox"][end][axis].as_f64().unwrap()).collect::<Vec<_>>();
    [end("min").into_iter().fold(f64::MAX, f64::min), end("max").into_iter().fold(f64::MIN, f64::max)]
}

/// The bodies as they are measured, reaching from `x[0]` to `x[1]`, each as wide as `width` says.
fn assert_reach(s: &mut Session, count: usize, x: [f64; 2], width: Option<f64>, what: &str) {
    let measured = run(s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), count, "{what}");
    let near = |found: f64, to: f64| (found - to).abs() < 0.01;
    let found = reach(bodies, 0);
    assert!(near(found[0], x[0]) && near(found[1], x[1]), "{what}: {found:?}, not {x:?}");
    for b in bodies {
        let [min, max] = reach(std::slice::from_ref(b), 0);
        assert!(width.is_none_or(|width| near(max - min, width)), "{what}: {} mm wide, not {width:?}", max - min);
    }
}

/// Every placement of the part holds what [`turn_about_pole`] makes about a line at its own
/// x = `at`: the size of each placement's bodies, and how far they reach from the line. `placed`
/// is each placement's x. By Pappus, with the square's centre `r` from the line, a turn is
/// 2 pi r * 100 mm3, two turns of the coil are twice that, and the sides, 40 mm around, sweep
/// 2 pi r * 40 mm2. At x = 0 that is 9,424.78 mm3, 18,849.56 mm3 and 3,769.91 mm2, reaching 20 mm.
fn assert_turned_about(s: &mut Session, tool: &str, at: f64, placed: &[f64]) {
    use std::f64::consts::TAU;
    let (r, outer) = ((15.0 - at).abs(), (10.0 - at).abs().max((20.0 - at).abs()));
    let (key, size, copies) = match tool {
        "solid.coil" => ("volume_mm3", 2.0 * TAU * r * 100.0, 1),
        "surface.revolve" => ("area_mm2", TAU * r * 40.0, 1),
        "solid.pattern.circular" => ("volume_mm3", 10.0 * 10.0 * 5.0, 4),
        _ => ("volume_mm3", TAU * r * 100.0, 1),
    };
    let measured = run(s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    let found: Vec<(f64, [f64; 2])> = bodies.iter().map(|b| (b[key].as_f64().unwrap(), reach(std::slice::from_ref(b), 0))).collect();
    assert_eq!(found.len(), copies * placed.len(), "{tool}: {found:?}");
    for (measure, ..) in &found {
        assert!((measure - size).abs() < size * 1e-4, "{tool}: {key} {measure:.2}, not {size:.2}; (size, x) of the bodies: {found:.2?}");
    }
    let lines: Vec<f64> = placed.iter().map(|x| x + at).collect();
    let (left, right) = (lines.iter().copied().fold(f64::MAX, f64::min) - outer, lines.iter().copied().fold(f64::MIN, f64::max) + outer);
    let [min, max] = reach(bodies, 0);
    assert!(
        (min - left).abs() < 0.01 && (max - right).abs() < 0.01,
        "{tool}: x from {min:.2} to {max:.2}, not {left:.2} to {right:.2} ({outer} mm about the line)"
    );
    let radius = reach(bodies, 1)[1];
    assert!((radius - outer).abs() < 0.01, "{tool}: an outer radius of {radius:.2}, not {outer}");
}

/// What the feature `name` made reaches `outer` mm from the line at x = `at`, in the feature's own
/// frame: to the left and to both sides.
fn assert_made_about(s: &Session, name: &str, at: f64, outer: f64, what: &str) {
    let id = s.doc.find_feature(name).unwrap().id;
    let state = s.model.state();
    let made: Vec<_> = state.bodies.iter().filter(|b| b.feature == id).map(|b| b.body.outline_bounds()).collect();
    assert!(!made.is_empty(), "{what}: {:?}", s.model.result(id).unwrap().error);
    let least = |of: fn(&cad_values::Vec3) -> f64| made.iter().flat_map(|b| [of(&b.min), of(&b.max)]).fold(f64::MAX, f64::min);
    let found = [least(|p| p.x), least(|p| p.y), -least(|p| -p.y)];
    let near = found.iter().zip([at - outer, -outer, outer]).all(|(found, to)| (found - to).abs() < 0.01);
    assert!(near, "{what}: least x, least and most y {found:?}, not {outer} mm about {at}");
}

/// The placement the axis of `Turn` is kept with.
fn turn_path(s: &Session) -> Vec<u64> {
    s.doc.find_feature("Turn").unwrap().kind.placed_axis().unwrap().1.to_vec()
}

fn reopened(s: &Session) -> Session {
    Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// The first placement has the axis where it always did and keeps no path, and neither does a
/// placement of the part whose axis is its own. A design saved without the path, as each was
/// before #43496, builds as it did: about the axis as the first placement has it, 100 mm away. An edit
/// that picks the same axis keeps that; one to another axis and a second one back put it right.
#[test]
fn an_axis_picked_in_the_first_placement_or_saved_without_one_is_read_from_the_first() {
    for tool in TURNING_TOOLS {
        let (mut s, part, first, _) = pole_and_part_in_its_second_placement();
        run(&mut s, "component.activate", json!({"component": part, "occurrence": first}));
        turn_about_pole(&mut s, tool);
        assert_eq!(turn_path(&s), [0u64; 0], "{tool}");
        assert!(!s.doc.to_json().contains("author_path"), "{tool}");
        assert_turned_about(&mut s, tool, 100.0, &[0.0, 100.0]);

        let (mut s, part, _, second) = pole_and_part_in_its_second_placement();
        turn_about_pole(&mut s, tool);
        assert_eq!(turn_path(&s), [second], "{tool}");
        let saved = s.doc.to_json();
        let mut old: Value = serde_json::from_str(&saved).unwrap();
        let turn = old["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Turn").unwrap();
        for holder in ["axis", "axis_ref", "pattern"] {
            if let Some(holder) = turn.get_mut(holder).and_then(Value::as_object_mut) {
                holder.remove("author_path");
            }
        }
        let mut old = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
        assert_eq!(turn_path(&old), [0u64; 0], "{tool}");
        assert_turned_about(&mut old, tool, 100.0, &[0.0, 100.0]);
        run(&mut old, "component.activate", json!({"component": part, "occurrence": second}));
        edit_turn(&mut old, tool, turn_params(tool, "Profile", "Pole"));
        assert_eq!(turn_path(&old), [0u64; 0], "{tool}");
        assert_turned_about(&mut old, tool, 100.0, &[0.0, 100.0]);
        edit_turn(&mut old, tool, turn_params(tool, "Profile", "Z"));
        edit_turn(&mut old, tool, turn_params(tool, "Profile", "Pole"));
        assert_eq!(turn_path(&old), [second], "{tool}");
        assert_turned_about(&mut old, tool, 0.0, &[0.0, 100.0]);

        let mut s = pole_and_part_in_its_second_placement().0;
        run(&mut s, "timeline.rename", json!({"feature": "Pole", "name": "Far"}));
        run(&mut s, "construct.axis.two_points", json!({"a": {"point": [100, 0, 0]}, "b": {"point": [100, 0, 10]}, "name": "Pole"}));
        turn_about_pole(&mut s, tool);
        assert_eq!(turn_path(&s), [0u64; 0], "{tool}: the part's own axis");
        assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);
    }
}

/// What turns about the axis in the second placement is the same after the design is saved and
/// opened, or replayed from its script, and follows the axis and that placement, and not the first one.
#[test]
fn a_turn_in_the_second_placement_is_saved_and_follows_the_axis_and_its_placement() {
    for tool in TURNING_TOOLS {
        let (mut s, _, first, second) = pole_and_part_in_its_second_placement();
        turn_about_pole(&mut s, tool);
        run(&mut s, "component.activate", json!({"component": 0}));
        let script = run(&mut s, "timeline.export_script", json!({}))["script"].clone();
        let mut replayed = Session::default();
        replayed.run_script(&script).unwrap_or_else(|e| panic!("{tool}: {e}"));
        assert_turned_about(&mut replayed, tool, 0.0, &[0.0, 100.0]);
        let mut s = reopened(&s);
        assert_eq!(turn_path(&s), [second], "{tool}");
        assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);
        run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [5, 0, 0], "move_grounded": true}));
        assert_turned_about(&mut s, tool, -5.0, &[0.0, 105.0]);
        run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [-30, 0, 0], "move_grounded": true}));
        assert_turned_about(&mut s, tool, -5.0, &[-30.0, 105.0]);
        let to = json!({"a": {"point": [102, 0, 0]}, "b": {"point": [102, 0, 10]}});
        run(&mut s, "timeline.redefine", json!({"feature": "Pole", "command": "construct.axis.two_points", "params": to}));
        assert_turned_about(&mut s, tool, -3.0, &[-30.0, 105.0]);
        run(&mut s, "edit.undo", json!({}));
        assert_turned_about(&mut s, tool, -5.0, &[-30.0, 105.0]);
    }
}

/// The marks on a pattern's copies while it is edited from the first placement stand about the
/// axis as the pattern keeps it: at the copies of this placement, 100 mm beside the second's. So
/// does the handle of its total angle turn.
#[test]
fn the_marks_of_an_edited_pattern_stand_about_the_axis_it_keeps() {
    let handle_at = |s: &Session, params: &Value, editing: Option<u64>| {
        let guide = s.pattern_guide_for_edit("solid.pattern.circular", params, editing).unwrap();
        let Some(solidcraft_doc::PatternGuide::Turn(turn)) = guide else { panic!("{guide:?}") };
        cad_values::Vec3::new(turn.origin.x, turn.origin.y, 0.0)
    };
    let (mut s, part, first, second) = pole_and_part_in_its_second_placement();
    turn_about_pole(&mut s, "solid.pattern.circular");
    let id = s.doc.find_feature("Turn").unwrap().id;
    let params = turn_params("solid.pattern.circular", "Profile", "Pole");
    // The last is a pattern saved without the placement: the first has the axis 100 mm away.
    for (occurrence, x, kept) in [(second, 100.0, true), (first, 0.0, true), (second, 200.0, false)] {
        if !kept {
            s.doc_mut().feature_mut(id).unwrap().kind.placed_axis_mut().unwrap().1.clear();
            s.refresh();
        }
        run(&mut s, "component.activate", json!({"component": part, "occurrence": occurrence}));
        let info = s.pattern_marker_info_for_edit("solid.pattern.circular", &params, Some(id)).unwrap();
        assert!(info.markers.len() >= 3, "{info:?}");
        let axis = cad_values::Vec3::new(x, 0.0, 0.0);
        for at in info.markers.iter().flat_map(|marker| marker.positions) {
            let from_axis = cad_values::Vec3::new(at.x, at.y, 0.0).dist(axis);
            let ring = if kept { 10.0..=21.0 } else { 80.0..=91.0 };
            assert!(ring.contains(&from_axis), "{from_axis} mm from the axis at x = {x}");
        }
        let turned = handle_at(&s, &params, Some(id));
        assert!(turned.dist(axis) < 1e-6, "the handle turns about {turned:?}, not x = {x}");
    }
    // A block of the design, 10 to 20 mm from the axis, is copied where the axis is drawn.
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 5, "height": 10, "corner": [110, 0, 0], "operation": "new", "body_name": "Far"}));
    run(&mut s, "component.activate", json!({"component": part, "occurrence": second}));
    let params = turn_params("solid.pattern.circular", "Far", "Pole");
    let info = s.pattern_marker_info_for_edit("solid.pattern.circular", &params, None).unwrap();
    let ats: Vec<_> = info.markers.iter().flat_map(|marker| marker.positions).collect();
    assert!(ats.len() >= 3, "{info:?}");
    let spread = |of: &dyn Fn(&cad_values::Vec3) -> f64| {
        let all = ats.iter().map(of);
        all.clone().fold(f64::MIN, f64::max) - all.fold(f64::MAX, f64::min)
    };
    // The middles of the copies are 15.2 mm from the axis, a quarter turn apart.
    assert!(spread(&|at| at.x) < 42.0 && spread(&|at| at.y) < 42.0, "{ats:?}");
    let turned = handle_at(&s, &params, None);
    let from_axis: Vec<f64> = ats.iter().map(|at| cad_values::Vec3::new(at.x, at.y, 0.0).dist(turned)).collect();
    assert!(from_axis.iter().all(|r| (10.0..=21.0).contains(r)), "the handle turns about {turned:?}, {from_axis:?} mm from the copies");
    // One of the part's own body, before it is made.
    let turned = handle_at(&s, &turn_params("solid.pattern.circular", "Profile", "Pole"), None);
    assert!(turned.dist(cad_values::Vec3::new(100.0, 0.0, 0.0)) < 1e-6, "the handle turns about {turned:?}, not x = 100");
}

/// The placement the axis was picked in is deleted: `Turn` says that its axis is to be picked
/// again and makes nothing, rather than turn about the axis as another placement has it.
#[test]
fn a_turn_whose_placement_is_deleted_asks_for_its_axis_again() {
    for tool in TURNING_TOOLS {
        let (mut s, part, first, second) = pole_and_part_in_its_second_placement();
        turn_about_pole(&mut s, tool);
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "selection.delete", json!({"occurrences": [second]}));
        let id = s.doc.find_feature("Turn").unwrap().id;
        let error = s.model.result(id).unwrap().error.clone().unwrap_or_default();
        assert!(error.contains("the reference `Pole`"), "{tool}: {error:?}");
        assert!(!s.model.state().bodies.iter().any(|b| b.feature == id), "{tool}");
        // An edit that leaves the axis alone asks for it too.
        let set = match tool {
            "solid.coil" => json!({"pitch": 20}),
            "solid.pattern.circular" => json!({"pattern": {"count": 3}}),
            _ => json!({"angle": "180 deg"}),
        };
        let edited = s.execute("timeline.edit", &json!({"feature": "Turn", "set": set})).map_err(|e| e.to_string());
        assert!(edited.as_ref().is_err_and(|e| e.contains("the reference `Pole`")), "{tool}: {edited:?}");
        assert_eq!(turn_path(&s), [second], "{tool}");
        // Picked again, it is where the placement active then has it: the first, or a new one.
        let mut again = reopened(&s);
        run(&mut again, "component.activate", json!({"component": part, "occurrence": first}));
        edit_turn(&mut again, tool, turn_params(tool, "Profile", "Pole"));
        assert_eq!(turn_path(&again), [0u64; 0], "{tool}");
        assert_turned_about(&mut again, tool, 100.0, &[0.0]);
        let third = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": part, "occurrence": third}));
        edit_turn(&mut s, tool, turn_params(tool, "Profile", "Pole"));
        assert_eq!(turn_path(&s), [third], "{tool}");
        assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);
    }
}

/// The placement the axis was picked in is deleted: an edit of only the angle is refused, as the axis
/// is to be picked again, with a profile of the part and with one of the design. Picked again, axis
/// and profile are both read in the placement active then.
#[test]
fn an_edit_after_the_placement_is_deleted_reads_axis_and_profile_in_the_same_one() {
    for tool in ["solid.revolve", "surface.revolve"] {
        for of_design in [false, true] {
            let what = format!("{tool}, profile of the design: {of_design}");
            let (mut s, part, first, second) = pole_and_part_in_its_second_placement();
            if of_design {
                run(&mut s, "component.activate", json!({"component": 0}));
            }
            draw(&mut s, tool, "Profile", if of_design { 110 } else { 10 });
            run(&mut s, "component.activate", json!({"component": part, "occurrence": second}));
            run(&mut s, tool, turn_params(tool, "Profile", "Pole"));
            assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "selection.delete", json!({"occurrences": [second]}));
            let edited = s.execute("timeline.edit", &json!({"feature": "Turn", "set": {"angle": "180 deg"}}));
            let error = edited.map_err(|e| e.to_string());
            assert!(error.as_ref().is_err_and(|e| e.contains("the reference `Pole`")), "{what}: {error:?}");
            assert_eq!(turn_path(&s), [second], "{what}");
            let mut again = reopened(&s);
            run(&mut again, "component.activate", json!({"component": part, "occurrence": first}));
            edit_turn(&mut again, tool, turn_params(tool, "Profile", "Pole"));
            assert_eq!(turn_path(&again), [0u64; 0], "{what}");
            let (at, placed) = if of_design { (0.0, [100.0]) } else { (100.0, [0.0]) };
            assert_turned_about(&mut again, tool, at, &placed);
            // A new placement 200 mm along X, not where the deleted one was.
            let third = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [200, 0, 0]}))["occurrence"].as_u64().unwrap();
            run(&mut s, "component.activate", json!({"component": part, "occurrence": third}));
            edit_turn(&mut s, tool, turn_params(tool, "Profile", "Pole"));
            assert_eq!(turn_path(&s), [third], "{what}");
            let (at, placed) = if of_design { (0.0, [-100.0, 100.0]) } else { (-100.0, [0.0, 200.0]) };
            assert_turned_about(&mut s, tool, at, &placed);
        }
    }
}

/// The assembly placement a turn was made in is deleted, then its axis is changed between one of the
/// design and one of the assembly, which its other placement still has beside the part: axis and
/// profile, one of the design, are read in the same placement.
#[test]
fn an_edit_to_an_axis_of_another_owner_reads_the_profile_where_it_reads_the_axis() {
    for tool in ["solid.revolve", "surface.revolve"] {
        for (from, to, placed) in [("Pole", "Near", [0.0, 100.0]), ("Near", "Pole", [1100.0, 1200.0])] {
            let mut s = Session::default();
            run(&mut s, "construct.axis.two_points", json!({"a": {"point": [1100, 0, 0]}, "b": {"point": [1100, 0, 10]}, "name": "Pole"}));
            draw(&mut s, tool, "Profile", 1110);
            let (assembly, one) = created(&mut s, "Assembly");
            run(&mut s, "construct.axis.two_points", json!({"a": {"point": [100, 0, 0]}, "b": {"point": [100, 0, 10]}, "name": "Near"}));
            let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
            let (part, first) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
            let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
            run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [100, 0, 0], "move_grounded": true}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let two = run(&mut s, "occurrence.copy", json!({"component": assembly, "translate": [1000, 0, 0]}))["occurrence"].as_u64().unwrap();
            run(&mut s, "component.activate", json!({"component": part, "occurrence": second, "path": [two, second]}));
            run(&mut s, tool, turn_params(tool, "Profile", from));
            assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0, 1000.0, 1100.0]);
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "selection.delete", json!({"occurrences": [two]}));
            run(&mut s, "component.activate", json!({"component": part, "occurrence": first, "path": [one, first]}));
            edit_turn(&mut s, tool, turn_params(tool, "Profile", to));
            assert_turned_about(&mut s, tool, 0.0, &placed);
        }
    }
}

/// The axis is changed after its placement is deleted, while the assembly that holds the part, or
/// another part of it, is active in its second placement: axis and profile are both read in the
/// first, as with the design active.
#[test]
fn an_edit_with_another_component_active_reads_axis_and_profile_in_the_first_placement() {
    for tool in ["solid.revolve", "surface.revolve"] {
        for active in ["Assembly", "Side", "design"] {
            let mut s = Session::default();
            for (name, x) in [("Pole", 100), ("Far", 2100)] {
                run(&mut s, "construct.axis.two_points", json!({"a": {"point": [x, 0, 0]}, "b": {"point": [x, 0, 10]}, "name": name}));
            }
            let (assembly, _) = created(&mut s, "Assembly");
            draw(&mut s, tool, "Profile", 110);
            let [(part, inside), (side, beside)] = ["Part", "Side"].map(|name| {
                let made = run(&mut s, "component.create", json!({"name": name, "activate": false}));
                (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap())
            });
            run(&mut s, "occurrence.move", json!({"occurrence": inside, "translate": [100, 0, 0], "move_grounded": true}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let [two, three] = [1000, 2000]
                .map(|x| run(&mut s, "occurrence.copy", json!({"component": assembly, "translate": [x, 0, 0]}))["occurrence"].as_u64().unwrap());
            run(&mut s, "component.activate", json!({"component": part, "occurrence": inside, "path": [three, inside]}));
            run(&mut s, tool, turn_params(tool, "Profile", "Far"));
            assert_turned_about(&mut s, tool, 0.0, &[100.0, 1100.0, 2100.0]);
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "selection.delete", json!({"occurrences": [three]}));
            match active {
                "Assembly" => run(&mut s, "component.activate", json!({"component": assembly, "occurrence": two, "path": [two]})),
                "Side" => run(&mut s, "component.activate", json!({"component": side, "occurrence": beside, "path": [two, beside]})),
                _ => json!(null),
            };
            edit_turn(&mut s, tool, turn_params(tool, "Profile", "Pole"));
            assert_turned_about(&mut s, tool, 0.0, &[100.0, 1100.0]);
        }
    }
}

/// The handle of a pattern of components, or of the faces of a body, of the design turns about the
/// line that its copies are placed about, also from the part's second placement.
#[test]
fn the_handle_of_a_pattern_of_components_or_faces_turns_about_the_axis_of_its_copies() {
    let command = "solid.pattern.circular";
    let hole = std::f64::consts::PI * 2.0 * 2.0 * 10.0;
    for faces in [false, true] {
        let (mut s, part, _, second) = pole_and_part_in_its_second_placement();
        run(&mut s, "component.activate", json!({"component": 0}));
        let params = if faces {
            run(
                &mut s,
                "solid.box",
                json!({"length": 60, "width": 60, "height": 10, "corner": [70, -30, 0], "operation": "new", "body_name": "Plate"}),
            );
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 2, "height": 10, "base": [115, 0, 0], "axis": "Z", "operation": "cut", "targets": ["Plate"]}),
            );
            json!({"faces": [[117, 0, 5]], "axis": "Pole", "count": 4})
        } else {
            created(&mut s, "Block");
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 5, "height": 10, "corner": [110, 0, 0], "operation": "new", "body_name": "Block"}),
            );
            json!({"components": ["Block"], "axis": "Pole", "count": 4})
        };
        run(&mut s, "component.activate", json!({"component": part, "occurrence": second}));
        let guide = s.pattern_guide_for_edit(command, &params, None).unwrap();
        let Some(solidcraft_doc::PatternGuide::Turn(turn)) = guide else { panic!("{guide:?}") };
        assert!((turn.origin.x - 100.0).abs() < 1e-6 && turn.origin.y.abs() < 1e-6, "faces {faces}: {turn:?}");
        run(&mut s, command, params);
        run(&mut s, "component.activate", json!({"component": 0}));
        let measured = run(&mut s, "inspect.measure", json!({}));
        let bodies = measured["bodies"].as_array().unwrap();
        if faces {
            let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
            assert!((volume - (36_000.0 - 4.0 * hole)).abs() < 0.1, "four holes in the plate: {measured}");
        } else {
            assert_eq!(bodies.len(), 4, "{measured}");
            assert!(reach(bodies, 0)[0] > 79.0 && reach(bodies, 0)[1] < 121.0, "about x = 100: {measured}");
        }
    }
}

/// The part and the axis in an assembly that is placed twice: each placement of the assembly
/// has the axis beside the part alike. A part in it once is right without a path, and stays so
/// without the assembly's second placement. One in it twice is turned about the axis as its own
/// second placement has it, whichever placement of the assembly is left.
#[test]
fn an_axis_inside_an_assembly_placed_twice_is_the_one_beside_the_part() {
    for tool in TURNING_TOOLS {
        for twice in [false, true] {
            let mut s = Session::default();
            let (assembly, one) = created(&mut s, "Assembly");
            run(&mut s, "construct.axis.two_points", json!({"a": {"point": [100, 0, 0]}, "b": {"point": [100, 0, 10]}, "name": "Pole"}));
            let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
            let (part, mut inside) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
            if twice {
                inside = run(&mut s, "occurrence.copy", json!({"occurrence": inside}))["occurrence"].as_u64().unwrap();
            }
            run(&mut s, "occurrence.move", json!({"occurrence": inside, "translate": [100, 0, 0], "move_grounded": true}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let two = run(&mut s, "occurrence.copy", json!({"component": assembly, "translate": [1000, 0, 0]}))["occurrence"].as_u64().unwrap();
            run(&mut s, "component.activate", json!({"component": part, "occurrence": inside, "path": [two, inside]}));
            turn_about_pole(&mut s, tool);
            let (kept, at): (Vec<u64>, &[f64]) = if twice { (vec![two, inside], &[0.0, 100.0]) } else { (Vec::new(), &[100.0]) };
            assert_eq!(turn_path(&s), kept, "{tool} twice {twice}");
            let all: Vec<f64> = at.iter().copied().chain(at.iter().map(|x| x + 1000.0)).collect();
            assert_turned_about(&mut s, tool, 0.0, &all);
            run(&mut s, "component.activate", json!({"component": 0}));
            for (gone, shift) in [(one, 1000.0), (two, 0.0)] {
                let mut left = reopened(&s);
                run(&mut left, "selection.delete", json!({"occurrences": [gone]}));
                let at: Vec<f64> = at.iter().map(|x| x + shift).collect();
                assert_turned_about(&mut left, tool, 0.0, &at);
            }
        }
    }
}

/// An assembly that holds the axis and the part twice becomes a design of its own: the path starts
/// at that design's root, and the part is the same in both.
#[test]
fn an_extracted_assembly_keeps_the_placement_of_an_axis_inside_it() {
    let dir = std::env::temp_dir().join(format!("solidcraft-axis-placement-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for tool in TURNING_TOOLS {
        let mut s = Session::default();
        let (assembly, _) = created(&mut s, "Assembly");
        run(&mut s, "construct.axis.two_points", json!({"a": {"point": [100, 0, 0]}, "b": {"point": [100, 0, 10]}, "name": "Pole"}));
        let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": part["occurrence"]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [100, 0, 0], "move_grounded": true}));
        run(&mut s, "component.activate", json!({"component": part["component"], "occurrence": second}));
        turn_about_pole(&mut s, tool);
        run(&mut s, "component.activate", json!({"component": 0}));
        let path = dir.join(format!("{tool}.solidcraft"));
        run(&mut s, "component.extract", json!({"component": assembly, "path": path}));
        assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);
        let mut own = Session::default();
        run(&mut own, "doc.open", json!({"path": path}));
        assert_eq!(turn_path(&own), [second], "{tool}");
        assert_turned_about(&mut own, tool, 0.0, &[0.0, 100.0]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A copy of the part as a component of its own, a copy of the features in the part, the axis moved
/// to another component and the second placement moved into one: none changes what is turned.
#[test]
fn copying_and_moving_a_part_keeps_what_it_turns_about_the_axis_of_its_second_placement() {
    for tool in TURNING_TOOLS {
        let made = || {
            let (mut s, part, first, second) = pole_and_part_in_its_second_placement();
            turn_about_pole(&mut s, tool);
            run(&mut s, "component.activate", json!({"component": 0}));
            (s, part, first, second)
        };
        for translate in [[0, 0, 0], [50, 0, 0], [0, 60, 0]] {
            let (mut s, part, first, second) = made();
            run(&mut s, "component.paste_new", json!({"component": part, "translate": translate}));
            let copy = s.doc.occurrences.iter().find(|o| ![first, second].contains(&o.id)).unwrap();
            let at = solidcraft_doc::apply_point(&copy.transform, cad_values::Vec3::ZERO);
            assert!(
                at.dist(cad_values::Vec3::new(f64::from(translate[0]), f64::from(translate[1]), 0.0)) < 1e-9,
                "{tool}: the copy is at {at:?}, not {translate:?}"
            );
            let copy = copy.component;
            run(&mut s, "component.delete", json!({"component": part}));
            assert!(s.doc.features.iter().any(|f| f.component == copy), "{tool}");
            if translate[1] == 0 {
                assert_turned_about(&mut s, tool, 0.0, &[f64::from(translate[0])]);
                continue;
            }
            let measured = run(&mut s, "inspect.measure", json!({}));
            let bodies = measured["bodies"].as_array().unwrap();
            assert_eq!(bodies.len(), if tool == "solid.pattern.circular" { 4 } else { 1 }, "{tool}");
            for (i, to) in [[-20.0, 20.0], [40.0, 80.0]].into_iter().enumerate() {
                assert!(reach(bodies, i).iter().zip(to).all(|(found, to)| (found - to).abs() < 0.01), "{tool}: {:?}, not {to:?}", reach(bodies, i));
            }
        }

        let (mut s, part, first, second) = made();
        if tool != "solid.pattern.circular" {
            run(&mut s, "timeline.copy", json!({"features": ["Profile", "Turn"]}));
            run(&mut s, "timeline.paste", json!({"component": part, "component_path": [first]}));
            run(&mut s, "timeline.delete", json!({"features": ["Turn"]}));
            let kept: Vec<&[u64]> = s.doc.features.iter().filter_map(|f| f.kind.placed_axis()).map(|(_, path)| path).collect();
            assert_eq!(kept, [[second]], "{tool}");
            assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);
        }

        let (mut s, _, _, second) = made();
        let other = run(&mut s, "component.create", json!({"name": "Other", "activate": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": other["occurrence"], "translate": [30, 0, 0], "move_grounded": true}));
        run(&mut s, "component.move_features", json!({"features": ["Pole"], "component": other["component"]}));
        assert_eq!(turn_path(&s), [second], "{tool}");
        assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);

        let (mut s, _, _, second) = made();
        let other = run(&mut s, "component.create", json!({"name": "Other", "activate": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": other["occurrence"], "translate": [30, 0, 0], "move_grounded": true}));
        run(&mut s, "occurrence.reparent", json!({"occurrence": second, "parent": other["component"]}));
        assert_eq!(turn_path(&s), [other["occurrence"].as_u64().unwrap(), second], "{tool}");
        assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);
    }
}

/// A pattern of the feature that turns about the axis follows the second placement with it.
#[test]
fn a_pattern_of_a_turn_follows_the_placement_of_its_axis() {
    let (mut s, _, _, second) = pole_and_part_in_its_second_placement();
    turn_about_pole(&mut s, "solid.revolve");
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Turn"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 40}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for (step, r) in [(0, 15.0), (5, 20.0)] {
        run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [step, 0, 0], "move_grounded": true}));
        let measured = run(&mut s, "inspect.measure", json!({}));
        let volume: f64 = measured["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum();
        let size = 4.0 * std::f64::consts::TAU * r * 100.0;
        assert!((volume - size).abs() < size * 1e-4, "{volume}, not {size}: two rings in each of two placements");
    }
}

/// A circular pattern of a feature, whose copies are bodies of their own and meet nothing, reads no
/// placement but that of its axis, and follows it.
#[test]
fn a_circular_pattern_of_a_feature_follows_the_placement_of_its_axis() {
    let (mut s, _, _, second) = pole_and_part_in_its_second_placement();
    draw(&mut s, "solid.pattern.circular", "Profile", 10);
    run(&mut s, "solid.pattern.circular", json!({"features": ["Profile"], "axis": "Pole", "count": 4, "name": "Turn"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for (step, at, outer) in [(0, 0.0, 20.0), (5, -5.0, 25.0)] {
        run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [step, 0, 0], "move_grounded": true}));
        assert_made_about(&s, "Turn", at, outer, "of a feature");
    }
}

/// A pattern made with the timeline rolled back comes before the feature it copies. Its copies
/// follow the placement of that feature's axis as the feature does.
#[test]
fn a_pattern_before_the_turn_it_copies_follows_the_placement_of_its_axis() {
    for tool in ["solid.revolve", "solid.coil"] {
        let (mut s, _, _, second) = pole_and_part_in_its_second_placement();
        turn_about_pole(&mut s, tool);
        let at = s.doc.features.iter().position(|f| f.name == "Turn").unwrap();
        run(&mut s, "timeline.rollback", json!({"position": at}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Turn"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 40, "name": "Row"}));
        run(&mut s, "timeline.rollback", json!({}));
        let row = s.doc.find_feature("Row").unwrap().id;
        assert!(s.doc.feature_index(row) < s.doc.feature_index(s.doc.find_feature("Turn").unwrap().id), "{tool}");
        run(&mut s, "component.activate", json!({"component": 0}));
        for (step, at, outer) in [(0, 0.0, 20.0), (5, -5.0, 25.0)] {
            run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [step, 0, 0], "move_grounded": true}));
            assert_made_about(&s, "Row", at, outer, tool);
        }
    }
}

/// A feature moved to another part of an assembly, from the assembly's second placement, keeps
/// that placement of the assembly, and the axis of the design as it is seen from there.
#[test]
fn a_turn_moved_to_another_part_keeps_the_placement_of_its_axis() {
    for tool in ["solid.revolve", "surface.revolve", "solid.coil"] {
        let mut s = Session::default();
        run(&mut s, "construct.axis.two_points", json!({"a": {"point": [100, 0, 0]}, "b": {"point": [100, 0, 10]}, "name": "Pole"}));
        let (assembly, _) = created(&mut s, "Assembly");
        let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
        let other = run(&mut s, "component.create", json!({"name": "Other", "activate": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": other["occurrence"], "translate": [0, 0, 30], "move_grounded": true}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let two = run(&mut s, "occurrence.copy", json!({"component": assembly, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
        let inside = part["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": part["component"], "occurrence": inside, "path": [two, inside]}));
        turn_about_pole(&mut s, tool);
        assert_eq!(turn_path(&s), [two, inside], "{tool}");
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.move_features", json!({"features": ["Profile", "Turn"], "component": other["component"]}));
        assert_eq!(turn_path(&s), [two, other["occurrence"].as_u64().unwrap()], "{tool}");
        assert_turned_about(&mut s, tool, 0.0, &[0.0, 100.0]);
    }
}

/// Paste New of a part with two turns, each about the axis `Pole` as another placement of the part
/// has it. The copy has one placement: it holds both turns where the two placements stand alike,
/// at its place and moved, and is refused where they stand apart, until one turns about an axis of
/// the part's own, as the refusal says.
#[test]
fn a_part_with_axes_picked_in_two_placements_is_copied_unless_they_stand_apart() {
    for tool in ["solid.revolve", "surface.revolve", "solid.coil"] {
        let two_turns = |apart: bool| {
            let (mut s, part, first, second) = pole_and_part_in_its_second_placement();
            if !apart {
                run(&mut s, "component.activate", json!({"component": 0}));
                run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [100, 0, 0], "move_grounded": true}));
                run(&mut s, "component.activate", json!({"component": part, "occurrence": second}));
            }
            turn_about_pole(&mut s, tool);
            run(&mut s, "component.activate", json!({"component": part, "occurrence": first}));
            draw(&mut s, tool, "Other profile", if apart { 80 } else { 10 });
            let mut other = turn_params(tool, "Other profile", "Pole");
            other["name"] = json!("Other turn");
            run(&mut s, tool, other);
            let path = |name: &str| s.doc.find_feature(name).unwrap().kind.placed_axis().unwrap().1.to_vec();
            assert_eq!((path("Turn"), path("Other turn")), (vec![second], Vec::new()), "{tool}");
            run(&mut s, "component.activate", json!({"component": 0}));
            (s, part, second)
        };
        for y in [0, 300] {
            let (mut s, part, ..) = two_turns(false);
            run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, y, 0]}));
            // Both turns in both placements and in the copy, all about x = 100.
            assert_reach(&mut s, 6, [80.0, 120.0], Some(40.0), &format!("{tool} copied {y} mm on"));

            let (mut s, part, second) = two_turns(true);
            let paste = json!({"component": part, "translate": [0, y, 0]});
            let saved = s.doc.to_json();
            let e = s.execute("component.paste_new", &paste).unwrap_err().to_string();
            assert!(e.contains("Turn and Other turn turn about axes outside Part"), "{tool}: {e}");
            let way =
                "roll the timeline back to before Turn, make a construction axis inside Part where Turn has its axis now, roll forward, edit Turn";
            assert!(e.contains(way), "{tool}: {e}");
            assert_eq!(e.matches("invalid parameters").count(), 1, "{tool}: {e}");
            assert_eq!(s.doc.to_json(), saved, "{tool}: a refusal changes nothing");
            let turn = s.doc.features.iter().position(|f| f.name == "Turn").unwrap();
            run(&mut s, "timeline.roll_to", json!({"position": turn}));
            run(&mut s, "component.activate", json!({"component": part, "occurrence": second}));
            run(&mut s, "construct.axis.two_points", json!({"a": {"point": [100, 0, 0]}, "b": {"point": [100, 0, 10]}, "name": "Own"}));
            run(&mut s, "timeline.roll_to", json!({"position": "end"}));
            edit_turn(&mut s, tool, turn_params(tool, "Profile", "Own"));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "component.paste_new", paste);
            // The part's turns stand about x = 0 and x = 100 in it, its placements at x = 0 and
            // x = 100, the copy at x = 0.
            assert_reach(&mut s, 6, [-20.0, 220.0], Some(40.0), &format!("{tool} copied {y} mm on with an axis of its own"));
        }
    }
}

/// A turn of the design keeps no path in a part it is moved into or started for: the first placement
/// is the one without.
#[test]
fn a_turn_of_the_design_keeps_no_path_in_a_new_part() {
    for moves in [true, false] {
        let mut s = Session::default();
        run(&mut s, "construct.axis.two_points", json!({"a": {"point": [100, 0, 0]}, "b": {"point": [100, 0, 10]}, "name": "Pole"}));
        draw(&mut s, "solid.revolve", "Profile", 110);
        run(&mut s, "solid.revolve", turn_params("solid.revolve", "Profile", "Pole"));
        if moves {
            let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].clone();
            run(&mut s, "component.move_features", json!({"features": ["Profile", "Turn"], "component": part}));
        } else {
            let mut params = turn_params("solid.revolve", "Profile", "Pole");
            params["operation"] = json!("new_component");
            edit_turn(&mut s, "solid.revolve", params);
        }
        assert_ne!(s.doc.find_feature("Turn").unwrap().component, 0);
        assert_eq!(turn_path(&s), [0u64; 0], "moves {moves}");
        assert_reach(&mut s, 1, [80.0, 120.0], Some(40.0), &format!("moves {moves}"));
    }
}

/// An edit that starts a component of its own for the turned body, or takes it out again, leaves
/// the body where it is.
#[test]
fn a_turn_edited_into_a_new_component_and_back_keeps_the_placement_of_its_axis() {
    let (mut s, part, first, second) = pole_and_part_in_its_second_placement();
    turn_about_pole(&mut s, "solid.revolve");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "selection.delete", json!({"occurrences": [first]}));
    run(&mut s, "component.activate", json!({"component": part, "occurrence": second}));
    let mut params = turn_params("solid.revolve", "Profile", "Pole");
    params["operation"] = json!("new_component");
    edit_turn(&mut s, "solid.revolve", params.clone());
    let own = s.doc.find_feature("Turn").unwrap().component;
    let inside = s.doc.occurrences.iter().find(|o| o.component == own).unwrap().id;
    assert_eq!(turn_path(&s), [second, inside]);
    assert_turned_about(&mut s, "solid.revolve", 0.0, &[100.0]);
    params["operation"] = json!("new");
    params["new_component"] = json!(false);
    edit_turn(&mut s, "solid.revolve", params);
    assert_eq!(turn_path(&s), [second]);
    assert_turned_about(&mut s, "solid.revolve", 0.0, &[100.0]);
}

/// #3223 for Loft: a loft from a circle on the nested part's face to one 5 mm above joins it.
#[test]
fn a_loft_from_a_nested_step_parts_face_joins_it() {
    let (mut s, sketch, top, _, c) = nested_part_face_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let at = solidcraft_doc::apply_point(&s.doc.component_transform(s.active_component), top);
    let high =
        run(&mut s, "sketch.create", json!({"plane": {"face": [at.x, at.y, at.z]}, "offset": 5, "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": sketch}, {"sketch": high}], "operation": "join"}));
    assert_block_changed_by(&mut s, std::f64::consts::PI * 9.0 * 5.0);
}

/// #3223 for Sweep: a circle on the nested part's face swept 5 mm out along its normal joins it.
#[test]
fn a_sweep_from_a_nested_step_parts_face_joins_it() {
    let (mut s, sketch, top, n, c) = nested_part_face_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let root = s.doc.component_transform(s.active_component);
    let (a, b) = (solidcraft_doc::apply_point(&root, top), solidcraft_doc::apply_point(&root, top + n * 5.0));
    let path = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points": [[a.x, a.y, a.z], [b.x, b.y, b.z]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": sketch, "path_sketch": path, "path": [wire], "operation": "join"}));
    assert_block_changed_by(&mut s, std::f64::consts::PI * 9.0 * 5.0);
}

/// #3223 for Hole: a hole at a point sketched on the nested part's face, with the imported root
/// active, drills the part instead of finding no body to cut.
#[test]
fn a_hole_at_a_point_on_a_nested_step_parts_face_drills_it() {
    let (mut s, sketch, _, _, c) = nested_part_face_sketch();
    run(&mut s, "sketch.point", json!({"point": [c.x, c.y]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": sketch, "diameter": 4, "depth": 5}));
    assert_block_changed_by(&mut s, -std::f64::consts::PI * 4.0 * 5.0);
}

/// Pasting a body into a component placed elsewhere puts the copy in that component, where the
/// body is in the world, as one step to undo.
#[test]
fn pasted_bodies_go_into_the_component_where_the_body_is() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    let (component, occurrence) = created(&mut s, "A");
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [100,0,0]}));
    let undo = s.undo.len();
    let out = run(&mut s, "component.copy_bodies", json!({"bodies": ["Cube"]}));
    let copy = out["bodies"][0].as_str().unwrap().to_string();
    assert_eq!(s.undo.len(), undo + 1, "one step to undo");
    let state = s.model.state();
    assert_eq!(s.doc.model_body_component(state.body(&copy).unwrap()), component);
    let placed = run(&mut s, "occurrence.properties", json!({"occurrence": occurrence, "path": [occurrence]}));
    for i in 0..3 {
        near(&placed["total"]["center_of_mass"][i], 10.0);
    }
    assert_eq!(s.selection, vec![crate::Sel::Body { name: copy.clone() }]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body(&copy).is_none());
}

/// #41338: a body given twice was copied twice in the same place. The same body in two placements
/// is two picks, each copied where that placement shows it.
#[test]
fn a_body_pasted_twice_from_one_placement_is_refused() {
    let mut s = Session::default();
    let (part, occurrence) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"occurrence": occurrence, "translate": [100, 0, 0]}));
    let shown: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let [first, second] = &shown[..] else { panic!("{shown:?}") };
    let before = s.doc.to_json();
    for (bodies, twice) in [(json!([first, first]), first), (json!([first, second, second]), second)] {
        let e = s.execute("component.copy_bodies", &json!({"bodies": bodies, "component": 0})).unwrap_err().to_string();
        assert!(e.contains(&format!("body `{twice}` was listed more than once")), "{bodies}: {e}");
        assert_eq!(s.doc.to_json(), before, "{bodies}");
    }
    let out = run(&mut s, "component.copy_bodies", json!({"bodies": [first, second], "component": 0}));
    let world = s.world_state().unwrap();
    let mut at: Vec<f64> = out["bodies"].as_array().unwrap().iter().map(|b| world.body(b.as_str().unwrap()).unwrap().mesh().bounds().min.x).collect();
    at.sort_by(f64::total_cmp);
    assert!(at.len() == 2 && at[0].abs() < 1e-6 && (at[1] - 100.0).abs() < 1e-6, "{at:?} in {out}, from component {part}");
}

/// #34353: a body with an offset of its own (as a STEP import places a body in its part) is
/// pasted where it is shown, offset included, both into its own component and into another one.
/// The part's 20 mm cube is offset up 100, so it and both copies span z 100…120; without the
/// offset the copies sat at z 0…20.
#[test]
fn pasted_bodies_keep_the_bodys_own_offset() {
    let mut s = Session::default();
    let (part, _) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (other, other_at) = created(&mut s, "Other");
    run(&mut s, "occurrence.move", json!({"occurrence": other_at, "translate": [0,50,0]}));
    let mut up = solidcraft_doc::IDENTITY;
    up[3][2] = 100.0;
    s.doc_mut().body_offsets.insert("Cube".into(), up);
    s.refresh();
    run(&mut s, "component.activate", json!({"component": part}));
    let copy = |s: &mut Session, p: Value| run(s, "component.copy_bodies", p)["bodies"][0].as_str().unwrap().to_string();
    let beside = copy(&mut s, json!({"bodies": ["Cube"]}));
    let elsewhere = copy(&mut s, json!({"bodies": ["Cube"], "component": other}));
    let world = s.world_state().unwrap();
    let shown = world.body("Cube").unwrap().mesh().bounds();
    assert!((shown.min.z - 100.0).abs() < 1e-6 && (shown.max.z - 120.0).abs() < 1e-6, "{shown:?}");
    for (name, component) in [(&beside, part), (&elsewhere, other)] {
        let copied = world.body(name).unwrap().mesh().bounds();
        assert!(shown.min.dist(copied.min) < 1e-6 && shown.max.dist(copied.max) < 1e-6, "{name}: {shown:?} vs {copied:?}");
        let state = s.model.state();
        assert_eq!(s.doc.model_body_component(state.body(name).unwrap()), component, "{name}");
    }
}

/// The body's own offset `O` for the #34353 turned cases: turned 45° about Z, then shifted 100
/// along Y (columns are the matrix's first index, as `IDENTITY[3]` is the translation).
fn turned_offset() -> solidcraft_doc::Mat {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    [[h, h, 0.0, 0.0], [-h, h, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 100.0, 0.0, 1.0]]
}

/// A 40 × 20 × 10 block (corner at the origin, so it has no symmetry a 45° or 90° turn hides) in
/// `Part`, whose placement `P` turns it 90° about X and shifts it 50 along Y, with the body offset
/// `O` of [`turned_offset`]; `Other` is placed turned 90° about Y and shifted (200, 0, 0). The
/// block is pasted beside itself and into `Other`. Returns the session, `Part`, `Other` and the
/// two copies.
fn pasted_turned_offset_block() -> (Session, u64, u64, String, String) {
    let mut s = Session::default();
    let (part, part_at) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (other, other_at) = created(&mut s, "Other");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part_at, "translate": [0, 50, 0], "axis": [1, 0, 0], "angle": "90 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": other_at, "translate": [200, 0, 0], "axis": [0, 1, 0], "angle": "90 deg"}));
    s.doc_mut().body_offsets.insert("Block".into(), turned_offset());
    s.refresh();
    run(&mut s, "component.activate", json!({"component": part}));
    let copy = |s: &mut Session, p: Value| run(s, "component.copy_bodies", p)["bodies"][0].as_str().unwrap().to_string();
    let beside = copy(&mut s, json!({"bodies": ["Block"]}));
    let elsewhere = copy(&mut s, json!({"bodies": ["Block"], "component": other}));
    (s, part, other, beside, elsewhere)
}

/// Where [`pasted_turned_offset_block`]'s block is shown, worked out by hand: the world point of
/// a block point (x, y, z) is P·O applied to it, O first. Rz45 gives (h(x−y), h(x+y), z) with
/// h = 1/√2; O's shift makes it (h(x−y), h(x+y) + 100, z); Rx90 takes (a, b, c) to (a, −c, b):
/// (h(x−y), −z, h(x+y) + 100); P's shift: (h(x−y), 50 − z, 100 + h(x+y)).
///
/// So the centre of mass (20, 10, 5) is at (10h, 45, 100 + 30h) = (7.0711, 45, 121.2132), the
/// box spans x −14.142…28.284, y 40…50, z 100…142.426, and the volume stays 8000.
///
/// The frames in the wrong order (O·P: P first) put the centre at (−25h, 100 + 65h, 10) =
/// (−17.678, 145.962, 10); leaving O out (the bug) puts it at (20, 45, 10).
fn assert_shown_as_the_turned_offset_block(s: &mut Session, name: &str) {
    use cad_values::Vec3;
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let mesh = s.world_state().unwrap().body(name).unwrap_or_else(|| panic!("no body {name}")).mesh();
    let b = mesh.bounds();
    let (min, max) = (Vec3::new(-20.0 * h, 40.0, 100.0), Vec3::new(40.0 * h, 50.0, 100.0 + 60.0 * h));
    assert!(b.min.dist(min) < 1e-6 && b.max.dist(max) < 1e-6, "{name}: {b:?}, want {min:?}…{max:?}");
    // Every corner of the block where the formula above puts it.
    for x in [0.0, 40.0] {
        for y in [0.0, 20.0] {
            for z in [0.0, 10.0] {
                let corner = Vec3::new(h * (x - y), 50.0 - z, 100.0 + h * (x + y));
                assert!(mesh.positions.iter().any(|p| p.dist(corner) < 1e-6), "{name}: no vertex at {corner:?} (block corner {x}, {y}, {z})");
            }
        }
    }
    let com = run(s, "inspect.center_of_mass", json!({"bodies": [name]}));
    near(&com["volume"], 8000.0);
    for (i, want) in [10.0 * h, 45.0, 100.0 + 30.0 * h].into_iter().enumerate() {
        near(&com["center"][i], want);
    }
}

/// #34353 with turns: the body's offset turns it 45° about Z and shifts it, inside a part that is
/// itself turned and moved, and the paste into another turned part. A frame taken in the wrong
/// order still passes the pure up-shift case above, not this one (see
/// [`assert_shown_as_the_turned_offset_block`]).
#[test]
fn pasted_bodies_keep_a_turning_offset_in_a_turned_part() {
    let (mut s, part, other, beside, elsewhere) = pasted_turned_offset_block();
    for name in ["Block", beside.as_str(), elsewhere.as_str()] {
        assert_shown_as_the_turned_offset_block(&mut s, name);
    }
    let state = s.model.state();
    assert_eq!(s.doc.model_body_component(state.body(&beside).unwrap()), part);
    assert_eq!(s.doc.model_body_component(state.body(&elsewhere).unwrap()), other);
}

/// #34353 saved: the copies keep the body's offset in their Move's `copy_frames`, so a saved and
/// reopened design shows them where the body is.
#[test]
fn pasted_bodies_keep_the_bodys_own_offset_when_reopened() {
    let (mut s, _, _, beside, elsewhere) = pasted_turned_offset_block();
    for name in ["Block", beside.as_str(), elsewhere.as_str()] {
        assert_shown_as_the_turned_offset_block(&mut s, name);
    }
    let saved = s.doc.to_json();
    let parsed: Value = serde_json::from_str(&saved).unwrap();
    let offset = turned_offset();
    let copies: Vec<&Value> = parsed["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["type"] == "move" && f["copy"] == true && f["bodies"] == json!(["Block"]))
        .collect();
    assert_eq!(copies.len(), 2, "one copying Move per paste: {copies:?}");
    for f in copies {
        let frames = f["copy_frames"].as_array().unwrap_or_else(|| panic!("no copy_frames: {f}"));
        assert_eq!(frames.len(), 1, "{f}");
        for (c, column) in offset.iter().enumerate() {
            for (r, want) in column.iter().enumerate() {
                near(&frames[0][c][r], *want);
            }
        }
    }
    let mut reopened = Session::opened(solidcraft_doc::Document::from_json(&saved).unwrap(), None);
    reopened.refresh();
    for name in ["Block", beside.as_str(), elsewhere.as_str()] {
        assert_shown_as_the_turned_offset_block(&mut reopened, name);
    }
}

/// A component pasted into another component, as an instance or as a new copy, sits where the
/// copied placement is in the world; a new copy can't go inside the component itself.
#[test]
fn components_paste_in_place_into_another_component() {
    let mut s = Session::default();
    let (part, part_occurrence) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    run(&mut s, "occurrence.move", json!({"occurrence": part_occurrence, "translate": [50,0,0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (holder, holder_occurrence) = created(&mut s, "Holder");
    run(&mut s, "occurrence.move", json!({"occurrence": holder_occurrence, "translate": [0,100,0]}));
    let source = json!({"component": part, "occurrence": part_occurrence, "parent": holder, "in_place": true});
    let instance = run(&mut s, "occurrence.copy", source.clone())["occurrence"].as_u64().unwrap();
    let copy = run(&mut s, "component.paste_new", source)["occurrence"].as_u64().unwrap();
    for placed in [instance, copy] {
        let result = run(&mut s, "occurrence.properties", json!({"occurrence": placed, "path": [holder_occurrence, placed]}));
        for (i, expected) in [51.0, 1.0, 1.0].into_iter().enumerate() {
            near(&result["total"]["center_of_mass"][i], expected);
        }
    }
    let into_itself = json!({"component": holder, "occurrence": holder_occurrence, "parent": holder, "in_place": true});
    assert!(s.execute("component.paste_new", &into_itself).is_err());
}

/// Pasted into a component placed more than once, a component goes into every instance: placed
/// by the active instance where the copied one is, and in the same place in the other.
#[test]
fn a_component_pasted_into_an_instanced_component_goes_into_every_instance() {
    let mut s = Session::default();
    let (_, part_occurrence) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (plate, first) = created(&mut s, "Plate");
    let second = run(&mut s, "occurrence.copy", json!({"component": plate, "translate": [0,100,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    let source = json!({"occurrence": part_occurrence, "parent": plate, "in_place": true});
    assert!(s.execute("occurrence.copy", &source).is_err(), "no instance of Plate to place it by");
    run(&mut s, "component.activate", json!({"component": plate, "occurrence": second, "path": [second]}));
    let pasted = run(&mut s, "occurrence.copy", source)["occurrence"].as_u64().unwrap();
    for (instance, y) in [(second, 1.0), (first, -99.0)] {
        let result = run(&mut s, "occurrence.properties", json!({"occurrence": pasted, "path": [instance, pasted]}));
        near(&result["total"]["center_of_mass"][1], y);
    }
}

#[test]
fn paste_in_place_uses_the_active_parent_beyond_the_display_limit() {
    let mut s = Session::default();
    let (_, part) = created(&mut s, "Part");
    run(&mut s, "component.activate", json!({"component": 0}));
    let doc = s.doc_mut();
    let plate = doc.add_component(Some("Plate"), 0).unwrap();
    let first = doc.occurrence_of(plate).unwrap().id;
    let holder = doc.add_component(Some("Holder"), 0).unwrap();
    let outer = doc.occurrence_of(holder).unwrap().id;
    let mut offset = solidcraft_doc::IDENTITY;
    offset[3][1] = 100.0;
    let inner = doc.add_occurrence(plate, holder, offset).unwrap();
    let socket = doc.add_component(Some("Socket"), holder).unwrap();
    // The display walk lists the root's Plate, then spends its budget in this last branch
    // before reaching the other Plate and the only Socket inside Holder.
    let mut parent = 0;
    for _ in 0..16 {
        let child = doc.add_component(None, parent).unwrap();
        doc.add_occurrence(child, parent, solidcraft_doc::IDENTITY).unwrap();
        parent = child;
    }
    let copy = json!({"occurrence":part, "parent":plate, "in_place":true});
    let before = s.doc.clone();
    let refused = s.execute("occurrence.copy", &copy).unwrap_err().to_string();
    assert!(refused.contains("placed more than once") && refused.contains("parent_path"), "{refused}");
    assert_eq!(s.doc, before);

    run(&mut s, "component.activate", json!({"component":plate, "occurrence":inner, "path":[outer,inner]}));
    let active = run(&mut s, "occurrence.copy", copy.clone())["occurrence"].as_u64().unwrap();
    assert_eq!(s.occurrence_placement(&[outer, inner, active]).unwrap().world[3][1], 0.0);
    assert_eq!(s.occurrence_placement(&[first, active]).unwrap().world[3][1], -100.0);

    let mut explicit = copy;
    explicit["parent_path"] = json!([outer]);
    assert!(s.execute("occurrence.copy", &explicit).is_err());
    explicit["parent_path"] = json!([first]);
    let named = run(&mut s, "occurrence.copy", explicit)["occurrence"].as_u64().unwrap();
    assert_eq!(s.occurrence_placement(&[first, named]).unwrap().world[3][1], 0.0);
    run(&mut s, "occurrence.copy", json!({"occurrence":part, "parent":socket, "in_place":true}));
}

/// A body pasted into a component placed more than once goes into every instance: placed by the
/// active instance where the body is, and in the same place in the other.
#[test]
fn a_body_pasted_into_an_instanced_component_goes_into_every_instance() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    let (plate, first) = created(&mut s, "Plate");
    let second = run(&mut s, "occurrence.copy", json!({"component": plate, "translate": [0,100,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": plate, "occurrence": second, "path": [second]}));
    run(&mut s, "component.copy_bodies", json!({"bodies": ["Cube"]}));
    for (instance, y) in [(second, 1.0), (first, -99.0)] {
        let result = run(&mut s, "occurrence.properties", json!({"occurrence": instance, "path": [instance]}));
        near(&result["total"]["center_of_mass"][1], y);
    }
}

/// A nested placement moves out to the design and back in, staying where it is in the world, and
/// the session's paths to it (selection, hidden placements) follow it.
#[test]
fn reparent_keeps_the_world_position_and_follows_paths() {
    let mut s = Session::default();
    let (parent_component, parent) = created(&mut s, "Parent");
    run(&mut s, "occurrence.move", json!({"occurrence": parent, "translate": [100,0,0], "axis": [0,0,1], "angle": "90 deg"}));
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    let centre =
        |s: &mut Session, path: Value| run(s, "occurrence.properties", json!({"occurrence": child, "path": path}))["total"]["center_of_mass"].clone();
    let before = centre(&mut s, json!([parent, child]));
    run(&mut s, "select.set", json!({"items": [{"type": "occurrence", "path": [parent, child]}]}));
    s.visibility.hidden_occurrences.push(vec![parent, child]);

    let out = run(&mut s, "occurrence.reparent", json!({"occurrence": child, "parent": "root"}));
    assert_eq!(out["path"], json!([child]));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == child).unwrap().parent, 0);
    let after = centre(&mut s, json!([child]));
    for i in 0..3 {
        near(&after[i], before[i].as_f64().unwrap());
    }
    assert_eq!(s.selection, vec![crate::Sel::Occurrence { path: vec![child] }]);
    assert_eq!(s.visibility.hidden_occurrences, vec![vec![child]]);

    run(&mut s, "occurrence.reparent", json!({"occurrence": child, "parent": parent_component}));
    let back = centre(&mut s, json!([parent, child]));
    for i in 0..3 {
        near(&back[i], before[i].as_f64().unwrap());
    }
    // Undo puts it where it was.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == child).unwrap().parent, 0);
}

/// Board, turned by a rotation written to five decimals (0.79864 and 0.60182 for 37 degrees) as
/// a design file may have it, holding Header (a 10 mm cube and the plane Shelf 5 mm up) turned
/// so too. The design takes each placement within `ROTATION_TOLERANCE`; Header's world
/// placement carries the rounding of both. Returns (session, Board's occurrence, Header's).
fn nested_under_two_rounded_turns() -> (Session, u64, u64) {
    let (c, n) = (0.79864, 0.60182);
    let turned = |t: [f64; 3]| [[c, n, 0.0, 0.0], [-n, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [t[0], t[1], t[2], 1.0]];
    let mut s = Session::default();
    let (_, board) = created(&mut s, "Board");
    let (_, header) = created(&mut s, "Header");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Pin"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Shelf"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let mut doc = (*s.doc).clone();
    doc.occurrences.iter_mut().find(|o| o.id == board).unwrap().transform = turned([50.0, 0.0, 0.0]);
    doc.occurrences.iter_mut().find(|o| o.id == header).unwrap().transform = turned([0.0, 20.0, 0.0]);
    (Session::new(solidcraft_doc::format::read(&doc.to_json()).unwrap()), board, header)
}

/// Moving Header to the design was refused as "the move exceeds the supported rigid coordinate
/// range". It moves now, stays where it was, and the design opens again.
#[test]
fn a_part_nested_under_two_rounded_turns_moves_to_another_parent() {
    let (mut s, board, header) = nested_under_two_rounded_turns();
    let centre = |s: &mut Session, path: Value| {
        run(s, "occurrence.properties", json!({"occurrence": header, "path": path}))["total"]["center_of_mass"].clone()
    };
    let before = centre(&mut s, json!([board, header]));
    run(&mut s, "occurrence.reparent", json!({"occurrence": header, "parent": "root"}));
    let after = centre(&mut s, json!([header]));
    for i in 0..3 {
        assert!((after[i].as_f64().unwrap() - before[i].as_f64().unwrap()).abs() < 1e-3, "{after} != {before}");
    }
    assert!(solidcraft_doc::format::read(&s.doc.to_json()).is_ok());
}

/// A sketch in Board on Header's plane Shelf was refused as "invalid construction plane capture
/// frame". It is made on Shelf now, and the design opens again.
#[test]
fn a_sketch_takes_the_plane_of_a_part_nested_under_two_rounded_turns() {
    let (mut s, _, _) = nested_under_two_rounded_turns();
    run(&mut s, "component.activate", json!({"component": "Board"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "Shelf"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let plane = s.model.state().sketch(sketch).unwrap().plane;
    assert!((plane.origin.z - 5.0).abs() < 1e-6 && plane.normal().z > 1.0 - 1e-6, "{plane:?}");
    assert!(solidcraft_doc::format::read(&s.doc.to_json()).is_ok());
}

/// #22216: a joint on a placement's origin plane names it by the placement's path from the design
/// (`o:4/origin/XY`). Moving the placement into another component kept that path, which no longer
/// leads anywhere, and the joint stopped with "the placement no longer exists". The datum follows
/// the move as the joint's other references do, and it follows it back out again.
#[test]
fn reparent_carries_a_joint_on_the_moved_placements_origin_plane() {
    let mut s = Session::default();
    // Three components at the design's top, as the issue's script makes them.
    let top = |s: &mut Session, name: &str| {
        let made = created(s, name);
        run(s, "component.activate", json!({"component": 0}));
        made
    };
    let (_, a) = top(&mut s, "A");
    let (_, b) = top(&mut s, "B");
    let (group_component, group) = top(&mut s, "Group");
    run(
        &mut s,
        "joint.create",
        json!({"name": "J1", "type": "rigid", "a": {"occurrence": a, "plane": "XY"}, "b": {"occurrence": b, "plane": "XY"}, "offset": 5}),
    );
    // A plane built on the datum (an offset of it) names the same path, one level down.
    let offset = json!({"type": "offset", "base": {"type": "datum", "datum": format!("o:{b}/origin/XZ")}, "distance": "2 mm"});
    run(
        &mut s,
        "joint.create",
        json!({"name": "J2", "type": "planar", "a": {"occurrence": a, "plane": "XZ"}, "b": {"occurrence": b, "plane": offset}}),
    );
    let joint = |s: &mut Session, name: &str| run(s, "joint.inspect", json!({"joint": name}))["joints"][0].clone();
    let datums = |s: &mut Session| {
        let (j1, j2) = (joint(s, "J1"), joint(s, "J2"));
        for j in [&j1, &j2] {
            assert_eq!(j["b"]["resolves"], json!(true), "{j}");
            assert!(j["errors"].as_array().is_none_or(Vec::is_empty), "{j}");
        }
        (j1["b"]["snap"]["plane"]["datum"].clone(), j2["b"]["snap"]["plane"]["base"]["datum"].clone())
    };
    assert_eq!(datums(&mut s), (json!(format!("o:{b}/origin/XY")), json!(format!("o:{b}/origin/XZ"))));

    run(&mut s, "occurrence.reparent", json!({"occurrence": b, "parent": group_component}));
    assert_eq!(datums(&mut s), (json!(format!("o:{group}/{b}/origin/XY")), json!(format!("o:{group}/{b}/origin/XZ"))));

    run(&mut s, "occurrence.reparent", json!({"occurrence": b, "parent": "root"}));
    assert_eq!(datums(&mut s), (json!(format!("o:{b}/origin/XY")), json!(format!("o:{b}/origin/XZ"))));
}

/// A component can't go inside itself or what it holds. Out of a parent placed more than once it
/// moves from the placement named, keeping that one's place in the world.
/// #11063: a part with a hole cut from a sketch on its disc's top face moves into another
/// component. The sketch's face attachment was found through the part's old placement path,
/// which no longer starts at the design once the part is inside the other component, and the
/// move was refused ("would break Sketch2"). The attachment follows the move, and the hole stays.
#[test]
fn reparent_carries_a_sketch_on_a_face_inside_the_moved_part() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Component1", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Component2"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 3, "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 5, 3]}, "name": "Sketch2"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch2", "distance": -3, "operation": "cut"}));
    let volume = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| b.mesh().measure().volume.abs()).sum::<f64>();
    let before = volume(&s);
    let r = run(&mut s, "occurrence.reparent", json!({"occurrence": "Component2:1", "parent": "Component1"}));
    assert_eq!(r["path"].as_array().map(Vec::len), Some(2), "{r}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "every feature still builds");
    assert!((volume(&s) - before).abs() < 1e-6, "the disc keeps its hole: {} vs {before}", volume(&s));
    let reopened = Session::new(crate::doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "and after reopening");
}

/// A projection's link names its source placement by path; moving that placement one level down
/// rewrites the path, so the link is not lost (#34741).
#[test]
fn reparent_carries_a_projection_link_to_the_moved_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Sub"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"radius": 1.5, "height": 10, "body_name": "pin"}));
    run(&mut s, "component.activate.parent", json!({}));
    run(&mut s, "occurrence.copy", json!({"occurrence": 4, "translate": [10, 0, 0]}));
    run(&mut s, "component.activate.parent", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [11.5, 0, 10], "body": "pin", "path": [2, 6]}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name": "Group", "activate": false}));
    run(&mut s, "browser.reparent", json!({"occurrences": [2], "component": "Group"}));
    let lost =
        s.doc.features.iter().any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Sketch { sketch, .. } if sketch.links.iter().any(|l| l.lost)));
    assert!(!lost, "the projection follows the moved placement");
}

/// A parent placed twice is one definition: a sketch on the child's face made through the
/// second placement moves along when the child is moved out through the first one, to the
/// child's one new place.
#[test]
fn reparent_carries_a_face_sketch_made_through_another_placement_of_the_parent() {
    let mut s = Session::default();
    let (parent, first_parent) = created(&mut s, "Assembly");
    let (_, child) = created(&mut s, "Knob");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Knob"}));
    let second_parent = run(&mut s, "occurrence.copy", json!({"component": parent, "translate": [20, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": {"face": [25, 5, 10], "path": [second_parent, child]}, "name": "OnTop"}));
    run(&mut s, "sketch.finish", json!({}));
    let out = run(&mut s, "occurrence.reparent", json!({"occurrence": child, "parent": "root", "path": [first_parent, child]}));
    assert_eq!(out["path"], json!([child]));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "the sketch still finds its face");
    let sketch = s.doc.features.iter().find(|f| f.name == "OnTop").unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &sketch.kind else { panic!("OnTop is no sketch") };
    let anchor = crate::cmd::sketch::face::anchor(plane).unwrap();
    assert_eq!(anchor.path, vec![child], "{anchor:?}");
}

#[test]
fn reparent_refuses_cycles_and_moves_out_of_a_named_instance() {
    let mut s = Session::default();
    let (parent_component, parent) = created(&mut s, "Parent");
    let (child_component, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    for into in [parent_component, child_component] {
        assert!(s.execute("occurrence.reparent", &json!({"occurrence": parent, "parent": into})).is_err(), "into {into}");
    }
    let second = run(&mut s, "occurrence.copy", json!({"component": parent_component, "translate": [50,0,0]}))["occurrence"].as_u64().unwrap();
    let err = s.execute("occurrence.reparent", &json!({"occurrence": child, "parent": 0})).unwrap_err().to_string();
    assert!(err.contains("path"), "which placement is ambiguous: {err}");
    run(&mut s, "occurrence.reparent", json!({"occurrence": child, "path": [second, child], "parent": 0}));
    let result = run(&mut s, "occurrence.properties", json!({"occurrence": child, "path": [child]}));
    near(&result["total"]["center_of_mass"][0], 51.0);
}

/// A component placed somewhere other than where it was made still can't take a placement of
/// what holds it: A placed in B means B can't then be placed in A, by copy or by a move.
#[test]
fn a_component_placed_in_another_cannot_then_hold_it() {
    let mut s = Session::default();
    let a = run(&mut s, "component.create", json!({"name": "A", "activate": false}))["component"].as_u64().unwrap();
    let b = run(&mut s, "component.create", json!({"name": "B", "activate": false}));
    let (b, b_occurrence) = (b["component"].as_u64().unwrap(), b["occurrence"].as_u64().unwrap());
    run(&mut s, "occurrence.copy", json!({"component": a, "parent": b}));
    let before = s.doc.to_json();
    let refused = s.execute("occurrence.copy", &json!({"component": b, "parent": a})).unwrap_err().to_string();
    assert!(
        refused.contains("occurrence.copy") && refused.contains("copy of B") && refused.contains("inside itself"),
        "B inside A inside B: {refused}"
    );
    let itself = s.execute("occurrence.copy", &json!({"component": a, "parent": a})).unwrap_err().to_string();
    assert!(itself.contains("copy of A") && itself.contains("inside itself"), "A inside A: {itself}");
    assert_eq!(s.doc.to_json(), before, "a refused copy changes nothing");
    assert!(s.execute("occurrence.reparent", &json!({"occurrence": b_occurrence, "parent": a})).is_err(), "moved, too");
}

/// A component named after its body: each Paste New numbers the component and its body alike,
/// one after the other, with no number skipped (they are numbered among their own kind).
#[test]
fn paste_new_numbers_a_component_and_its_body_alike() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Plate"}));
    let plate = run(&mut s, "component.from_bodies", json!({"bodies": ["Plate"]}))["components"][0]["component"].as_u64().unwrap();
    for _ in 0..2 {
        run(&mut s, "component.paste_new", json!({"component": plate}));
    }
    let components: Vec<&str> = s.doc.components.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(components, ["Plate", "Plate (2)", "Plate (3)"]);
    let state = s.model.state();
    let mut bodies: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    bodies.sort_unstable();
    assert_eq!(bodies, ["Plate", "Plate (2)", "Plate (3)"]);
}

/// A Paste New copy has features of its own: editing the copy leaves the original as it was.
#[test]
fn a_paste_new_copy_is_independent_of_its_original() {
    let mut s = Session::default();
    let (part, _) = created(&mut s, "Part");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.paste_new", json!({"component": part}));
    run(&mut s, "timeline.edit", json!({"feature": "Extrude1 (2)", "set": {"extent": {"distance": "30"}}}));
    let state = s.model.state();
    let volume = |name: &str| solidcraft_kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
    assert!((volume("Block") - 500.0).abs() < 1e-6, "the original is as it was");
    assert!((volume("Block (2)") - 3000.0).abs() < 1e-6, "the copy changed");
}

/// What was pasted and moved keeps its place, name and component when the design is saved and
/// opened again.
#[test]
fn pasted_and_moved_things_survive_reopening() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    let (a, a_at) = created(&mut s, "A");
    run(&mut s, "occurrence.move", json!({"occurrence": a_at, "translate": [100,0,0]}));
    run(&mut s, "component.copy_bodies", json!({"bodies": ["Cube"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (_, b_at) = created(&mut s, "B");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [50, 0, 0], "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": b_at, "parent": a}));
    let before = s.world_state().unwrap();
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    let after = reopened.world_state().unwrap();
    for name in ["Cube", "Cube (2)", "Pin"] {
        let (was, is) = (before.body(name).unwrap().mesh().bounds(), after.body(name).unwrap().mesh().bounds());
        assert!(was.min.dist(is.min) < 1e-6 && was.max.dist(is.max) < 1e-6, "{name}: {was:?} → {is:?}");
    }
    let state = reopened.model.state();
    assert_eq!(reopened.doc.model_body_component(state.body("Cube (2)").unwrap()), a);
    assert_eq!(reopened.doc.occurrences.iter().find(|o| o.id == b_at).unwrap().parent, a);
}

/// A body seen in another placement of its component (`Cube (B:2)`) copies from there: the copy
/// is of that body, named after it, and sits where that placement shows it.
#[test]
fn a_body_seen_in_another_placement_copies_from_there() {
    let mut s = Session::default();
    let (b, _) = created(&mut s, "B");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"component": b, "translate": [0,100,0]}))["occurrence"].as_u64().unwrap();
    let shown = s.occurrence_placement(&[second]).unwrap().bodies[0].world.clone();
    assert_ne!(shown, "Cube");
    let out = run(&mut s, "component.copy_bodies", json!({"bodies": [shown.clone()], "component": 0}));
    assert_eq!(out["bodies"], json!(["Cube (2)"]));
    let world = s.world_state().unwrap();
    let (seen, copy) = (world.body(&shown).unwrap().mesh().bounds(), world.body("Cube (2)").unwrap().mesh().bounds());
    assert!(seen.min.dist(copy.min) < 1e-6 && seen.max.dist(copy.max) < 1e-6, "{seen:?} vs {copy:?}");
    let state = s.model.state();
    assert_eq!(s.doc.model_body_component(state.body("Cube (2)").unwrap()), 0);
}

/// A nested assembly's body listing, and the indexed placement agreeing with the plain walk
/// (#7502: listing a subtree must cost the subtree, not the subtree times the design).
#[test]
fn occurrence_bodies_lists_a_nested_assembly() {
    let mut s = Session::default();
    let (_outer, outer) = created(&mut s, "Outer");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Shell"}));
    let (_middle, middle) = created(&mut s, "Middle");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Plate"}));
    let (_inner, inner) = created(&mut s, "Inner");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Pin"}));
    let deep = [outer, middle, inner];
    let sorted = |v: Vec<String>| {
        let mut v = v;
        v.sort();
        v
    };
    assert_eq!(sorted(s.occurrence_bodies(&deep, true).unwrap()), ["Pin"]);
    assert_eq!(sorted(s.occurrence_bodies(&[outer, middle], true).unwrap()), ["Pin", "Plate"]);
    assert_eq!(sorted(s.occurrence_bodies(&[outer], true).unwrap()), ["Pin", "Plate", "Shell"]);
    assert_eq!(sorted(s.occurrence_bodies(&[outer, middle], false).unwrap()), ["Plate"]);
    // The indexed placement answers exactly what the plain walk does.
    for path in [&deep[..], &[outer, middle][..], &[outer][..]] {
        let (indexed, walked) = (s.occurrence_placement(path).unwrap(), s.occurrence_placement_walk(path).unwrap());
        assert_eq!(indexed.component, walked.component);
        assert_eq!(indexed.name, walked.name);
        assert_eq!(indexed.world, walked.world);
        assert_eq!(indexed.bodies.len(), walked.bodies.len());
        for (a, b) in indexed.bodies.iter().zip(&walked.bodies) {
            assert_eq!((a.source.as_str(), a.world.as_str()), (b.source.as_str(), b.world.as_str()));
        }
    }
}

/// A burst of other paths retires single remembered answers instead of clearing the whole
/// cache, so the active occurrence's listing survives and needn't re-expand (#7502).
#[test]
fn occurrence_bodies_cache_retires_one_answer_when_full() {
    let mut s = Session::default();
    let (_assembly, assembly) = created(&mut s, "Assembly");
    let (part, _) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Part"}));
    let mut copies = Vec::new();
    for i in 0..130 {
        let o = run(&mut s, "occurrence.copy", json!({"component": part, "translate": [i as f64 * 10.0, 0.0, 0.0]}))["occurrence"].as_u64().unwrap();
        copies.push(o);
    }
    // The active listing (the whole assembly) is asked first and remembered.
    let root = vec![assembly];
    assert_eq!(s.occurrence_bodies(&root, true).unwrap().len(), 131);
    // Then a burst of per-copy queries: 260 more keys, over the cache's 256-entry limit.
    for o in &copies {
        let path = vec![assembly, *o];
        assert_eq!(s.occurrence_bodies(&path, false).unwrap().len(), 1);
        assert_eq!(s.occurrence_bodies(&path, true).unwrap().len(), 1);
    }
    let guard = s.occurrence_bodies_cache.lock().unwrap();
    let cache = guard.as_ref().unwrap();
    assert!(cache.bodies.contains_key(&(root.clone(), true)), "the active listing survives a burst of other paths");
    assert!(cache.bodies.len() <= 256, "the cache stays bounded at its limit");
    drop(guard);
    assert_eq!(s.occurrence_bodies(&root, true).unwrap().len(), 131);
}

/// Listing a subtree makes the design's name index once, not once for each placement in it: an
/// assembly's active placement is listed at every model scene build, and making the index for
/// each of its placements cost the subtree times the design (about 70 ms a build on a 561-body
/// assembly, each appearance edit a frame of over 100 ms).
#[test]
fn listing_a_subtree_makes_the_name_index_once() {
    let mut s = Session::default();
    let (_assembly, assembly) = created(&mut s, "Assembly");
    let (part, _) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Part"}));
    for i in 0..130 {
        run(&mut s, "occurrence.copy", json!({"component": part, "translate": [i as f64 * 10.0, 0.0, 0.0]}));
    }
    crate::occurrences::NAME_INDEXES.with(|n| n.set(0));
    let listed = s.occurrence_bodies(&[assembly], true).unwrap();
    assert_eq!(listed.len(), 131);
    assert_eq!(crate::occurrences::NAME_INDEXES.with(std::cell::Cell::get), 1, "one name index for the 131 placements");
    let mut unique = listed.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 131, "each placement's body has its own world name");
}

/// Asking for the placements one at a time (each Browser row asks for its own after a design
/// change) makes the design's name index once, not once for each placement: on a 1000-body
/// assembly that was over 120 ms of the frame after each change. The names are the same.
#[test]
fn placements_asked_one_by_one_make_the_name_index_once() {
    let mut s = Session::default();
    let (assembly_component, _assembly) = created(&mut s, "Assembly");
    run(&mut s, "component.activate", json!({"component": assembly_component}));
    let (part, _) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Part"}));
    for i in 0..130 {
        run(&mut s, "occurrence.copy", json!({"component": part, "translate": [i as f64 * 10.0, 0.0, 0.0]}));
    }
    // Every placement, the design itself (its empty path) left out.
    let placements: Vec<_> = s.doc.placements().into_iter().filter(|(_, path, _)| !path.is_empty()).collect();
    assert_eq!(placements.len(), 132, "the assembly, the part and its 130 copies");
    crate::occurrences::NAME_INDEXES.with(|n| n.set(0));
    let asked: Vec<_> = placements.iter().map(|(_, path, _)| s.occurrence_placement(path).unwrap()).collect();
    let made = crate::occurrences::NAME_INDEXES.with(std::cell::Cell::get);
    assert!(made <= 1, "one name index for the 132 placements, not {made}");
    let state = s.model.state();
    let mut named = 0;
    for placement in &asked {
        for body in &placement.bodies {
            assert_eq!(body.world, s.doc.world_body_name(&state, &body.source, placement.component, &placement.path));
            named += 1;
        }
    }
    assert_eq!(named, 131, "each placed body is named");
}

/// Finding the bodies a hidden placement hides looks at each placed body once, not at every
/// body of the design for every placement: with anything hidden, each design change and each
/// joint drag frame paid the placements times the bodies.
#[test]
fn bodies_hidden_by_a_placement_look_at_each_placed_body_once() {
    let mut s = Session::default();
    let (assembly_component, assembly) = created(&mut s, "Assembly");
    let mut copies = Vec::new();
    for p in 0..8 {
        run(&mut s, "component.activate", json!({"component": assembly_component}));
        let (part, _) = created(&mut s, &format!("Part{p}"));
        run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": format!("Part{p}")}));
        for i in 1..8 {
            let o = run(&mut s, "occurrence.copy", json!({"component": part, "translate": [i as f64 * 10.0, p as f64 * 10.0, 0.0]}));
            copies.push(o["occurrence"].as_u64().unwrap());
        }
    }
    let hidden = vec![assembly, copies[0]];
    let shown = vec![assembly, copies[1]];
    run(&mut s, "browser.visibility", json!({"paths": [hidden], "visible": false}));
    let hidden_body = s.occurrence_bodies(&hidden, false).unwrap();
    let shown_body = s.occurrence_bodies(&shown, false).unwrap();
    assert_eq!((hidden_body.len(), shown_body.len()), (1, 1));
    // A design change: the hidden bodies are found again.
    s.doc_mut();
    crate::occurrences::HIDDEN_BY_PARENTS_CHECKS.with(|n| n.set(0));
    assert!(!s.body_visible(&hidden_body[0]), "the hidden placement's body is hidden");
    assert!(s.body_visible(&shown_body[0]), "another placement of the same part stays shown");
    // 8 parts placed 8 times each, one body apiece; asking every body at every placement was about 8 times this.
    let checks = crate::occurrences::HIDDEN_BY_PARENTS_CHECKS.with(std::cell::Cell::get);
    assert_eq!(checks, 64, "each placed body is looked at once");
}

/// A connector's boss extruded To Object up to the shell of another component joins the
/// connector only: the shell it runs to stays its own body in its own component, and the PCB
/// sketched on the shell afterwards is still made (a Join extrude to an object joined the body
/// it ran to across components, 0.24.1).
#[test]
fn join_extrude_to_a_body_of_another_component_leaves_that_body_alone() {
    let mut s = Session::default();
    let (shell, _) = created(&mut s, "Shell");
    run(&mut s, "solid.box", json!({"corner":[-20,-20,20],"length":40,"width":40,"height":5,"body_name":"Shell"}));
    let (connector, _) = created(&mut s, "Connector");
    run(&mut s, "solid.cylinder", json!({"radius":6,"height":10,"body_name":"Connector"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":{"face":[0,0,10]},"project_edges":false}))["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(sketch).unwrap().plane;
    let centre = plane.to_local(cad_values::Vec3::new(0.0, 0.0, 10.0));
    run(&mut s, "sketch.circle.center", json!({"center":[centre.x, centre.y],"radius":4}));
    run(&mut s, "sketch.finish", json!({}));
    // The boss runs up to the shell's underside and joins the connector it was sketched on.
    run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[0,0,20],"operation":"join","targets":["Connector"]}));
    let (pcb, _) = created(&mut s, "PCB");
    run(&mut s, "solid.box", json!({"corner":[-15,-15,25],"length":30,"width":30,"height":1.6,"body_name":"PCB"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let st = s.model.state();
    let mut names: Vec<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Connector", "PCB", "Shell"], "three bodies, none merged into another");
    for (name, component) in [("Shell", shell), ("Connector", connector), ("PCB", pcb)] {
        assert_eq!(s.doc.model_body_component(st.body(name).unwrap()), component, "{name} stays in its component");
    }
    let volume = |name: &str| solidcraft_kernel::measure(&st.body(name).unwrap().body).unwrap().volume;
    let pi = std::f64::consts::PI;
    assert!((volume("Shell") - 8000.0).abs() < 1e-3, "the shell is unchanged: {}", volume("Shell"));
    assert!((volume("Connector") - (pi * 36.0 * 10.0 + pi * 16.0 * 10.0)).abs() < 1.0, "the connector took the boss: {}", volume("Connector"));
}

/// Mirror Components (#8400): a plate 40 × 20 × 5 (symmetric about its own mid-planes) and an L
/// bracket with a gusset at one end (symmetric about none), placed off centre.
fn mirror_parts() -> (Session, u64, u64) {
    let mut s = Session::default();
    let (_, plate) = created(&mut s, "Plate");
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5}));
    run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": [30, 10, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (_, bracket) = created(&mut s, "Bracket");
    run(&mut s, "parameters.add", json!({"name": "reach", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "reach", "width": 30, "height": 5}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 30, "height": 35, "operation": "join"}));
    run(&mut s, "solid.box", json!({"length": 15, "width": 5, "height": 15, "corner": [5, 0, 5], "operation": "join"}));
    run(&mut s, "occurrence.move", json!({"occurrence": bracket, "translate": [30, -60, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    (s, plate, bracket)
}

fn placed(s: &mut Session, occurrence: u64) -> (Value, Value) {
    let r = run(s, "occurrence.properties", json!({"occurrence": occurrence}));
    (r["total"]["bbox"].clone(), r["total"]["center_of_mass"].clone())
}

/// A component name two components share is refused as ambiguous, with their ids, as other
/// component commands refuse it; it used to say no component had that name.
#[test]
fn a_mirror_of_a_shared_component_name_says_it_is_shared() {
    let (mut s, plate, _) = mirror_parts();
    for c in s.doc_mut().components.iter_mut().filter(|c| c.name == "Bracket") {
        c.name = "Plate".into();
    }
    let mut ids: Vec<u64> = s.doc.components.iter().filter(|c| c.name == "Plate").map(|c| c.id).collect();
    ids.sort_unstable();
    let ids: Vec<String> = ids.iter().map(u64::to_string).collect();
    let e = s.execute("component.mirror", &json!({"components": ["Plate"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e.contains(&format!("ambiguous component `Plate`; matching IDs: {}", ids.join(", "))), "{e}");
    // The plate's own placement still names one of them.
    run(&mut s, "component.mirror", json!({"components": [plate.to_string()], "plane": "YZ"}));
}

#[test]
fn a_symmetric_part_is_mirrored_as_another_placement_of_itself() {
    let (mut s, plate, _) = mirror_parts();
    let r = run(&mut s, "component.mirror", json!({"components": ["Plate"], "plane": "YZ"}));
    let m = &r["mirrored"][0];
    assert_eq!(m["as"], "instance");
    assert_eq!(m["source"], plate);
    assert_eq!(m["symmetry"], "X");
    assert_eq!(m["follows"], true);
    let mirror = m["occurrence"].as_u64().unwrap();
    let o = s.doc.occurrences.iter().find(|o| o.id == mirror).unwrap();
    assert_eq!(o.component, s.doc.occurrences.iter().find(|o| o.id == plate).unwrap().component);
    assert!(solidcraft_doc::valid_transfer_matrix(&o.transform), "a placement stays rigid: {:?}", o.transform);
    // The plate spans x 30…70: its mirror image across YZ spans x −70…−30.
    let (bbox, com) = placed(&mut s, mirror);
    near(&bbox["min"][0], -70.0);
    near(&bbox["max"][0], -30.0);
    near(&bbox["min"][1], 10.0);
    near(&bbox["max"][1], 30.0);
    near(&com[0], -50.0);
    // It follows the plate when the plate moves, and when it turns.
    run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": [10, 5, 0]}));
    let (bbox, _) = placed(&mut s, mirror);
    near(&bbox["min"][0], -80.0);
    near(&bbox["max"][0], -40.0);
    near(&bbox["min"][1], 15.0);
    run(&mut s, "occurrence.move", json!({"occurrence": plate, "axis": [0, 0, 1], "angle": "90 deg", "origin": [40, 15, 0], "space": "world"}));
    let (source_box, source_com) = placed(&mut s, plate);
    let (bbox, com) = placed(&mut s, mirror);
    near(&bbox["min"][0], -source_box["max"][0].as_f64().unwrap());
    near(&bbox["max"][0], -source_box["min"][0].as_f64().unwrap());
    near(&com[1], source_com[1].as_f64().unwrap());
    // It is placed by its source only, and a deleted source leaves it where it is, free.
    let refused = s.execute("occurrence.move", &json!({"occurrence": mirror, "translate": [1, 0, 0]})).unwrap_err().to_string();
    assert!(refused.contains("mirror image of Plate:1"), "{refused}");
    run(&mut s, "selection.delete", json!({"occurrences": [plate]}));
    assert!(s.doc.assembly.mirrors.is_empty());
    run(&mut s, "occurrence.move", json!({"occurrence": mirror, "translate": [1, 0, 0]}));
}

#[test]
fn a_part_that_is_not_symmetric_is_refused_as_an_instance_and_mirrored_as_an_opposite_hand() {
    let (mut s, _, bracket) = mirror_parts();
    let doc = s.doc.clone();
    let refused = s.execute("component.mirror", &json!({"components": ["Bracket:1"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(refused.contains("not symmetric") && refused.contains("opposite_hand"), "{refused}");
    assert_eq!(s.doc, doc);
    let (source_box, source_com) = placed(&mut s, bracket);
    // The new part, through solid.mirror as through component.mirror.
    let r =
        run(&mut s, "solid.mirror", json!({"components": ["Bracket"], "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}, "as": "opposite_hand"}));
    let m = &r["mirrored"][0];
    assert_eq!(m["as"], "opposite_hand");
    assert_eq!(m["name"], "Bracket (mirror):1");
    let (mirror, part) = (m["occurrence"].as_u64().unwrap(), m["component"].as_u64().unwrap());
    assert!(s.doc.feature(m["feature"].as_u64().unwrap()).is_some_and(|f| f.component == part));
    // Exactly the mirror image: the box and the centre of mass reflected across YZ.
    let (bbox, com) = placed(&mut s, mirror);
    near(&bbox["min"][0], -source_box["max"][0].as_f64().unwrap());
    near(&bbox["max"][0], -source_box["min"][0].as_f64().unwrap());
    for k in 1..3 {
        near(&bbox["min"][k], source_box["min"][k].as_f64().unwrap());
        near(&com[k], source_com[k].as_f64().unwrap());
    }
    near(&com[0], -source_com[0].as_f64().unwrap());
    // `solid.mirror` takes components or bodies, not both, and the component options need them.
    let doc = s.doc.clone();
    for (p, says) in [
        (json!({"components": ["Bracket"], "bodies": ["Body1"], "plane": "XY"}), "does not go with `components`"),
        (json!({"bodies": ["Body1"], "as": "opposite_hand", "plane": "XY"}), "needs `components`"),
    ] {
        let refused = s.execute("solid.mirror", &p).unwrap_err().to_string();
        assert!(refused.contains(says), "{refused}");
    }
    assert_eq!(s.doc, doc);
    // The source's features carry over; it follows the source when it moves.
    run(&mut s, "parameters.change", json!({"name": "reach", "expression": "60 mm"}));
    run(&mut s, "occurrence.move", json!({"occurrence": bracket, "translate": [0, 0, 10]}));
    let (source_box, source_com) = placed(&mut s, bracket);
    let (bbox, com) = placed(&mut s, mirror);
    near(&bbox["min"][0], -source_box["max"][0].as_f64().unwrap());
    near(&bbox["min"][2], 10.0);
    near(&com[0], -source_com[0].as_f64().unwrap());
    // Placed once, it no longer follows.
    let once = run(&mut s, "component.mirror", json!({"components": ["Bracket:1"], "plane": "XZ", "as": "opposite_hand", "follow": false}));
    assert_eq!(once["mirrored"][0]["follows"], false);
    assert_eq!(once["mirrored"][0]["name"], "Bracket (mirror 2):1");
    assert_eq!(s.doc.assembly.mirrors.len(), 1);
}

/// Paste New of a subassembly that holds a mirrored placement copies the mirror too, when the
/// mirror's plane and source are in the copy; otherwise the reply says the copy no longer follows.
#[test]
fn a_pasted_subassembly_keeps_its_mirrored_part_following_the_copy() {
    let mut s = Session::default();
    let (rig, _) = created(&mut s, "Rig");
    let (_, plate) = created(&mut s, "Plate");
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5}));
    run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": [30, 10, 0]}));
    run(&mut s, "component.activate", json!({"component": rig}));
    // With Rig active, the plane is Rig's own YZ plane.
    run(&mut s, "solid.mirror", json!({"components": ["Plate"], "plane": "YZ", "as": "instance"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pasted = run(&mut s, "component.paste_new", json!({"component": rig, "translate": [0, 200, 0]}));
    assert_eq!(pasted["notices"], json!([]), "{pasted}");
    let copy = pasted["component"].as_u64().unwrap();
    let children: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.parent == copy).map(|o| o.id).collect();
    let [new_plate, new_image] = children[..] else { panic!("two placements in the copy: {children:?}") };
    assert_eq!(s.doc.assembly.mirrors.len(), 2);
    let (bbox, _) = placed(&mut s, new_image);
    near(&bbox["min"][0], -70.0);
    near(&bbox["min"][1], 210.0);
    run(&mut s, "occurrence.move", json!({"occurrence": new_plate, "translate": [10, 0, 0]}));
    let (bbox, _) = placed(&mut s, new_image);
    near(&bbox["min"][0], -80.0);
    near(&bbox["max"][0], -40.0);
    // The original's mirrored plate stays where it is.
    let image = s.doc.assembly.mirrors[0].occurrence;
    let (bbox, _) = placed(&mut s, image);
    near(&bbox["min"][0], -70.0);
    near(&bbox["min"][1], 10.0);

    // A mirror in the design's own YZ plane is not part of Rig: the copy is free, and says so.
    s.doc_mut().assembly.mirrors.truncate(1);
    s.doc_mut().assembly.mirrors[0].frame = 0;
    let pasted = run(&mut s, "component.paste_new", json!({"component": rig, "translate": [0, 400, 0]}));
    assert_eq!(s.doc.assembly.mirrors.len(), 1);
    let notices = pasted["notices"].to_string();
    assert!(notices.contains("no longer follows its mirror"), "{notices}");

    // Nor is another part's origin plane, though the mirror's frame is Rig's.
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (_, other) = created(&mut s, "Other");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    s.doc_mut().assembly.mirrors.clear();
    run(&mut s, "component.activate", json!({"component": rig}));
    run(&mut s, "solid.mirror", json!({"components": ["Plate"], "plane": format!("o:{other}/origin/YZ"), "as": "instance"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pasted = run(&mut s, "component.paste_new", json!({"component": rig, "translate": [0, 600, 0]}));
    assert_eq!(s.doc.assembly.mirrors.len(), 1, "{pasted}");
    assert!(pasted["notices"].to_string().contains("no longer follows its mirror"), "{pasted}");

    // Nor is an offset by a dimension of the other part's box.
    let outside = s.doc.features.iter().rev().find_map(|f| f.param_names.first().cloned()).unwrap();
    let base = Box::new(solidcraft_doc::PlaneRef::Origin { name: "YZ".into() });
    s.doc_mut().assembly.mirrors[0].plane = solidcraft_doc::PlaneRef::Offset { base, distance: outside.as_str().into() };
    let pasted = run(&mut s, "component.paste_new", json!({"component": rig, "translate": [0, 800, 0]}));
    assert_eq!(s.doc.assembly.mirrors.len(), 1, "{pasted}");
    assert!(pasted["notices"].to_string().contains("no longer follows its mirror"), "{pasted}");
}

/// The Mirror window sends a picked face as the plane: a component is mirrored across it as a
/// Mirror of bodies is, not refused for wanting a normal.
#[test]
fn a_component_is_mirrored_across_a_picked_face() {
    let (mut s, plate, _) = mirror_parts();
    // The plate spans 30..70 in x; mirrored across its own end face it spans 70..110.
    let r = run(&mut s, "solid.mirror", json!({"components": ["Plate"], "plane": {"face": [70, 20, 2.5]}, "as": "instance"}));
    let copy = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let (bbox, _) = placed(&mut s, copy);
    near(&bbox["min"][0], 70.0);
    near(&bbox["max"][0], 110.0);
    let (source_box, _) = placed(&mut s, plate);
    near(&source_box["max"][0], 70.0);
}

/// A picked face stays the mirror plane: found in the right place while another component is
/// active, and followed when its part moves.
#[test]
fn a_mirror_across_a_face_finds_it_with_a_component_active_and_follows_it() {
    let (mut s, plate, _) = mirror_parts();
    run(&mut s, "component.activate", json!({"component": "Plate"}));
    let r = run(&mut s, "component.mirror", json!({"components": ["Plate"], "plane": {"face": [70, 20, 2.5]}}));
    let copy = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let (bbox, _) = placed(&mut s, copy);
    near(&bbox["min"][0], 70.0);
    near(&bbox["max"][0], 110.0);
    run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": [10, 0, 0]}));
    let (bbox, _) = placed(&mut s, copy);
    near(&bbox["min"][0], 80.0);
    near(&bbox["max"][0], 120.0);
}

#[test]
fn a_mirrored_placement_stays_the_mirror_image_when_the_part_changes_size() {
    let mut s = Session::default();
    created(&mut s, "Bar");
    run(&mut s, "parameters.add", json!({"name": "reach", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": "reach", "width": 10, "height": 5, "corner": [10, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(&mut s, "component.mirror", json!({"components": ["Bar"], "plane": "YZ"}));
    let copy = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    run(&mut s, "parameters.change", json!({"name": "reach", "expression": "50 mm"}));
    let (bbox, _) = placed(&mut s, copy);
    near(&bbox["min"][0], -60.0);
    near(&bbox["max"][0], -10.0);
}

#[test]
fn a_part_inside_a_subassembly_placed_twice_is_not_mirrored_by_guesswork() {
    let mut s = Session::default();
    let (sub, _) = created(&mut s, "Sub");
    created(&mut s, "Leaf");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": sub, "translate": [100, 0, 0]}));
    let doc = s.doc.clone();
    let refused = s.execute("component.mirror", &json!({"components": ["Leaf"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(refused.contains("placed more than once"), "{refused}");
    assert_eq!(s.doc, doc);
}

#[test]
fn mirrored_occurrences_survive_saving_and_hostile_mirrors_are_ignored() {
    let (mut s, plate, _) = mirror_parts();
    run(&mut s, "component.mirror", json!({"components": [plate.to_string()], "plane": {"origin": [-5, 0, 0], "normal": [1, 0, 0]}}));
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.assembly.mirrors, s.doc.assembly.mirrors);
    // A forced mirror of a part that is not symmetric places it anyway, about its own X.
    let forced = run(&mut s, "component.mirror", json!({"components": ["Bracket"], "plane": "YZ", "symmetry": "x"}));
    assert_eq!(forced["mirrored"][0]["symmetry"], "X");
    for bad in [
        json!({"components": [], "plane": "YZ"}),
        json!({"components": ["root"], "plane": "YZ"}),
        json!({"components": ["Nothing"], "plane": "YZ"}),
        json!({"components": ["Plate"], "plane": "Nowhere"}),
        json!({"components": ["Plate"], "plane": "YZ", "as": "sideways"}),
        json!({"components": ["Plate"], "plane": "YZ", "symmetry": "W"}),
        json!({"components": ["Plate"], "plane": {"origin": [0, 0, 0], "normal": [0, 0, 0]}}),
    ] {
        assert!(s.execute("component.mirror", &bad).is_err(), "{bad}");
    }
    // A design whose mirror points at nothing, or holds no reflection, opens and evaluates.
    let mut doc = (*s.doc).clone();
    doc.assembly.mirrors[0].local = solidcraft_doc::IDENTITY;
    doc.assembly.mirrors.push(solidcraft_doc::occurrence_mirror::OccurrenceMirror {
        occurrence: u64::MAX,
        source: 0,
        ..doc.assembly.mirrors[0].clone()
    });
    s.doc = std::sync::Arc::new(doc);
    s.refresh();
    assert_eq!(s.doc.assembly.mirrors.len(), 2);
}

/// A mirror plane placed by a parameter is one of the parameter's users: renaming the parameter
/// renames it there, and the mirror keeps following the plane.
#[test]
fn a_mirror_plane_follows_a_renamed_parameter() {
    let (mut s, _, _) = mirror_parts();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "5 mm"}));
    let r = run(&mut s, "component.mirror", json!({"components": ["Plate"], "plane": {"origin": ["gap", 0, 0], "normal": [1, 0, 0]}}));
    let mirror = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let users = run(&mut s, "parameters.users", json!({"name": "gap"}));
    assert_eq!(users["users"][0]["type"], "mirror", "{users}");
    assert_eq!(users["users"][0]["occurrence"], mirror, "{users}");
    assert!(s.execute("parameters.delete", &json!({"name": "gap"})).is_err(), "a parameter a mirror plane uses can't be deleted");
    run(&mut s, "parameters.rename", json!({"name": "gap", "new_name": "offset"}));
    run(&mut s, "parameters.change", json!({"name": "offset", "expression": "10 mm"}));
    // The plate spans x 30…70: across x = 10 its image spans x −50…−10.
    let (bbox, _) = placed(&mut s, mirror);
    near(&bbox["min"][0], -50.0);
    near(&bbox["max"][0], -10.0);
}

/// A mirror of a mirrored occurrence is placed from where its source is now, in the same refresh.
#[test]
fn a_mirror_of_a_mirror_follows_in_one_step() {
    let (mut s, plate, _) = mirror_parts();
    let r = run(&mut s, "component.mirror", json!({"components": ["Plate"], "plane": "YZ"}));
    let first = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let r = run(&mut s, "component.mirror", json!({"components": [first.to_string()], "plane": "XZ"}));
    let second = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    // The plate spans x 30…70, y 10…30; the second image is it turned half about z: x −70…−30, y −30…−10.
    run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": [10, 5, 0]}));
    let (bbox, _) = placed(&mut s, second);
    near(&bbox["min"][0], -80.0);
    near(&bbox["max"][0], -40.0);
    near(&bbox["min"][1], -35.0);
    near(&bbox["max"][1], -15.0);
}

/// An occurrence a mirror places moves with its source only: aligning it, reaching with it and
/// joining it are refused, as moving and dragging it are.
#[test]
fn a_mirrored_occurrence_is_not_aligned_reached_or_joined() {
    let (mut s, _, bracket) = mirror_parts();
    let r = run(&mut s, "component.mirror", json!({"components": ["Plate"], "plane": "YZ"}));
    let mirror = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let doc = s.doc.clone();
    let at = |o: u64| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    for (cmd, p) in [
        ("occurrence.align", json!({"paths": [[mirror]], "from": [0, 0, 0], "to": [5, 0, 0]})),
        ("joint.reach", json!({"occurrence": mirror, "point": [5, 0, 0]})),
        ("joint.create", json!({"type": "rigid", "a": at(bracket), "b": at(mirror)})),
        ("joint.create", json!({"type": "rigid", "a": at(mirror), "b": at(bracket)})),
    ] {
        let refused = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(refused.contains("mirror image of Plate:1"), "{cmd}: {refused}");
        assert_eq!(s.doc, doc, "{cmd} changed the design");
    }
}

/// A mirrored occurrence moved into a parent placed twice, through the parent's second
/// placement: the mirror places it again by the parent's first placement as the design
/// refreshes. The command reports that final placement, not the one worked out from the second,
/// and the occurrence is still the mirror image of its source.
#[test]
fn a_mirrored_occurrence_moved_into_a_second_placement_reports_where_its_mirror_puts_it() {
    let (mut s, _, _) = mirror_parts();
    let r = run(&mut s, "component.mirror", json!({"components": ["Plate"], "plane": "YZ"}));
    let mirror = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let c = run(&mut s, "component.create", json!({"name": "Holder", "activate": false}));
    let (holder, first) = (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap());
    let second = run(&mut s, "occurrence.copy", json!({"component": holder, "translate": [0, 100, 0]}))["occurrence"].as_u64().unwrap();
    let out = run(&mut s, "occurrence.reparent", json!({"occurrence": mirror, "parent": holder, "parent_path": [second]}));
    let o = s.doc.occurrences.iter().find(|o| o.id == mirror).unwrap();
    assert_eq!(o.parent, holder);
    assert_eq!(out["transform"], json!(o.transform), "the reported placement is the final one");
    // The plate spans x 30…70, y 10…30: through the first placement its image spans x −70…−30.
    let r = run(&mut s, "occurrence.properties", json!({"occurrence": mirror, "path": [first, mirror]}));
    let bbox = &r["total"]["bbox"];
    near(&bbox["min"][0], -70.0);
    near(&bbox["max"][0], -30.0);
    near(&bbox["min"][1], 10.0);
    near(&bbox["max"][1], 30.0);
}

/// An associative mirror image inherits its source's degrees of freedom in `joint.list`, and
/// pattern copies of that mirror image inherit them too (#34530).
#[test]
fn a_mirrored_occurrence_and_its_pattern_copies_inherit_their_sources_dof() {
    let dof_map = |s: &mut Session| -> std::collections::BTreeMap<u64, u64> {
        run(s, "joint.list", json!({}))["dof"]
            .as_array()
            .expect("dof array")
            .iter()
            .map(|e| (e["occurrence"].as_u64().expect("occ"), e["dof"].as_u64().expect("dof")))
            .collect()
    };

    // Exact repro from #34530: grounded Base, Pin rigidly joined to Base, mirror of Pin across YZ,
    // circular pattern of Pin, and circular pattern of the mirror image.
    let mut s = Session::default();
    let base = run(&mut s, "component.create", json!({"name": "Base", "grounded": true}))["occurrence"].as_u64().expect("base");
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 6, "corner": [-50, -50, -6]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}))["occurrence"].as_u64().expect("pin");
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Pin:1", "translate": [30, -40, 0]}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Pin:1", "b": "Base:1"}));
    let mirror =
        run(&mut s, "component.mirror", json!({"components": ["Pin:1"], "plane": "YZ"}))["mirrored"][0]["occurrence"].as_u64().expect("mirror");
    let source_copies: Vec<u64> =
        run(&mut s, "solid.pattern.circular", json!({"occurrences": [[pin]], "axis": "Z", "count": 3, "name": "Source copies"}))["occurrences"]
            .as_array()
            .expect("source copies")
            .iter()
            .map(|v| v.as_u64().expect("copy id"))
            .collect();
    let mirror_copies: Vec<u64> =
        run(&mut s, "solid.pattern.circular", json!({"occurrences": [[mirror]], "axis": "Z", "count": 3, "name": "Mirror copies"}))["occurrences"]
            .as_array()
            .expect("mirror copies")
            .iter()
            .map(|v| v.as_u64().expect("copy id"))
            .collect();
    assert_eq!(source_copies.len(), 2);
    assert_eq!(mirror_copies.len(), 2);

    let dofs = dof_map(&mut s);
    assert_eq!(dofs.get(&base), Some(&0), "base");
    assert_eq!(dofs.get(&pin), Some(&0), "source pin");
    for &c in &source_copies {
        assert_eq!(dofs.get(&c), Some(&0), "source copy {c}");
    }
    assert_eq!(dofs.get(&mirror), Some(&0), "mirror image should inherit source dof 0: {dofs:?}");
    for &c in &mirror_copies {
        assert_eq!(dofs.get(&c), Some(&0), "mirror copy {c} should inherit dof 0: {dofs:?}");
    }
    let free = run(&mut s, "joint.list", json!({"dof_free_only": true}));
    assert_eq!(free["dof"].as_array().expect("free dof").len(), 0, "dof_free_only: {free}");
    let inspected = run(&mut s, "inspect.free_occurrences", json!({}));
    assert_eq!(inspected["summary"]["free"], json!(0), "{inspected}");
    assert!(inspected.get("driven").is_none(), "nothing is left free by joints: {inspected}");

    // Mirror of a mirror (chained), mirror of a pattern copy, opposite-hand following mirror, and
    // non-following mirror (follow: false stays independent with dof 6).
    let mirror_of_mirror = run(&mut s, "component.mirror", json!({"components": [mirror.to_string()], "plane": "XZ"}))["mirrored"][0]["occurrence"]
        .as_u64()
        .expect("mirror of mirror");
    let mirror_of_copy =
        run(&mut s, "component.mirror", json!({"components": [source_copies[0].to_string()], "plane": "XZ"}))["mirrored"][0]["occurrence"]
            .as_u64()
            .expect("mirror of copy");
    let opp_hand =
        run(&mut s, "component.mirror", json!({"components": [pin.to_string()], "plane": "XZ", "as": "opposite_hand"}))["mirrored"][0]["occurrence"]
            .as_u64()
            .expect("opposite hand");
    let detached =
        run(&mut s, "component.mirror", json!({"components": [pin.to_string()], "plane": "XZ", "follow": false}))["mirrored"][0]["occurrence"]
            .as_u64()
            .expect("detached");
    let dofs = dof_map(&mut s);
    assert_eq!(dofs.get(&mirror_of_mirror), Some(&0), "mirror of mirror");
    assert_eq!(dofs.get(&mirror_of_copy), Some(&0), "mirror of pattern copy");
    assert_eq!(dofs.get(&opp_hand), Some(&0), "opposite-hand following mirror");
    assert_eq!(dofs.get(&detached), Some(&6), "non-following mirror stays independent");

    // Moving source (revolute, dof 1), free source (dof 6), and closed-loop DOF reduction (1 -> 0).
    let mut s = Session::default();
    let base = run(&mut s, "component.create", json!({"name": "Base", "grounded": true}))["occurrence"].as_u64().expect("base");
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 6, "corner": [-50, -50, -6]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let arm = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}))["occurrence"].as_u64().expect("arm");
    run(&mut s, "solid.box", json!({"length": 10, "width": 4, "height": 4, "corner": [20, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": base, "b": arm, "at": {"occurrence": base, "point": [20, 0, 0], "z": [0, 0, 1]}}));
    let arm_mirror =
        run(&mut s, "component.mirror", json!({"components": ["Arm"], "plane": "YZ"}))["mirrored"][0]["occurrence"].as_u64().expect("arm mirror");
    let arm_mirror_copy = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"occurrences": [[arm_mirror]], "dir1": [0, 1, 0], "count1": 2, "spacing1": 15}),
    )["occurrences"][0]
        .as_u64()
        .expect("arm mirror copy");
    let loose = run(&mut s, "component.create", json!({"name": "Loose", "grounded": false}))["occurrence"].as_u64().expect("loose");
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 40, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let loose_mirror =
        run(&mut s, "component.mirror", json!({"components": ["Loose"], "plane": "YZ"}))["mirrored"][0]["occurrence"].as_u64().expect("loose mirror");

    let dofs = dof_map(&mut s);
    assert_eq!(dofs.get(&arm), Some(&1), "revolute source");
    assert_eq!(dofs.get(&arm_mirror), Some(&1), "revolute mirror");
    assert_eq!(dofs.get(&arm_mirror_copy), Some(&1), "pattern copy of revolute mirror");
    assert_eq!(dofs.get(&loose), Some(&6), "free source");
    assert_eq!(dofs.get(&loose_mirror), Some(&6), "mirror of free source");

    // Closing rigid joint locks the revolute loop to dof 0: mirror and its pattern copy reconcile.
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": base, "b": arm, "at": {"occurrence": base, "point": [20, 0, 0], "z": [0, 0, 1]}}));
    let dofs = dof_map(&mut s);
    assert_eq!(dofs.get(&arm), Some(&0), "loop-locked source");
    assert_eq!(dofs.get(&arm_mirror), Some(&0), "loop-locked mirror");
    assert_eq!(dofs.get(&arm_mirror_copy), Some(&0), "loop-locked pattern copy of mirror");
}

/// A pattern of bodies made in a component copies them about its own component's axis, so
/// moving that component's occurrence moves the copies of a body that lives elsewhere. The model
/// kept between edits must show them where a fresh evaluation does: a root block patterned four
/// times about the Z axis of component Part, then Part moved.
#[test]
fn a_pattern_of_another_components_body_follows_its_own_component_when_moved() {
    let boxes = |st: &solidcraft_doc::ModelState| -> Vec<String> {
        st.bodies
            .iter()
            .map(|b| {
                let bb = b.body.outline_bounds();
                format!("{} [{:.6} {:.6} {:.6}]..[{:.6} {:.6} {:.6}]", b.name, bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z)
            })
            .collect()
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-4, -27, 0], "length": 20, "width": 13, "height": 4}));
    created(&mut s, "Part");
    run(&mut s, "solid.pattern.circular", json!({"axis": "Z", "bodies": ["Body1"], "count": 4}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [6, -14, -3]}));
    let mut fresh = solidcraft_doc::Model::new();
    fresh.no_cache = true;
    fresh.evaluate(&s.doc);
    assert_eq!(boxes(&s.model.state()), boxes(&fresh.state()), "the kept model against a fresh evaluation");
}

#[test]
fn occurrence_align_moves_only_selected_instance_including_90_degree_face_mate() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Extrusion"}));
    let (comp, first) = (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 60, "body_name": "Beam"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]}))["occurrence"].as_u64().unwrap();

    // Activate the second instance (the user's exact workflow) and align its bottom face (-Z at
    // [45, 5, 0]) onto the first instance's +X side face ([10, 5, 30]): instance 2 turns 90 deg
    // to extend along +X, while instance 1 remains untouched.
    run(&mut s, "component.activate", json!({"component": comp, "occurrence": second, "path": [second]}));
    let features_before = s.doc.features.len();
    run(
        &mut s,
        "occurrence.align",
        json!({
            "occurrence": second,
            "path": [second],
            "from_face": [45, 5, 0],
            "to_face": [10, 5, 30]
        }),
    );
    assert_eq!(s.doc.features.len(), features_before, "aligning an occurrence must not add a body feature to the shared component");

    let st = s.world_state().unwrap();
    let b1 = st.body("Beam").unwrap().mesh().bounds();
    assert!((b1.min.x - 0.0).abs() < 1e-5 && (b1.max.x - 10.0).abs() < 1e-5, "{b1:?}");
    assert!((b1.min.y - 0.0).abs() < 1e-5 && (b1.max.y - 10.0).abs() < 1e-5, "{b1:?}");
    assert!((b1.min.z - 0.0).abs() < 1e-5 && (b1.max.z - 60.0).abs() < 1e-5, "{b1:?}");

    let b2 = st.body("Beam (Extrusion:2)").unwrap().mesh().bounds();
    assert!((b2.min.x - 10.0).abs() < 1e-5 && (b2.max.x - 70.0).abs() < 1e-5, "{b2:?}");
    assert!((b2.min.y - 0.0).abs() < 1e-5 && (b2.max.y - 10.0).abs() < 1e-5, "{b2:?}");
    // Onto the side face's plane only: the bottom keeps its height (#21331).
    assert!((b2.min.z + 5.0).abs() < 1e-5 && (b2.max.z - 5.0).abs() < 1e-5, "{b2:?}");

    // Grounded first part refuses without move_grounded, leaving both placements untouched.
    let doc_before = s.doc.clone();
    let err = s.execute("occurrence.align", &json!({"occurrence": first, "from": [0, 0, 0], "to": [5, 0, 0]})).unwrap_err().to_string();
    assert!(err.contains("grounded"), "{err}");
    assert_eq!(s.doc, doc_before);
}

#[test]
fn occurrence_align_supports_snaps_planes_flip_nested_paths_and_pending_capture() {
    let mut s = Session::default();
    let (_, parent) = created(&mut s, "Frame");
    run(&mut s, "occurrence.move", json!({"occurrence": parent, "axis": [0, 0, 1], "angle": "90 deg"}));
    let (_, child) = created(&mut s, "Bracket");
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 4, "corner": [5, 5, 10], "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    // Align the child under a 90-deg rotated parent onto XY plane along plane normal only (capture: false).
    let before = s.world_state().unwrap().body("Plate").unwrap().mesh().bounds();
    run(
        &mut s,
        "occurrence.align",
        json!({
            "paths": [[parent, child]],
            "from_face": [before.center().x, before.center().y, 10.0],
            "to_plane": "XY",
            "capture": false
        }),
    );
    let moved = s.world_state().unwrap().body("Plate").unwrap().mesh().bounds();
    assert!((moved.min.z - 0.0).abs() < 1e-5 && (moved.max.z - 4.0).abs() < 1e-5, "{moved:?}");
    assert!((moved.center().x - before.center().x).abs() < 1e-5 && (moved.center().y - before.center().y).abs() < 1e-5, "{moved:?}");

    // Revert drops the pending alignment; re-align with capture: true and vertex snap to origin.
    run(&mut s, "component.revert_position", json!({}));
    assert!((s.world_state().unwrap().body("Plate").unwrap().mesh().bounds().min.z - 10.0).abs() < 1e-5);

    run(
        &mut s,
        "occurrence.align",
        json!({
            "occurrence": child,
            "path": [parent, child],
            "from": {"snap": "vertex", "at": [before.min.x, before.min.y, before.min.z]},
            "to": "origin"
        }),
    );
    let at_origin = s.world_state().unwrap().body("Plate").unwrap().mesh().bounds();
    assert!(at_origin.min.dist(cad_values::Vec3::ZERO) < 1e-5, "{at_origin:?}");

    // Hostile / invalid parameters never panic.
    for bad_params in [
        json!({}),
        json!({"occurrence": 999999, "from": [0, 0, 0], "to": [1, 0, 0]}),
        json!({"paths": [], "from": [0, 0, 0], "to": [1, 0, 0]}),
        json!({"occurrence": child, "path": [parent, child], "from": [1e12, 0, 0], "to": [0, 0, 0]}),
        json!({"occurrence": child, "path": [parent, child], "from": {"snap": "bogus", "at": [0, 0, 0]}, "to": [0, 0, 0]}),
        json!({"occurrence": child, "path": [parent, child], "from_plane": "XY", "from": [0, 0, 0], "to": [0, 0, 1]}),
    ] {
        assert!(s.execute("occurrence.align", &bad_params).is_err(), "{bad_params}");
    }
}

#[test]
fn occurrence_align_keeps_every_pick_and_reports_shared_definitions() {
    // Frame holds Bracket and is placed twice (A and B). Aligning [A, Bracket] together with B
    // must move both picks: B is another placement of Frame, not an ancestor of [A, Bracket].
    let mut s = Session::default();
    let (frame, a) = created(&mut s, "Frame");
    let (_, bracket) = created(&mut s, "Bracket");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 4, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let b = run(&mut s, "occurrence.copy", json!({"component": frame, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    let origin = |s: &Session, path: &[u64]| solidcraft_doc::apply_point(&s.occurrence_placement(path).unwrap().world, cad_values::Vec3::ZERO);
    let (a0, ab0, b0, bb0) = (origin(&s, &[a]), origin(&s, &[a, bracket]), origin(&s, &[b]), origin(&s, &[b, bracket]));

    assert!(!s.occurrence_shared(&[a]) && !s.occurrence_shared(&[b]), "top-level placements are their own");
    assert!(s.occurrence_shared(&[a, bracket]) && s.occurrence_shared(&[b, bracket]), "Bracket's placement lives in Frame, placed twice");

    let r = run(&mut s, "occurrence.align", json!({"paths": [[a, bracket], [b]], "from": [0, 0, 0], "to": [5, 0, 0]}));
    assert_eq!(r["paths"], json!([[a, bracket], [b]]), "{r}");
    assert_eq!(r["shared"], json!([[a, bracket]]), "{r}");

    let shift = cad_values::Vec3::new(5.0, 0.0, 0.0);
    assert!(origin(&s, &[a]).dist(a0) < 1e-9, "A itself stays");
    assert!(origin(&s, &[a, bracket]).dist(ab0 + shift) < 1e-9, "the picked Bracket moves");
    assert!(origin(&s, &[b]).dist(b0 + shift) < 1e-9, "B moves");
    // B's Bracket moves with B and, sharing Frame's definition, with the other pick too.
    assert!(origin(&s, &[b, bracket]).dist(bb0 + shift + shift) < 1e-9);

    // A top-level-only alignment reports nothing shared.
    let r = run(&mut s, "occurrence.align", json!({"paths": [[b]], "from": [0, 0, 0], "to": [1, 0, 0]}));
    assert!(r.get("shared").is_none(), "{r}");
}

/// A length typed without a unit as a sum or a parameter (`1+1`, `w`) is read in its design's
/// units. A component pasted into a design with other units keeps its size and its place.
#[test]
fn a_component_pasted_from_another_design_keeps_lengths_typed_without_a_unit() {
    for (from, to, length) in [("in", "mm", "w"), ("in", "mm", "1+1"), ("mm", "in", "w"), ("mm", "in", "=w"), ("in", "cm", "w*2")] {
        let mut source = Session::default();
        run(&mut source, "document.units", json!({"units": from}));
        run(&mut source, "parameters.add", json!({"name": "w", "expression": "2", "unit": ""}));
        let (part, occurrence) = created(&mut source, "Part");
        run(&mut source, "component.activate", json!({"component": part}));
        run(&mut source, "solid.box", json!({"length": length, "width": 1, "height": 1, "corner": ["w", 0, 0], "body_name": "Cube"}));
        let was = source.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
        let copy = crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occurrence]]).unwrap();

        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": to}));
        s.foreign_copy = Some(std::sync::Arc::new(copy));
        run(&mut s, "component.paste_from_design", json!({}));
        let is = s.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
        assert!(was.min.dist(is.min) < 1e-6 && was.max.dist(is.max) < 1e-6, "{from} to {to}, {length}: {was:?} vs {is:?}");
    }
}

/// A body copied in another design pastes here as an imported body: at the world coordinates it
/// had there, into the component asked for (placed elsewhere), named as it was or numbered when
/// that name is taken, from one Import feature named as any import is, as one step to undo.
#[test]
fn a_body_copied_in_another_design_pastes_as_an_imported_body() {
    let mut source = Session::default();
    source.doc_mut().name = "Bracket".into();
    let (_, holder) = created(&mut source, "Holder");
    run(&mut source, "occurrence.move", json!({"occurrence": holder, "translate": [0,50,0]}));
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    let was = source.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
    let copy = crate::ForeignCopy::of(&source, vec!["Cube".into()], Vec::new()).unwrap();

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Cube"}));
    let (a, a_at) = created(&mut s, "A");
    run(&mut s, "occurrence.move", json!({"occurrence": a_at, "translate": [100,0,0]}));
    s.foreign_copy = Some(std::sync::Arc::new(copy));
    let undo = s.undo.len();
    let out = run(&mut s, "component.paste_from_design", json!({"component": a, "component_path": [a_at]}));
    assert_eq!(out["bodies"], json!(["Cube (2)"]));
    assert_eq!(out["feature"], "Import1");
    assert_eq!(s.undo.len(), undo + 1);
    let is = s.world_state().unwrap().body("Cube (2)").unwrap().mesh().bounds();
    assert!(was.min.dist(is.min) < 1e-6 && was.max.dist(is.max) < 1e-6, "{was:?} vs {is:?}");
    let state = s.model.state();
    assert_eq!(s.doc.model_body_component(state.body("Cube (2)").unwrap()), a);
    assert!(matches!(&s.doc.find_feature("Import1").unwrap().kind, solidcraft_doc::FeatureKind::Import { file, .. } if file == "Bracket (pasted)"));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body("Cube (2)").is_none());
}

#[test]
fn body_visual_style_follows_a_body_pasted_into_another_design() {
    let mut source = Session::default();
    let mut dest = Session::default();
    let cube = json!({"length":2,"width":2,"height":2,"body_name":"Cube"});
    run(&mut source, "solid.box", cube.clone());
    run(&mut source, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[5,0,0],"body_name":"Plain","operation":"new"}));
    run(&mut source, "body.visual_style", json!({"body":"Cube","style":"wireframe"}));
    let copy = crate::ForeignCopy::of(&source, vec!["Cube".into(), "Plain".into()], Vec::new()).unwrap();
    run(&mut source, "body.visual_style", json!({"body":"Cube","style":"inherit"}));
    run(&mut dest, "solid.box", cube);
    dest.foreign_copy = Some(std::sync::Arc::new(copy));
    let result = run(&mut dest, "component.paste_from_design", json!({"component":0}));
    assert_eq!(result["bodies"], json!(["Cube (2)", "Plain"]));
    assert_eq!(dest.doc.body_visual_styles.len(), 1);
    assert_eq!(dest.doc.body_visual_styles["Cube (2)"], solidcraft_doc::BodyVisualStyle::Wireframe);
    run(&mut dest, "edit.undo", json!({}));
    assert!(dest.doc.body_visual_styles.is_empty());
}

/// A body pasted from another design while an exploded view moves the target component is at
/// the world coordinates it had there once the target is shown assembled again.
#[test]
fn a_body_pasted_from_another_design_while_an_exploded_view_is_shown_keeps_its_world_position() {
    let mut source = Session::default();
    source.doc_mut().name = "Bracket".into();
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    let was = source.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
    let copy = crate::ForeignCopy::of(&source, vec!["Cube".into()], Vec::new()).unwrap();

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Block"}));
    let (a, a_at) = created(&mut s, "A");
    run(&mut s, "occurrence.move", json!({"occurrence": a_at, "translate": [100,0,0]}));
    // An exploded view needs two placements: B stays put.
    run(&mut s, "component.create", json!({"name": "B", "parent": 0, "activate": false}));
    let view = run(&mut s, "explode.create", json!({"moves": [{"occurrence": a_at, "translate": [0, 60, 0]}]}))["view"].as_u64().unwrap();
    run(&mut s, "explode.show", json!({"view": view}));
    s.foreign_copy = Some(std::sync::Arc::new(copy));
    run(&mut s, "component.paste_from_design", json!({"component": a, "component_path": [a_at]}));
    run(&mut s, "explode.show", json!({}));
    let is = s.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
    assert!(was.min.dist(is.min) < 1e-6 && was.max.dist(is.max) < 1e-6, "{was:?} vs {is:?}");
}

/// A body seen in another placement of its component ("Cube (Holder:2)") pastes into another
/// design under its own name, at that placement's position.
#[test]
fn a_body_seen_in_another_placement_pastes_into_another_design_under_its_own_name() {
    let mut source = Session::default();
    source.doc_mut().name = "Bracket".into();
    let (holder, first) = created(&mut source, "Holder");
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    run(&mut source, "component.activate", json!({"component": 0}));
    let second = run(&mut source, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
    run(&mut source, "occurrence.move", json!({"occurrence": second, "translate": [0,40,0]}));
    let seen = source.placed_document().world_body_name(&source.model.state(), "Cube", holder, &[second]);
    assert_ne!(seen, "Cube");
    let was = source.world_state().unwrap().body(&seen).unwrap().mesh().bounds();
    let copy = crate::ForeignCopy::of(&source, vec![seen], Vec::new()).unwrap();
    assert_eq!(copy.names, vec!["Cube".to_string()]);

    let mut s = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Default::default() };
    let out = run(&mut s, "component.paste_from_design", json!({}));
    assert_eq!(out["bodies"], json!(["Cube"]));
    let is = s.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
    assert!(was.min.dist(is.min) < 1e-6 && was.max.dist(is.max) < 1e-6, "{was:?} vs {is:?}");
}

// #12150: `occurrence.move` with `to` / `to_matrix` places the occurrence at a target pose, not
// on top of its current one.
#[test]
fn absolute_move_places_at_target_whatever_the_current_placement() {
    let mut s = Session::default();
    let (_, occ) = created(&mut s, "Part");
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [7,8,9], "axis": [1,0,0], "angle": "30 deg"}));
    for _ in 0..2 {
        let r = run(&mut s, "occurrence.move", json!({"occurrence": occ, "to": {"position": [10,20,30], "axis": [0,0,1], "angle": "90 deg"}}));
        let t = &r["transform"];
        near(&t[3][0], 10.0);
        near(&t[3][1], 20.0);
        near(&t[3][2], 30.0);
        // X turns onto Y about Z.
        near(&t[0][0], 0.0);
        near(&t[0][1], 1.0);
        near(&t[2][2], 1.0);
    }
    let r = run(&mut s, "occurrence.move", json!({"occurrence": occ, "to": {"position": [1,2,3]}}));
    near(&r["transform"][0][0], 1.0);
    near(&r["transform"][3][2], 3.0);
}

#[test]
fn absolute_move_to_matrix_in_world_under_a_turned_parent() {
    let mut s = Session::default();
    let (_, parent) = created(&mut s, "Parent");
    run(&mut s, "occurrence.move", json!({"occurrence": parent, "translate": [100,0,0], "axis": [0,0,1], "angle": "90 deg"}));
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    run(&mut s, "occurrence.move", json!({"occurrence": child, "path": [parent, child], "translate": [3,4,5]}));
    let target = json!([1, 0, 0, 10, 0, 1, 0, 20, 0, 0, 1, 30]);
    for _ in 0..2 {
        run(&mut s, "occurrence.move", json!({"occurrence": child, "path": [parent, child], "space": "world", "to_matrix": target}));
        let result = run(&mut s, "occurrence.properties", json!({"occurrence": child, "path": [parent,child]}));
        near(&result["total"]["center_of_mass"][0], 10.5);
        near(&result["total"]["center_of_mass"][1], 20.5);
        near(&result["total"]["center_of_mass"][2], 30.5);
    }
    // Local: the same numbers are the placement in the parent.
    let r = run(&mut s, "occurrence.move", json!({"occurrence": child, "to_matrix": target}));
    near(&r["transform"][3][0], 10.0);
    near(&r["transform"][3][1], 20.0);
}

/// `component.list`'s transform is column-major (its translation in the fourth row) and
/// `to_matrix` is row-major: the listed transform given back as it is stays refused, but the
/// refusal says it is column-major and to transpose it, not that it is projective. Its transpose
/// puts the occurrence back. A projective or scaled 4×4 keeps the old refusal.
#[test]
fn a_listed_transform_given_to_to_matrix_is_refused_as_column_major() {
    let mut s = Session::default();
    let (component, occ) = created(&mut s, "Part");
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "to": {"position": [0, -222.1, 0], "axis": [0, 0, 1], "angle": "90 deg"}}));
    let list = run(&mut s, "component.list", json!({}));
    let block = list["components"].as_array().unwrap().iter().find(|c| c["id"] == component).unwrap().clone();
    let listed = block["occurrences"].as_array().unwrap().iter().find(|o| o["id"] == occ).unwrap()["transform"].clone();
    near(&listed[3][1], -222.1);
    near(&listed[0][1], 1.0);
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "to": {"position": [5, 5, 5]}}));
    let flat: Vec<f64> = listed.as_array().unwrap().iter().flat_map(|c| c.as_array().unwrap().iter().map(|x| x.as_f64().unwrap())).collect();
    for given in [listed.clone(), Value::from(flat)] {
        let err = s.execute("occurrence.move", &json!({"occurrence": occ, "to_matrix": given})).unwrap_err().to_string();
        assert!(err.contains("column-major") && err.contains("transpose"), "{err}");
        assert!(!err.contains("projective"), "{err}");
    }
    let still = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().transform;
    assert!((still[3][0] - 5.0).abs() < 1e-9, "{still:?}");
    let rows: Vec<Vec<f64>> = (0..4).map(|row| (0..4).map(|col| listed[col][row].as_f64().unwrap()).collect()).collect();
    let r = run(&mut s, "occurrence.move", json!({"occurrence": occ, "to_matrix": Value::from(rows)}));
    for col in 0..4 {
        for row in 0..4 {
            near(&r["transform"][col][row], listed[col][row].as_f64().unwrap());
        }
    }
    for projective in
        [json!([[1, 0, 0, 3], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0.5, 1]]), json!([[2, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [1, 2, 3, 1]])]
    {
        let err = s.execute("occurrence.move", &json!({"occurrence": occ, "to_matrix": projective})).unwrap_err().to_string();
        assert!(err.contains("not affine") && !err.contains("column-major"), "{err}");
    }
}

#[test]
fn absolute_move_refuses_relative_keys_and_keeps_capture_and_grounding() {
    let mut s = Session::default();
    let (_, occ) = created(&mut s, "Part");
    for extra in [
        json!({"translate": [1,0,0]}),
        json!({"axis": [0,0,1]}),
        json!({"angle": 1}),
        json!({"origin": [0,0,0]}),
        json!({"matrix": [1,0,0,0,0,1,0,0,0,0,1,0]}),
        json!({"to_matrix": [1,0,0,0,0,1,0,0,0,0,1,0]}),
    ] {
        let mut p = json!({"occurrence": occ, "to": {"position": [1,2,3]}});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        assert!(s.execute("occurrence.move", &p).is_err(), "{p}");
    }
    assert!(s.execute("occurrence.move", &json!({"occurrence": occ, "to_matrix": [1,0,0,0,0,1,0,0,0,0,1,0], "translate": [1,0,0]})).is_err());
    assert!(s.execute("occurrence.move", &json!({"occurrence": occ, "to": {"axis": [0,0,1]}})).is_err());
    assert!(s.execute("occurrence.move", &json!({"occurrence": occ, "to": {"position": [0,0,0], "spin": 1}})).is_err());
    assert!(s.execute("occurrence.move", &json!({"occurrence": occ, "to_matrix": [2,0,0,0,0,1,0,0,0,0,1,0]})).is_err());
    let before = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().transform;
    let r = run(&mut s, "occurrence.move", json!({"occurrence": occ, "to": {"position": [5,0,0]}, "capture": false}));
    assert_eq!(r["pending"], json!(true));
    near(&r["transform"][3][0], 5.0);
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().transform, before);
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": true}));
    assert!(s.execute("occurrence.move", &json!({"occurrence": occ, "to": {"position": [9,0,0]}})).is_err());
    let r = run(&mut s, "occurrence.move", json!({"occurrence": occ, "to": {"position": [9,0,0]}, "move_grounded": true}));
    near(&r["transform"][3][0], 9.0);
}
/// The one resolution order, pinned at the engine's resolver sites: a feature (exact name)
/// first, then a datum key, then the origin aliases. A construction feature named like a datum
/// key resolves as the feature at every site (its saved reference names the feature, or its
/// geometry is where the feature is now); without the feature, the same key is the datum. The
/// dialog sites (`plane_by_name`, `axis_of`, `named_plane`) pin the same order in the ui tests.
#[test]
fn resolver_order_is_feature_first_at_every_site() {
    use crate::origins;
    use cad_values::Vec3;
    use solidcraft_doc::{FeatureKind, PlaneRef};
    let mut s = Session::default();
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "occurrence.move", json!({"occurrence": child, "translate": [100, 0, 0]}));
    // The features are created in the active component, and `component.create` made Child active:
    // back to the root, so "where the feature is now" is the root origin, not the child placement.
    run(&mut s, "component.activate", json!({"component": 0}));
    let axis_key = origins::key(&[child], "X");
    let plane_key = origins::key(&[child], "XY");
    // The features the datum-looking names resolve to at every site below.
    run(&mut s, "construct.axis.two_planes", json!({"a": "XY", "b": "XZ", "name": &axis_key}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "2 mm", "name": &plane_key}));

    // construct.geo: a saved reference keeps the feature's id.
    let axis_id = s.doc.find_feature(&axis_key).unwrap().id;
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XY", "line": {"axis": &axis_key}, "name": "Geo axis"}));
    let f = s.doc.features.iter().find(|f| f.name == "Geo axis").unwrap();
    let FeatureKind::ConstructionPlane { plane: PlaneRef::Perpendicular { line, .. } } = &f.kind else { panic!("{:?}", f.kind) };
    assert!(matches!(line.as_ref(), solidcraft_doc::construct::GeoRef::Axis { feature } if *feature == axis_id), "{line:?}");

    // named_axis_line: the axis is where the feature is now (the root origin), not the datum's.
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": &axis_key, "angle": "30 deg", "name": "Axis line"}));
    let f = s.doc.features.iter().find(|f| f.name == "Axis line").unwrap();
    let FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { axis_origin, .. } } = &f.kind else { panic!("{:?}", f.kind) };
    assert!(s.doc.eval_point(axis_origin).unwrap().dist(Vec3::ZERO) < 1e-9, "{axis_origin:?}");

    // axis_param: a revolve saves the construction axis by its id, not the datum.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": &axis_key, "angle": "180 deg", "name": "Revolved"}));
    let f = s.doc.features.iter().find(|f| f.name == "Revolved").unwrap();
    let FeatureKind::Revolve { axis: solidcraft_doc::AxisRef::Construction { feature, .. }, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!(feature.0, axis_id);

    // plane_param: a sketch on the named plane is attached to the feature, not the datum.
    let sid = run(&mut s, "sketch.create", json!({"plane": &plane_key, "name": "On the feature"}))["sketch"].as_u64().unwrap();
    let FeatureKind::Sketch { plane: PlaneRef::Construction { feature, .. }, .. } = &s.doc.feature(sid).unwrap().kind else {
        panic!("{:?}", s.doc.feature(sid).unwrap().kind)
    };
    let named = s.doc.features.iter().find(|f| f.name == plane_key).unwrap().id;
    assert_eq!(feature.0, named);

    // shown_item: the exact name is the feature, and a datum key with no feature is the datum.
    run(&mut s, "browser.visibility", json!({"items": [&axis_key], "visible": false}));
    assert!(s.visibility.hidden_origin.iter().any(|h| h == &axis_key), "the feature hides by its exact name");
    run(&mut s, "browser.visibility", json!({"items": [origins::key(&[child], "Y")], "visible": false}));
    assert!(s.visibility.hidden_origin.iter().any(|h| h == &origins::key(&[child], "Y")), "the datum item hides by its key");
}

/// The world axes keep the precedence they always had at the axis resolvers: X, Y and Z name
/// the design's axes before a construction axis answers to the same letters, however it is
/// cased (#7313 review). An angled plane about `x` stands on the world axis, as it did before
/// component origins, not on a construction axis named `x`.
#[test]
fn world_axis_names_keep_their_precedence_at_the_axis_resolvers() {
    use cad_values::Vec3;
    use solidcraft_doc::{FeatureKind, PlaneRef};
    let mut s = Session::default();
    // An older design can hold a construction axis named like a world axis (case included):
    // away from the origin, so the geometry tells which one the command took.
    run(&mut s, "construct.axis.two_points", json!({"a":{"point":[7,0,0]},"b":{"point":[12,0,0]},"name":"x"}));
    for name in ["x", "X"] {
        run(&mut s, "construct.plane.at_angle", json!({"base":"XY","axis":name,"angle":"30 deg","name":format!("Angled {name}")}));
        let f = s.doc.features.iter().find(|f| f.name == format!("Angled {name}")).unwrap();
        let FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { axis_origin, .. } } = &f.kind else { panic!("{:?}", f.kind) };
        assert!(
            s.doc.eval_point(axis_origin).unwrap().dist(Vec3::ZERO) < 1e-9,
            "{name}: the world axis, not the construction axis at {axis_origin:?}"
        );
    }
}

/// Look At keeps the world planes for their names: a picked `XY` looks at the design's XY
/// plane, not at a construction plane of the same name (an older design can hold one), as it
/// did before component origins (#7313 review). A datum key without a feature of its name
/// still follows its placement.
#[test]
fn look_at_keeps_the_world_planes_for_their_names() {
    use crate::origins;
    use cad_values::Vec3;
    let mut s = Session::default();
    let (_, occurrence) = created(&mut s, "Part");
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[0,0,5]}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":"3 mm","name":"Old plane"}));
    // The commands refuse a plane named like a world plane today; an older design predates
    // that check, so the fixture renames it by hand.
    s.doc_mut().features.iter_mut().find(|f| f.name == "Old plane").unwrap().name = "XY".into();
    s.selection = vec![crate::Sel::Plane { name: "XY".into(), feature: None }];
    run(&mut s, "view.normal_to", json!({}));
    let camera = s.camera.unwrap();
    assert!(camera.target.dist(Vec3::ZERO) < 1e-9, "the design's XY plane, not the construction plane of the same name at {:?}", camera.target);
    let key = origins::key(&[occurrence], "XY");
    s.selection = vec![crate::Sel::Plane { name: key, feature: None }];
    run(&mut s, "view.normal_to", json!({}));
    let camera = s.camera.unwrap();
    assert!(camera.target.dist(Vec3::new(0., 0., 5.)) < 1e-9, "the datum follows its placement: {:?}", camera.target);
}

/// Where an occurrence's bodies' centre of mass is, in the world.
fn centre(s: &mut Session, occurrence: u64) -> [f64; 3] {
    let r = run(s, "occurrence.properties", json!({"occurrence": occurrence}));
    let c = &r["total"]["center_of_mass"];
    [c[0].as_f64().unwrap(), c[1].as_f64().unwrap(), c[2].as_f64().unwrap()]
}

fn at(c: [f64; 3], expected: [f64; 3]) {
    assert!(c.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "{c:?} != {expected:?}");
}

/// #8192: an occurrence moved by a translation typed as expressions (a STEP part placed at a
/// station that is a parameter) sits where they work out to, keeps them, and moves with the
/// parameter: after a change, past another move of it, through undo, a rename, and saving and
/// opening the design.
#[test]
fn an_occurrence_moved_by_expressions_follows_its_parameters() {
    let (dir, path) = temp_design("expressed-move", "solidcraft");
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    // The box's centre is (1, 0.5, 0.5) in its component.
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["0 mm", "dy", 0]}));
    at(centre(&mut s, occ), [1.0, 10.5, 0.5]);
    let o = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap();
    assert_eq!(o.expressed_moves.len(), 1);
    assert_eq!(o.expressed_moves[0].translate, [None, Some("dy".to_string()), None], "text that names no parameter is a number");

    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
    at(centre(&mut s, occ), [1.0, 25.5, 0.5]);
    // Another move of it stays: the parameter moves it on from there.
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [5, 0, 0]}));
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "3 mm"}));
    at(centre(&mut s, occ), [6.0, 3.5, 0.5]);
    run(&mut s, "edit.undo", json!({}));
    at(centre(&mut s, occ), [6.0, 25.5, 0.5]);
    // A renamed parameter carries into the move; one it uses can't be deleted.
    run(&mut s, "parameters.rename", json!({"name": "dy", "new_name": "station"}));
    let e = s.execute("parameters.delete", &json!({"name": "station"})).unwrap_err().to_string();
    assert!(e.contains("occurrence Block:1 (translate y)"), "{e}");
    run(&mut s, "parameters.change", json!({"name": "station", "expression": "12 mm"}));
    at(centre(&mut s, occ), [6.0, 12.5, 0.5]);

    // Saved and opened, it still follows.
    run(&mut s, "file.save", json!({"path": path}));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    at(centre(&mut s, occ), [6.0, 12.5, 0.5]);
    run(&mut s, "parameters.change", json!({"name": "station", "expression": "40 mm"}));
    at(centre(&mut s, occ), [6.0, 40.5, 0.5]);
    let _ = std::fs::remove_dir_all(dir);
}

/// A move given in world axes follows its parameter along those axes, under a turned parent.
#[test]
fn an_expressed_world_move_under_a_turned_parent_follows_along_world_axes() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dx", "expression": "10 mm"}));
    let (_, parent) = created(&mut s, "Parent");
    run(&mut s, "occurrence.move", json!({"occurrence": parent, "axis": [0, 0, 1], "angle": "90 deg"}));
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let path = json!([parent, child]);
    run(&mut s, "occurrence.move", json!({"occurrence": child, "path": path, "space": "world", "translate": ["dx", 0, 0]}));
    let props = |s: &mut Session| {
        let r = run(s, "occurrence.properties", json!({"occurrence": child, "path": path}));
        [r["total"]["center_of_mass"][0].as_f64().unwrap(), r["total"]["center_of_mass"][1].as_f64().unwrap()]
    };
    let before = props(&mut s);
    assert!((before[0] - 9.5).abs() < 1e-6 && (before[1] - 0.5).abs() < 1e-6, "{before:?}");
    run(&mut s, "parameters.change", json!({"name": "dx", "expression": "30 mm"}));
    let after = props(&mut s);
    assert!((after[0] - 29.5).abs() < 1e-6 && (after[1] - 0.5).abs() < 1e-6, "{after:?}");
}

/// Plain numbers move as they always did and keep nothing; a move by expressions with
/// `capture: false` stays pending with its expressions until `component.capture_position`, and an
/// expression that is not a length is refused with the design unchanged.
#[test]
fn numbers_keep_no_expressions_and_bad_expressions_are_refused() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "30 deg"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 10, 0]}));
    let mut other = Session::default();
    run(&mut other, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let (_, o2) = created(&mut other, "Block");
    let r2 = run(&mut other, "occurrence.move", json!({"occurrence": o2, "translate": ["0 mm", "dy", "0"]}));
    assert_eq!(r["transform"], r2["transform"], "numbers and expressions that work out the same move the same");
    assert!(s.doc.occurrences.iter().all(|o| o.expressed_moves.is_empty()));
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "20 mm"}));
    at(centre(&mut s, occ), [1.0, 10.5, 0.5]);

    // Pending expression moves are accepted and update live before capture, then enter CapturePosition.
    let pending_move = run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, "dy", 0], "capture": false}));
    assert_eq!(pending_move["pending"], json!(true));
    assert_eq!(s.pending_moves.get(&occ).unwrap()[3][1], 30.0);
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
    assert_eq!(s.pending_moves.get(&occ).unwrap()[3][1], 35.0);
    let cap = run(&mut s, "component.capture_position", json!({}));
    assert!(cap["feature"].as_u64().is_some(), "{cap}");
    at(centre(&mut s, occ), [1.0, 35.5, 0.5]);

    let doc = s.doc.clone();
    for (translate, capture, expected) in [
        (json!([0, "turn", 0]), true, "translate:"),
        (json!([0, "turn", 0]), false, "translate:"),
        (json!([0, "nope", 0]), true, "translate:"),
        (json!([0, true, 0]), true, "three finite numbers"),
        (json!([0, true, "dy"]), true, "numbers or length expressions"),
    ] {
        let e = s.execute("occurrence.move", &json!({"occurrence": occ, "translate": translate, "capture": capture})).unwrap_err().to_string();
        assert!(e.contains(expected), "{e}");
        assert_eq!(s.doc, doc);
    }
}

/// parameters.users names an occurrence moved by an expression, and an absolute pose (`to`) is
/// not given expressions.
#[test]
fn an_expressed_move_is_a_parameter_user_and_absolute_poses_take_numbers_only() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, "dy + 1 mm", 0]}));
    let r = run(&mut s, "parameters.users", json!({"name": "dy"}));
    let text = r.to_string();
    assert!(text.contains("\"occurrence\"") && text.contains("translate y"), "{text}");
    let doc = s.doc.clone();
    let e =
        s.execute("occurrence.move", &json!({"occurrence": occ, "to": {"position": [0, 0, 0]}, "translate": [0, "dy", 0]})).unwrap_err().to_string();
    assert!(e.contains("not both"), "{e}");
    assert_eq!(s.doc, doc);
}

/// A grounded occurrence doesn't follow a parameter, but its moves keep up with it: ungrounded
/// later, it stays and then follows by the next change only.
#[test]
fn a_grounded_occurrence_with_an_expressed_move_stays_and_follows_after_ungrounding() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["0 mm", "dy", 0]}));
    at(centre(&mut s, occ), [1.0, 10.5, 0.5]);
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": true}));
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
    at(centre(&mut s, occ), [1.0, 10.5, 0.5]);
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    at(centre(&mut s, occ), [1.0, 10.5, 0.5]);
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "30 mm"}));
    at(centre(&mut s, occ), [1.0, 15.5, 0.5]);
}

/// A parameter change moves the pending placement and its exploded entry together, so the
/// exploded view still shows as display only.
#[test]
fn an_expressed_move_follows_its_parameter_in_an_exploded_view() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["0 mm", "dy", 0]}));
    run(&mut s, "component.create", json!({"name": "B", "parent": 0, "activate": false}));
    let view = run(&mut s, "explode.create", json!({"moves": [{"occurrence": occ, "translate": [0, 0, 60]}]}))["view"].as_u64().unwrap();
    run(&mut s, "explode.show", json!({"view": view}));
    assert_eq!(s.pending_moves.get(&occ), s.exploded.get(&occ));
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
    assert!(s.uncaptured_moves().is_empty(), "the exploded placement is still display only: {:?}", s.uncaptured_moves());
    assert_eq!(s.pending_moves.get(&occ), s.exploded.get(&occ));
    let shown = s.pending_moves.get(&occ).unwrap()[3];
    assert!((shown[1] - 25.0).abs() < 1e-9 && (shown[2] - 60.0).abs() < 1e-9, "{shown:?}");
    run(&mut s, "explode.show", json!({}));
    at(centre(&mut s, occ), [1.0, 25.5, 0.5]);
}

/// #30315: a parameter that moves a part a shown view shows apart shifts the view's entry, which
/// can then differ in its last bit from the view's placement worked out again, so the view no
/// longer reads as shown; its placements are still display only, and a save keeps the cache.
#[test]
fn a_save_after_a_parameter_moves_a_part_under_a_shown_view_keeps_the_model_cache() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["0 mm", "dy", 0]}));
    run(&mut s, "component.create", json!({"name": "B", "parent": 0, "activate": false}));
    let view = run(&mut s, "explode.create", json!({"moves": [{"occurrence": occ, "translate": [0, 0.83, 0]}]}))["view"].as_u64().unwrap();
    run(&mut s, "explode.show", json!({"view": view}));
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "17.77 mm"}));
    assert!(s.uncaptured_moves().is_empty(), "{:?}", s.uncaptured_moves());
    // The last bit depends on the platform's float results, so the mismatch is noted, not
    // asserted: where the two agree, the save below must keep the cache all the same.
    if crate::cmd::motion::shows_exploded_view(&s) {
        eprintln!("note: on this platform the entry equals the view worked out again; the mismatch is not exercised");
    }
    crate::cmd::file::assert_a_shown_view_saves_the_assembled_cache(&mut s, "parameter");
}

/// A world-axes move keeps following along world axes after it is reparented under a turned parent.
#[test]
fn an_expressed_world_move_follows_along_world_axes_after_reparenting() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dx", "expression": "10 mm"}));
    let (parent_component, parent) = created(&mut s, "Parent");
    run(&mut s, "occurrence.ground", json!({"occurrence": parent, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": parent, "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": child, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": child, "space": "world", "translate": ["dx", 0, 0]}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": child, "parent": parent_component}));
    let path = json!([parent, child]);
    let props = |s: &mut Session| {
        let r = run(s, "occurrence.properties", json!({"occurrence": child, "path": path}));
        [r["total"]["center_of_mass"][0].as_f64().unwrap(), r["total"]["center_of_mass"][1].as_f64().unwrap()]
    };
    let before = props(&mut s);
    run(&mut s, "parameters.change", json!({"name": "dx", "expression": "30 mm"}));
    let after = props(&mut s);
    assert!((after[0] - before[0] - 20.0).abs() < 1e-6 && (after[1] - before[1]).abs() < 1e-6, "{before:?} -> {after:?}");
}

/// A joint that holds an occurrence still wins over its expressed move after a parameter changes.
#[test]
fn a_joint_wins_over_an_expressed_move_when_a_parameter_changes() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let mut ids = Vec::new();
    for name in ["Base", "Block"] {
        run(&mut s, "component.activate", json!({"component": 0}));
        ids.push(created(&mut s, name).1);
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    }
    let (base, block) = (ids[0], ids[1]);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": block, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": block, "translate": ["0 mm", "dy", 0]}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": base, "point": [0,0,0]}, "b": {"occurrence": block, "point": [0,0,0]}, "name": "Held"}),
    );
    let held = centre(&mut s, block);
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
    at(centre(&mut s, block), held);
}

/// A design with one ungrounded 2 x 1 x 1 box occurrence and the parameter `dy`.
fn expressed_block() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    (s, occ)
}

/// `expressed_block` with 99,999 more placements of the block, each with its own x.
fn many_blocks(s: &mut Session, occ: u64) {
    let d = s.doc_mut();
    let seed = d.occurrences.iter().find(|o| o.id == occ).unwrap().clone();
    let mut id = d.next_id;
    for k in 1..100_000 {
        let mut o = seed.clone();
        (o.id, o.name) = (id, format!("Block:{}", k + 1));
        o.transform[3][0] = k as f64 * 3.0;
        d.occurrences.push(o);
        id += 1;
    }
    d.next_id = id;
}

/// A parameter that 100,000 placements are moved by moves each of them, found by its id from one
/// look through the design: a look for each took 15 s of every refresh after the change.
#[test]
fn a_parameter_that_moves_every_placement_finds_each_once() {
    let (mut s, occ) = expressed_block();
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["0 mm", "dy", 0]}));
    many_blocks(&mut s, occ);
    let started = std::time::Instant::now();
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
    let took = started.elapsed();
    assert_eq!(s.doc.occurrences.len(), 100_000);
    for (k, o) in s.doc.occurrences.iter().enumerate() {
        let t = o.transform[3];
        assert!((t[0] - k as f64 * 3.0).abs() < 1e-9 && (t[1] - 25.0).abs() < 1e-9 && t[2].abs() < 1e-9, "{}: {t:?}", o.name);
    }
    assert!(took < std::time::Duration::from_secs(5), "the change took {took:?}");
}

/// #8192: the translation column of `occurrence.move`'s `matrix` takes length expressions, in
/// every layout, and the occurrence follows the parameter. Numbers still work, and a string
/// outside the translation column or an expression that doesn't work out is refused.
#[test]
fn a_matrix_translation_given_as_expressions_follows_its_parameters() {
    for matrix in [
        json!([1, 0, 0, 0, 0, 1, 0, "dy", 0, 0, 1, 0]),
        json!([1, 0, 0, 0, 0, 1, 0, "dy", 0, 0, 1, 0, 0, 0, 0, 1]),
        json!([[1, 0, 0, 0], [0, 1, 0, "dy + 0 mm"], [0, 0, 1, 0]]),
    ] {
        let (mut s, occ) = expressed_block();
        run(&mut s, "occurrence.move", json!({"occurrence": occ, "matrix": matrix}));
        at(centre(&mut s, occ), [1.0, 10.5, 0.5]);
        let o = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap();
        assert_eq!(o.expressed_moves.len(), 1);
        assert_eq!(o.expressed_moves[0].translate[0], None);
        assert!(o.expressed_moves[0].translate[1].is_some());
        run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
        at(centre(&mut s, occ), [1.0, 25.5, 0.5]);
        let users = run(&mut s, "parameters.users", json!({"name": "dy"})).to_string();
        assert!(users.contains("translate y"), "{users}");
    }

    // Numbers keep working and keep nothing.
    let (mut s, occ) = expressed_block();
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "matrix": [1, 0, 0, 0, 0, 1, 0, 10, 0, 0, 1, 0]}));
    assert!(s.doc.occurrences.iter().all(|o| o.expressed_moves.is_empty()));
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
    at(centre(&mut s, occ), [1.0, 10.5, 0.5]);

    let doc = s.doc.clone();
    for (matrix, expected) in [
        (json!([1, 0, 0, 0, 0, 1, 0, "nope", 0, 0, 1, 0]), "matrix translation `nope`"),
        (json!([1, 0, 0, 0, 0, 1, 0, "30 deg", 0, 0, 1, 0]), "matrix translation `30 deg`"),
        (json!(["dy", 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]), "only its translation column"),
        (json!([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, "dy"]), "only its translation column"),
    ] {
        let e = s.execute("occurrence.move", &json!({"occurrence": occ, "matrix": matrix})).unwrap_err().to_string();
        assert!(e.contains(expected), "{e}");
        assert_eq!(s.doc, doc);
    }
}

/// #8192: the `origin` a move turns about takes length expressions. The part follows a change of
/// it as the turn about the new point would take it (`origin - R origin`), the turn staying.
#[test]
fn a_turn_about_an_origin_given_as_expressions_follows_its_parameters() {
    let (mut s, occ) = expressed_block();
    // A quarter turn about (0, dy, 0): the box (centre (1, 0.5, 0.5)) lands at (-(0.5 - 10), 10 + 1, 0.5).
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, "dy", 0]}));
    at(centre(&mut s, occ), [9.5, 11.0, 0.5]);
    let o = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap();
    assert_eq!(o.expressed_moves[0].origin, [None, Some("dy".to_string()), None]);
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "20 mm"}));
    // The same turn about (0, 20, 0): (1, 0.5) turned a quarter about (0, 20) is (19.5, 21).
    at(centre(&mut s, occ), [19.5, 21.0, 0.5]);
    let users = run(&mut s, "parameters.users", json!({"name": "dy"})).to_string();
    assert!(users.contains("origin y"), "{users}");
    run(&mut s, "edit.undo", json!({}));
    at(centre(&mut s, occ), [9.5, 11.0, 0.5]);

    // Without a turn the origin changes nothing, as with numbers.
    let (mut s, occ) = expressed_block();
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 5, 0], "origin": [0, "dy", 0]}));
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "20 mm"}));
    at(centre(&mut s, occ), [1.0, 5.5, 0.5]);

    // Numbers keep working, and bad expressions are refused with the design unchanged.
    let (mut s, occ) = expressed_block();
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 10, 0]}));
    at(centre(&mut s, occ), [9.5, 11.0, 0.5]);
    assert!(s.doc.occurrences.iter().all(|o| o.expressed_moves.is_empty()));
    let doc = s.doc.clone();
    for (origin, expected) in [(json!([0, "nope", 0]), "origin:"), (json!([0, true, "dy"]), "origin entries must be numbers or length expressions")] {
        let e = s.execute("occurrence.move", &json!({"occurrence": occ, "origin": origin, "angle": 1})).unwrap_err().to_string();
        assert!(e.contains(expected), "{e}");
        assert_eq!(s.doc, doc);
    }
}

/// #8192 (CaliLuke's report): a grounded part moved by an expression with `move_grounded` keeps
/// following its parameter, and stays grounded.
#[test]
fn a_grounded_part_moved_by_an_expression_with_move_grounded_follows_parameter_changes() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Block", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let occ = s.doc.occurrences.iter().find(|o| o.grounded).unwrap().id;
    run(&mut s, "parameters.add", json!({"name": "offset_x", "expression": "0 mm"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "space": "world", "translate": ["offset_x", 0, 0], "move_grounded": true}));
    run(&mut s, "parameters.change", json!({"name": "offset_x", "expression": "100 mm"}));
    at(centre(&mut s, occ), [105.0, 5.0, 5.0]);
    assert!(s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().grounded);
}

/// #8192: when the moves of an ungrounded part cancel each other on a parameter change, each still
/// takes in what it now works out to, so a later change doesn't carry the part by the difference.
#[test]
fn moves_that_cancel_each_other_still_keep_up_with_their_parameter() {
    let (mut s, occ) = expressed_block();
    run(&mut s, "parameters.add", json!({"name": "p", "expression": "0 mm"}));
    run(&mut s, "parameters.add", json!({"name": "q", "expression": "0 mm"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["p", 0, 0]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": true}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["-p", 0, 0], "move_grounded": true}));
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": false}));
    run(&mut s, "parameters.change", json!({"name": "p", "expression": "10 mm"}));
    at(centre(&mut s, occ), [1.0, 0.5, 0.5]);
    // Grounded again, a change of something else must not carry it by what B worked out to.
    run(&mut s, "occurrence.ground", json!({"occurrence": occ, "grounded": true}));
    run(&mut s, "parameters.change", json!({"name": "q", "expression": "5 mm"}));
    at(centre(&mut s, occ), [1.0, 0.5, 0.5]);
}

/// A component's name is 1…128 characters, as the refusal says, not 128 bytes of its UTF-8: a
/// hundred `ł` (200 bytes) is taken, 129 characters are not.
#[test]
fn component_names_count_characters_not_bytes() {
    let mut s = Session::default();
    let (component, _) = created(&mut s, "A");
    let long = "ł".repeat(100);
    run(&mut s, "component.rename", json!({"component": component, "name": long}));
    assert_eq!(s.doc.find_component(&long), Some(component));
    let error = s.execute("component.rename", &json!({"component": component, "name": "ł".repeat(129)})).unwrap_err().to_string();
    assert!(error.contains("1…128 characters"), "{error}");
}

/// Activate Parent goes up one level a call, through the placement the active part sits in, to
/// the design at the top; there it is refused and nothing changes (#18516).
#[test]
fn activate_parent_goes_up_one_level_through_the_active_placement() {
    let mut s = Session::default();
    let (assembly, first) = created(&mut s, "Assembly");
    let (part, _) = created(&mut s, "Part");
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [50, 0, 0]}))["occurrence"].as_u64().unwrap();
    let active = |s: &Session| (s.active_component, s.active_occurrence_path.clone());
    // The part inside the second placement of the assembly, as a double-click on its face activates it.
    let path = s.doc.placements().into_iter().map(|(_, path, _)| path).find(|p| p.len() == 2 && p[0] == second).unwrap();
    run(&mut s, "component.activate", json!({"component": part, "occurrence": path[1], "path": path}));
    assert_eq!(run(&mut s, "component.activate.parent", json!({}))["active"], json!(assembly));
    assert_eq!(active(&s), (assembly, Some(vec![second])), "the assembly the part sits in, not its first placement");
    assert_eq!(s.active_component_frame()[3][0], 50.0);
    run(&mut s, "component.activate.parent", json!({}));
    assert_eq!(active(&s), (0, None));
    // At the top: refused, and the design stays active.
    let error = s.execute("component.activate.parent", &json!({})).unwrap_err().to_string();
    assert!(error.contains("no parent"), "{error}");
    assert_eq!(active(&s), (0, None));
    // Activated with no placement (the Browser's radio button): up through its first placement.
    run(&mut s, "component.activate", json!({"component": part}));
    run(&mut s, "component.activate.parent", json!({}));
    assert_eq!(active(&s), (assembly, Some(vec![first])));
    // A placement that no longer leads to the active component (deleted since) counts as none.
    s.active_component = part;
    s.active_occurrence_path = Some(vec![999]);
    run(&mut s, "component.activate.parent", json!({}));
    assert_eq!(active(&s), (assembly, Some(vec![first])));
}

#[test]
fn browser_body_paths_keep_manual_owners_and_first_feature_matches_on_long_timelines() {
    let mut s = Session::default();
    let (a, first) = created(&mut s, "Left");
    run(&mut s, "solid.box", json!({"length":1, "width":1, "height":1, "body_name":"Seed"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let (b, second) = created(&mut s, "Right");
    let mut state = s.model.state();
    let seed = state.bodies[0].clone();
    let doc = s.doc_mut();
    let feature = doc.feature(seed.feature).unwrap().clone();
    doc.features.clear();
    Arc::make_mut(&mut state).bodies.clear();
    for i in 1..=256 {
        let mut f = feature.clone();
        f.id = i;
        f.component = if i % 2 == 0 { a } else { b };
        let mut body = seed.clone();
        body.feature = i;
        body.name = format!("Body{i}");
        body.component = if f.component == a { b } else { a };
        match i % 11 {
            0 => body.transferred = true,
            1 => body.source_name = Some("linked".to_string()),
            2 => {
                doc.body_components.insert(body.name.clone(), body.component);
            }
            _ => {}
        }
        doc.features.push(f);
        Arc::make_mut(&mut state).bodies.push(body);
    }
    // A repeated feature id must still take its first definition.
    let mut duplicate = doc.feature(248).unwrap().clone();
    duplicate.component = b;
    doc.features.push(duplicate);
    let names = solidcraft_doc::WorldNameIndex::new(&s.doc, &state);
    let paths = crate::occurrences::body_paths(&s.doc, &state);
    assert_eq!(paths.len(), state.bodies.len());
    for body in &state.bodies {
        let owner = s.doc.model_body_component(body);
        let path = vec![if owner == a { first } else { second }];
        assert_eq!(paths.get(&names.name(&s.doc, &body.name, owner, &path)), Some(&path));
    }
}

/// The Browser's index of placed bodies (their path, by world name) makes the design's name
/// index once for the whole walk, not once at every placement: naming each placement on its own
/// built the index for every placement, and on a 100-printer assembly that was 14 s inside one
/// frame on the window thread.
#[test]
fn the_browser_body_paths_make_the_name_index_once() {
    let mut s = Session::default();
    let (assembly_component, assembly) = created(&mut s, "Assembly");
    run(&mut s, "component.activate", json!({"component": assembly_component}));
    let (part, _) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Part"}));
    let mut copies = Vec::new();
    for i in 0..130 {
        let o = run(&mut s, "occurrence.copy", json!({"component": part, "translate": [i as f64 * 10.0, 0.0, 0.0]}));
        copies.push(o["occurrence"].as_u64().unwrap());
    }
    let (doc, state) = (s.doc.clone(), s.model.state());
    crate::occurrences::NAME_INDEXES.with(|n| n.set(0));
    let paths = crate::occurrences::body_paths(&doc, &state);
    assert_eq!(crate::occurrences::NAME_INDEXES.with(std::cell::Cell::get), 1, "one name index for the 131 placements");
    // Every placed body is named at its own path, exactly as `Session::occurrence_placement`
    // names it: the Browser's answer is the same one.
    let mut named = 0;
    for o in &copies {
        let path = vec![assembly, *o];
        let placement = s.occurrence_placement(&path).unwrap();
        for body in &placement.bodies {
            assert_eq!(paths.get(&body.world), Some(&path), "{body:?}");
            named += 1;
        }
    }
    assert_eq!(named, copies.len(), "each copy's body");
    // Every entry names a body at the path it is placed at, and nothing else.
    for (world, path) in &paths {
        let placement = s.occurrence_placement(path).expect("a path the index named");
        assert!(placement.bodies.iter().any(|b| &b.world == world), "{world} at {path:?}");
    }
}

#[test]
fn capture_position_creates_timeline_feature_preserves_expressions_and_isolates_history() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dx", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "5 mm"}));
    run(&mut s, "parameters.add", json!({"name": "ox", "expression": "5 mm"}));
    run(&mut s, "parameters.add", json!({"name": "theta", "expression": "90 deg"}));

    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // #20644: a root-level cut using Block before CapturePosition sees Block at its pre-capture placement.
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "cut", "keep_tools": true}));
    let plate_vol = |s: &Session| s.model.state().body("Plate").map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).unwrap_or(0.0);
    assert!((plate_vol(&s) - 3000.0).abs() < 1e-6, "pre-capture cut volume: {}", plate_vol(&s));

    // Move Block with capture: false preserving translate, origin, and angle expressions.
    let mv = run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": occ, "translate": ["dx", "dy", 0], "origin": ["ox", 0, 0], "axis": [0, 0, 1], "angle": "theta", "capture": false}),
    );
    assert_eq!(mv["pending"], json!(true));
    assert!(s.pending_moves.contains_key(&occ));

    // While pending, parameters.users lists the pending move and parameters.delete refuses.
    let users = run(&mut s, "parameters.users", json!({"name": "dx"}));
    assert!(users.to_string().contains("translate x"), "{users}");
    assert!(s.execute("parameters.delete", &json!({"name": "dx"})).is_err());

    // Capture Pos. creates FeatureKind::CapturePosition preserving all expressions.
    let cap = run(&mut s, "component.capture_position", json!({}));
    assert_eq!(cap["captured"], json!(1));
    let cp_id = cap["feature"].as_u64().expect("CapturePosition feature id");
    assert!(s.pending_moves.is_empty());

    let feat = s.doc.feature(cp_id).expect("CapturePosition feature exists");
    let solidcraft_doc::FeatureKind::CapturePosition { moves, .. } = &feat.kind else {
        panic!("expected CapturePosition, got {:?}", feat.kind);
    };
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].translate, ["dx", "dy", "0"]);
    assert_eq!(moves[0].origin, Some([solidcraft_doc::Expr::new("ox"), solidcraft_doc::Expr::new("0"), solidcraft_doc::Expr::new("0")]));
    assert_eq!(moves[0].angle.as_deref(), Some("theta"));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().base_transform, Some(solidcraft_doc::IDENTITY));

    // A 10x10x10 box rotated 90 deg about (5, 0, 0) lands at x in [-5, 5], y in [-5, 5], then + (10, 5, 0) -> center (10, 5, 5).
    at(centre(&mut s, occ), [10.0, 5.0, 5.0]);

    // Changing dx updates CapturePosition and downstream world placement, while Plate's pre-capture cut stays at 3000 mm3.
    run(&mut s, "parameters.change", json!({"name": "dx", "expression": "25 mm"}));
    at(centre(&mut s, occ), [25.0, 5.0, 5.0]);
    assert!((plate_vol(&s) - 3000.0).abs() < 1e-6, "post-capture change must not alter pre-capture cut: {}", plate_vol(&s));

    // Renaming dx updates the CapturePosition expression and deleting a referenced parameter is refused.
    run(&mut s, "parameters.rename", json!({"name": "dx", "new_name": "shift_x"}));
    let solidcraft_doc::FeatureKind::CapturePosition { moves, .. } = &s.doc.feature(cp_id).unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert_eq!(moves[0].translate[0], "shift_x");
    assert!(s.execute("parameters.delete", &json!({"name": "shift_x"})).is_err());
    run(&mut s, "parameters.change", json!({"name": "shift_x", "expression": "40 mm"}));
    at(centre(&mut s, occ), [40.0, 5.0, 5.0]);

    // Save/reopen preserves base_transform, CapturePosition timeline, and live parameter rebuilds.
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    at(centre(&mut reopened, occ), [40.0, 5.0, 5.0]);
    run(&mut reopened, "parameters.change", json!({"name": "shift_x", "expression": "15 mm"}));
    at(centre(&mut reopened, occ), [15.0, 5.0, 5.0]);
}

#[test]
fn capture_position_composes_multiple_pending_moves_base_transform_world_space_and_direct_moves() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "step_x", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "step_y", "expression": "4 mm"}));

    let (parent_c, parent_occ) = created(&mut s, "Parent");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let (_, child_occ) = (
        run(&mut s, "component.create", json!({"name": "Child", "parent": parent_c}))["component"].as_u64().unwrap(),
        s.doc.occurrences.last().unwrap().id,
    );
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // Sequential pending moves on parent (expression + matrix expression), then world-space child move.
    run(&mut s, "occurrence.move", json!({"occurrence": parent_occ, "translate": ["step_x", 0, 0], "capture": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": parent_occ, "matrix": [0, -1, 0, 0, 1, 0, 0, "step_y", 0, 0, 1, 0], "capture": false}));
    let baseline = s.occurrence_placement(&[parent_occ]).unwrap().local;
    for scrub in [2.0, 7.0, 0.0] {
        run(&mut s, "occurrence.move", json!({"occurrence": parent_occ, "base_transform": baseline, "translate": [scrub, 0, 0], "capture": false}));
    }
    // World-space move on child after parent moved + rotated.
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": child_occ, "path": [parent_occ, child_occ], "space": "world", "translate": ["step_x", 0, 0], "capture": false}),
    );
    let child_world_before = s.occurrence_placement(&[parent_occ, child_occ]).unwrap().world;

    let cap = run(&mut s, "component.capture_position", json!({}));
    assert_eq!(cap["captured"], json!(2), "{cap}");
    assert!(cap["feature"].as_u64().is_some(), "{cap}");
    let child_world_after = s.occurrence_placement(&[parent_occ, child_occ]).unwrap().world;
    for (a, b) in child_world_before.iter().flatten().zip(child_world_after.iter().flatten()) {
        assert!((a - b).abs() < 1e-6, "world transform mismatch: {child_world_before:?} vs {child_world_after:?}");
    }

    // Second empty capture is a no-op with no timeline feature created.
    let features_before = s.doc.features.len();
    let noop = run(&mut s, "component.capture_position", json!({}));
    assert_eq!(noop["captured"], json!(0));
    assert!(noop.get("feature").is_none(), "{noop}");
    assert_eq!(s.doc.features.len(), features_before);

    // Direct capture: true move after CapturePosition adjusts base_transform so rebuilds keep it.
    run(&mut s, "occurrence.move", json!({"occurrence": parent_occ, "space": "world", "translate": [0, 0, 20], "capture": true}));
    let z_after_direct = s.occurrence_placement(&[parent_occ]).unwrap().world[3][2];
    assert!((z_after_direct - 20.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "step_x", "expression": "15 mm"}));
    let z_after_param = s.occurrence_placement(&[parent_occ]).unwrap().world[3][2];
    assert!((z_after_param - 20.0).abs() < 1e-6, "direct move lost on rebuild: {z_after_param}");
}

#[test]
fn capture_position_timeline_suppress_rollback_reorder_delete_and_undo_redo() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dx", "expression": "10 mm"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // Step 1: translate by dx (10, 0, 0) -> pending -> capture -> undo -> redo.
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["dx", 0, 0], "capture": false}));
    let cap1 = run(&mut s, "component.capture_position", json!({}));
    let cp1 = cap1["feature"].as_u64().unwrap();
    at(centre(&mut s, occ), [10.0, 0.0, 0.0]);

    // Undo restores pending_moves AND pending_move_records (with expression "dx"); redo restores CapturePosition.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.pending_moves.contains_key(&occ));
    assert!(s.doc.feature(cp1).is_none());
    run(&mut s, "edit.redo", json!({}));
    assert!(s.pending_moves.is_empty());
    at(centre(&mut s, occ), [10.0, 0.0, 0.0]);
    // Verify undo-restored pending_move_records still follow parameter changes when undone cleanly.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "parameters.change", json!({"name": "dx", "expression": "12 mm"}));
    assert_eq!(s.pending_moves.get(&occ).unwrap()[3][0], 12.0);
    run(&mut s, "parameters.change", json!({"name": "dx", "expression": "10 mm"}));
    let cp1 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert!(s.pending_moves.is_empty());
    at(centre(&mut s, occ), [10.0, 0.0, 0.0]);

    // Step 2: rotate 90 deg about origin -> capture as cp2.
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "axis": [0, 0, 1], "angle": "90 deg", "capture": false}));
    let cp2 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    // Translate (10,0,0) THEN rotate 90 deg about Z -> (0, 10, 0).
    at(centre(&mut s, occ), [0.0, 10.0, 0.0]);

    // Suppress cp2 -> back to cp1 (10, 0, 0); unsuppress -> (0, 10, 0).
    run(&mut s, "timeline.suppress", json!({"feature": cp2, "suppressed": true}));
    at(centre(&mut s, occ), [10.0, 0.0, 0.0]);
    run(&mut s, "timeline.suppress", json!({"feature": cp2, "suppressed": false}));
    at(centre(&mut s, occ), [0.0, 10.0, 0.0]);

    // Rollback before cp1 -> back to base (0, 0, 0); roll_to end -> (0, 10, 0).
    let idx1 = s.doc.feature_index(cp1).unwrap();
    run(&mut s, "timeline.rollback", json!({"position": idx1}));
    at(centre(&mut s, occ), [0.0, 0.0, 0.0]);
    run(&mut s, "timeline.roll_to", json!({}));
    at(centre(&mut s, occ), [0.0, 10.0, 0.0]);

    // Reorder cp2 before cp1: rotate 90 deg about Z (at origin) THEN translate (10, 0, 0) -> (10, 0, 0)!
    run(&mut s, "timeline.reorder", json!({"feature": cp2, "position": idx1}));
    at(centre(&mut s, occ), [10.0, 0.0, 0.0]);

    // Delete cp2 -> cp1 still active -> delete cp1 -> base_transform cleared to None and o.transform restored to 0.
    run(&mut s, "timeline.delete", json!({"feature": cp2}));
    at(centre(&mut s, occ), [10.0, 0.0, 0.0]);
    assert!(s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().base_transform.is_some());

    run(&mut s, "timeline.delete", json!({"feature": cp1}));
    at(centre(&mut s, occ), [0.0, 0.0, 0.0]);
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().base_transform, None);
}

#[test]
fn capture_position_timeline_inspect_edit_and_redefine() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dx", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "theta", "expression": "90 deg"}));
    let (_, occ) = created(&mut s, "Block");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    run(&mut s, "component.activate", json!({"component": 0}));

    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": ["dx", 0, 0], "capture": false}));
    let cp_id = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    at(centre(&mut s, occ), [10.0, 0.0, 0.0]);

    // timeline.inspect exposes definition and dN inputs.
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": cp_id}));
    assert_eq!(inspected["definition"]["moves"][0]["translate"][0], json!("dx"));
    assert!(!inspected["inputs"].as_array().unwrap().is_empty(), "{inspected}");
    let first_param = inspected["inputs"][0]["param"].as_str().unwrap().to_string();

    // timeline.edit updates expressions and rebuilds; bad occurrence or typo field is refused atomically.
    run(&mut s, "timeline.edit", json!({"feature": cp_id, "set": {"moves": [{"occurrence": occ, "translate": ["dx * 2", "0", "0"]}]}}));
    at(centre(&mut s, occ), [20.0, 0.0, 0.0]);
    let doc_before_err = s.doc.clone();
    assert!(s.execute("timeline.edit", &json!({"feature": cp_id, "set": {"moves": [{"occurrence": 9999, "translate": ["1", "0", "0"]}]}})).is_err());
    assert!(s.execute("timeline.edit", &json!({"feature": cp_id, "set": {"moves": [{"occurrence": occ, "typo": 1}]}})).is_err());
    assert_eq!(s.doc, doc_before_err);

    // timeline.redefine with component.capture_position preserves dN parameter names and updates geometry.
    run(
        &mut s,
        "timeline.redefine",
        json!({
            "feature": cp_id,
            "command": "component.capture_position",
            "params": {"moves": [{"occurrence": occ, "translate": ["dx + 5 mm", 0, 0], "angle": "theta"}]}
        }),
    );
    at(centre(&mut s, occ), [15.0, 0.0, 0.0]);
    let inspected_after = run(&mut s, "timeline.inspect", json!({"feature": cp_id}));
    assert_eq!(inspected_after["inputs"][0]["param"], json!(first_param));
    assert!(
        s.execute(
            "timeline.redefine",
            &json!({"feature": cp_id, "command": "component.capture_position", "params": {"moves": [{"occurrence": 9999, "translate": [1, 0, 0]}]}})
        )
        .is_err()
    );
    at(centre(&mut s, occ), [15.0, 0.0, 0.0]);
}

#[test]
fn capture_position_redefine_while_rolled_back_does_not_leak_transforms() {
    let mut s = Session::default();
    let (_, o1) = created(&mut s, "One");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (_, o2) = created(&mut s, "Two");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    run(&mut s, "component.activate", json!({"component": 0}));

    run(&mut s, "occurrence.move", json!({"occurrence": o1, "translate": [10, 0, 0], "capture": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": o2, "translate": [0, 5, 0], "capture": false}));
    let cp_id = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    at(centre(&mut s, o1), [10.0, 0.0, 0.0]);
    at(centre(&mut s, o2), [0.0, 5.0, 0.0]);

    let cp_idx = s.doc.feature_index(cp_id).unwrap();
    run(&mut s, "timeline.rollback", json!({"position": cp_idx}));
    at(centre(&mut s, o1), [0.0, 0.0, 0.0]);
    at(centre(&mut s, o2), [0.0, 0.0, 0.0]);

    let redef = run(
        &mut s,
        "timeline.redefine",
        json!({
            "feature": cp_id,
            "command": "component.capture_position",
            "params": {
                "moves": [
                    {"occurrence": o1, "translate": [20, 0, 0]},
                    {"occurrence": o2, "translate": [0, 7, 0]}
                ]
            }
        }),
    );
    assert_eq!(redef["rolled_back"], json!(true), "{redef}");
    // While still rolled back behind marker, occurrences must remain at pre-capture (0, 0, 0).
    at(centre(&mut s, o1), [0.0, 0.0, 0.0]);
    at(centre(&mut s, o2), [0.0, 0.0, 0.0]);

    run(&mut s, "timeline.roll_to", json!({}));
    at(centre(&mut s, o1), [20.0, 0.0, 0.0]);
    at(centre(&mut s, o2), [0.0, 7.0, 0.0]);
}

#[test]
fn capture_position_isolates_failing_pending_move_and_validates_suppressed_edit() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dx", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "1"}));

    let (_, o1) = created(&mut s, "Healthy");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (p_comp, o2) = created(&mut s, "BrokenParent");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    let (_, c_occ) = (
        run(&mut s, "component.create", json!({"name": "HealthyWorldChild", "parent": p_comp, "grounded": false}))["component"].as_u64().unwrap(),
        s.doc.occurrences.last().unwrap().id,
    );
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    run(&mut s, "component.activate", json!({"component": 0}));

    run(&mut s, "occurrence.move", json!({"occurrence": o1, "translate": ["dx", 0, 0], "capture": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": o2, "translate": ["10 mm / k", 0, 0], "capture": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": c_occ, "path": [o2, c_occ], "space": "world", "translate": ["dx", 0, 0], "capture": false}));
    // Break o2's pending expression without removing its pending transform.
    run(&mut s, "parameters.change", json!({"name": "k", "expression": "0"}));

    let cap_id = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::CapturePosition { moves, .. } = &s.doc.feature(cap_id).unwrap().kind else {
        panic!("expected CapturePosition");
    };
    let m1 = moves.iter().find(|m| m.occurrence == o1).expect("o1 move");
    let mc = moves.iter().find(|m| m.occurrence == c_occ).expect("c_occ move");
    assert_eq!(m1.translate[0].as_ref(), "dx", "healthy o1 must keep its expression");
    assert_eq!(mc.translate[0].as_ref(), "dx", "healthy world child must keep its expression");
    at(centre(&mut s, o1), [10.0, 0.0, 0.0]);
    assert!((s.occurrence_placement(&[o2]).unwrap().world[3][0] - 10.0).abs() < 1e-6);
    assert!((s.occurrence_placement(&[o2, c_occ]).unwrap().world[3][0] - 20.0).abs() < 1e-6);

    run(&mut s, "parameters.change", json!({"name": "dx", "expression": "25 mm"}));
    at(centre(&mut s, o1), [25.0, 0.0, 0.0]);
    assert!((s.occurrence_placement(&[o2]).unwrap().world[3][0] - 10.0).abs() < 1e-6);
    assert!((s.occurrence_placement(&[o2, c_occ]).unwrap().world[3][0] - 35.0).abs() < 1e-6);

    // Eager validation in timeline.edit even when CapturePosition is suppressed or behind marker.
    run(&mut s, "timeline.suppress", json!({"feature": cap_id, "suppressed": true}));
    let doc_before = s.doc.clone();
    let scale_rot = [[2.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let trans_rot = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 0.0, 0.0, 1.0]];
    assert!(s.execute("timeline.edit", &json!({"feature": cap_id, "set": {"moves": [{"occurrence": o1, "rotation": scale_rot}]}})).is_err());
    assert!(s.execute("timeline.edit", &json!({"feature": cap_id, "set": {"moves": [{"occurrence": o1, "rotation": trans_rot}]}})).is_err());
    assert_eq!(s.doc, doc_before);

    // Bug 2 regression: suppressed and rolled-back timeline.edit eagerly rejects invalid move expressions and zero rotation axis.
    for state in ["suppressed", "rolled_back"] {
        if state == "suppressed" {
            run(&mut s, "timeline.suppress", json!({"feature": cap_id, "suppressed": true}));
        } else {
            run(&mut s, "timeline.suppress", json!({"feature": cap_id, "suppressed": false}));
            let idx = s.doc.feature_index(cap_id).unwrap();
            run(&mut s, "timeline.rollback", json!({"position": idx}));
        }
        let doc_snap = s.doc.clone();
        for bad_set in [
            json!({"moves": [{"occurrence": o1, "translate": ["missing_param", "0", "0"]}]}),
            json!({"moves": [{"occurrence": o1, "translate": ["2 * (", "0", "0"]}]}),
            json!({"moves": [{"occurrence": o1, "translate": ["1e12", "0", "0"]}]}),
            json!({"moves": [{"occurrence": o1, "translate": ["0", "0", "0"], "rotate_axis": [0, 0, 0], "angle": "90 deg"}]}),
        ] {
            assert!(s.execute("timeline.edit", &json!({"feature": cap_id, "set": bad_set})).is_err(), "{state}: {bad_set}");
        }
        assert_eq!(s.doc, doc_snap, "{state}: failed edit must not mutate doc");
        if state == "rolled_back" {
            run(&mut s, "timeline.roll_to", json!({}));
        }
    }
}

#[test]
fn capture_position_joint_driven_20644_isolation_across_suppress_rollback_and_reopen() {
    let mut s = Session::default();
    let (_, base_occ) = created(&mut s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base_occ, "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "body_name": "BaseBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    let (_, arm_occ) = created(&mut s, "Arm");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [20, 0, 0], "body_name": "ArmBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // Create Slider joint placing ArmBox aligned on BaseBox top (at [0..10, 0..10, 0..20]).
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [5, 5, 20]}, "b": {"face": [25, 5, 0]}, "name": "Rail"}));

    // Pre-capture Plate [0..20, 0..10, 25..35] cut by ArmBox (initially at [0..10, 0..10, 20..40]).
    // Measure pre-drive Plate cut volume and pre-capture offset plane Z on ArmBox top face (z=40).
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 25], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["ArmBox"], "operation": "cut", "keep_tools": true}));
    let pre_plane =
        run(&mut s, "construct.plane.offset", json!({"base": {"face": [5, 5, 40]}, "offset": 0, "name": "PreArmTop"}))["feature"].as_u64().unwrap();
    let plate_vol = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
    let plane_z = |s: &Session, name: &str| crate::view::construction_planes(s).into_iter().find(|(_, n, _)| n == name).unwrap().2.origin.z;
    let base_vol = plate_vol(&s);
    let base_z = plane_z(&s, "PreArmTop");

    // Drive Rail by +20 mm and capture in timeline.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 20}));
    let cp1 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == arm_occ).unwrap().base_transform, None);

    // #20644 isolation: pre-capture Plate cut and PreArmTop must keep pre-capture pose while CP1 is active.
    assert!((plate_vol(&s) - base_vol).abs() < 1e-4, "active CP1 leaked joint pose into pre-capture Plate: {} vs {base_vol}", plate_vol(&s));
    assert!(
        (plane_z(&s, "PreArmTop") - base_z).abs() < 1e-6,
        "active CP1 leaked joint pose into PreArmTop: {} vs {base_z}",
        plane_z(&s, "PreArmTop")
    );

    // Post-capture offset plane sees driven pose (base_z + 20).
    let post_top = run(&mut s, "construct.plane.offset", json!({"base": {"face": [5, 5, base_z + 20.0]}, "offset": 0, "name": "PostArmTop"}));
    let _ = post_top;
    assert!((plane_z(&s, "PostArmTop") - (base_z + 20.0)).abs() < 1e-6);

    // Suppress, unsuppress, rollback, roll_to, and save/reopen preserve pre-capture isolation.
    run(&mut s, "timeline.suppress", json!({"feature": cp1, "suppressed": true}));
    assert!((plate_vol(&s) - base_vol).abs() < 1e-4);
    assert!((plane_z(&s, "PreArmTop") - base_z).abs() < 1e-6);
    assert!((plane_z(&s, "PostArmTop") - base_z).abs() < 1e-6);

    run(&mut s, "timeline.suppress", json!({"feature": cp1, "suppressed": false}));
    assert!((plate_vol(&s) - base_vol).abs() < 1e-4);
    assert!((plane_z(&s, "PreArmTop") - base_z).abs() < 1e-6);
    assert!((plane_z(&s, "PostArmTop") - (base_z + 20.0)).abs() < 1e-6);

    let idx = s.doc.feature_index(cp1).unwrap();
    run(&mut s, "timeline.rollback", json!({"position": idx}));
    assert!((plate_vol(&s) - base_vol).abs() < 1e-4);
    assert!((plane_z(&s, "PreArmTop") - base_z).abs() < 1e-6);
    run(&mut s, "timeline.roll_to", json!({}));
    assert!((plate_vol(&s) - base_vol).abs() < 1e-4);
    assert!((plane_z(&s, "PreArmTop") - base_z).abs() < 1e-6);

    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((plate_vol(&reopened) - base_vol).abs() < 1e-4);
    assert!((plane_z(&reopened, "PreArmTop") - base_z).abs() < 1e-6);
    assert!((plane_z(&reopened, "PostArmTop") - (base_z + 20.0)).abs() < 1e-6);
    let _ = pre_plane;
}

#[test]
fn capture_position_edit_cleanup_redefine_zero_delta_copy_and_rollback_persistence() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "5 mm"}));
    run(&mut s, "parameters.add", json!({"name": "ox", "expression": "2 mm"}));
    run(&mut s, "parameters.add", json!({"name": "theta", "expression": "90 deg"}));

    // Parent rotated 90 deg around Z + nested Child + Copy of Parent + Free Part.
    let (p_comp, p_occ1) = created(&mut s, "Parent");
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [-2, -2, -2]}));
    run(&mut s, "occurrence.move", json!({"occurrence": p_occ1, "axis": [0, 0, 1], "angle": "90 deg"}));
    let (_, c_occ) = (
        run(&mut s, "component.create", json!({"name": "Child", "parent": p_comp, "grounded": false}))["component"].as_u64().unwrap(),
        s.doc.occurrences.last().unwrap().id,
    );
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let p_occ2 = run(&mut s, "occurrence.copy", json!({"component": p_comp, "translate": [0, 40, 0]}))["occurrence"].as_u64().unwrap();
    let (_, free_occ) = created(&mut s, "Free");
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1]}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // Item 3a: Zero-delta parametric move ("gap - gap" and "gap - 5 mm") still records and tracks parameter changes.
    run(&mut s, "occurrence.move", json!({"occurrence": free_occ, "translate": ["gap - 5 mm", "gap - gap", 0], "capture": false}));
    let cp_zero = run(&mut s, "component.capture_position", json!({}));
    assert_eq!(cp_zero["captured"], json!(1));
    let cp1 = cp_zero["feature"].as_u64().unwrap();
    at(centre(&mut s, free_occ), [0.0, 0.0, 0.0]);
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "15 mm"}));
    at(centre(&mut s, free_occ), [10.0, 0.0, 0.0]);

    // Item 2b: timeline.edit reassigning moves (free_occ -> p_occ2) and clearing moves: [] cleans up unused base_transform.
    run(&mut s, "timeline.edit", json!({"feature": cp1, "set": {"moves": [{"occurrence": p_occ2, "translate": ["10 mm", "0", "0"]}]}}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == free_occ).unwrap().base_transform, None);
    assert!(s.doc.occurrences.iter().find(|o| o.id == p_occ2).unwrap().base_transform.is_some());
    assert!((s.occurrence_placement(&[p_occ2]).unwrap().world[3][0] - 10.0).abs() < 1e-6);
    assert!((s.occurrence_placement(&[p_occ1]).unwrap().world[3][0]).abs() < 1e-6);

    run(&mut s, "timeline.edit", json!({"feature": cp1, "set": {"moves": []}}));
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == p_occ2).unwrap().base_transform, None);
    assert!((s.occurrence_placement(&[p_occ2]).unwrap().world[3][0]).abs() < 1e-6);

    // Item 2b nested World edit preserving vs omitting space/path + Item 4b same-occurrence nested reorder.
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": c_occ, "path": [p_occ1, c_occ], "space": "world", "translate": [10, 0, 0], "capture": false}),
    );
    let cp_world = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    run(
        &mut s,
        "timeline.edit",
        json!({"feature": cp_world, "set": {"moves": [{"occurrence": c_occ, "space": "world", "path": [p_occ1, c_occ], "translate": ["18 mm", "0", "0"]}]}}),
    );
    // Preserving space=world and path keeps +18 along world +X even though p_occ1 is rotated +90Z.
    let w_after_world = s.occurrence_placement(&[p_occ1, c_occ]).unwrap().world;
    assert!((w_after_world[3][0] - 18.0).abs() < 1e-6 && w_after_world[3][1].abs() < 1e-6, "{:?}", w_after_world[3]);
    run(&mut s, "timeline.edit", json!({"feature": cp_world, "set": {"moves": [{"occurrence": c_occ, "translate": ["12 mm", "0", "0"]}]}}));
    // Replacing moves without space/path defaults to Local (+12 in p_occ1's +90Z frame -> world +12 Y).
    let w_after_local = s.occurrence_placement(&[p_occ1, c_occ]).unwrap().world;
    assert!(w_after_local[3][0].abs() < 1e-6 && (w_after_local[3][1] - 12.0).abs() < 1e-6, "{:?}", w_after_local[3]);

    // Item 2c: redefine with origin expression + multi-move on p_occ1 checks input_keys.
    run(
        &mut s,
        "timeline.redefine",
        json!({
            "feature": cp_world,
            "command": "component.capture_position",
            "params": {
                "moves": [
                    {"occurrence": p_occ1, "origin": ["ox", 0, 0], "rotate_axis": [0, 0, 1], "angle": "theta", "translate": [0, 0, 0]},
                    {"occurrence": p_occ1, "translate": [5, 0, 0]}
                ]
            }
        }),
    );
    let inspect = run(&mut s, "timeline.inspect", json!({"feature": cp_world}));
    assert!(inspect["inputs"].as_array().unwrap().len() >= 4, "{inspect}");
    let before_ox = s.occurrence_placement(&[p_occ1]).unwrap().world[3];
    run(&mut s, "parameters.change", json!({"name": "ox", "expression": "10 mm"}));
    let after_ox = s.occurrence_placement(&[p_occ1]).unwrap().world[3];
    assert!((after_ox[0] - before_ox[0]).abs() > 1.0 || (after_ox[1] - before_ox[1]).abs() > 1.0);

    // Item 3b: occurrence.copy isolation across suppress & rollback.
    run(&mut s, "timeline.suppress", json!({"feature": cp_world, "suppressed": true}));
    assert!((s.occurrence_placement(&[p_occ2]).unwrap().world[3][1] - 40.0).abs() < 1e-6);
    assert!((s.occurrence_placement(&[p_occ1]).unwrap().world[3][0]).abs() < 1e-6);
    run(&mut s, "timeline.suppress", json!({"feature": cp_world, "suppressed": false}));

    // Item 3c: Save/reopen while suppressed (without rollback), save/reopen while rolled back before CP1,
    // and capturing a new CapturePosition while rolled back before CP1.
    run(&mut s, "timeline.suppress", json!({"feature": cp_world, "suppressed": true}));
    let mut reopened_sup = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((reopened_sup.occurrence_placement(&[p_occ1]).unwrap().world[3][0]).abs() < 1e-6);
    run(&mut reopened_sup, "timeline.suppress", json!({"feature": cp_world, "suppressed": false}));
    assert!((reopened_sup.occurrence_placement(&[p_occ1]).unwrap().world[3][0] - after_ox[0]).abs() < 1e-6);

    let idx_cp1 = s.doc.feature_index(cp1).unwrap();
    run(&mut s, "timeline.rollback", json!({"position": idx_cp1}));
    let mut reopened_rb = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(reopened_rb.doc.marker, Some(idx_cp1));
    run(&mut reopened_rb, "occurrence.move", json!({"occurrence": free_occ, "translate": [7, 0, 0], "capture": false}));
    let cp_rb = run(&mut reopened_rb, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    at(centre(&mut reopened_rb, free_occ), [7.0, 0.0, 0.0]);
    run(&mut reopened_rb, "timeline.roll_to", json!({}));
    at(centre(&mut reopened_rb, free_occ), [7.0, 0.0, 0.0]);
    let _ = cp_rb;

    // Item 4c: Mixed-ID revert_position atomicity.
    run(&mut s, "timeline.roll_to", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": free_occ, "translate": [3, 0, 0], "capture": false}));
    let doc_snap = s.doc.clone();
    let pending_snap = s.pending_moves.clone();
    assert!(s.execute("component.revert_position", &json!({"occurrences": [free_occ, 99999]})).is_err());
    assert_eq!(s.doc, doc_snap);
    assert_eq!(s.pending_moves, pending_snap);

    // Item 5: selection.delete of referenced occurrence + suppress does not panic.
    run(&mut s, "select.set", json!({"items": [{"type": "occurrence", "path": [p_occ1]}]}));
    let _ = s.execute("selection.delete", &json!({}));
    let _ = s.execute("timeline.suppress", &json!({"feature": cp_world, "suppressed": true}));
}

#[test]
fn capture_position_rotational_align_persistence_and_reorder() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dx", "expression": "10 mm"}));
    let (_, o_base) = created(&mut s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": o_base, "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BaseBox"}));
    // Tilt BaseBox 90 deg about X so its top face normal tilts onto -Y.
    run(&mut s, "occurrence.move", json!({"occurrence": o_base, "axis": [1, 0, 0], "angle": "90 deg", "move_grounded": true}));
    run(&mut s, "component.activate", json!({"component": 0}));

    let (_, o_part) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "PartBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // Non-parallel rotational align(capture: false) followed by parametric move -> capture -> save/reopen -> suppress.
    run(&mut s, "occurrence.align", json!({"occurrence": o_part, "from_face": [25, 5, 10], "to_face": [5, -10, 5], "capture": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": o_part, "translate": ["dx", 0, 0], "capture": false}));
    let cp1 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::CapturePosition { moves, .. } = &s.doc.feature(cp1).unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert!(moves[0].rotation.is_some(), "rotational align should persist rotation matrix");

    let pos_after = centre(&mut s, o_part);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    at(centre(&mut reopened, o_part), [pos_after[0], pos_after[1], pos_after[2]]);
    run(&mut reopened, "parameters.change", json!({"name": "dx", "expression": "25 mm"}));
    at(centre(&mut reopened, o_part), [pos_after[0] + 15.0, pos_after[1], pos_after[2]]);
    run(&mut reopened, "timeline.suppress", json!({"feature": cp1, "suppressed": true}));
    at(centre(&mut reopened, o_part), [25.0, 5.0, 5.0]);
}

#[test]
fn capture_position_session_new_syncs_unsynced_document_moves_and_joints() {
    let mut s = Session::default();
    let (_, occ_a) = created(&mut s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": occ_a, "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BoxA"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    let (_, _occ_b) = created(&mut s, "Slider");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "BoxB"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let jid = run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "name": "Rail"}))["joint"]
        .as_u64()
        .unwrap();

    let (_, occ_c) = created(&mut s, "Mover");
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "BoxC"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // Build an unsynced Document where CapturePosition exists in doc.features, while occurrences and joints
    // still hold pre-capture values/transforms (Bug A: Session::with_model must not short-circuit sync).
    let mut doc = (*s.doc).clone();
    if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == occ_c) {
        o.base_transform = Some(solidcraft_doc::IDENTITY);
        o.transform = solidcraft_doc::IDENTITY;
    }
    if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == jid) {
        j.base_values = Some(vec![0.0]);
        j.values = vec![0.0];
        j.captured = None;
    }
    doc.add_feature(
        solidcraft_doc::FeatureKind::CapturePosition {
            moves: vec![solidcraft_doc::CapturedOccurrenceMove {
                occurrence: occ_c,
                space: solidcraft_doc::MoveSpace::Local,
                translate: ["15 mm".into(), "0 mm".into(), "0 mm".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: None,
                path: None,
            }],
            joints: vec![solidcraft_doc::CapturedJoint { joint: jid, values: vec![20.0], exprs: Vec::new() }],
        },
        None,
    )
    .unwrap();

    let synced = Session::new(doc);
    let world_c = synced.occurrence_placement(&[occ_c]).unwrap().world;
    assert!((world_c[3][0] - 15.0).abs() < 1e-6, "occ_c remained unsynced: {:?}", world_c[3]);
    let joint = synced.doc.assembly.joints.iter().find(|j| j.id == jid).unwrap();
    assert_eq!(joint.captured, Some(vec![20.0]));
    assert_eq!(joint.values, vec![20.0]);
}

/// A mesh body has one face, the whole body. A look given to that face (a pick on the mesh in
/// the view selects its face) hid every body look from then on: a mesh in a component painted
/// red from the top of the design stayed in the face's grey, and its opacity stayed at the
/// face's 0.41 (#22573). A body look on a mesh now replaces its face look; a solid keeps its own.
#[test]
fn a_body_look_on_a_mesh_in_a_component_replaces_the_look_on_its_one_face() {
    let dir = std::env::temp_dir().join(format!("solidcraft-22573-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("Chip.stl");
    // A tetrahedron with 10 mm legs; its slanted side is x + y + z = 10.
    let facet = |[a, b, c]: [[i32; 3]; 3]| {
        let v = |p: [i32; 3]| format!("vertex {} {} {}\n", p[0], p[1], p[2]);
        format!("facet normal 0 0 0\nouter loop\n{}{}{}endloop\nendfacet\n", v(a), v(b), v(c))
    };
    let corners = [
        [[0, 0, 0], [0, 10, 0], [10, 0, 0]],
        [[0, 0, 0], [10, 0, 0], [0, 0, 10]],
        [[0, 0, 0], [0, 0, 10], [0, 10, 0]],
        [[10, 0, 0], [0, 10, 0], [0, 0, 10]],
    ];
    std::fs::write(&stl, format!("solid t\n{}endsolid t\n", corners.into_iter().map(facet).collect::<String>())).unwrap();
    let mut s = Session::default();
    created(&mut s, "Door");
    // Insert Mesh puts the mesh in a component of its own, here inside Door.
    run(&mut s, "file.insert_mesh", json!({"path": stl}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[30,0,0],"body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let world = s.world_state().unwrap();
    let mesh = world.bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone();
    assert_eq!(world.body(&mesh).unwrap().body.face_count(), 1);
    // The grey and opacity the reporter's mesh face kept, then the face of the solid.
    run(&mut s, "appearance.assign", json!({"faces":[{"body":mesh,"point":[3,3,4]}],"color":"#c4c7cc","opacity":0.41}));
    run(&mut s, "appearance.assign", json!({"faces":[{"body":"Block","point":[35,5,10]}],"color":"#00ff00"}));
    let look = |s: &Session, name: &str| {
        let world = s.world_state().unwrap();
        let b = world.body(name).unwrap();
        (s.doc.model_face_look(b, 0).map(|l| (l.color, l.opacity)), s.doc.face_colors(b).len())
    };
    assert_eq!(look(&s, &mesh), (Some(([196, 199, 204], 0.41)), 1));
    for opacity in [1.0, 0.5, 1.0] {
        run(&mut s, "appearance.assign", json!({"bodies":[mesh],"color":"#ff0000","opacity":opacity}));
        assert_eq!(look(&s, &mesh), (Some(([255, 0, 0], opacity)), 0), "the mesh shows its body look at opacity {opacity}");
    }
    run(&mut s, "appearance.assign", json!({"bodies":["Block"],"color":"#0000ff"}));
    let world = s.world_state().unwrap();
    let block = world.body("Block").unwrap();
    assert_eq!(s.doc.face_colors(block).iter().map(|(_, l)| l.color).collect::<Vec<_>>(), [[0, 255, 0]], "a solid keeps its face look");
    let _ = std::fs::remove_dir_all(dir);
}

/// `coaxial` (Gabe, round 3): a pin's side onto a hole's side lines the pin up on the hole's axis,
/// turning the least way (here none) and keeping its place along it; without it the picked rims
/// meet.
#[test]
fn occurrence_align_coaxial_keeps_the_place_along_the_axis() {
    for (coaxial, z) in [(false, [10.0, 16.0]), (true, [0.0, 6.0])] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 12, "base": [45, 20, -1], "operation": "cut", "targets": ["Plate"]}));
        let pin = run(&mut s, "component.create", json!({"name": "Pin"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 6, "base": [100, 20, 0], "body_name": "Pin"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let p = json!({
            "occurrence": pin,
            "from": {"snap": "circle_center", "at": [104, 20, 4]},
            "to": {"snap": "circle_center", "at": [49, 20, 7]},
            "coaxial": coaxial,
            "move_grounded": true
        });
        run(&mut s, "occurrence.align", p);
        let b = s.world_state().unwrap().body("Pin").unwrap().mesh().bounds();
        let why = format!("coaxial {coaxial}: {b:?}");
        assert!((b.center().x - 45.0).abs() < 1e-5 && (b.center().y - 20.0).abs() < 1e-5, "{why}");
        assert!((b.min.z - z[0]).abs() < 1e-5 && (b.max.z - z[1]).abs() < 1e-5, "{why}");
    }
}

/// Total closed-body volume of the assembly, mm³, as `assembly.mass_properties` counts it.
fn assembly_volume(s: &mut Session) -> f64 {
    let r = run(s, "assembly.mass_properties", json!({}));
    r["occurrences"].as_array().unwrap().iter().flat_map(|o| o["bodies"].as_array().unwrap().iter()).filter_map(|b| b["volume_mm3"].as_f64()).sum()
}

/// #23999: Disable turns a placement and everything inside it off without taking it out of the
/// assembly: its bodies are still there (and visible), still counted in mass and the bill of
/// materials, and selected as before; only the view draws them see-through and lets a click
/// through their faces. It is saved with the design, undone, and every path is checked first.
#[test]
fn disabling_a_placement_keeps_it_in_the_assembly_and_undoes() {
    let mut s = Session::default();
    // A 10 mm cube part, a 2 × 3 × 4 mm block inside it as a sub-part, and a 5 mm cube beside.
    let (_, parent) = created(&mut s, "Parent");
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
    let (_, child) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length":2,"width":3,"height":4}));
    run(&mut s, "component.activate", json!({"component":0}));
    let (_, other) = created(&mut s, "Other");
    run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5}));
    run(&mut s, "component.activate", json!({"component":0}));
    let body = |s: &Session, path: &[u64]| s.occurrence_bodies(path, false).unwrap()[0].clone();
    let (parent_body, child_body, other_body) = (body(&s, &[parent]), body(&s, &[parent, child]), body(&s, &[other]));
    let volume = 1000.0 + 24.0 + 125.0;
    assert!((assembly_volume(&mut s) - volume).abs() < 1e-6);
    let parts = run(&mut s, "assembly.bom", json!({}))["total_occurrences"].clone();
    let undo = s.undo.len();

    let r = run(&mut s, "occurrence.enable", json!({"paths":[[parent]],"enabled":false}));
    assert_eq!((r["enabled"].clone(), r["changed"].clone(), r["disabled_occurrences"].clone()), (json!(false), json!(1), json!([[parent]])));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert!(s.occurrence_disabled(&[parent]) && !s.occurrence_disabled(&[parent, child]), "the child's own state is untouched");
    assert!(!s.occurrence_enabled(&[parent, child]), "but its parent turns it off");
    assert!(s.body_disabled(&parent_body) && s.body_disabled(&child_body) && !s.body_disabled(&other_body));
    assert_eq!(s.disabled_bodies().len(), 2);
    // Still in the assembly: shown, weighed and counted as before.
    assert!(s.body_visible(&parent_body) && s.body_visible(&child_body));
    assert!((assembly_volume(&mut s) - volume).abs() < 1e-6, "a disabled part keeps its mass");
    assert_eq!(run(&mut s, "assembly.bom", json!({}))["total_occurrences"], parts);
    // Selection is unchanged: the disabled part's body and placement still select.
    run(&mut s, "select.set", json!({"items":[{"type":"body","name":parent_body},{"type":"occurrence","path":[parent]}]}));
    assert_eq!(s.selection.len(), 2);
    // The design saves it, and asking again changes nothing.
    assert_eq!(crate::as_saved(&s.doc, &s.visibility, &Default::default()).visibility.disabled_occurrences, vec![vec![parent]]);
    run(&mut s, "occurrence.enable", json!({"paths":[[other]],"enabled":false}));
    let steps = s.undo.len();
    let again = run(&mut s, "occurrence.enable", json!({"paths":[[parent]],"enabled":false}));
    assert_eq!(again["changed"], 0);
    assert_eq!(s.visibility.disabled_occurrences, vec![vec![parent], vec![other]], "kept in its place");
    assert_eq!(s.undo.len(), steps, "no undo step");
    run(&mut s, "occurrence.enable", json!({"paths":[[other]],"enabled":true}));
    assert_eq!(s.visibility.disabled_occurrences, vec![vec![parent]]);

    // A bad path is refused before anything changes.
    assert!(s.execute("occurrence.enable", &json!({"paths":[[other],[987654]],"enabled":false})).is_err());
    assert!(s.execute("occurrence.enable", &json!({"paths":[],"enabled":false})).is_err());
    assert!(s.execute("occurrence.enable", &json!({"paths":[[other]]})).is_err());
    assert!(s.occurrence_enabled(&[other]));

    run(&mut s, "occurrence.enable", json!({"paths":[[parent]],"enabled":true}));
    assert!(s.visibility.disabled_occurrences.is_empty() && !s.body_disabled(&child_body));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.body_disabled(&child_body), "undo turns it off again");
    while s.undo.len() > undo {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(s.visibility.disabled_occurrences.is_empty(), "back to before the first Disable");
}

#[test]
fn a_copy_of_a_suppressed_pattern_is_not_mirrored() {
    let (mut s, _, _) = mirror_parts();
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Plate"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 20}));
    run(&mut s, "timeline.suppress", json!({"feature": r["feature"], "suppressed": true}));
    let copy = *s.doc.inactive_pattern_occurrences().iter().next().unwrap();
    let count = s.doc.occurrences.len();
    let e = s.execute("component.mirror", &json!({"components": [copy.to_string()], "plane": "YZ"})).unwrap_err();
    assert!(e.to_string().contains("suppressed"), "{e}");
    assert_eq!(s.doc.occurrences.len(), count);
}

/// The bodies a hidden placement, folder or group hides are kept while only the view changes
/// (#28630). They come from the design, its model and the hidden placements and folders alone,
/// but were kept for a revision, which a selection, a body's own eye or any other change of the
/// view moves: the next answer worked them out again.
mod visibility_cache {
    use super::*;
    use crate::occurrences::HIDDEN_BY_PARENTS_CHECKS;

    /// 8 parts of one body each, placed 8 times in an assembly: each part's component and the 64
    /// placement paths.
    fn assembly(s: &mut Session) -> (Vec<u64>, Vec<Vec<u64>>) {
        let (assembly_component, assembly) = created(s, "Assembly");
        let (mut parts, mut paths) = (Vec::new(), Vec::new());
        for p in 0..8 {
            run(s, "component.activate", json!({"component": assembly_component}));
            let (part, first) = created(s, &format!("Part{p}"));
            run(s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": format!("Part{p}")}));
            paths.push(vec![assembly, first]);
            for i in 1..8 {
                let o = run(s, "occurrence.copy", json!({"component": part, "translate": [i as f64 * 10.0, p as f64 * 10.0, 0.0]}));
                paths.push(vec![assembly, o["occurrence"].as_u64().unwrap()]);
            }
            parts.push(part);
        }
        (parts, paths)
    }

    /// Whether each placed body shows, as the session answers it.
    fn shown(s: &Session) -> Vec<(String, bool)> {
        s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), s.body_visible(&b.name))).collect()
    }

    /// The reference: each answer worked out afresh, with nothing kept from before. The old code
    /// gave it after any change of the revision.
    fn shown_afresh(s: &Session) -> Vec<(String, bool)> {
        let world = s.world_state().unwrap();
        world
            .bodies
            .iter()
            .map(|b| {
                *s.occurrence_visibility_cache.lock().unwrap() = None;
                (b.name.clone(), s.body_visible(&b.name))
            })
            .collect()
    }

    fn checks_take() -> usize {
        HIDDEN_BY_PARENTS_CHECKS.with(|n| n.replace(0))
    }

    fn bodies_folder(path: &[u64]) -> String {
        format!("{}/bodies", Session::folder_scope(path))
    }

    /// Makes the change `f` and checks that the answers are worked out again, as the reference's.
    fn step(s: &mut Session, what: &str, f: &dyn Fn(&mut Session)) {
        shown(s);
        checks_take();
        f(s);
        let now = shown(s);
        assert!(checks_take() > 0, "{what}: worked out again");
        assert_eq!(now, shown_afresh(s), "{what}");
    }

    /// A selection, a body's own eye, a display refresh or a bare revision step work nothing out
    /// again, and every answer stays the reference's. The old code worked the 64 placed bodies out
    /// again after each of them.
    #[test]
    fn a_change_of_the_view_alone_keeps_the_hidden_bodies() {
        let mut s = Session::default();
        let (_, paths) = assembly(&mut s);
        let (hidden, folder) = (paths[0].clone(), bodies_folder(&paths[9]));
        run(&mut s, "browser.visibility", json!({"paths": [hidden], "visible": false}));
        run(&mut s, "browser.visibility", json!({"tree_folders": [folder], "visible": false}));
        let body = |s: &Session, i: usize| s.occurrence_bodies(&paths[i], false).unwrap()[0].clone();
        let (by_placement, by_folder, other) = (body(&s, 0), body(&s, 9), body(&s, 20));
        assert!(!s.body_visible(&by_placement) && !s.body_visible(&by_folder) && s.body_visible(&other));
        let (mut kept, mut old) = (0, 0);
        for change in 0..6 {
            checks_take();
            match change {
                0 => drop(run(&mut s, "select.set", json!({"items": [{"type": "body", "name": other}]}))),
                1 => drop(run(&mut s, "select.clear", json!({}))),
                2 => drop(run(&mut s, "browser.visibility", json!({"items": [other], "visible": false}))),
                3 => drop(run(&mut s, "browser.visibility", json!({"items": [other], "visible": true}))),
                4 => s.refresh_display(),
                _ => s.revision += 1,
            }
            let now = shown(&s);
            kept += checks_take();
            // As the old code: worked out again once after the change.
            *s.occurrence_visibility_cache.lock().unwrap() = None;
            let then = shown(&s);
            old += checks_take();
            assert_eq!(now, then, "change {change}");
            assert_eq!(now, shown_afresh(&s), "change {change}");
        }
        assert_eq!((kept, old), (0, 6 * 64), "nothing worked out again, where the old code looked at 384 placed bodies");
    }

    /// Each change that can alter the answer works it out again, and the answers stay the
    /// reference's: hiding and showing placements and folders, a list written in place, a body
    /// added to a part placed under a hidden placement, a design replaced by an equal copy, undo
    /// and redo.
    #[test]
    fn each_change_that_can_alter_the_answer_works_it_out_again() {
        let mut s = Session::default();
        let (parts, paths) = assembly(&mut s);
        let (first, second, folder) = (paths[0].clone(), paths[17].clone(), bodies_folder(&paths[30]));
        step(&mut s, "hide a placement", &|s| drop(run(s, "browser.visibility", json!({"paths": [first], "visible": false}))));
        step(&mut s, "hide another", &|s| drop(run(s, "browser.visibility", json!({"paths": [second], "visible": false}))));
        step(&mut s, "hide a folder", &|s| drop(run(s, "browser.visibility", json!({"tree_folders": [folder], "visible": false}))));
        step(&mut s, "show a placement", &|s| drop(run(s, "browser.visibility", json!({"paths": [second], "visible": true}))));
        step(&mut s, "show the folder", &|s| drop(run(s, "browser.visibility", json!({"tree_folders": [folder], "visible": true}))));
        step(&mut s, "a duplicate written in place", &|s| s.visibility.hidden_occurrences.push(first.clone()));
        step(&mut s, "taken out again", &|s| drop(s.visibility.hidden_occurrences.pop()));
        // A second body in the first part: its copy under the hidden placement is hidden too,
        // with the hidden lists unchanged.
        step(&mut s, "a body added", &|s| {
            run(s, "component.activate", json!({"component": parts[0]}));
            run(s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 0, 5], "body_name": "Extra"}));
        });
        let under_hidden = s.occurrence_bodies(&first, false).unwrap();
        assert_eq!(under_hidden.len(), 2);
        assert!(under_hidden.iter().all(|b| !s.body_visible(b)), "{under_hidden:?}");
        step(&mut s, "an equal copy of the design", &|s| s.doc = std::sync::Arc::new((*s.doc).clone()));
        step(&mut s, "undo", &|s| drop(run(s, "edit.undo", json!({}))));
        step(&mut s, "redo", &|s| drop(run(s, "edit.redo", json!({}))));
    }

    /// Random hides, shows, selections, edits, undos and redos (fixed seed): after each, every
    /// placed body's answer is the reference's.
    #[test]
    fn random_changes_keep_the_answers_of_working_them_out_afresh() {
        let mut s = Session::default();
        let (parts, paths) = assembly(&mut s);
        let mut seed = 0x0002_8630_u64;
        let mut pick = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let mut hidden_seen = false;
        for k in 0..80 {
            let path = paths[pick(paths.len())].clone();
            let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
            let name = names[pick(names.len())].clone();
            let visible = pick(2) == 0;
            // A refused change leaves the session as it was, and the answers are checked all the same.
            let _ = match pick(10) {
                0 | 1 => s.execute("browser.visibility", &json!({"paths": [path], "visible": visible})),
                2 => s.execute("browser.visibility", &json!({"tree_folders": [bodies_folder(&path)], "visible": visible})),
                3 => s.execute("select.set", &json!({"items": [{"type": "body", "name": name}]})),
                4 => s.execute("browser.visibility", &json!({"items": [name], "visible": visible})),
                5 => {
                    s.revision += 1;
                    Ok(json!({}))
                }
                6 => {
                    run(&mut s, "component.activate", json!({"component": parts[pick(parts.len())]}));
                    let (corner, name) = ([0, 0, 2 * k + 3], format!("Extra{k}"));
                    s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "corner": corner, "body_name": name}))
                }
                7 => s.execute("edit.undo", &json!({})),
                8 => s.execute("edit.redo", &json!({})),
                _ => {
                    s.doc = std::sync::Arc::new((*s.doc).clone());
                    Ok(json!({}))
                }
            };
            let now = shown(&s);
            hidden_seen |= now.iter().any(|(_, visible)| !visible);
            assert_eq!(now, shown_afresh(&s), "step {k}");
        }
        assert!(hidden_seen, "some body was hidden along the way");
    }
}

/// A plain number for `occurrence.move`'s angle is radians, where joints, patterns and
/// `joint.drive` read degrees: the reply says so and gives the turn in degrees. An angle
/// expression, a zero turn or a translation gets no note.
#[test]
fn a_plain_number_angle_is_named_as_radians_in_the_move_reply() {
    let mut s = Session::default();
    let (_, occurrence) = created(&mut s, "Part");
    let turned = run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": 90}));
    let note = turned["angle_note"].as_str().unwrap();
    assert!(note.contains("angle 90 was read as radians (5156.6202 deg)") && note.contains("\"90 deg\""), "{note}");
    let pending = run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": 0.5, "capture": false}));
    assert!(pending["angle_note"].as_str().unwrap().starts_with("angle 0.5 was read as radians"), "{pending}");
    let placed = run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "to": {"position": [0, 0, 0], "axis": [0, 0, 1], "angle": 1.5}}));
    assert!(placed["angle_note"].as_str().unwrap().starts_with("to.angle 1.5 was read as radians"), "{placed}");
    for quiet in [
        json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"}),
        json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": 0}),
        json!({"occurrence": occurrence, "translate": [5, 0, 0]}),
        json!({"occurrence": occurrence, "to": {"position": [0, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"}}),
    ] {
        let reply = run(&mut s, "occurrence.move", quiet);
        assert!(reply.get("angle_note").is_none(), "{reply}");
    }
}

/// `changed` counts the hide and show settings a call really changes, not the targets it
/// names: showing bodies that already show changes nothing, and a body, placement or folder
/// already hidden adds nothing when it is hidden again.
#[test]
fn visibility_changed_counts_only_the_states_that_change() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "B"}));
    let (_, first) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 40, 0]}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
    let changed = |s: &mut Session, p: Value| run(s, "browser.visibility", p)["changed"].clone();

    // Bodies: none is hidden, so showing them changes nothing.
    assert_eq!(changed(&mut s, json!({"items": ["A", "B"], "visible": true})), json!(0));
    assert_eq!(changed(&mut s, json!({"items": ["A"], "visible": false})), json!(1));
    assert_eq!(changed(&mut s, json!({"items": ["A", "B"], "visible": false})), json!(1), "A was hidden already");
    assert_eq!(s.visibility.hidden_bodies, ["A", "B"]);
    // Placements.
    assert_eq!(changed(&mut s, json!({"paths": [[first]], "visible": false})), json!(1));
    assert_eq!(changed(&mut s, json!({"paths": [[first], [second]], "visible": false})), json!(1), "the first was hidden already");
    // Browser folders.
    assert_eq!(changed(&mut s, json!({"tree_folders": ["c0/sketches"], "visible": false})), json!(1));
    assert_eq!(changed(&mut s, json!({"tree_folders": ["c0/sketches"], "visible": false})), json!(0));
    // Showing every body shows the two hidden bodies and the two hidden placements, once.
    assert_eq!(changed(&mut s, json!({"folder": "bodies", "visible": true})), json!(4));
    assert_eq!(changed(&mut s, json!({"folder": "bodies", "visible": true})), json!(0));
    assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.hidden_occurrences.is_empty());
}

/// An inch design with `w` = 0.2 in: a 10 mm cube PartA (x 20…30, z 0…10) mirrored about a plane
/// placed at z = `1 - w`, which is 0.8 in (20.32 mm) as the features read it (#31221).
fn mirrored_about_a_plane_beside_a_parameter() -> (Session, u64) {
    let mut s = Session::default();
    created(&mut s, "PartA");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
    let plane = json!({"origin": [0, 0, "1 - w"], "normal": [0, 0, 1]});
    let r = run(&mut s, "component.mirror", json!({"components": ["PartA"], "plane": plane}));
    let mirrored = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    (s, mirrored)
}

/// The height of the middle of the mirrored cube.
fn mirrored_middle(s: &Session, occurrence: u64) -> f64 {
    let o = s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap();
    solidcraft_doc::apply_point(&o.transform, cad_values::Vec3::new(25.0, 5.0, 5.0)).z
}

#[test]
fn a_part_mirrored_about_a_plane_beside_a_parameter_reads_it_in_the_designs_unit() {
    let (mut s, mirrored) = mirrored_about_a_plane_beside_a_parameter();
    // The cube's middle at z 5 mirrors across z 20.32 to 35.64.
    let z = mirrored_middle(&s, mirrored);
    assert!((z - 35.64).abs() < 1e-9, "mirrored to z {z}");
    let m = s.doc.assembly.mirrors[0].clone();
    let plane = solidcraft_doc::occurrence_mirror::world_plane(&s.doc, None, &m.plane, m.frame).unwrap();
    assert!((plane.origin.z - 20.32).abs() < 1e-9, "the mirror plane is at z {}", plane.origin.z);
    // It follows the parameter at the same reading: 1 - 0.6 in is 10.16 mm.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "0.6"}));
    let z = mirrored_middle(&s, mirrored);
    assert!((z - 15.32).abs() < 1e-9, "mirrored to z {z}");
}

/// A design saved before #31221 holds the mirrored placement at the millimetre reading, the plane
/// at z 1 - 5.08 mm. Opening it mirrors the part at the new reading, and says so.
#[test]
fn opening_a_part_mirrored_at_the_millimetre_reading_says_it_moved() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, mirrored) = mirrored_about_a_plane_beside_a_parameter();
    let name = s.doc.occurrences.iter().find(|o| o.id == mirrored).unwrap().name.clone();
    let open = |s: &mut Session, file: &str| {
        let path = dir.path().join(file);
        // The design as it stands, written without a save's refresh.
        std::fs::write(&path, solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
        let path = path.to_str().unwrap();
        let mut opened = Session::default();
        let reply = run(&mut opened, "doc.open", json!({"path": path, "reuse_import": false}));
        let said = reply["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")).unwrap_or_default();
        (opened, said)
    };
    // As this version saves it, nothing moves and nothing is said.
    let (_, said) = open(&mut s, "now.sc");
    assert!(!said.contains("mirrored elsewhere"), "{said}");
    // As saved before: the cube's middle mirrored across z -4.08, at -13.16.
    let shift = -13.16 - mirrored_middle(&s, mirrored);
    let o = s.doc_mut().occurrences.iter_mut().find(|o| o.id == mirrored).unwrap();
    o.transform[3][2] += shift;
    let (opened, said) = open(&mut s, "before.sc");
    assert!(said.contains(&format!("{name} is mirrored elsewhere")), "{said}");
    let z = mirrored_middle(&opened, mirrored);
    assert!((z - 35.64).abs() < 1e-9, "mirrored to z {z}");
}

/// A part of its own: a box from `corner`, `size` long in x, y and z, named `name` (its body
/// `<name>Body`).
fn boxed(s: &mut Session, name: &str, corner: [f64; 3], size: [f64; 3]) -> u64 {
    let (_, occurrence) = created(s, name);
    run(s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": format!("{name}Body")}));
    run(s, "component.activate", json!({"component": 0}));
    occurrence
}

/// The lowest z of a body, as placed.
fn bottom(s: &mut Session, body: &str) -> f64 {
    run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["bbox"]["min"][2].as_f64().unwrap()
}

/// #32341: `until_contact` moves a part along `translate` only until it touches another, on the
/// exact bodies: a plug 20 mm above a base, pushed down 50 mm, sits on it (ending on the clear
/// side, within the default 0.01 mm), in one undo step; with a clearance it stops that far short.
#[test]
fn move_until_contact_seats_a_part_on_the_one_below() {
    let mut s = Session::default();
    boxed(&mut s, "Base", [0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
    let plug = boxed(&mut s, "Plug", [15.0, 15.0, 30.0], [10.0, 10.0, 10.0]);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plug, "translate": [0, 0, -50], "until_contact": {}}));
    let u = &r["until_contact"];
    let travel = u["travel_mm"].as_f64().unwrap();
    assert!((19.99..=20.0).contains(&travel), "{r}");
    near(&u["requested_mm"], 50.0);
    assert_eq!(u["stopped_by"], json!({"a": "PlugBody", "b": "BaseBody"}), "{r}");
    let z = bottom(&mut s, "PlugBody");
    assert!((10.0..=10.01).contains(&z), "the plug sits on the base, on the clear side: {z}");
    run(&mut s, "edit.undo", json!({}));
    assert!((bottom(&mut s, "PlugBody") - 30.0).abs() < 1e-9, "one undo step puts it back");

    let r =
        run(&mut s, "occurrence.move", json!({"occurrence": plug, "translate": [0, 0, -50], "until_contact": {"clearance": 2, "tolerance": 0.001}}));
    let travel = r["until_contact"]["travel_mm"].as_f64().unwrap();
    assert!((17.999..=18.0).contains(&travel), "{r}");
}

/// A slide steps by the gap it measures, so a thin plate in the way stops it however far the
/// move asks for; a part with nothing in its way moves the whole `translate`, and `against`
/// leaves out what it does not name.
#[test]
fn move_until_contact_stops_at_a_thin_plate_and_moves_freely_past_nothing() {
    let mut s = Session::default();
    boxed(&mut s, "Base", [0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
    boxed(&mut s, "Shelf", [0.0, 0.0, 20.0], [40.0, 40.0, 0.2]);
    let plug = boxed(&mut s, "Plug", [15.0, 15.0, 30.0], [10.0, 10.0, 10.0]);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plug, "translate": [0, 0, -500], "until_contact": {}}));
    assert_eq!(r["until_contact"]["stopped_by"]["b"], "ShelfBody", "{r}");
    let z = bottom(&mut s, "PlugBody");
    assert!((20.2..=20.21).contains(&z), "{z}");
    run(&mut s, "edit.undo", json!({}));

    // Only the base counts: the shelf is passed through.
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plug, "translate": [0, 0, -500], "until_contact": {"against": ["Base"]}}));
    assert_eq!(r["until_contact"]["stopped_by"]["b"], "BaseBody", "{r}");
    run(&mut s, "edit.undo", json!({}));

    // Sideways, above everything: nothing in the way.
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plug, "translate": [50, 0, 0], "until_contact": {}}));
    near(&r["until_contact"]["travel_mm"], 50.0);
    assert!(r["until_contact"]["stopped_by"].is_null(), "{r}");
}

/// A part resting on another may slide along it but not be pushed into it; a part already
/// overlapping another (a plug partly in its socket) is pushed on, the overlap set aside.
#[test]
fn move_until_contact_reads_what_touches_or_overlaps_where_it_starts() {
    let mut s = Session::default();
    boxed(&mut s, "Base", [0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
    let plug = boxed(&mut s, "Plug", [15.0, 15.0, 10.0], [10.0, 10.0, 10.0]);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plug, "translate": [0, 0, -5], "until_contact": {}}));
    let u = &r["until_contact"];
    assert!(u["travel_mm"].as_f64().unwrap() <= 0.01, "{r}");
    assert_eq!(u["stopped_by"]["b"], "BaseBody", "{r}");
    assert_eq!(u["touching_at_start"], json!([{"a": "PlugBody", "b": "BaseBody"}]), "{r}");
    run(&mut s, "edit.undo", json!({}));

    let r = run(&mut s, "occurrence.move", json!({"occurrence": plug, "translate": [10, 0, 0], "until_contact": {}}));
    near(&r["until_contact"]["travel_mm"], 10.0);
    assert!(r["until_contact"]["stopped_by"].is_null(), "sliding along the base's top: {r}");
    run(&mut s, "edit.undo", json!({}));

    let socketed = boxed(&mut s, "Pin", [2.0, 2.0, 5.0], [4.0, 4.0, 10.0]);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": socketed, "translate": [0, 0, -3], "until_contact": {}}));
    near(&r["until_contact"]["travel_mm"], 3.0);
    assert_eq!(r["until_contact"]["overlapping_at_start"], json!([{"a": "PinBody", "b": "BaseBody"}]), "{r}");
}

/// `until_contact` is a captured translation: other kinds of move, a missing or zero
/// `translate`, `capture: false`, unknown keys and bad numbers are refused, and nothing moves.
#[test]
fn move_until_contact_refuses_what_it_cannot_do() {
    let mut s = Session::default();
    boxed(&mut s, "Base", [0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
    let plug = boxed(&mut s, "Plug", [15.0, 15.0, 30.0], [10.0, 10.0, 10.0]);
    let before = s.doc.clone();
    for (params, says) in [
        (json!({"occurrence": plug, "until_contact": {}}), "needs `translate`"),
        (json!({"occurrence": plug, "translate": [0, 0, 0], "until_contact": {}}), "must not be zero"),
        (json!({"occurrence": plug, "translate": [0, 0, -5], "angle": "10 deg", "until_contact": {}}), "not with `angle`"),
        (json!({"occurrence": plug, "translate": [0, 0, -5], "capture": false, "until_contact": {}}), "capture: false"),
        (json!({"occurrence": plug, "translate": [0, 0, -5], "until_contact": {"gap": 1}}), "gap"),
        (json!({"occurrence": plug, "translate": [0, 0, -5], "until_contact": {"tolerance": 0}}), "tolerance"),
        (json!({"occurrence": plug, "translate": [0, 0, -5], "until_contact": {"clearance": -1}}), "clearance"),
        (json!({"occurrence": plug, "translate": [0, 0, -5], "until_contact": {"against": ["Nope"]}}), "Nope"),
        (json!({"occurrence": plug, "translate": [0, 0, -5], "until_contact": 3}), "until_contact"),
    ] {
        let e = s.execute("occurrence.move", &params).expect_err(&params.to_string()).to_string();
        assert!(e.contains(says), "{params}: {e}");
        assert_eq!(s.doc, before, "{params}");
    }
}

/// The slide is tested on each moving body's exact swept volume, so a contact shorter than any
/// sample is not missed: a box touching another's side face, moved along [6, -8, 0], would graze
/// its corner for the first 0.25 mm (they overlap for travel 0 to 0.25), so it does not move; a
/// sliver 0.01 mm thick 0.02 mm ahead stops it at 0.02.
#[test]
fn move_until_contact_misses_no_short_contact() {
    let mut s = Session::default();
    boxed(&mut s, "Wall", [10.0, 9.8, 0.0], [10.0, 10.0, 10.0]);
    let block = boxed(&mut s, "Block", [0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": block, "translate": [6, -8, 0], "until_contact": {}}));
    let u = &r["until_contact"];
    assert!(u["travel_mm"].as_f64().unwrap() <= 0.01, "{r}");
    assert_eq!(u["stopped_by"], json!({"a": "BlockBody", "b": "WallBody"}), "{r}");
    assert_eq!(u["touching_at_start"], json!([{"a": "BlockBody", "b": "WallBody"}]), "{r}");

    let mut s = Session::default();
    boxed(&mut s, "Sliver", [0.03, 0.0, 0.0], [0.01, 10.0, 10.0]);
    let block = boxed(&mut s, "Block", [-10.0, 0.0, 0.0], [10.01, 10.0, 10.0]);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": block, "translate": [5, 0, 0], "until_contact": {"tolerance": 0.001}}));
    let travel = r["until_contact"]["travel_mm"].as_f64().unwrap();
    assert!((0.019..=0.02).contains(&travel), "{r}");
    assert_eq!(r["until_contact"]["stopped_by"]["b"], "SliverBody", "{r}");
}

/// A ring standing on its edge (its axis square to the move) stops at contact however short the
/// way: over a short slide the ring and what its faces sweep do not join into one solid, and they
/// are tested apart. It reaches `R + r` along the move; a pin in its hole meets the tube's inner
/// side after `R - r` less the pin's radius.
#[test]
fn move_until_contact_stops_a_ring_on_its_edge() {
    let stop = |(major, minor): (f64, f64), wall: &str, gap: f64, travel: f64, clearance: f64| {
        let mut s = Session::default();
        let (_, ring) = created(&mut s, "Ring");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, major], "radius": minor}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.revolve",
            json!({"sketch": "R", "axis": {"origin": [0, 0, 0], "dir": [1, 0, 0]}, "angle": "360 deg", "operation": "new", "body_name": "RingBody"}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));
        let reach = major + minor;
        created(&mut s, "Wall");
        match wall {
            "flat" => run(&mut s, "solid.box", json!({"corner": [-9, reach + gap, -9], "length": 18, "width": 2, "height": 18})),
            "post" => run(&mut s, "solid.cylinder", json!({"base": [0, reach + gap + 2.0, -9], "radius": 2, "height": 18})),
            _ => {
                run(&mut s, "solid.cylinder", json!({"base": [0, 0, -9], "radius": major - minor - gap, "height": 18, "body_name": "Pin"}));
                run(&mut s, "solid.move", json!({"bodies": ["Pin"], "origin": [0, 0, 0], "axis": [0, 1, 0], "angle": "90 deg"}))
            }
        };
        run(&mut s, "component.activate", json!({"component": 0}));
        let r = run(&mut s, "occurrence.move", json!({"occurrence": ring, "translate": [0, travel, 0], "until_contact": {"clearance": clearance}}));
        let went = r["until_contact"]["travel_mm"].as_f64().unwrap();
        let expected = gap - clearance;
        assert!((expected - 0.0101..=expected + 1e-6).contains(&went), "{major}/{minor}, {wall} at {gap}: {r}");
        assert_eq!(r["until_contact"]["stopped_by"]["a"], "RingBody", "{r}");
    };
    // the first six are the moves 0.69.0 stops
    for ring in [(3.0, 1.0), (2.0, 0.419), (5.0, 0.6)] {
        stop(ring, "flat", 0.2, 0.5, 0.0);
        stop(ring, "flat", 0.3, 5.0, 0.0);
    }
    // with a clearance, and against a round post
    stop((3.0, 1.0), "flat", 0.3, 0.5, 0.1);
    stop((3.0, 1.0), "post", 0.2, 0.5, 0.0);
    // a union that lost a side of the hole let the ring go 0.14 past the pin
    stop((3.0, 1.0), "pin", 0.2, 0.5, 0.0);
}

/// A part within the clearance where it starts may move away from what is near it, and is
/// stopped only where the move would bring them closer; every pair where it starts is listed.
#[test]
fn move_until_contact_lets_a_part_within_the_clearance_move_away() {
    let mut s = Session::default();
    boxed(&mut s, "Base", [0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
    boxed(&mut s, "Side", [0.0, -10.3, 10.0], [40.0, 10.0, 20.0]);
    let board = boxed(&mut s, "Board", [5.0, 0.0, 20.0], [30.0, 30.0, 2.0]);
    // 0.3 mm from the side wall, lowered with a 0.5 mm clearance: the wall does not stop it, the
    // base does, 0.5 mm above it.
    let r = run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": board, "translate": [0, 0, -15], "until_contact": {"clearance": 0.5, "tolerance": 0.001}}),
    );
    let u = &r["until_contact"];
    let travel = u["travel_mm"].as_f64().unwrap();
    assert!((9.499..=9.5).contains(&travel), "{r}");
    assert_eq!(u["stopped_by"]["b"], "BaseBody", "{r}");
    assert_eq!(u["touching_at_start"], json!([{"a": "BoardBody", "b": "SideBody"}]), "{r}");
    run(&mut s, "edit.undo", json!({}));
    // Toward the wall it closes the gap at once: no move.
    let r = run(&mut s, "occurrence.move", json!({"occurrence": board, "translate": [0, -5, 0], "until_contact": {"clearance": 0.5}}));
    assert!(r["until_contact"]["travel_mm"].as_f64().unwrap() <= 0.01, "{r}");
    assert_eq!(r["until_contact"]["stopped_by"]["b"], "SideBody", "{r}");
}

/// A part inside a component placed twice moves in the placement its `path` names, against the
/// bodies as placed there; the other placement's copy of it is not one of the moving bodies.
#[test]
fn move_until_contact_moves_the_placement_its_path_names() {
    let mut s = Session::default();
    boxed(&mut s, "Base", [0.0, 0.0, 0.0], [100.0, 40.0, 10.0]);
    let (holder, first) = created(&mut s, "Holder");
    let (_, plug) = created(&mut s, "Plug");
    run(&mut s, "solid.box", json!({"corner": [5.0, 5.0, 30.0], "length": 10, "width": 10, "height": 10, "body_name": "PlugBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"component": holder, "translate": [50, 0, 0]}))["occurrence"].as_u64().unwrap();
    let r = run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": plug, "path": [second, plug], "space": "world", "translate": [0, 0, -50], "until_contact": {}}),
    );
    let u = &r["until_contact"];
    let travel = u["travel_mm"].as_f64().unwrap();
    assert!((19.99..=20.0).contains(&travel), "{r}");
    assert_eq!(u["stopped_by"]["b"], "BaseBody", "{r}");
    let e = s.execute("occurrence.move", &json!({"occurrence": plug, "translate": [0, 0, -5], "until_contact": {}})).unwrap_err().to_string();
    assert!(e.contains("path"), "a part placed twice needs its path: {e}");
    let _ = first;
}

/// Joints that hold the part to something fixed put it back: the reply says it did not move.
#[test]
fn move_until_contact_reports_no_travel_when_joints_put_it_back() {
    let mut s = Session::default();
    let base = boxed(&mut s, "Base", [0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let plate = boxed(&mut s, "Plate", [0.0, 0.0, 30.0], [10.0, 10.0, 2.0]);
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Base:1", "b": "Plate:1", "at": {"occurrence": "Base:1", "point": [0, 0, 10]}}));
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": [0, 0, 5], "until_contact": {}}));
    assert_eq!(r["reverted"], true, "{r}");
    assert_eq!(r["until_contact"]["travel_mm"], 0.0, "{r}");
}

#[test]
fn occurrence_align_frame_match_turns_only_the_requested_copy() {
    use cad_values::Vec3;
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name":"Insert"}));
    run(&mut s, "solid.box", json!({"length":10,"width":4,"height":2,"body_name":"Tab"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let copy = run(&mut s, "occurrence.copy", json!({"component":c["component"],"translate":[40,0,0]}))["occurrence"].as_u64().unwrap();
    let before = s.doc.clone();
    run(
        &mut s,
        "occurrence.align",
        json!({
            "path":[copy],"flip":true,
            "from_frame":{"occurrence":copy,"frame":{"origin":[40,0,0],"x":[1,0,0],"z":[0,0,1]}},
            "to_frame":{"occurrence":0,"frame":{"origin":[30,10,5],"x":[0,1,0],"z":[0,0,1]}},
            "match_axes":[true,true,true,true,true,true]
        }),
    );
    assert_eq!(s.doc.features, before.features);
    let st = s.world_state().unwrap();
    let b = st.body("Tab (Insert:2)").unwrap().mesh().bounds();
    assert!(b.min.dist(Vec3::new(26., 10., 5.)) < 1e-6 && b.max.dist(Vec3::new(30., 20., 7.)) < 1e-6, "{b:?}");
    assert!(st.body("Tab").unwrap().mesh().bounds().min.dist(Vec3::ZERO) < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before);
}

#[test]
fn occurrence_align_frame_match_rejects_a_target_attached_to_the_moving_parent() {
    let mut s = Session::default();
    let (_, parent) = created(&mut s, "Holder");
    let (_, child) = created(&mut s, "Pin");
    run(&mut s, "solid.box", json!({"length":4,"width":6,"height":10}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let frame = json!({"origin":[5,3,2],"x":[1,0,0],"z":[0,0,1]});
    run(&mut s, "joint.origin", json!({"name":"Seat","occurrence":child,"frame":frame}));
    let before = s.doc.clone();
    for target in [json!("Seat"), json!({"occurrence":child,"frame":frame})] {
        let p = json!({"path":[parent],"flip":true,
            "from_frame":{"occurrence":parent,"frame":{"origin":[0,0,0],"x":[1,0,0],"z":[0,0,1]}},
            "to_frame":target,"match_axes":[true,true,true,true,true,true]});
        let err = s.execute("occurrence.align", &p).unwrap_err();
        assert!(err.to_string().contains("outside the moving components"), "{err}");
        assert_eq!(s.doc, before);
    }
}

#[test]
fn occurrence_align_frame_match_keeps_the_parent_rotation_and_child_standoff() {
    let mut s = Session::default();
    let (_, parent) = created(&mut s, "Frame");
    run(&mut s, "occurrence.move", json!({"occurrence":parent,"axis":[0,0,1],"angle":"90 deg"}));
    let (_, child) = created(&mut s, "Insert");
    run(&mut s, "solid.box", json!({"length":10,"width":4,"height":2,"body_name":"Tab"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let initial = s.occurrence_placement(&[parent, child]).unwrap();
    let parent_before = s.occurrence_placement(&[parent]).unwrap().world;
    let mut p = json!({"path":[parent,child],"flip":true,
        "from_frame":{"occurrence":child,"frame":{"origin":[0,0,0],"x":[0,1,0],"z":[0,0,1]}},
        "to_frame":{"occurrence":0,"frame":{"origin":[30,10,5],"x":[-1,0,0],"z":[0,0,1]}},
        "match_axes":[true,false,false,false,false,false]});
    let slide = run(&mut s, "occurrence.align", p.clone());
    let after = s.occurrence_placement(&[parent, child]).unwrap();
    assert!((after.local[3][0] - 10.).abs() < 1e-8 && after.local[3][1].abs() < 1e-8, "{:?}", after.local);
    assert!((after.world[3][1] - 10.).abs() < 1e-8 && after.world[3][2].abs() < 1e-8);
    run(&mut s, "edit.undo", json!({}));
    p["match_axes"] = json!([false, false, false, false, false, true]);
    run(&mut s, "occurrence.align", p.clone());
    let turned = s.occurrence_placement(&[parent, child]).unwrap();
    assert!((turned.world[0][0] + 1.).abs() < 1e-8 && turned.world[3] == initial.world[3]);
    assert_eq!(s.occurrence_placement(&[parent]).unwrap().world, parent_before);
    run(&mut s, "edit.undo", json!({}));
    p["match_axes"] = json!([true, false, false, false, false, false]);
    assert_eq!(run(&mut s, "occurrence.align", p)["world_transform"], slide["world_transform"]);
}

/// #34100: a shown exploded view that leaves a placement where the design has it (a zero move)
/// does not block a pattern of that placement; one it moves away still does.
#[test]
fn a_shown_view_that_does_not_move_a_placement_lets_a_pattern_take_it() {
    let mut s = Session::default();
    let (_, a) = created(&mut s, "A");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (_, b) = created(&mut s, "B");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let view = run(
        &mut s,
        "explode.create",
        json!({"moves": [{"occurrence": a, "translate": [0, 0, 60]}, {"occurrence": b, "translate": [0, 0, 0]}]}),
    )["view"]
        .as_u64()
        .unwrap();
    run(&mut s, "explode.show", json!({"view": view}));
    let pattern = |o: u64| json!({"occurrences": [[o]], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20});
    let moved = s.execute("solid.pattern.rectangular", &pattern(a)).unwrap_err().to_string();
    assert!(moved.contains("is shown in an exploded view"), "{moved}");
    s.execute("solid.pattern.rectangular", &pattern(b)).unwrap();
}

/// Where `path` is shown now, and its copies at `copies` one pattern step of 20 mm along Y apart.
fn placed_one_step_apart(s: &Session, path: &[u64], copies: &[u64]) {
    let from = s.occurrence_placement(path).unwrap().world;
    let parent = &path[..path.len() - 1];
    for (k, copy) in copies.iter().enumerate() {
        let mut copy_path = parent.to_vec();
        copy_path.push(*copy);
        let at = s.occurrence_placement(&copy_path).unwrap().world;
        let step = 20.0 * (k as f64 + 1.0);
        for (row, (got, want)) in at.iter().zip(from).enumerate() {
            let want = if row == 3 { [want[0], want[1] + step, want[2], want[3]] } else { want };
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "copy {copy} of {path:?}: {at:?}, want {from:?} + {step} along Y");
        }
    }
}

/// #34100, the issue's own sequence: an automatic exploded view made at scale 0 (no `moves`),
/// shown, leaves every placement where the design has it, so a pattern of a placement builds.
/// Beside the issue's A and B: a part turned 37° about a skew axis and shifted by non-round
/// amounts, and a part inside it turned and shifted again, so a shown pose that came out of the
/// view's arithmetic not quite equal to the design's would be refused here.
#[test]
fn a_view_shown_at_scale_zero_lets_a_pattern_take_any_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let b = run(&mut s, "component.create", json!({"name": "B"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (_, c) = created(&mut s, "C");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0]}));
    let (_, d) = created(&mut s, "D");
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [60, 20, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": d, "translate": [-3.21, 6.54, 0.987], "axis": [-2, 1, 5], "angle": "23.7 deg"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": c, "translate": [12.3, -45.6, 7.89], "axis": [1, 2, 3], "angle": "37 deg"}));
    run(&mut s, "explode.create", json!({"name": "V0", "scale": 0}));
    for (path, what) in [(vec![b], "the issue's placement"), (vec![c], "a skew-turned placement"), (vec![c, d], "a placement inside it")] {
        // Shown again before each: every case is the issue's order, view shown then pattern.
        run(&mut s, "explode.show", json!({"view": "V0"}));
        assert!(s.exploded.contains_key(&path[0]), "{what}: the view is shown and lists {path:?}");
        let r = s
            .execute("solid.pattern.rectangular", &json!({"occurrences": [path], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20}))
            .unwrap_or_else(|e| panic!("{what} {path:?}: {e}"));
        let copies: Vec<u64> = r["occurrences"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
        assert_eq!(copies.len(), 2, "{what}: {r}");
        placed_one_step_apart(&s, &path, &copies);
    }
}

/// #34100: a shown view that moves a placement by a small but real amount (0.01 mm) still blocks
/// a pattern of it; one that moves it by far less than any placement is read to (1e-9 mm) does not.
#[test]
fn a_view_moving_a_placement_by_a_hundredth_blocks_a_pattern_and_a_rounding_move_does_not() {
    let mut s = Session::default();
    let (_, a) = created(&mut s, "A");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (_, b) = created(&mut s, "B");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [12.3, -45.6, 7.89], "axis": [1, 2, 3], "angle": "37 deg"}));
    let pattern = json!({"occurrences": [[b]], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20});
    for (step, accepted) in [(0.01, false), (1e-9, true)] {
        run(
            &mut s,
            "explode.create",
            json!({"name": format!("by {step}"), "moves": [{"occurrence": a, "translate": [0, 0, 0]}, {"occurrence": b, "translate": [0, 0, step]}]}),
        );
        run(&mut s, "explode.show", json!({"view": format!("by {step}")}));
        let count = s.doc.occurrences.len();
        let r = s.execute("solid.pattern.rectangular", &pattern);
        if accepted {
            let r = r.unwrap_or_else(|e| panic!("moved by {step}: {e}"));
            assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(2), "{r}");
        } else {
            let e = r.unwrap_err().to_string();
            assert!(e.contains("is shown in an exploded view"), "moved by {step}: {e}");
            assert_eq!(s.doc.occurrences.len(), count, "nothing placed");
        }
    }
}

/// The placements selected, in order.
fn selected_paths(s: &Session) -> Vec<Vec<u64>> {
    s.selection.iter().filter_map(|x| if let crate::Sel::Occurrence { path } = x { Some(path.clone()) } else { None }).collect()
}

/// `select.components` takes every placement of a part, nested and hidden ones too, and only
/// those (#30151).
#[test]
fn select_components_takes_every_placement_of_the_part_nested_and_hidden_too() {
    let mut s = Session::default();
    let (assembly, one) = created(&mut s, "Assembly");
    let (_, inner) = created(&mut s, "Child");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let two = run(&mut s, "occurrence.copy", json!({"component": assembly, "translate": [50, 0, 0]}))["occurrence"].as_u64().unwrap();
    let (other, lone) = created(&mut s, "Other");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 90, 0], "body_name": "Root"}));
    run(&mut s, "browser.visibility", json!({"paths": [[two]], "visible": false}));

    let before = serde_json::to_string(&*s.doc).unwrap();
    let children = vec![vec![one, inner], vec![two, inner]];
    assert_eq!(run(&mut s, "select.components", json!({"component": "Child"}))["selected"], 2);
    assert_eq!(selected_paths(&s), children);
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before, "only the selection changes");

    // From what is selected: a placement, or a body in one. Two different parts give both.
    run(&mut s, "select.set", json!({"items": [{"type": "occurrence", "path": [two]}]}));
    assert_eq!(run(&mut s, "select.components", json!({"by": "definition"}))["selected"], 2);
    assert_eq!(selected_paths(&s), [vec![one], vec![two]]);
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Pin"}, {"type": "body", "name": "Root"}]}));
    run(&mut s, "select.components", json!({}));
    assert_eq!(selected_paths(&s), children);
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Pin"}, {"type": "occurrence", "path": [lone]}]}));
    assert_eq!(run(&mut s, "select.components", json!({}))["selected"], 3);
    assert_eq!(selected_paths(&s), [vec![one, inner], vec![two, inner], vec![lone]]);

    // A refused call leaves the selection as it was.
    for wrong in [json!({"component": "Nobody"}), json!({"component": 0}), json!({"component": other, "by": "folder"})] {
        assert!(s.execute("select.components", &wrong).is_err(), "{wrong}");
        assert_eq!(s.selection.len(), 3, "{wrong}");
    }
    for nothing in [json!([]), json!([{"type": "body", "name": "Root"}])] {
        run(&mut s, "select.set", json!({"items": nothing}));
        assert!(s.execute("select.components", &json!({})).is_err(), "nothing in a component is selected");
    }
}

/// One file inserted twice, or one standard part, is one part for `select.components` though each
/// insert made its own component; another configuration or size is another part (#30151).
#[test]
fn select_components_joins_separate_inserts_of_one_file_or_standard_part() {
    let dir = std::env::temp_dir().join(format!("solidcraft-30151-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.solidcraft");
    let mut part = Session::default();
    run(&mut part, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    run(&mut part, "solid.box", json!({"length": "L", "width": 1, "height": 1, "body_name": "Box"}));
    run(&mut part, "config.configure", json!({"params": ["L"]}));
    run(&mut part, "config.row", json!({"name": "Long", "values": {"L": "30 mm"}}));
    run(&mut part, "file.save", json!({"path": path.to_str().unwrap()}));

    let mut s = Session::default();
    let mut placed = Vec::new();
    for (x, configuration) in [(0, "Default"), (10, "Default"), (20, "Long")] {
        let r =
            run(&mut s, "component.insert_design", json!({"path": path.to_str().unwrap(), "configuration": configuration, "translate": [x, 0, 0]}));
        placed.push((r["component"].as_u64().unwrap(), r["occurrence"].as_u64().unwrap()));
    }
    let [(first, a), (second, b), (long, c)] = placed[..] else { panic!("three inserts") };
    assert!(first != second, "each insert made its own component");
    assert_eq!(run(&mut s, "select.components", json!({"component": first}))["selected"], 2);
    assert_eq!(selected_paths(&s), [vec![a], vec![b]]);
    run(&mut s, "select.components", json!({"component": long}));
    assert_eq!(selected_paths(&s), [vec![c]]);

    let mut screws = Vec::new();
    for (x, length) in [(0, 20), (30, 20), (60, 30)] {
        let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": length, "point": [x, 50, 0]}));
        screws.push(r["component"].as_u64().unwrap());
    }
    assert_eq!(run(&mut s, "select.components", json!({"component": screws[0]}))["selected"], 2);
    assert_eq!(run(&mut s, "select.components", json!({"component": screws[2]}))["selected"], 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two designs inserted from memory have no file, and are two parts (#30151); the placements of
/// one are still found.
#[test]
fn select_components_keeps_two_unsaved_designs_apart() {
    let mut s = Session::default();
    let mut placed = Vec::new();
    for (x, length) in [(0, 10), (50, 30)] {
        let mut part = Session::default();
        run(&mut part, "component.create", json!({"name": "Inner"}));
        run(&mut part, "solid.box", json!({"length": length, "width": 1, "height": 1}));
        let r = run(&mut s, "component.insert_design", json!({"document": part.doc.to_json(), "translate": [x, 0, 0]}));
        placed.push((r["component"].as_u64().unwrap(), r["occurrence"].as_u64().unwrap()));
    }
    let [(short, a), (long, b)] = placed[..] else { panic!("two inserts") };
    let copy = run(&mut s, "occurrence.copy", json!({"component": short, "translate": [0, 90, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "select.components", json!({"component": short}));
    assert_eq!(selected_paths(&s), [vec![a], vec![copy]]);
    run(&mut s, "select.components", json!({"component": long}));
    assert_eq!(selected_paths(&s), [vec![b]]);
    // The component inside one is not the one inside the other.
    let inside: Vec<u64> = s.doc.links.values().flat_map(|link| &link.tree).flat_map(|tree| tree.components.values().copied()).collect();
    for component in inside {
        let placements = s.doc.component_placement_paths(component).unwrap().len();
        assert_eq!(run(&mut s, "select.components", json!({"component": component}))["selected"], placements);
    }
}

/// Occurrence `path`'s place in the design.
fn placed_at(s: &Session, path: &[u64]) -> solidcraft_doc::Mat {
    s.doc.path_placement(path).unwrap().1
}

fn same_place(a: solidcraft_doc::Mat, b: solidcraft_doc::Mat, what: &str) {
    assert!(a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9), "{what}: {a:?} != {b:?}");
}

/// A captured position is a move along the parent's axes. Moved into a turned component and out
/// again, the part stays where it is in the design, also once the timeline is built again.
#[test]
fn a_captured_position_stays_put_when_its_part_moves_into_a_turned_component() {
    let mut s = Session::default();
    let (_, part) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [0, 50, 0], "axis": [0, 0, 1], "angle": "30 deg", "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    let (holder, holder_at) = created(&mut s, "Holder");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": holder_at, "translate": [200, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
    let before = placed_at(&s, &[part]);
    run(&mut s, "occurrence.reparent", json!({"occurrence": part, "parent": holder}));
    same_place(placed_at(&s, &[holder_at, part]), before, "moved in");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [300, 300, 0]}));
    same_place(placed_at(&s, &[holder_at, part]), before, "after a later feature");
    let reopened = Session::new(serde_json::from_str(&serde_json::to_string(&*s.doc).unwrap()).unwrap());
    same_place(placed_at(&reopened, &[holder_at, part]), before, "reopened");
    run(&mut s, "occurrence.reparent", json!({"occurrence": part, "parent": "root"}));
    same_place(placed_at(&s, &[part]), before, "moved out again");
}

/// A captured move typed with a parameter keeps it where the move reads the same along the new
/// parent's axes, and is refused where it would have to turn.
#[test]
fn a_captured_position_typed_with_a_parameter_follows_only_an_unturned_parent() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "40 mm"}));
    let (_, part) = created(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": part, "translate": ["gap", "0", "0"]}]}));
    let (turned, turned_at) = created(&mut s, "Turned");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": turned_at, "axis": [0, 0, 1], "angle": "90 deg"}));
    let (shifted, shifted_at) = created(&mut s, "Shifted");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": shifted_at, "translate": [0, 70, 0]}));
    let before = placed_at(&s, &[part]);
    let features = s.doc.features.clone();
    let e = s.execute("occurrence.reparent", &json!({"occurrence": part, "parent": turned})).unwrap_err().to_string();
    assert!(e.contains("typed with parameters"), "{e}");
    assert_eq!(s.doc.features, features, "a refusal changes nothing");
    run(&mut s, "occurrence.reparent", json!({"occurrence": part, "parent": shifted}));
    same_place(placed_at(&s, &[shifted_at, part]), before, "moved in");
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "60 mm"}));
    near(&json!(placed_at(&s, &[shifted_at, part])[3][0]), 60.0);
}

/// A World capture of a part at the root is replayed against its parent's frame of that moment,
/// so it is turned with the Local ones where a later capture turns the new parent, and left as
/// typed where none does.
#[test]
fn a_world_capture_before_the_new_parent_turns_stays_put() {
    for (turn_later, typed) in [(true, false), (true, true), (false, true)] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "gap", "expression": "10 mm"}));
        let (_, part) = created(&mut s, "Part");
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let (holder, holder_at) = created(&mut s, "Holder");
        run(&mut s, "component.activate", json!({"component": 0}));
        // The holder's quarter turn, as a capture of its own.
        let turn = json!({"moves": [{"occurrence": holder_at, "rotate_axis": [0, 0, 1], "angle": "90 deg"}]});
        if !turn_later {
            run(&mut s, "component.capture_position", turn.clone());
        }
        // Along Z the typed distance keeps its axis in the turned holder.
        let z = if typed { json!("gap") } else { json!(10) };
        for (x, space) in [(10, "world"), (-10, "local")] {
            run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": part, "translate": [x, 0, z], "space": space}]}));
        }
        if turn_later {
            run(&mut s, "component.capture_position", turn);
        }
        let before = placed_at(&s, &[part]);
        let features = s.doc.features.clone();
        run(&mut s, "occurrence.reparent", json!({"occurrence": part, "parent": holder}));
        same_place(placed_at(&s, &[holder_at, part]), before, &format!("turn later {turn_later}, typed {typed}"));
        if !turn_later {
            let world = |f: &[solidcraft_doc::Feature]| {
                f.iter().find_map(|f| match &f.kind {
                    solidcraft_doc::FeatureKind::CapturePosition { moves, .. } => {
                        moves.iter().find(|m| m.space == solidcraft_doc::MoveSpace::World).cloned()
                    }
                    _ => None,
                })
            };
            assert_eq!(world(&s.doc.features), world(&features), "left as typed");
        }
        if typed {
            run(&mut s, "parameters.change", json!({"name": "gap", "expression": "30 mm"}));
            near(&json!(placed_at(&s, &[holder_at, part])[3][2]), 60.0);
        }
    }
}

/// Whether a move typed with a parameter may stay is decided by the new parent's frame, not by
/// what the parameter holds today.
#[test]
fn a_typed_capture_is_refused_for_a_turned_parent_whatever_the_parameter_holds() {
    for (value, key, typed) in [
        ("0 mm", "translate", json!(["gap", "0", "0"])),
        ("40 mm", "translate", json!(["gap", "0", "0"])),
        ("0 mm", "origin", json!(["gap", "0", "0"])),
    ] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "gap", "expression": value}));
        let (_, part) = created(&mut s, "Part");
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let mut step = json!({"occurrence": part, "rotate_axis": [0, 0, 1], "angle": if key == "origin" { "30 deg" } else { "0 deg" }});
        step[key] = typed.clone();
        run(&mut s, "component.capture_position", json!({"moves": [step]}));
        let (turned, turned_at) = created(&mut s, "Turned");
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": turned_at, "axis": [0, 0, 1], "angle": "90 deg"}));
        let features = s.doc.features.clone();
        let e = s.execute("occurrence.reparent", &json!({"occurrence": part, "parent": turned})).unwrap_err().to_string();
        assert!(e.contains("typed with parameters"), "{value} {key} {typed}: {e}");
        assert_eq!(s.doc.features, features, "a refusal changes nothing");
    }
}

/// A line at x = `line` about which the 10 mm wide square from x = `from` is turned, both as the
/// component of the feature has them.
#[derive(Clone, Copy)]
struct Turned {
    from: f64,
    line: f64,
}

impl Turned {
    /// How far the square reaches from the line.
    fn outer(self) -> f64 {
        (self.from - self.line).abs().max((self.from + 10.0 - self.line).abs())
    }
}

/// Where the root axes `Pole` and `Near` are.
const POLE: f64 = 100.0;
const NEAR: f64 = 95.0;
/// Where the two placements of the component `Part` are, and those of `Other`.
const PART: [f64; 2] = [0.0, 100.0];
const OTHER: [f64; 2] = [300.0, 500.0];
/// What there is to turn: name, whether it is the Part's own, where it starts in its component.
const SQUARES: [(&str, bool, f64); 4] = [("Own", true, 10.0), ("Own 2", true, 30.0), ("Root", false, 110.0), ("Root 2", false, 130.0)];

/// The design all cases start from, and the placements of the Part and the Other.
fn grid(tool: &str) -> (Session, [u64; 2], [[u64; 2]; 2]) {
    let mut s = Session::default();
    for (name, x) in [("Pole", POLE), ("Near", NEAR)] {
        run(&mut s, "construct.axis.two_points", json!({"a": {"point": [x, 0, 0]}, "b": {"point": [x, 0, 10]}, "name": name}));
    }
    let mut parts = [0; 2];
    let mut placed = [[0; 2]; 2];
    for (k, (name, at)) in [("Part", PART), ("Other", OTHER)].into_iter().enumerate() {
        let made = run(&mut s, "component.create", json!({"name": name, "activate": false, "grounded": false}));
        parts[k] = made["component"].as_u64().unwrap();
        let first = made["occurrence"].as_u64().unwrap();
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
        placed[k] = [first, second];
        for (occurrence, x) in placed[k].into_iter().zip(at) {
            if x != 0.0 {
                run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [x, 0, 0], "move_grounded": true}));
            }
        }
    }
    for (name, own, x) in SQUARES {
        activate(&mut s, if own { parts[0] } else { 0 }, None);
        let sketch = if tool == "solid.pattern.circular" { format!("{name} square") } else { name.into() };
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": sketch}))["sketch"].clone();
        run(&mut s, "sketch.line", json!({"points": [[x, 0], [x + 10.0, 0], [x + 10.0, 10], [x, 10], [x, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        if tool == "solid.pattern.circular" {
            run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": 5, "operation": "new", "name": name, "body_name": name}));
        }
    }
    activate(&mut s, 0, None);
    (s, parts, placed)
}

fn activate(s: &mut Session, component: u64, occurrence: Option<u64>) {
    run(s, "component.activate", occurrence.map_or_else(|| json!({"component": component}), |o| json!({"component": component, "occurrence": o})));
}

/// `tool` with `of` about `axis`; `larger` is another size that reaches as far.
fn grid_params(tool: &str, of: &str, axis: &str, larger: bool) -> Value {
    match tool {
        "solid.coil" => {
            json!({"sketch": of, "axis": axis, "pitch": if larger { 16 } else { 15 }, "revolutions": 2, "operation": "new", "name": "Turn"})
        }
        "surface.revolve" => json!({"sketch": of, "axis": axis, "angle": if larger { "360 deg" } else { "350 deg" }, "name": "Turn"}),
        "solid.pattern.circular" => json!({"bodies": [of], "axis": axis, "count": if larger { 2 } else { 4 }, "name": "Turn"}),
        _ => json!({"sketch": of, "axis": axis, "angle": if larger { "360 deg" } else { "350 deg" }, "operation": "new", "name": "Turn"}),
    }
}

/// The bodies the feature `name` made as the design shows them: how many, the least x, the most x,
/// the most y. Or why there are none.
fn grid_seen(s: &mut Session, name: &str) -> String {
    let Some(id) = s.doc.find_feature(name).map(|f| f.id) else { return "no feature".into() };
    if let Some(e) = s.model.result(id).and_then(|r| r.error.clone()) {
        return format!("fails: {e:?}").chars().take(110).collect();
    }
    let world = s.world_state().unwrap();
    let names: Vec<&str> = world.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.as_str()).collect();
    let measured = run(s, "inspect.measure", json!({}));
    let made: Vec<&Value> =
        measured["bodies"].as_array().unwrap().iter().filter(|b| b["name"].as_str().is_some_and(|n| names.contains(&n))).collect();
    let end = |end: &str, axis: usize, sign: f64| made.iter().map(|b| sign * b["bbox"][end][axis].as_f64().unwrap()).fold(f64::MAX, f64::min) * sign;
    let whole = |v: f64| v.round() + 0.0;
    format!("{} bodies, x {} to {}, y {}", made.len(), whole(end("min", 0, 1.0)), whole(end("max", 0, -1.0)), whole(end("max", 1, -1.0)))
}

/// Whether `Turn` is a pattern of bodies saved with the placements they were picked at.
fn saves(s: &Session) -> bool {
    let turn = s.doc.find_feature("Turn").map(|f| &f.kind);
    matches!(turn, Some(solidcraft_doc::FeatureKind::Pattern { placements, .. }) if !placements.is_empty())
}

/// `tool` about an axis of the design in a part placed twice, made in either placement of its own
/// square or one of the design, then edited, pasted and moved every way: each case stands where a
/// calculation by hand has it. The square and the line are always taken as one placement has them,
/// the one the square is read in; its own square is the part's in every placement, so there it is
/// the one the axis was picked in (#43496).
fn assert_reads_square_and_line_in_one_placement(tool: &str) {
    let mut rows: Vec<(String, String, String)> = Vec::new();
    let captured = tool.ends_with("revolve");
    let (base, parts, placed) = grid(tool);
    let doc = (*base.doc).clone();
    let fresh = || Session::new(doc.clone());
    // By hand: the square and the line as placement `by` has them, at `at`.
    let whole = |v: f64| v.round() + 0.0;
    let hand = |t: Turned, at: &[f64], larger: bool| {
        // How far it reaches from the line to the left, to the right and to the front, and the bodies.
        let (from, to) = (t.from - t.line, t.from + 10.0 - t.line);
        let (left, right, front, count) = match (tool, larger) {
            // The square stands 5 mm to the front: turned by 90, 180 and 270 degrees, or by 180 only.
            ("solid.pattern.circular", false) => (to.max(5.0), (-from).max(5.0), t.outer(), 3),
            ("solid.pattern.circular", true) => (to, -from, 0.0, 1),
            _ => (t.outer(), t.outer(), t.outer(), 1),
        };
        let (first, last) = (at.iter().copied().fold(f64::MAX, f64::min), at.iter().copied().fold(f64::MIN, f64::max));
        format!("{} bodies, x {} to {}, y {}", at.len() * count, whole(first + t.line - left), whole(last + t.line + right), whole(front))
    };
    // The copies of a body of another component are bodies of that component, shown where the
    // first placement has them.
    let pattern = tool == "solid.pattern.circular";
    let shown = |own: bool, at: [f64; 2]| if own || !pattern { at.to_vec() } else { vec![at[0]] };
    for (of, own, x) in SQUARES.into_iter().step_by(2) {
        for made in 0..2 {
            // The placement a square of the root is read in: the one the frame of a revolve is
            // taken from, else the first.
            let read = |by: usize| if captured { PART[by] } else { PART[0] };
            let start = if own { Turned { from: x, line: POLE - PART[made] } } else { Turned { from: x - read(made), line: POLE - read(made) } };
            let build = || {
                let mut s = fresh();
                activate(&mut s, parts[0], Some(placed[0][made]));
                s.execute(tool, &grid_params(tool, of, "Pole", false)).map(|_| s).map_err(|e| format!("refused: {e}"))
            };
            let case = format!("{tool} {of} made in {}", made + 1);
            let mut row = |what: String, hand: String, seen: std::result::Result<String, String>| {
                rows.push((format!("{case}: {what}"), hand, seen.unwrap_or_else(|e| e.chars().take(160).collect())));
            };
            let mut built = build();
            row("create".into(), hand(start, &shown(own, PART), false), built.as_mut().map(|s| grid_seen(s, "Turn")).map_err(|e| e.clone()));
            let Ok(built) = built else { continue };
            let after = built.doc.clone();
            if own {
                let mut s = Session::new((*after).clone());
                let params = json!({"feature": "Turn", "command": tool, "params": grid_params(tool, of, "Pole", true)});
                let done = s.execute("timeline.redefine", &params).map(|_| grid_seen(&mut s, "Turn")).map_err(|e| format!("refused: {e}"));
                row("edit in the design: size".into(), hand(start, &PART, true), done);
            }
            for by in 0..2 {
                let mut edit = |what: String, (to, to_own): (&str, bool), axis: &str, larger: bool, t: Turned| {
                    let mut s = Session::new((*after).clone());
                    activate(&mut s, parts[0], Some(placed[0][by]));
                    let done = s
                        .execute("timeline.redefine", &json!({"feature": "Turn", "command": tool, "params": grid_params(tool, to, axis, larger)}))
                        .map(|_| grid_seen(&mut s, "Turn"))
                        .map_err(|e| format!("refused: {e}"));
                    row(format!("edit in {}: {what}", by + 1), hand(t, &shown(own && to_own, PART), larger), done);
                };
                edit("size".into(), (of, own), "Pole", true, start);
                let near = if own { NEAR - PART[by] } else { NEAR - read(made) };
                edit("axis".into(), (of, own), "Near", false, Turned { line: near, ..start });
                for (to, to_own, to_x) in SQUARES.into_iter().filter(|(to, ..)| *to != of) {
                    for (axis, at) in [("Pole", POLE), ("Near", NEAR)] {
                        // An axis that is not picked anew stays the line it was, except that one read
                        // in the first placement for a square of the root never was one picked there. A
                        // pattern saves that placement and copies the part's square there too.
                        let line = if !to_own || pattern && !own {
                            at - read(by)
                        } else if axis == "Pole" && (own || captured) {
                            start.line
                        } else {
                            at - PART[by]
                        };
                        let from = if to_own { to_x } else { to_x - read(by) };
                        edit(format!("{to} about {axis}"), (to, to_own), axis, false, Turned { from, line });
                    }
                }
            }
            // The sketch set on its own, as a script does.
            for (by, (to, to_own, to_x)) in (0..2).flat_map(|by| SQUARES.map(|to| (by, to))).filter(|(_, (to, ..))| *to != of && !pattern) {
                let mut s = Session::new((*after).clone());
                activate(&mut s, parts[0], Some(placed[0][by]));
                let sketch = s.doc.find_feature(to).unwrap().id;
                let done = s
                    .execute("timeline.edit", &json!({"feature": "Turn", "set": {"sketch": sketch}}))
                    .map(|_| grid_seen(&mut s, "Turn"))
                    .map_err(|e| format!("refused: {e}"));
                let line = if !to_own {
                    POLE - read(by)
                } else if own || captured {
                    start.line
                } else {
                    POLE - PART[by]
                };
                let from = if to_own { to_x } else { to_x - read(by) };
                row(format!("set in {}: {to}", by + 1), hand(Turned { from, line }, &PART, false), done);
            }
            // An axis a script sets keeps the placement.
            if captured {
                let mut s = Session::new((*after).clone());
                let near = s.doc.find_feature("Near").unwrap().id;
                let done = s
                    .execute("timeline.edit", &json!({"feature": "Turn", "set": {"axis": {"type": "construction", "feature": near}}}))
                    .map(|_| grid_seen(&mut s, "Turn"))
                    .map_err(|e| format!("refused: {e}"));
                let line = NEAR - if own { PART[made] } else { read(made) };
                row("set the axis".into(), hand(Turned { line, ..start }, &PART, false), done);
            }
            for (dest, at) in [PART, OTHER].into_iter().enumerate() {
                for active in [None, Some(0), Some(1)] {
                    for target in 0..2 {
                        for with in [true, false] {
                            // The copy of a body picked in the design is not found again: "the placement
                            // was copied from no longer shows it", without a path too.
                            if pattern && !own && with {
                                continue;
                            }
                            let mut s = Session::new((*after).clone());
                            let features = match (with, tool) {
                                (false, _) => json!(["Turn"]),
                                (true, "solid.pattern.circular") => json!([format!("{of} square"), of, "Turn"]),
                                _ => json!([of, "Turn"]),
                            };
                            run(&mut s, "timeline.copy", json!({"features": features}));
                            activate(&mut s, active.map_or(0, |_| parts[dest]), active.map(|k: usize| placed[dest][k]));
                            let done = s
                                .execute("timeline.paste", &json!({"component": parts[dest], "component_path": [placed[dest][target]]}))
                                .map(|_| grid_seen(&mut s, "Turn (2)"))
                                .map_err(|e| format!("refused: {e}"));
                            // Within the component its own square and the line stay as they are; else
                            // both stand in the world as they did in the Part's first placement: the
                            // copy of a square in the placement pasted into, one left behind as the
                            // copy reads it.
                            let frame = match (with, active) {
                                (true, _) => at[target],
                                (false, Some(active)) if captured => at[active],
                                _ => at[0],
                            };
                            let t = match (own && dest == 0, with || !pattern) {
                                (true, _) => start,
                                (_, true) => Turned { from: x - frame, line: POLE - frame },
                                // The copies are bodies of the component of the square.
                                _ => Turned { from: x, line: POLE },
                            };
                            let active = active.map_or("root".into(), |k| (k + 1).to_string());
                            row(
                                format!(
                                    "paste {} geometry into {} {}, active {active}",
                                    if with { "with" } else { "without" },
                                    ["Part", "Other"][dest],
                                    target + 1
                                ),
                                hand(t, &if with || !pattern { at.to_vec() } else { shown(own, PART) }, false),
                                done,
                            );
                        }
                    }
                }
            }
            // Not asked: a square of the design turned where its frame has it does not go with the
            // placement it was made in, and a pattern made in the first does not follow it.
            for moved in (0..2).filter(|moved| *moved != made || !(captured && !own || pattern && made == 0)) {
                let mut s = Session::new((*after).clone());
                let done = s
                    .execute("occurrence.move", &json!({"occurrence": placed[0][moved], "translate": [50, 0, 0], "move_grounded": true}))
                    .map(|_| grid_seen(&mut s, "Turn"))
                    .map_err(|e| format!("refused: {e}"));
                let mut now = PART;
                now[moved] += 50.0;
                let line = if own {
                    POLE - now[made]
                } else if captured {
                    start.line
                } else {
                    POLE - now[0]
                };
                let from = if own || captured { start.from } else { x - now[0] };
                row(format!("then {} moved by 50", moved + 1), hand(Turned { from, line }, &shown(own, now), false), done);
            }
        }
    }
    if tool == "solid.pattern.circular" {
        // A body of the Part picked at a placement by its full name.
        for by in 0..2 {
            for (k, body) in ["Own (Part:1)", "Own (Part:2)"].into_iter().enumerate() {
                let mut s = fresh();
                activate(&mut s, parts[0], Some(placed[0][by]));
                let done = s.execute(tool, &grid_params(tool, body, "Pole", false)).map_err(|e| format!("refused: {e}"));
                let saved = saves(&s);
                // One picked at another placement than the active one is copied there, by the first.
                let expected = |saved: bool, axis: f64, by: usize, larger: bool| {
                    if saved {
                        hand(Turned { from: 10.0 + PART[k], line: axis }, &[0.0], larger)
                    } else {
                        hand(Turned { from: 10.0, line: axis - PART[by] }, &PART, larger)
                    }
                };
                let case = format!("{tool} {body} (saved {saved}) made in {}", by + 1);
                rows.push((
                    format!("{case}: create"),
                    expected(saved, POLE, by, false),
                    done.map(|_| grid_seen(&mut s, "Turn")).unwrap_or_else(|e| e),
                ));
                let after = s.doc.clone();
                for (again, occurrence) in placed[0].into_iter().enumerate() {
                    for (axis, at) in [("Pole", POLE), ("Near", NEAR)] {
                        let mut s = Session::new((*after).clone());
                        activate(&mut s, parts[0], Some(occurrence));
                        let done = s
                            .execute("timeline.redefine", &json!({"feature": "Turn", "command": tool, "params": grid_params(tool, body, axis, true)}))
                            .map(|_| grid_seen(&mut s, "Turn"))
                            .unwrap_or_else(|e| format!("refused: {e}"));
                        let now = saves(&s);
                        let read = if axis == "Pole" && !saved { by } else { again };
                        rows.push((format!("{case}: edit in {} about {axis} (saved {now})", again + 1), expected(now, at, read, true), done));
                    }
                }
            }
        }
    }
    let wrong: Vec<String> =
        rows.iter().filter(|(_, hand, seen)| hand != seen).map(|(case, hand, seen)| format!("{case}: {seen}, not {hand}")).collect();
    assert!(wrong.is_empty(), "{tool}, {} of {}:\n{}", wrong.len(), rows.len(), wrong.join("\n"));
}

#[test]
fn a_revolve_reads_its_square_and_its_line_in_one_placement() {
    assert_reads_square_and_line_in_one_placement("solid.revolve");
}

#[test]
fn a_surface_revolve_reads_its_square_and_its_line_in_one_placement() {
    assert_reads_square_and_line_in_one_placement("surface.revolve");
}

#[test]
fn a_coil_reads_its_square_and_its_line_in_one_placement() {
    assert_reads_square_and_line_in_one_placement("solid.coil");
}

#[test]
fn a_circular_pattern_reads_its_square_and_its_line_in_one_placement() {
    assert_reads_square_and_line_in_one_placement("solid.pattern.circular");
}

/// A pattern of components turns them about the axis as it is where they stand: a component of the
/// design, whichever placement is active, and one inside the part as the active placement has both.
#[test]
fn a_pattern_of_components_turns_about_the_axis_beside_them() {
    for by in 0..2 {
        for inside in [false, true] {
            let (mut s, parts, placed) = grid("solid.revolve");
            let holder = if inside { parts[0] } else { 0 };
            activate(&mut s, holder, None);
            let pin = run(&mut s, "component.create", json!({"name": "Pin", "activate": true, "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 10, "corner": [-1, -1, 0], "body_name": "Pin body"}));
            activate(&mut s, holder, None);
            let at = if inside { 10 } else { 110 };
            run(&mut s, "occurrence.move", json!({"occurrence": pin["occurrence"], "translate": [at, 0, 0], "move_grounded": true}));
            activate(&mut s, parts[0], Some(placed[0][by]));
            run(&mut s, "solid.pattern.circular", json!({"components": ["Pin"], "axis": "Pole", "count": 4}));
            // 10 mm from the line at x = 100 in the design, and in the part from its second
            // placement; from the first 90 mm from it, once more 100 mm on.
            let (count, x) = match (inside, by) {
                (false, _) => (4, [89.0, 111.0]),
                (true, 0) => (8, [9.0, 291.0]),
                (true, _) => (8, [-11.0, 111.0]),
            };
            assert_reach(&mut s, count, x, Some(2.0), &format!("inside {inside}, active {}", by + 1));
        }
    }
}

/// A pattern of a join of the design turns it about the axis where both are, whichever placement of
/// the part is active: four arms, each 10 mm out of a plate 60 mm wide around the axis.
#[test]
fn a_pattern_of_a_join_of_the_design_turns_about_the_axis_beside_it() {
    for by in 0..2 {
        let (mut s, parts, placed) = grid("solid.revolve");
        activate(&mut s, 0, None);
        run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 4, "corner": [70, -30, 0], "operation": "new", "name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 5, "height": 4, "corner": [110, -2.5, 0], "operation": "join", "name": "Arm"}));
        activate(&mut s, parts[0], Some(placed[0][by]));
        run(&mut s, "solid.pattern.circular", json!({"features": ["Arm"], "axis": "Pole", "count": 4}));
        assert_reach(&mut s, 1, [60.0, 140.0], Some(80.0), &format!("active {}", by + 1));
    }
}

/// A turn of a sketch of the design, saved in the second placement before #43496, turns about the
/// line as the first has it. An edit to another axis in the second placement puts it right.
#[test]
fn an_edit_to_another_axis_puts_right_an_old_turn_of_a_sketch_of_the_design() {
    for tool in ["solid.revolve", "surface.revolve"] {
        let (mut s, parts, placed) = grid(tool);
        activate(&mut s, parts[0], Some(placed[0][1]));
        run(&mut s, tool, turn_params(tool, "Root", "Pole"));
        let id = s.doc.find_feature("Turn").unwrap().id;
        s.doc_mut().feature_mut(id).unwrap().kind.placed_axis_mut().unwrap().1.clear();
        s.refresh();
        // The part has the square at its x = 10 to 20 and the line at 100, where it is at 0.
        assert_reach(&mut s, 2, [10.0, 290.0], Some(180.0), &format!("{tool} as saved"));
        // Near is 5 mm before Pole: 15 to 25 mm from the square.
        edit_turn(&mut s, tool, turn_params(tool, "Root", "Near"));
        assert_reach(&mut s, 2, [-30.0, 120.0], Some(50.0), &format!("{tool} about Near"));
    }
}

/// `Part`, a 20 mm cube at the origin of its component, in an inch design with `Gap` = 1 in. The
/// component's placement; it is held by `parent` (0: the design).
fn part_in_an_inch_design(s: &mut Session, parent: u64) -> u64 {
    run(s, "document.units", json!({"units": "in"}));
    run(s, "parameters.add", json!({"name": "Gap", "expression": "1 in"}));
    let part = run(s, "component.create", json!({"name": "Part", "parent": parent, "activate": true, "grounded": false}));
    let corner = json!(["0 mm", "0 mm", "0 mm"]);
    run(s, "solid.box", json!({"length": "20 mm", "width": "20 mm", "height": "20 mm", "corner": corner, "body_name": "Peg"}));
    run(s, "component.activate", json!({"component": 0}));
    part["occurrence"].as_u64().unwrap()
}

/// Where the one body a placement shows starts along X, in mm, in this session and reopened.
fn left_side(s: &Session, path: &[u64]) -> [f64; 2] {
    let left = |s: &Session| {
        let name = s.occurrence_bodies(path, true).unwrap().remove(0);
        s.world_state().unwrap().body(&name).unwrap().body.exact_bounds().unwrap().min.x
    };
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    [left(s), left(&reopened)]
}

fn assert_left_side(s: &Session, path: &[u64], want: f64, what: &str) {
    let got = left_side(s, path);
    assert!(got.iter().all(|x| (x - want).abs() < 1e-6), "{what}: {got:?} mm, not {want}");
}

/// #42919: a move reads the bare 1 of `Gap + 1` as a millimetre, the timeline in the design's
/// unit. Capture Position leaves the part where it stands, and it keeps following its parameter. A
/// move that can't be written alike for both (`max(Gap / 5, 6)`) is recorded as numbers.
#[test]
fn capture_position_leaves_a_part_in_place_in_an_inch_design() {
    for (typed, stands, at_two_inches) in [
        ("Gap + 1", 26.4, 51.8),
        ("1 + 1", 2.0, 2.0),
        ("Gap + 1 in", 50.8, 76.2),
        ("2 * Gap", 50.8, 101.6),
        ("1", 1.0, 1.0),
        ("max(Gap / 5, 6)", 6.0, 6.0),
    ] {
        let mut s = Session::default();
        let part = part_in_an_inch_design(&mut s, 0);
        run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [typed, 0, 0], "capture": false}));
        run(&mut s, "component.capture_position", json!({}));
        assert_left_side(&s, &[part], stands, typed);
        run(&mut s, "parameters.change", json!({"name": "Gap", "expression": "2 in"}));
        assert_left_side(&s, &[part], at_two_inches, &format!("{typed}, Gap = 2 in"));
    }
}

/// #42919: a move that joins a step already in the timeline starts from where the timeline puts
/// the part: `Gap + 1` is 50.8 mm there, and 10 mm on is 60.8.
#[test]
fn a_move_joined_to_a_captured_formula_starts_where_the_part_stands_in_an_inch_design() {
    let mut s = Session::default();
    let part = part_in_an_inch_design(&mut s, 0);
    run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": part, "translate": ["Gap + 1", 0, 0]}]}));
    assert_left_side(&s, &[part], 50.8, "captured");
    let replayed = s.doc.replay_occurrence_transforms().unwrap().0[&part][3][0];
    assert!((replayed - 50.8).abs() < 1e-6, "replayed: {replayed} mm");
    let mut before = solidcraft_doc::IDENTITY;
    for o in s.doc_mut().occurrences.iter_mut().filter(|o| o.id == part) {
        before = o.transform;
        o.transform[3][0] += 10.0;
    }
    crate::cmd::component::capture_now(&mut s, &[(part, before)], &[], &[]).unwrap();
    s.refresh();
    assert_left_side(&s, &[part], 60.8, "moved on");
}

/// #42919: a copied assembly keeps the part inside where the timeline put the original's. The step
/// is the assembly's own, so it is copied with it.
#[test]
fn a_copied_assembly_keeps_a_captured_formula_move_in_an_inch_design() {
    let mut s = Session::default();
    let (assembly, _) = created(&mut s, "Assembly");
    let part = part_in_an_inch_design(&mut s, assembly);
    run(&mut s, "component.activate", json!({"component": assembly}));
    run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": part, "translate": ["Gap + 1", 0, 0]}]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let copy = run(&mut s, "component.paste_new", json!({"component": assembly}))["occurrence"].as_u64().unwrap();
    let holder = s.doc.occurrences.iter().find(|o| o.id == copy).unwrap().component;
    let inner = s.doc.occurrences.iter().find(|o| o.parent == holder).unwrap().id;
    assert_left_side(&s, &[copy, inner], 50.8, "the copy");
}

/// #42919: a move given to Capture Position is placed where the timeline puts it. In a design with
/// joints the reply said the joints had put the part back, though no joint holds it.
#[test]
fn a_captured_formula_is_not_said_to_be_put_back_by_joints_in_an_inch_design() {
    let mut s = Session::default();
    let part = part_in_an_inch_design(&mut s, 0);
    let mut others = Vec::new();
    for name in ["HoldA", "HoldB"] {
        others.push(created(&mut s, name).1);
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let side = |o: u64| json!({"occurrence": o, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
    run(&mut s, "joint.create", json!({"type": "rigid", "a": side(others[0]), "b": side(others[1]), "flip": true}));
    let r = run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": part, "translate": ["Gap + 1", 0, 0]}]}));
    assert!(r.get("reverted").is_none() && r.get("warning").is_none(), "{r}");
    assert_left_side(&s, &[part], 50.8, "captured");
}

/// #42919: a part whose captured move is a formula with bare numbers stays where it is when it goes
/// into a turned or shifted component: `10 / 2` is 5 in there, 127 mm.
#[test]
fn a_captured_formula_stays_put_when_its_part_changes_parent_in_an_inch_design() {
    let quarter = json!({"axis": [0, 0, 1], "angle": "90 deg"});
    for (captured, parent_move) in [
        (json!({"translate": ["10 / 2", 0, 0]}), quarter),
        (json!({"origin": ["1 + 1", 0, 0], "rotate_axis": [0, 0, 1], "angle": "90 deg"}), json!({"translate": [0, 70, 0]})),
    ] {
        let mut s = Session::default();
        let part = part_in_an_inch_design(&mut s, 0);
        let mut step = captured.clone();
        step["occurrence"] = json!(part);
        run(&mut s, "component.capture_position", json!({"moves": [step]}));
        let before = placed_at(&s, &[part]);
        near(&json!(before[3][0]), if captured.get("origin").is_some() { 50.8 } else { 127.0 });
        let (holder, holder_at) = created(&mut s, "Holder");
        run(&mut s, "component.activate", json!({"component": 0}));
        let mut to = parent_move;
        to["occurrence"] = json!(holder_at);
        run(&mut s, "occurrence.move", to);
        run(&mut s, "occurrence.reparent", json!({"occurrence": part, "parent": holder}));
        same_place(placed_at(&s, &[holder_at, part]), before, &format!("moved in, {captured}"));
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.refresh();
        same_place(placed_at(&reopened, &[holder_at, part]), before, &format!("reopened, {captured}"));
    }
}
