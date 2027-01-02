use crate::context_menu::{self, Target};
use crate::scenario::Harness;
use crate::ui_kit::Item;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::MeshGeom;

/// A completed unground command shows both lost-origin and conflicting-joint reports, even
/// when the part stays where it was. The saved language applies outside a rendered frame too.
#[test]
fn unground_joint_issues_reach_status_and_messages_in_the_saved_language() {
    let mut h = Harness::new();
    let occurrence = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    for language in ["en", "ja"] {
        h.app.preferences.language = language.into();
        h.app.session.log.clear();
        h.app.messages.clear();
        h.app.status = None;
        let reply = json!({
            "occurrence": occurrence, "grounded": false, "moved": [],
            "errors": [{"joint": 10, "name": "Foot joint", "why": "the face no longer exists"}],
            "conflicts": [{"joint": 11, "name": "Brace joint", "why": "the other joints give a different placement"}]
        });
        assert_eq!(h.app.command_completed("occurrence.ground", Ok(reply.clone())).unwrap(), reply);
        let locale = solidcraft_ui_text::Locale::for_language(language);
        let expected: Vec<String> = [("Foot joint", "the face no longer exists"), ("Brace joint", "the other joints give a different placement")]
            .iter()
            .map(|(joint, reason)| tr!(locale, "joint.unground_issue", occurrence = "Part:1", joint = joint, reason = reason))
            .collect();
        assert_eq!(h.app.session.log.iter().skip(1).collect::<Vec<_>>(), expected.iter().collect::<Vec<_>>());
        assert_eq!(h.app.messages.iter().map(|m| (&m.text, m.error)).collect::<Vec<_>>(), expected.iter().map(|m| (m, false)).collect::<Vec<_>>());
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text, *error)), expected.last().map(|text| (text, false)));
        assert!(!expected[0].contains("joint.unground_issue"), "the pending message must be embedded");
    }
}

/// An unchanged part is normal when no joint needs to move it. Grounding does not show the
/// unground notice, even when the assembly already has an unrelated joint issue.
#[test]
fn unchanged_or_grounded_occurrences_do_not_show_an_unground_issue() {
    let mut h = Harness::new();
    for reply in [
        json!({"occurrence": 1, "grounded": false, "moved": [], "errors": [], "conflicts": []}),
        json!({"occurrence": 1, "grounded": true, "errors": [{"joint": 2, "name": "Other", "why": "lost origin"}], "conflicts": []}),
    ] {
        h.app.messages.clear();
        h.app.status = None;
        h.app.command_completed("occurrence.ground", Ok(reply)).unwrap();
        assert!(h.app.messages.iter().next().is_none());
        assert!(h.app.status.is_none());
    }
}

/// A new component lists its own expandable Origin in the Browser: the design's Origin stays
/// closed when the component's opens, and all seven items carry their rows and handles (#7313).
#[test]
fn new_component_has_its_own_origin_folder() {
    let mut h = Harness::new();
    let created = h.app.run("component.create", json!({"name":"Part"})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("fold:occurrence:{occurrence}")}})).unwrap();
    assert_eq!(super::drawn_rows().iter().filter(|row| row.0 == "Origin").count(), 2, "the design and the component each have an Origin");
    h.step(&json!({"click":{"handle":format!("fold:o:{occurrence}/origin")}})).unwrap();
    for item in ["O", "X", "Y", "Z", "XY", "XZ", "YZ"] {
        assert!(crate::scenario::handle_at(&format!("row:o:{occurrence}/origin/{item}")).is_some(), "missing component origin item {item}");
        assert!(crate::scenario::handle_at(&format!("indent:o:{occurrence}/origin/{item}")).is_some(), "missing component origin indent {item}");
        assert!(crate::scenario::rect_of(&format!("row_label:o:{occurrence}/origin/{item}")).is_some(), "missing component origin label {item}");
    }
    assert!(!h.app.tree.expanded.contains("origin"), "opening the component origin must not open the design origin");
}

/// #15658: a part's Origin is off by default, yet hovering its rows in the Browser shows each
/// item where the part is placed, and only while hovered: the folder's eye, the saved visibility
/// and the pick lists stay as they were. With the preference off, an axis or point row sets no
/// hover.
#[test]
fn hovering_a_parts_hidden_origin_rows_shows_them_where_the_part_is() {
    use crate::viewport::HoveredOrigin;
    use cad_values::Vec3;
    let mut h = Harness::new();
    let created = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[60,40,0]})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("fold:occurrence:{occurrence}")}})).unwrap();
    h.step(&json!({"click":{"handle":format!("fold:o:{occurrence}/origin")}})).unwrap();
    let shown = h.app.session.visibility.shown_component_origins.clone();
    assert!(crate::viewport::construction_points(&h.app).is_empty(), "the part's Origin is off");
    let at = Vec3::new(60., 40., 0.);
    for item in ["O", "X", "XY"] {
        let key = solidcraft_engine::origins::key(&[occurrence], item);
        let row = crate::scenario::handle_at(&format!("row:{key}")).expect("the origin row");
        h.call("ui.move", json!({"x": row.x, "y": row.y}));
        assert_eq!(h.app.viewport.hover_origin.as_deref(), Some(key.as_str()), "{item}: its row is hovered");
        let (name, shown_item) = crate::viewport::hovered_hidden_origin(&h.app).expect("drawn for the hover");
        assert_eq!(name, key);
        // The placement only moves the part, so its Origin's items are the design's, moved.
        match (item, shown_item) {
            ("O", HoveredOrigin::Point(p)) => assert_eq!(p, at),
            ("X", HoveredOrigin::Axis { origin, dir, .. }) => assert_eq!((origin, dir), (at, Vec3::X)),
            ("XY", HoveredOrigin::Plane(q)) => {
                assert_eq!(q[0], at, "{q:?}");
                assert!(q.iter().all(|c| c.z == 0.0), "in the XY plane: {q:?}");
            }
            (item, other) => panic!("{item}: {other:?}"),
        }
        assert_eq!(h.app.session.visibility.shown_component_origins, shown, "{item}: the folder stays off");
        assert!(crate::viewport::construction_quads(&h.app).iter().all(|(n, _, _)| !n.contains("/origin/")), "{item}: not pickable");
    }
    // The pointer off the Browser: nothing is drawn for the part's Origin.
    h.call("ui.move", json!({"x": 900.0, "y": 400.0}));
    assert_eq!(crate::viewport::hovered_hidden_origin(&h.app), None);
    // Preference off: an axis row under the pointer sets no hover, as before.
    h.app.preferences.browser_hover_shows_origin = false;
    let key = solidcraft_engine::origins::key(&[occurrence], "X");
    let row = crate::scenario::handle_at(&format!("row:{key}")).expect("the X row");
    h.call("ui.move", json!({"x": row.x, "y": row.y}));
    assert_eq!(h.app.viewport.hover_origin, None);
    assert_eq!(h.app.viewport.hover_plane, None, "an axis row lights no plane");
}

/// A sketch started on a shown component origin plane follows the component: after an
/// occurrence.move the sketch's plane sits where the placement moved, with the axes it was
/// drawn with (#7313).
#[test]
fn component_origin_plane_can_start_a_sketch_after_the_component_moves() {
    use cad_values::Vec3;
    use solidcraft_engine::geom::prelude::*;
    let mut h = Harness::new();
    let created = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[20,30,40],"axis":[1,0,0],"angle":"90 deg"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("fold:occurrence:{occurrence}")}})).unwrap();
    h.step(&json!({"click":{"handle":format!("fold:o:{occurrence}/origin")}})).unwrap();
    h.step(&json!({"click":{"handle":format!("eye:o:{occurrence}/origin")}})).unwrap();
    assert!(h.app.origin_shown(), "the component eye must not toggle the design origin");
    assert_eq!(crate::viewport::construction_points(&h.app).len(), 1);
    assert_eq!(crate::viewport::construction_axis_segments(&h.app).len(), 3);
    assert_eq!(crate::viewport::construction_quads(&h.app).len(), 3);
    h.app.start("sketch.create");
    h.frames(2);
    h.step(&json!({"click":{"handle":format!("row:o:{occurrence}/origin/XY")}})).unwrap();
    let sketch = h.app.session.active_sketch.expect("the component plane starts the sketch");
    let state = h.app.session.world_state().unwrap();
    let plane = state.sketch(sketch).unwrap().plane;
    assert!(plane.origin.dist(Vec3::new(20., 30., 40.)) < 1e-8);
    assert!(plane.normal().dot(Vec3::Y).abs() > 1. - 1e-8);
}

/// Opening a sketch must not bring a disabled component's origin back: the pick lists follow the
/// browser's eyes (the design Origin's #2581 pick-time reveal never extends to component
/// origins), and the sketch-plane preview refuses a disabled folder's plane while taking a
/// shown one's. Starting the sketch on the hidden plane leaves the folder's eye alone.
#[test]
fn opening_a_sketch_keeps_a_disabled_component_origin_hidden() {
    let mut h = Harness::new();
    let first = h.app.run("component.create", json!({"name":"Leaf A","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    // Two sibling leaves: `component.create` places under the active component and activates
    // what it made, so back to the root first. A Leaf B inside Leaf A would make its origin key
    // name a placement no root-first walk finds (`Document::placement_frame`).
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let second = h.app.run("component.create", json!({"name":"Leaf B","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":second,"translate":[40,0,0]})).unwrap();
    h.frames(2);
    let shown_plane = solidcraft_engine::origins::key(&[first], "XY");
    let hidden_plane = solidcraft_engine::origins::key(&[second], "XY");
    // Leaf A's origin folder shown, Leaf B's left disabled.
    h.app.run("browser.visibility", json!({"tree_folders":[solidcraft_engine::origins::folder(&[first])],"visible":true})).unwrap();
    let shown_prefix = format!("o:{first}/origin/");
    let datum_quads = |app: &crate::SolveApp| -> Vec<String> {
        crate::viewport::construction_quads(app).into_iter().map(|(n, _, _)| n).filter(|n| n.contains("/origin/")).collect()
    };
    let quads = datum_quads(&h.app);
    assert_eq!(quads.len(), 3, "{quads:?}");
    assert!(quads.iter().all(|n| n.starts_with(&shown_prefix)), "{quads:?}");
    // Create Sketch open: the disabled folder's datums stay out of the pick lists.
    h.app.start("sketch.create");
    h.frames(1);
    let quads = datum_quads(&h.app);
    assert_eq!(quads.len(), 3, "{quads:?}");
    assert!(quads.iter().all(|n| n.starts_with(&shown_prefix)), "{quads:?}");
    let hidden_prefix = format!("o:{second}/origin/");
    assert!(
        !crate::viewport::construction_axis_segments(&h.app).iter().any(|(n, _, _)| n.starts_with(&hidden_prefix)),
        "the disabled folder's axes stay out"
    );
    assert!(!crate::viewport::construction_points(&h.app).iter().any(|(n, _)| n.starts_with(&hidden_prefix)));
    // The preview lights the shown plane, and refuses the disabled one (selected, or hovered as
    // its browser row).
    h.app.session.selection = vec![Sel::Plane { name: hidden_plane.clone(), feature: None }];
    assert!(crate::viewport::previewed_sketch_plane(&h.app).is_none(), "a disabled origin plane does not preview");
    h.app.session.selection = vec![Sel::Plane { name: shown_plane.clone(), feature: None }];
    assert!(crate::viewport::previewed_sketch_plane(&h.app).is_some(), "the shown origin plane previews");
    h.app.session.selection.clear();
    // Starting the sketch on the hidden plane (its browser row stays a way in) does not turn the
    // folder on: visibility is design state, and the sketch flow does not write it.
    let before = h.app.session.visibility.shown_component_origins.clone();
    h.app.run("sketch.create", json!({"plane": hidden_plane})).unwrap();
    assert_eq!(h.app.session.visibility.shown_component_origins, before, "the sketch flow leaves the folder's eye alone");
}

/// A component's origin datums read like the design Origin's, not like construction geometry:
/// its planes are quarter squares that start at the placement's origin and span one origin size
/// along its own axes, its axes are one origin-axis arm long from the placement's origin, and
/// its point stays pickable while the scene draws it as the design's dot.
#[test]
fn component_origin_datums_are_drawn_like_the_design_origin() {
    use cad_values::Vec3;
    use solidcraft_engine::geom::prelude::*;
    let mut h = Harness::new();
    let created = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[20,30,40],"axis":[1,0,0],"angle":"90 deg"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("fold:occurrence:{occurrence}")}})).unwrap();
    h.step(&json!({"click":{"handle":format!("fold:o:{occurrence}/origin")}})).unwrap();
    h.step(&json!({"click":{"handle":format!("eye:o:{occurrence}/origin")}})).unwrap();
    let at = Vec3::new(20., 30., 40.);
    let size = crate::viewport::origin_axis_size_at(&h.app, at);
    for (name, _, q) in crate::viewport::construction_quads(&h.app) {
        assert!(q[0].dist(at) < 1e-8, "{name} starts at the placement's origin, not a square around it");
        assert!((q[1].dist(at) - size).abs() < 1e-8, "{name} spans one origin size along its own axis");
    }
    for (name, a, b) in crate::viewport::construction_axis_segments(&h.app) {
        assert!(a.dist(at) < 1e-8, "{name} starts at the placement's origin");
        assert!((b.dist(a) - size * crate::viewport::AXIS_LEN).abs() < 1e-8, "{name} is one origin-axis arm long");
    }
    assert_eq!(crate::viewport::construction_points(&h.app).len(), 1, "the origin point stays pickable");
}

/// A pick's chip names the placement it came from ("<placement> · <item>"), in the interface's
/// language, while the design's own origin keeps its bare name; a name that is not a datum key
/// labels itself, as before.
#[test]
fn component_origin_picks_label_the_placement() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name":"Bracket","grounded":false})).unwrap();
    let names = h.app.preferences.origin_plane_names;
    let (occurrence, placement) = {
        let o = h.app.session.doc.occurrences.iter().find(|o| o.component != 0).expect("the placed component");
        (o.id, o.name.clone())
    };
    let label = |name: &str| crate::dialogs::component_origin_label(&h.app.session, names, name);
    assert_eq!(label(&solidcraft_engine::origins::key(&[occurrence], "XY")).unwrap(), format!("{placement} · {}", names.label("XY")));
    assert_eq!(label(&solidcraft_engine::origins::key(&[occurrence], "O")).unwrap(), format!("{placement} · O"));
    // The design's own origin items are not datums: they keep their own labels.
    assert_eq!(label("XY"), None);
    assert_eq!(label("X"), None);
    // Anything else labels itself (`select_other::label` falls back to the name).
    assert_eq!(label("no/such/key"), None);
    assert_eq!(
        crate::select_other::label(&h.app, &Sel::Axis { name: solidcraft_engine::origins::key(&[occurrence], "Y"), feature: None }),
        format!("{placement} · {}", names.label("Y"))
    );
}

/// A shown placement's XZ square spans the placement's own +Z, the way the design Origin's XZ
/// square does at the design origin: the sketch plane `XZ` spans -Z (normal +Y), and the draw
/// kept that side, so the plane read flipped next to the design's (#7313).
#[test]
fn component_origin_xz_square_spans_the_placements_own_z() {
    use cad_values::Vec3;
    use solidcraft_engine::geom::Vec3Geom;
    let mut h = Harness::new();
    let occurrence = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("browser.visibility", json!({"tree_folders": [solidcraft_engine::origins::folder(&[occurrence])], "visible": true})).unwrap();
    h.frames(2);
    let key = solidcraft_engine::origins::key(&[occurrence], "XZ");
    let (_, n, q) = crate::viewport::construction_quads(&h.app).into_iter().find(|(name, _, _)| *name == key).expect("the shown XZ plane draws");
    // The placement sits at the world origin unrotated, so its own +Z is the world's.
    assert!(q.iter().all(|c| c.z > -1e-9), "the square must span +Z like the design's, got {q:?}");
    assert!(q.iter().any(|c| c.z > 1e-6), "the square must reach +Z, got {q:?}");
    assert!(n.dist(Vec3::new(0.0, -1.0, 0.0)) < 1e-9, "the normal reads the design's, got {n:?}");
}

/// A body a feature makes carries its evaluated owner's name in the Browser rows and the
/// component actions: the rename and the move-sketches targets name the component the
/// body belongs to now, not the one the feature was authored in (#7313).
#[test]
fn replaced_body_name_uses_evaluated_owner_in_browser_and_component_actions() {
    let mut h = Harness::new();
    // These rows are read with every placement open, as placements started before #9274.
    h.app.preferences.browser_components_open = true;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
    let transferred = h.app.run("component.from_bodies", json!({"bodies":["Block"]})).unwrap();
    let owner = transferred["components"][0]["component"].as_u64().unwrap();
    assert_eq!(context_menu::component_bodies(&h.app, owner), ["Block"]);
    h.app.run("solid.remove", json!({"bodies":["Block"]})).unwrap();
    h.app.run("solid.box", json!({"corner":[30,0,0],"length":5,"width":5,"height":5,"body_name":"Block"})).unwrap();
    h.frames(2);
    let state = h.app.session.model.state();
    let body = state.body("Block").unwrap();
    assert_eq!(h.app.session.doc.model_body_component(body), 0);
    assert_eq!(context_menu::component_bodies(&h.app, 0), ["Block"]);
    assert!(context_menu::component_bodies(&h.app, owner).is_empty());
    let cache = h.app.tree.cache.as_ref().unwrap();
    assert_eq!(cache.root.folders[0].as_ref().unwrap().entries().map(|entry| entry.key.as_str()).collect::<Vec<_>>(), ["Block"]);
    let occurrence = h.app.session.doc.occurrence_of(owner).unwrap().id;
    assert!(cache.occurrences.get([occurrence].as_slice()).unwrap().folders[0].as_ref().unwrap().entries().next().is_none());
    let bounds = h.app.session.world_state().unwrap().body("Block").unwrap().mesh().bounds();
    assert!((bounds.min.x - 30.0).abs() < 1e-9);
    assert!((bounds.max.x - 35.0).abs() < 1e-9);
}

fn fixture() -> (Harness, u64, u64, u64) {
    let (mut h, component, first) = crate::test_support::component_box();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[50,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    // These rows are read with every placement open, as placements started before #9274.
    h.app.preferences.browser_components_open = true;
    h.frames(3);
    (h, component, first, second)
}

#[test]
fn viewport_restores_isolated_occurrences_and_undo_restores_isolation() {
    for label in ["Show All", "Exit Isolation"] {
        let (mut h, _, first, second) = fixture();
        h.app.session.selection.clear();
        let menu_item =
            |h: &Harness, label: &str| context_menu::items(&h.app, &Target::Viewport).into_iter().find(|item| item.label == label).unwrap();
        assert!(!menu_item(&h, label).enabled, "nothing is hidden yet");
        let isolate =
            context_menu::items(&h.app, &Target::Occurrence { path: vec![first] }).into_iter().find(|item| item.label == "Isolate").unwrap();
        context_menu::run_item(&mut h.app, &isolate, egui::Pos2::ZERO);
        assert!(h.app.session.visibility.hidden_bodies.is_empty());
        assert_eq!(h.app.session.visibility.hidden_occurrences, vec![vec![second]]);
        let other_body = h.app.session.occurrence_bodies(&[second], false).unwrap()[0].clone();
        assert!(!h.app.session.body_visible(&other_body));

        let restore = menu_item(&h, label);
        assert!(restore.enabled, "{label} must restore a hidden component instance");
        let undo = h.app.session.undo.len();
        context_menu::run_item(&mut h.app, &restore, egui::Pos2::ZERO);
        assert!(h.app.session.visibility.hidden_occurrences.is_empty());
        assert!(h.app.session.body_visible(&other_body));
        assert_eq!(h.app.session.undo.len(), undo + 1, "restoring visibility is one undo step");
        assert!(!menu_item(&h, label).enabled, "all component instances are visible again");

        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.visibility.hidden_occurrences, vec![vec![second]]);
        assert!(!h.app.session.body_visible(&other_body));
        assert!(menu_item(&h, label).enabled);
    }
}

#[test]
fn folder_visibility_shortcut_targets_only_the_clicked_placement() {
    let (mut h, component, first, second) = fixture();
    let group = h.app.run("browser.group", json!({"component":component,"folder":"bodies","items":["Body1"],"name":"Group"})).unwrap()["group"]
        .as_u64()
        .unwrap();
    h.app.preferences.browser_bodies_folders = crate::prefs::BodiesFolders::Always;
    h.app.tree.collapsed.insert(super::occurrence_key(&[first]));
    h.settle();
    let first_body = h.app.session.occurrence_bodies(&[first], false).unwrap()[0].clone();
    let second_body = h.app.session.occurrence_bodies(&[second], false).unwrap()[0].clone();
    for (label, key) in [("Bodies", format!("o:{second}/bodies")), ("Group", format!("o:{second}/g{group}"))] {
        h.step(&json!({"click":{"handle":format!("row:{label}")}})).unwrap();
        h.step(&json!({"key":"V"})).unwrap();
        assert_eq!(h.app.session.visibility.hidden_folders, vec![key]);
        assert!(h.app.session.body_visible(&first_body));
        assert!(!h.app.session.body_visible(&second_body));
        h.step(&json!({"key":"V"})).unwrap();
        assert!(h.app.session.body_visible(&second_body));
        h.step(&json!({"click":{"handle":format!("row:{label}")}})).unwrap();
    }
}

#[test]
fn browser_reuses_unchanged_rows_and_refreshes_live_state_and_replaced_documents() {
    let (mut h, _, first, second) = fixture();
    let second_body = h.app.session.occurrence_bodies(&[second], false).unwrap().pop().unwrap();
    let first_body = h.app.session.occurrence_bodies(&[first], false).unwrap().pop().unwrap();
    let row = |h: &Harness| {
        let cache = h.app.tree.cache.as_ref().unwrap();
        let entry = cache.occurrences.get([second].as_slice()).unwrap().folders[0].as_ref().unwrap().entries().next().unwrap();
        (entry.row_key.as_ptr(), entry.row_key.len())
    };
    let before = row(&h);
    assert_ne!(first_body, second_body);
    h.frames(3);
    assert_eq!(row(&h), before, "unchanged frames replaced cached row storage");
    h.app.run("select.set", json!({"items":[Sel::Body { name: second_body.clone() }]})).unwrap();
    h.app.session.visibility.hidden_bodies.push(second_body.clone());
    h.frames(2);
    let entry =
        h.app.tree.cache.as_ref().unwrap().occurrences.get([second].as_slice()).unwrap().folders[0].as_ref().unwrap().entries().next().unwrap();
    assert_eq!(entry.row_key.strip_prefix("b:"), Some(second_body.as_str()));
    assert!(entry.is_selected(&h.app));
    assert!(!entry.is_visible(&h.app, Some(&[second])));
    assert!(h.app.session.body_visible(&first_body));
    assert_eq!(row(&h), before, "selection or visibility rebuilt stable row data");

    let revision = h.app.session.revision;
    h.app.session = solidcraft_engine::Session::new(solidcraft_engine::doc::Document::new("Replacement"));
    h.app.session.revision = revision;
    h.frames(2);
    assert!(super::drawn_rows().iter().any(|row| row.0 == "Replacement"));
    assert!(super::drawn_occurrences().is_empty());
}

fn click(h: &mut Harness, path: &[u64], control: &str) {
    let point = h.call("ui.at", json!({"occurrence":path,"control":control}));
    assert_eq!(point["ok"], true, "{point}");
    let p = &point["result"];
    let result = h.call("ui.click", json!({"x":p[0],"y":p[1]}));
    assert_eq!(result["ok"], true);
}

#[test]
fn save_mesh_browser_pick_uses_the_body_of_the_clicked_placement() {
    let (mut h, _, first, second) = fixture();
    h.app.tree.collapsed.insert(super::occurrence_key(&[first]));
    let expected = h.app.session.occurrence_bodies(&[second], true).unwrap();
    h.app.start("file.save_mesh");
    h.settle();
    h.step(&json!({"click":{"handle":"row:Body1"}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let crate::dialogs::Kind::SaveMesh(k) = &d.kind else { panic!("Save as Mesh is open") };
    let commands = crate::dialogs_save_mesh::commands(k, &d.inputs).unwrap();
    assert_eq!(commands[0].1["bodies"], json!(expected));
    assert_ne!(expected, h.app.session.occurrence_bodies(&[first], true).unwrap());
}

/// #8120: Isolate on an occurrence menu becomes Unisolate and restores sibling placements.
#[test]
fn occurrence_isolate_offers_unisolate_beside_it() {
    let (mut h, _, first, second) = fixture();
    let first_body = h.app.session.occurrence_bodies(&[first], true).unwrap()[0].clone();
    let second_body = h.app.session.occurrence_bodies(&[second], true).unwrap()[0].clone();
    let target = Target::Occurrence { path: vec![second] };
    let isolate = context_menu::items(&h.app, &target).into_iter().find(|i| i.label == "Isolate").expect("Isolate");
    context_menu::run_item(&mut h.app, &isolate, egui::Pos2::ZERO);
    assert!(!h.app.session.body_visible(&first_body));
    assert!(h.app.session.body_visible(&second_body));

    // The isolated placement: Isolate would change nothing, so Exit Isolation alone, with its key.
    let own = context_menu::items(&h.app, &target);
    assert!(!own.iter().any(|i| i.id == "ui.isolateOccurrence"), "no Isolate that changes nothing");
    assert!(own.iter().any(|i| i.id == "ui.unisolate" && i.shortcut == crate::ui_kit::chord_label("Ctrl+Shift+I")));
    // The hidden placement keeps its own Isolate, then Exit Isolation.
    let items = context_menu::items(&h.app, &Target::Occurrence { path: vec![first] });
    let at = items.iter().position(|i| i.id == "ui.isolateOccurrence").expect("Isolate on the hidden placement");
    assert_eq!(items[at].params.as_ref().unwrap()["path"], json!([first]), "this placement's own Isolate");
    assert_eq!(
        (items[at].shortcut.as_str(), items[at + 1].id.as_str(), items[at + 1].shortcut.as_str()),
        (crate::ui_kit::chord_label("Ctrl+I").as_str(), "ui.unisolate", crate::ui_kit::chord_label("Ctrl+Shift+I").as_str())
    );
    let unisolate = context_menu::items(&h.app, &target).into_iter().find(|i| i.label == "Exit Isolation").expect("Exit Isolation");
    context_menu::run_item(&mut h.app, &unisolate, egui::Pos2::ZERO);
    assert!(!context_menu::items(&h.app, &target).iter().any(|i| i.label == "Exit Isolation"), "gone once everything is back");
    assert!(h.app.session.body_visible(&first_body) && h.app.session.body_visible(&second_body));
    assert!(h.app.session.visibility.hidden_occurrences.is_empty());
}

#[test]
fn occurrence_second_row_selects_exact_path_and_menu_actions() {
    let (mut h, component, first, second) = fixture();
    click(&mut h, &[second], "row");
    assert_eq!(h.app.session.selection, vec![Sel::Occurrence { path: vec![second] }]);
    let bounds = crate::viewport::selection_bounds(&h.app).unwrap();
    assert!((bounds.center().x - 55.0).abs() < 1e-8);
    let target = Target::Occurrence { path: vec![second] };
    let items = context_menu::entries(&h.app, &target);
    // Copy takes this placement (the row right-clicked). Paste New pastes an independent copy of
    // it into the design, never into itself: off on its own row, on on the design's.
    let copy = items.iter().find(|i| i.id == "ui.copy").unwrap();
    assert!(copy.enabled);
    context_menu::run_item(&mut h.app, copy, egui::Pos2::ZERO);
    assert_eq!(h.app.copied_placements, vec![vec![second]]);
    let own = context_menu::entries(&h.app, &target);
    assert!(!own.iter().find(|i| i.id == "ui.pasteNew").unwrap().enabled, "not into itself");
    let design = context_menu::entries(&h.app, &Target::Component { id: 0 });
    let independent = design.iter().find(|i| i.id == "ui.pasteNew").unwrap();
    assert!(independent.enabled);
    assert_eq!(independent.params.as_ref().unwrap()["component"], 0);
    let properties = items.iter().find(|i| i.id == "ui.properties").unwrap();
    assert_eq!(properties.params.as_ref().unwrap()["occurrence"], second);
    context_menu::run_item(&mut h.app, properties, egui::Pos2::ZERO);
    assert!((h.app.menu.props.as_ref().unwrap().1["total"]["center_of_mass"][0].as_f64().unwrap() - 55.0).abs() < 1e-8);
    let movement = items.iter().find(|i| i.id == "ui.moveOccurrence").unwrap();
    context_menu::run_item(&mut h.app, movement, egui::Pos2::ZERO);
    assert_eq!(crate::dialogs_move::moving(&h.app), Some(vec![second]), "Move/Copy opens on this placement");
    let ground = items.iter().find(|i| i.id == "occurrence.ground").unwrap();
    context_menu::run_item(&mut h.app, ground, egui::Pos2::ZERO);
    assert!(h.app.session.doc.occurrences.iter().find(|o| o.id == second).unwrap().grounded);
    assert!(!h.app.session.doc.occurrences.iter().find(|o| o.id == first).unwrap().grounded);
    crate::dialogs::cancel(&mut h.app);
    click(&mut h, &[second], "activate");
    assert_eq!(h.app.session.active_component, component);
    assert_eq!(h.app.session.active_occurrence_path, Some(vec![second]));
}

#[test]
fn turn_up_axis_follows_the_placement_right_clicked() {
    // Whichever placement comes first, a grounded one can't turn and a free one can.
    let (mut h, _, first, second) = fixture();
    let turns = |h: &Harness, occurrence: u64| {
        let items = context_menu::entries(&h.app, &Target::Occurrence { path: vec![occurrence] });
        let turn = items.into_iter().find(|i| i.id == "ui.turnUpAxis").unwrap();
        let children: Vec<_> = turn.children.iter().map(|c| (c.enabled, c.params.as_ref().unwrap()["occurrence"].as_u64())).collect();
        (turn.enabled, children)
    };
    for (grounded, free) in [(first, second), (second, first)] {
        h.app.run("occurrence.ground", json!({"occurrence": grounded, "grounded": true})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": free, "grounded": false})).unwrap();
        assert_eq!(turns(&h, free), (true, vec![(true, Some(free)); 2]), "free placement {free}");
        assert_eq!(turns(&h, grounded), (false, vec![(false, Some(grounded)); 2]), "grounded placement {grounded}");
    }
}

#[test]
fn occurrence_eye_and_fold_are_independent_and_survive_rename() {
    let (mut h, component, first, second) = fixture();
    click(&mut h, &[second], "eye");
    assert!(h.app.session.occurrence_hidden(&[second]));
    assert!(h.app.session.occurrence_visible(&[first]));
    let second_body = h.app.session.occurrence_bodies(&[second], true).unwrap()[0].clone();
    assert!(!h.app.session.body_visible(&second_body));
    click(&mut h, &[second], "fold");
    assert!(h.app.tree.collapsed.contains(&format!("o:{second}")));
    assert!(!h.app.tree.collapsed.contains(&format!("o:{first}")));
    h.app.run("component.rename", json!({"component":component,"name":"Renamed Block"})).unwrap();
    h.frames(3);
    assert!(h.app.session.occurrence_hidden(&[second]));
    click(&mut h, &[second], "eye");
    assert!(h.app.session.occurrence_visible(&[second]));
}

/// Sets the open Move/Copy dialog's X distance as typed, and whether OK captures.
fn set_move(h: &mut Harness, x: &str, capture: bool) {
    let d = h.app.dialog.as_mut().unwrap();
    if let crate::dialogs::Kind::Move { x: value, .. } = &mut d.kind {
        *value = x.into();
    }
    d.extra.insert("capture".into(), json!(capture));
    h.frames(2);
}

fn press_ok(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
}

#[test]
fn move_copy_on_a_component_moves_on_from_its_pending_move_and_keeps_the_others() {
    let (mut h, _, first, second) = fixture();
    h.app.run("occurrence.move", json!({"occurrence":first,"translate":[0,10,0],"capture":false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":second,"translate":[5,0,0],"capture":false})).unwrap();
    let first_pending = h.app.session.pending_moves[&first];
    let x =
        |h: &Harness| solidcraft_engine::doc::apply_point(&h.app.session.occurrence_placement(&[second]).unwrap().world, cad_values::Vec3::ZERO).x;
    let items = context_menu::items(&h.app, &Target::Occurrence { path: vec![second] });
    let movement = items.iter().find(|i| i.id == "ui.moveOccurrence").unwrap();
    context_menu::run_item(&mut h.app, movement, egui::Pos2::ZERO);
    assert!(h.app.tree.capture_prompt.is_none(), "moving a component on asks nothing first");
    set_move(&mut h, "10 mm", false);
    press_ok(&mut h);
    assert!((x(&h) - 65.0).abs() < 1e-8, "on from its pending move: {}", x(&h));
    assert_eq!(h.app.session.pending_moves[&first], first_pending);

    context_menu::run_item(&mut h.app, movement, egui::Pos2::ZERO);
    set_move(&mut h, "3 mm", false);
    crate::dialogs::cancel(&mut h.app);
    assert!((x(&h) - 65.0).abs() < 1e-8, "Cancel leaves it where it was: {}", x(&h));
    assert_eq!(h.app.session.pending_moves[&first], first_pending);

    context_menu::run_item(&mut h.app, movement, egui::Pos2::ZERO);
    set_move(&mut h, "0 mm", true);
    press_ok(&mut h);
    assert!(h.app.session.pending_moves.is_empty(), "Capture All Positions captures the other component's move too");
    assert!((x(&h) - 65.0).abs() < 1e-8);
}

#[test]
fn occurrence_delete_targets_second_copy_even_if_first_was_selected() {
    let (mut h, _, first, second) = fixture();
    click(&mut h, &[first], "row");
    let items = context_menu::items(&h.app, &Target::Occurrence { path: vec![second] });
    let delete = items.iter().find(|i| i.id == "ui.delete").unwrap();
    context_menu::run_item(&mut h.app, delete, egui::Pos2::ZERO);
    crate::delete::confirm(&mut h.app, true);
    assert!(h.app.session.doc.occurrences.iter().any(|o| o.id == first));
    assert!(!h.app.session.doc.occurrences.iter().any(|o| o.id == second));
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
}

#[test]
fn occurrence_new_component_keeps_inactive_second_parent_authoring_context() {
    let (mut h, _, first, second) = fixture();
    assert_eq!(h.app.session.active_component, 0);
    let items = context_menu::entries(&h.app, &Target::Occurrence { path: vec![second] });
    let create = items.iter().find(|i| i.id == "component.create").unwrap();
    assert_eq!(create.params.as_ref().unwrap()["parent_path"], json!([second]));
    context_menu::run_item(&mut h.app, create, egui::Pos2::ZERO);
    let active = h.app.session.active_occurrence_path.as_ref().unwrap();
    assert_eq!(active.len(), 2);
    assert_eq!(active[0], second);
    assert_ne!(active[0], first);
    h.app.run("solid.box", json!({"corner":[51,1,1],"length":2,"width":2,"height":2})).unwrap();
    let feature = h.app.session.model.state().bodies.last().unwrap().feature;
    let mut centers: Vec<f64> =
        h.app.session.world_state().unwrap().bodies.iter().filter(|b| b.feature == feature).map(|b| b.mesh().bounds().center().x).collect();
    centers.sort_by(f64::total_cmp);
    assert_eq!(centers.len(), 2);
    assert!((centers[0] - 2.0).abs() < 1e-8 && (centers[1] - 52.0).abs() < 1e-8, "{centers:?}");
}

#[test]
fn occurrence_body_appearance_editor_inherits_definition_precision() {
    let (mut h, _, _, second) = fixture();
    h.app.run("appearance.assign", json!({"bodies":["Body1"],"color":"#123456","appearance":"Tinted source","opacity":0.123456})).unwrap();
    let name = h.app.session.occurrence_bodies(&[second], false).unwrap()[0].clone();
    h.app.session.selection = vec![Sel::Body { name }];
    let (kind, _) = crate::dialogs_appearance::start(&h.app, "appearance.assign").unwrap();
    let crate::dialogs::Kind::Appearance(look) = kind else { panic!("appearance editor") };
    assert_eq!(look.color, [0x12, 0x34, 0x56]);
    assert_eq!(look.opacity, 0.123456);
    assert_eq!(look.look.as_deref(), Some("Tinted source"));
}

#[test]
fn placement_name_order_keeps_groups_and_equal_names_in_place_without_resorting() {
    use super::cache::{ComponentGroup, ComponentRow};
    use super::placement_order::View;
    use solidcraft_engine::doc::ids::ObjectId;
    use solidcraft_engine::doc::placement_order::Order;
    let place = |id| ComponentRow::Placement(vec![1, id]);
    let rows = [
        place(1),
        ComponentRow::Group(ComponentGroup {
            id: ObjectId::numbered(7),
            key: "g7".to_owned(),
            label: "Fasteners".to_owned(),
            count: 1,
            rows: vec![place(4)],
        }),
        place(3),
        place(2),
    ];
    let ids = |view: &View| {
        view.rows(&rows, None)
            .map(|row| match row {
                ComponentRow::Group(group) => {
                    assert_eq!(group.rows.len(), 1);
                    0
                }
                ComponentRow::Placement(path) => path[1],
            })
            .collect::<Vec<_>>()
    };
    let mut view = View::default();
    let mut calls = 0;
    view.prepare(&rows, Order::Ascending, |id| {
        calls += 1;
        Some(
            match id {
                1 => "bolt",
                2 => "Bolt",
                3 => "Washer",
                _ => panic!("sorted a grouped item"),
            }
            .to_owned(),
        )
    });
    assert_eq!(calls, 3);
    assert_eq!(ids(&view), [1, 0, 2, 3]);
    view.prepare(&rows, Order::Descending, |_| panic!("resolved labels twice"));
    assert_eq!(ids(&view), [3, 0, 1, 2]);
    view.prepare(&rows, Order::Manual, |_| panic!("sorting in manual order"));
    assert_eq!(ids(&view), [1, 0, 3, 2]);
}

#[test]
fn placement_name_order_compares_unicode_and_numbers_without_breaking_ties() {
    use super::cache::ComponentRow;
    use super::placement_order::View;
    use solidcraft_engine::doc::placement_order::Order;

    let names = ["ägare", "Bolt:10", "Bolt:2", "Ägare", "bolt:002", "Bolt:1", "Bolt:99999999999999999999", "Bolt:100000000000000000000"];
    let rows: Vec<_> = (0..names.len()).map(|i| ComponentRow::Placement(vec![i as u64])).collect();
    let mut view = View::default();
    for (order, expected) in [(Order::Ascending, [5, 2, 4, 1, 6, 7, 0, 3]), (Order::Descending, [0, 3, 7, 6, 1, 2, 4, 5])] {
        view.prepare(&rows, order, |id| Some(names[id as usize].to_owned()));
        let ids: Vec<_> = view
            .rows(&rows, None)
            .map(|row| match row {
                ComponentRow::Placement(path) => path[0],
                ComponentRow::Group(_) => panic!("a group row"),
            })
            .collect();
        assert_eq!(ids, expected);
    }
}

#[test]
fn placement_name_order_blocks_reordering_but_allows_moving_to_a_folder() {
    use crate::scenario::handle_at;
    use solidcraft_engine::doc::BrowserEntry;

    let mut h = Harness::new();
    let mut place = |name: &str| {
        let id = h.app.run("component.create", json!({"name":name})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        id
    };
    let [bolt, washer, nut, pin] = ["Bolt", "Washer", "Nut", "Pin"].map(&mut place);
    h.app.run("browser.group", json!({"folder":"components","name":"Hardware","items":[pin.to_string(),nut.to_string()]})).unwrap();
    let group = h.app.session.doc.browser_groups[0].id;
    h.app.run("browser.name_order", json!({"path":[],"direction":"ascending"})).unwrap();
    h.frames(3);
    let drag = |h: &mut Harness, from: u64, to: u64| {
        let row = |id| handle_at(&format!("row:occurrence:{id}")).unwrap();
        let (from, to) = (row(from), row(to));
        assert_eq!(h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":to.x,"y1":to.y - 10.0,"steps":12}))["ok"], true);
        h.frames(3);
    };
    let doc = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    drag(&mut h, washer, bolt);
    assert_eq!(h.app.session.doc.browser_order, doc.browser_order);
    assert_eq!(h.app.session.doc.browser_groups, doc.browser_groups);
    assert_eq!(h.app.session.doc.occurrences, doc.occurrences);
    assert_eq!(h.app.session.undo.len(), undo);

    // The pointer is over Nut, but a move into its sorted folder appends in manual order.
    drag(&mut h, washer, nut);
    let expected = [pin, nut, washer].map(|id| BrowserEntry::item(&id.to_string()));
    assert_eq!(h.app.session.doc.ordered_entries(0, "components", Some(group)), expected);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    drag(&mut h, washer, pin);
    assert_eq!(h.app.session.doc.ordered_entries(0, "components", Some(group)), expected);
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

#[test]
fn placement_name_order_folder_drops_use_the_visible_slot() {
    use super::cache::ComponentRow;
    use super::placement_order::{View, drop_target};
    use solidcraft_engine::doc::BrowserEntry;
    use solidcraft_engine::doc::ids::ObjectId;
    use solidcraft_engine::doc::placement_order::Order;
    let rows = [ComponentRow::Placement(vec![1, 11]), ComponentRow::Placement(vec![1, 12])];
    let item = |id: u64| BrowserEntry::item(&id.to_string());
    let group = BrowserEntry::Group(ObjectId::numbered(8));
    let mut view = View::default();
    view.prepare(&rows, Order::Ascending, |id| Some(if id == 11 { "Washer" } else { "Bolt" }.to_owned()));
    let (ComponentRow::Placement(visible), slot) = view.rows(&rows, None).zip(&rows).next().unwrap() else { panic!("the first row is a group") };
    assert_eq!(visible, &[1, 12]);
    let anchor = item(drop_target(slot, visible[1]));
    let manual = [item(11), item(12), group.clone()];
    let moved = super::order_before(&manual, std::slice::from_ref(&group), Some(&anchor));
    assert_eq!(moved, [group, item(11), item(12)]);
}

#[test]
fn placement_name_order_sorts_each_folder_without_moving_parts_between_folders() {
    use super::cache::{ComponentGroup, ComponentRow, Node};

    fn level(node: &Node, folder: Option<&ComponentGroup>) -> Vec<u64> {
        node.display_rows(folder)
            .filter_map(|row| match row {
                ComponentRow::Placement(path) => path.last().copied(),
                ComponentRow::Group(_) => None,
            })
            .collect()
    }

    let mut h = Harness::new();
    h.app.preferences.browser_components_open = true;
    let parent = h.app.run("component.create", json!({"name":"Drive"})).unwrap();
    let first = parent["occurrence"].as_u64().unwrap();
    let mut ids = Vec::new();
    for name in ["Washer", "Bolt", "Spacer", "Nut"] {
        let child = h.app.run("component.create", json!({"name":name,"parent":parent["component"]})).unwrap();
        ids.push(child["occurrence"].as_u64().unwrap());
    }
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[80,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let keys: Vec<_> = ids.iter().map(u64::to_string).collect();
    let outer =
        h.app.run("browser.group", json!({"component":parent["component"],"folder":"components","name":"Hardware","items":&keys[..2]})).unwrap();
    h.app.run("browser.group", json!({"parent":outer["group"],"name":"Fasteners","items":&keys[2..]})).unwrap();
    let original = h.app.session.doc.browser_groups.clone();
    h.frames(3);
    let target = Target::Occurrence { path: vec![first] };
    for direction in ["ascending", "descending", "manual"] {
        let item = context_menu::entries(&h.app, &target)
            .into_iter()
            .find(|i| i.id == "browser.name_order" && i.params.as_ref().is_some_and(|p| p["direction"] == direction))
            .expect("the only top-level row is a folder");
        context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        h.frames(2);
        for copy in [first, second] {
            let node = &h.app.tree.cache.as_ref().unwrap().occurrences[[copy].as_slice()];
            let [ComponentRow::Group(folder)] = node.component_rows.as_slice() else { panic!("a placement escaped its folder") };
            let sub = folder
                .rows
                .iter()
                .find_map(|r| match r {
                    ComponentRow::Group(g) => Some(g),
                    _ => None,
                })
                .unwrap();
            let ascending = copy == first && direction == "ascending";
            assert_eq!(level(node, Some(folder)), if ascending { [ids[1], ids[0]] } else { [ids[0], ids[1]] });
            assert_eq!(level(node, Some(sub)), if ascending { [ids[3], ids[2]] } else { [ids[2], ids[3]] });
        }
        assert_eq!(h.app.session.doc.browser_groups, original);
    }
}

#[test]
fn placement_name_order_changes_only_the_clicked_assembly_copy() {
    let mut h = Harness::new();
    h.app.preferences.browser_components_open = true;
    let parent = h.app.run("component.create", json!({"name":"Assembly"})).unwrap();
    let first = parent["occurrence"].as_u64().unwrap();
    let mut ids = Vec::new();
    for name in ["Washer", "Bolt", "Nut"] {
        let child = h.app.run("component.create", json!({"name":name,"parent":parent["component"]})).unwrap();
        ids.push(child["occurrence"].as_u64().unwrap());
    }
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[80,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.frames(3);
    let shown = |h: &Harness, parent: u64| {
        h.app
            .tree
            .cache
            .as_ref()
            .unwrap()
            .occurrences
            .get([parent].as_slice())
            .unwrap()
            .display_rows(None)
            .filter_map(|row| match row {
                super::cache::ComponentRow::Placement(path) => path.last().copied(),
                super::cache::ComponentRow::Group(_) => None,
            })
            .collect::<Vec<_>>()
    };
    let target = Target::Occurrence { path: vec![second] };
    for (direction, expected) in [("ascending", vec![ids[1], ids[2], ids[0]]), ("descending", vec![ids[0], ids[2], ids[1]]), ("manual", ids.clone())]
    {
        let item = context_menu::entries(&h.app, &target)
            .into_iter()
            .find(|i| i.id == "browser.name_order" && i.params.as_ref().is_some_and(|p| p["direction"] == direction))
            .unwrap();
        context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        h.frames(2);
        assert_eq!(shown(&h, first), ids);
        assert_eq!(shown(&h, second), expected);
    }
}

#[test]
fn occurrence_nested_shared_child_has_distinct_rows_and_scope() {
    let mut h = Harness::new();
    // These rows are read with every placement open, as placements started before #9274.
    h.app.preferences.browser_components_open = true;
    let parent = h.app.run("component.create", json!({"name":"Assembly"})).unwrap();
    let parent_component = parent["component"].as_u64().unwrap();
    let parent_occurrence = parent["occurrence"].as_u64().unwrap();
    let child = h.app.run("component.create", json!({"name":"Child"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let other = h.app.run("occurrence.copy", json!({"component":parent_component,"translate":[80,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.frames(3);
    click(&mut h, &[other, child], "row");
    assert_eq!(h.app.session.selection, vec![Sel::Occurrence { path: vec![other, child] }]);
    assert!((crate::viewport::selection_bounds(&h.app).unwrap().center().x - 85.0).abs() < 1e-8);
    let items = context_menu::items(&h.app, &Target::Occurrence { path: vec![other, child] });
    assert!(items.iter().any(|i| i.label.starts_with("Shared child:")));
    click(&mut h, &[other, child], "fold");
    assert!(h.app.tree.collapsed.contains(&format!("o:{other}/{child}")));
    assert!(!h.app.tree.collapsed.contains(&format!("o:{parent_occurrence}/{child}")));
    click(&mut h, &[other, child], "eye");
    assert!(h.app.session.occurrence_visible(&[parent_occurrence, child]));
    assert!(!h.app.session.occurrence_visible(&[other, child]));
    let delete = items.iter().find(|i| i.id == "ui.delete").unwrap();
    context_menu::run_item(&mut h.app, delete, egui::Pos2::ZERO);
    assert!(h.app.menu.confirm.is_some(), "shared child deletion must communicate scope before removing both renderings");
}

#[test]
fn occurrence_distance_editor_reads_inches_and_keeps_four_digits_in_model_space() {
    let (mut h, _, first, _) = fixture();
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    let target = Target::Occurrence { path: vec![first] };
    let items = context_menu::items(&h.app, &target);
    let movement = items.iter().find(|i| i.id == "ui.moveOccurrence").unwrap();
    context_menu::run_item(&mut h.app, movement, egui::Pos2::ZERO);
    h.settle();
    let original = h.app.session.doc.to_json();
    set_move(&mut h, "1.2345", false);
    press_ok(&mut h);
    let moved = h.app.session.pending_moves[&first];
    assert!((moved[3][0] - 31.3563).abs() < 1e-8, "{moved:?}");
    assert_eq!(h.app.session.doc.to_json(), original, "a pending move does not alter the stored design");
    h.app.session.selection = vec![Sel::Occurrence { path: vec![first] }];
    let bounds = crate::viewport::selection_bounds(&h.app).unwrap();
    assert!((bounds.min.x - 31.3563).abs() < 1e-6);
    h.app.run("component.revert_position", json!({"occurrences":[first]})).unwrap();
    assert!(h.app.session.pending_moves.is_empty());
}

/// #3270: a body dragged from a child component onto the parent's Bodies folder moves back into
/// the parent, as a drop on the parent's own row does.
#[test]
fn a_body_dropped_on_a_bodies_folder_moves_into_that_component() {
    let mut h = Harness::new();
    // These rows are read with every placement open, as placements started before #9274.
    h.app.preferences.browser_components_open = true;
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":5,"width":5,"height":5,"body_name":"Lid"})).unwrap();
    let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"corner":[40,0,0],"length":5,"width":5,"height":5,"body_name":"Pin"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.frames(4);
    let owner = |h: &Harness, name: &str| {
        let state = h.app.session.model.state();
        h.app.session.doc.model_body_component(state.body(name).unwrap())
    };
    assert_eq!(owner(&h, "Pin"), part);
    let at = |h: &mut Harness, handle: &str| h.at(&json!({"handle": handle})).unwrap();
    let (plate, lid, pin) = (at(&mut h, "row:Plate"), at(&mut h, "row:Lid"), at(&mut h, "row:Pin"));
    // The root's Bodies folder row sits one row above its first body.
    let folder = [plate[0], plate[1] - (lid[1] - plate[1])];
    h.step(&json!({"drag": [pin, folder], "steps": 12})).unwrap();
    h.frames(3);
    assert_eq!(owner(&h, "Pin"), 0, "Pin moved back into the root component");
}

/// Paste on a component's row pastes inside it: never a component inside itself, so that Paste
/// is off on its own row, and a copy of it pastes into its parent (here the design) from there.
#[test]
fn a_copied_component_pastes_into_its_parent_not_into_itself() {
    let (mut h, component, _, second) = fixture();
    click(&mut h, &[second], "row");
    let own = Target::Occurrence { path: vec![second] };
    let design = Target::Component { id: 0 };
    let find = |h: &Harness, target: &Target, id: &str| context_menu::entries(&h.app, target).into_iter().find(|i| i.id == id).unwrap();
    assert!(!find(&h, &own, "ui.pasteNew").enabled, "nothing copied yet");
    let copy = find(&h, &own, "ui.copy");
    context_menu::run_item(&mut h.app, &copy, egui::Pos2::ZERO);
    assert!(!find(&h, &own, "ui.paste").enabled, "not inside itself");
    assert!(!find(&h, &own, "ui.pasteNew").enabled);
    let paste = find(&h, &design, "ui.paste");
    assert!(paste.enabled);
    let before = h.app.session.doc.occurrences.len();
    context_menu::run_item(&mut h.app, &paste, egui::Pos2::ZERO);
    assert_eq!(h.app.session.doc.occurrences.len(), before + 1);
    let pasted = h.app.session.doc.occurrences.last().unwrap().clone();
    assert_eq!((pasted.component, pasted.parent), (component, 0), "an instance of Block, in the design");
    assert_eq!(h.app.session.selection, vec![Sel::Occurrence { path: vec![pasted.id] }]);
    assert!((pasted.transform[3][0] - 50.0).abs() < 1e-9, "where the copied instance is");
    assert!(!crate::browser::is_open(&h.app, &format!("o:{}", pasted.id), true), "it arrives folded");
}

/// #4217: whether a component's Bodies folder folds away, under Always, Several bodies only and
/// Never. Several bodies only (the default) folds a lone body with no groups, Never every
/// component's folder, Always none. The design's own folder, an empty one and a hidden one never
/// fold, and hiding is per placement.
#[test]
fn bodies_folders_fold_by_the_preference_but_never_the_designs_or_a_hidden_one() {
    use crate::prefs::BodiesFolders;
    let (mut h, component, first, second) = fixture();
    assert_eq!(h.app.preferences.browser_bodies_folders, BodiesFolders::Several, "the default");
    let modes = |h: &mut Harness, comp: u64, scope: &str| {
        let bodies = super::entries(&h.app, comp, "bodies").len();
        BodiesFolders::ALL.map(|mode| {
            h.app.preferences.browser_bodies_folders = mode;
            super::bodies_folded(&h.app, comp, scope, bodies)
        })
    };
    let (one, two) = (super::occurrence_key(&[first]), super::occurrence_key(&[second]));
    assert_eq!(modes(&mut h, component, &one), [false, true, true], "one body");
    assert_eq!(modes(&mut h, component, &two), [false, true, true], "one body, the other placement");
    h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"corner":[0,40,0]})).unwrap();
    assert_eq!(modes(&mut h, 0, "c0"), [false; 3], "the design's own folder");
    let empty = h.app.run("component.create", json!({"name":"Empty"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let empty_scope = super::occurrence_key(&[empty["occurrence"].as_u64().unwrap()]);
    assert_eq!(modes(&mut h, empty["component"].as_u64().unwrap(), &empty_scope), [false; 3], "no bodies");
    let show = |h: &mut Harness, visible: bool| {
        h.app.run("browser.visibility", json!({"tree_folders":[format!("{one}/bodies")],"visible":visible})).unwrap()
    };
    show(&mut h, false);
    assert_eq!(modes(&mut h, component, &one), [false; 3], "a hidden folder stays: its eye is the way back");
    assert_eq!(modes(&mut h, component, &two), [false, true, true], "the other placement's folder has its own eye");
    show(&mut h, true);
    let group = h.app.run("browser.group", json!({"component":component,"folder":"bodies","items":["Body1"]})).unwrap()["group"].clone();
    assert_eq!(modes(&mut h, component, &one), [false, false, true], "a group");
    h.app.run("browser.ungroup", json!({"group":group})).unwrap();
    assert_eq!(modes(&mut h, component, &one), [false, true, true], "the group gone");
    h.app.run("component.activate", json!({"component":component})).unwrap();
    h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"corner":[20,0,0]})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    assert_eq!(modes(&mut h, component, &one), [false, false, true], "two bodies");
}

/// #4217: a folded folder's lone body is drawn one level under its placement, two placements
/// deep, with no Bodies row, even when that folder was closed while it was still drawn (nothing
/// could open it again). Always draws the folder, closed as it was left, then open with the body
/// two levels under the placement.
/// #8768: while the Browser's rows start closed (Preferences › Layout), a placement's contents
/// stay hidden until its arrow opens it, even with "Components start open" on (#9274), Find in
/// Browser opens the placements holding its body, and Collapse All and Expand All close and open
/// them.
#[test]
fn placements_start_closed_with_the_preference_and_find_in_browser_opens_the_path_to_its_body() {
    let mut h = Harness::new();
    assert_eq!(h.call("ui.prefs", json!({"browser_components_open": true, "browser_rows_start_closed": true}))["ok"], true);
    let outer = h.app.run("component.create", json!({"name":"Frame"})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Deep"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.frames(3);
    let row = |path: &str| crate::scenario::handle_at(&format!("row:occurrence:{path}"));
    assert!(row(&outer.to_string()).is_some(), "the top-level placement shows");
    assert!(row(&format!("{outer}/{inner}")).is_none(), "a placement's contents stay hidden until it is opened");
    click(&mut h, &[outer], "fold");
    assert!(row(&format!("{outer}/{inner}")).is_some(), "opening a placement shows its children");
    click(&mut h, &[outer], "fold");
    assert!(row(&format!("{outer}/{inner}")).is_none(), "closing it hides them again");
    let deep = h.app.session.occurrence_bodies(&[outer, inner], false).unwrap()[0].clone();
    crate::browser::reveal_body(&mut h.app, &deep);
    h.frames(3);
    assert!(h.app.tree.expanded.contains(&format!("o:{outer}")) && h.app.tree.expanded.contains(&format!("o:{outer}/{inner}")));
    assert!(row(&format!("{outer}/{inner}")).is_some(), "Find in Browser opened the placements holding the body");
    h.app.run("browser.collapse_all", json!({})).unwrap();
    h.frames(3);
    assert!(row(&format!("{outer}/{inner}")).is_none(), "Collapse All closes the placements");
    h.app.run("browser.expand_all", json!({})).unwrap();
    h.frames(3);
    assert!(row(&format!("{outer}/{inner}")).is_some(), "Expand All opens them");
}

#[test]
fn a_folded_body_sits_one_level_under_its_nested_placement() {
    use crate::prefs::BodiesFolders;
    let mut h = Harness::new();
    // These rows are read with every placement open, as placements started before #9274.
    h.app.preferences.browser_components_open = true;
    let parent = h.app.run("component.create", json!({"name":"Assembly"})).unwrap()["occurrence"].as_u64().unwrap();
    let child = h.app.run("component.create", json!({"name":"Child"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Pin"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.tree.collapsed.insert(format!("{}/bodies", super::occurrence_key(&[parent, child])));
    // How many levels the body's row sits under its placement's.
    let levels = || -> Option<i32> {
        let placement = crate::scenario::handle_at("indent:Child:1")?;
        let body = crate::scenario::handle_at("indent:Pin")?;
        Some(((body.x - placement.x) / super::INDENT).round() as i32)
    };
    for (mode, want) in [(BodiesFolders::Several, Some(1)), (BodiesFolders::Never, Some(1)), (BodiesFolders::Always, None)] {
        h.app.preferences.browser_bodies_folders = mode;
        h.frames(2);
        assert_eq!(levels(), want, "{mode:?}");
        assert_eq!(crate::scenario::handle_at("fold:Bodies").is_some(), mode == BodiesFolders::Always, "{mode:?}: the Bodies row");
    }
    h.app.tree.collapsed.clear();
    h.frames(2);
    assert_eq!(levels(), Some(2), "Always, open: under the Bodies folder");
}

/// #4217: Find in Browser reaches a body whose folder is folded away: its closed placement opens
/// and the body's row is drawn and scrolled to.
#[test]
fn find_in_browser_reaches_a_folded_body() {
    let (mut h, _, first, second) = fixture();
    let body = h.app.session.occurrence_bodies(&[second], true).unwrap()[0].clone();
    let scope = super::occurrence_key(&[second]);
    h.app.tree.collapsed.extend([super::occurrence_key(&[first]), scope.clone(), format!("{scope}/bodies")]);
    h.frames(2);
    assert!(
        !h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{body}")),
        "the body's row is closed away"
    );
    h.app.session.selection = vec![Sel::Body { name: body.clone() }];
    let find = context_menu::items(&h.app, &Target::Viewport).into_iter().find(|i| i.id == "ui.findBrowser").unwrap();
    context_menu::run_item(&mut h.app, &find, egui::Pos2::ZERO);
    assert_eq!(h.app.tree.reveal.as_deref(), Some(body.as_str()));
    h.frames(2);
    assert!(h.app.tree.reveal.is_none(), "revealed");
    assert!(!h.app.tree.collapsed.contains(&scope));
    assert!(
        h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{body}")),
        "the row is drawn"
    );
    assert!(crate::scenario::handle_at("fold:Bodies").is_none(), "with no folder row");
}

/// #4217: while a placement's Bodies folder is folded away, the placement's menu takes the
/// folder's items it lacks: Create Components from Bodies (the folder's bodies) and, with several
/// of them selected, Group Selected. With the folder drawn they stay on the folder's own menu.
#[test]
fn a_folded_folders_menu_items_move_to_the_placements_menu() {
    use crate::prefs::BodiesFolders;
    let (mut h, component, first, _) = fixture();
    let target = Target::Occurrence { path: vec![first] };
    let has = |h: &Harness, id: &str| context_menu::entries(&h.app, &target).iter().any(|i| i.id == id);
    let items = context_menu::items(&h.app, &target);
    assert!(!has(&h, "component.from_bodies"), "a component's only body is not offered as a component of its own");
    assert!(items.last().is_some_and(|i| i.id != "-"), "and leaves no separator behind");
    h.app.run("component.activate", json!({"component":component})).unwrap();
    h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"corner":[20,0,0],"body_name":"Second"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    assert!(!has(&h, "component.from_bodies"), "Several bodies only: two bodies keep their folder");
    h.app.preferences.browser_bodies_folders = BodiesFolders::Never;
    let items = context_menu::items(&h.app, &target);
    let from = items.iter().find(|i| i.id == "component.from_bodies").unwrap();
    assert_eq!(from.params.as_ref().unwrap()["bodies"], json!(["Body1", "Second"]));
    assert!(has(&h, "ui.newGroup"), "on every component's menu");
    assert!(!has(&h, "ui.showAllBodies"), "Show All Bodies only while something is hidden");
    h.app.run("browser.visibility", json!({"items": ["Second"], "visible": false})).unwrap();
    assert!(has(&h, "ui.showAllBodies"), "a hidden body anywhere brings it back");
    // #22707: it brings back bodies only; hidden sketches and the origin stay hidden.
    h.app.run("browser.visibility", json!({"folder": "sketches", "visible": false})).unwrap();
    h.app.run("browser.visibility", json!({"folder": "origin", "visible": false})).unwrap();
    let (sketches, origin) = (h.app.session.visibility.hidden_sketches.clone(), h.app.session.visibility.hidden_origin.clone());
    assert!(!origin.is_empty());
    let show = context_menu::items(&h.app, &target).into_iter().find(|i| i.id == "ui.showAllBodies").unwrap();
    assert_eq!(solidcraft_ui_text::tr_command(&show.id, &show.label), "Show All Bodies", "its own label, not Show All's");
    context_menu::run_item(&mut h.app, &show, egui::Pos2::ZERO);
    assert!(h.app.session.visibility.hidden_bodies.is_empty(), "the body is back");
    assert_eq!((&h.app.session.visibility.hidden_sketches, &h.app.session.visibility.hidden_origin), (&sketches, &origin));
    assert!(h.app.session.visibility.shown_sketches.is_empty());
    h.app.run("browser.visibility", json!({"folder": "all", "visible": true})).unwrap();
    assert!(!has(&h, "ui.groupSelected"), "nothing selected");
    h.app.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Second".into() }];
    let group = context_menu::items(&h.app, &target).into_iter().find(|i| i.id == "ui.groupSelected").unwrap();
    context_menu::run_item(&mut h.app, &group, egui::Pos2::ZERO);
    let made = h.app.session.doc.browser_groups.iter().find(|g| g.component == component).unwrap();
    assert_eq!(made.item_keys().collect::<Vec<_>>(), ["Body1", "Second"]);
    h.app.preferences.browser_bodies_folders = BodiesFolders::Always;
    assert!(!has(&h, "component.from_bodies"), "Always: on the folder's own menu");
}

/// #42087: Show All Bodies on a component brings back what is hidden in it: a body, one of a component inside it, a
/// component inside it and a group of bodies. What is hidden in another component, or in the design, stays hidden. With
/// two components selected it is for both; on the design's row it brings back everything, as before.
#[test]
fn show_all_bodies_on_a_component_leaves_the_others_as_they_are() {
    let mut h = Harness::new();
    let mut run = |id: &str, p: serde_json::Value| h.app.run(id, p).unwrap();
    let mut made = |name: &str, parent: u64, x: f64, bodies: [&str; 2]| {
        run("component.activate", json!({"component": parent}));
        let out = run("component.create", json!({"name": name}));
        for (i, body) in bodies.into_iter().enumerate() {
            run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 10 * i, 0], "body_name": body}));
        }
        (out["component"].as_u64().unwrap(), out["occurrence"].as_u64().unwrap())
    };
    let (a, a_at) = made("A", 0, 0.0, ["A1", "A2"]);
    let (inner, inner_at) = made("Inner", a, 20.0, ["I1", "I2"]);
    let (_, b_at) = made("B", 0, 40.0, ["B1", "B2"]);
    run("component.activate", json!({"component": 0}));
    run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Own"}));
    let group = run("browser.group", json!({"component": inner, "folder": "bodies", "items": ["I2"], "name": "Held"}))["group"].as_u64().unwrap();
    let in_a = h.app.session.occurrence_bodies(&[a_at], true).unwrap();
    let in_b = h.app.session.occurrence_bodies(&[b_at], true).unwrap();
    assert_eq!((in_a.len(), in_b.len()), (4, 2));
    let hide = |h: &mut Harness| {
        for hidden in [
            json!({"items": [in_a[0].clone(), "I1", in_b[0].clone(), "Own"], "visible": false}),
            json!({"paths": [[a_at, inner_at], [b_at]], "visible": false}),
            json!({"tree_folders": [format!("o:{a_at}/{inner_at}/g{group}"), format!("o:{b_at}/bodies")], "visible": false}),
        ] {
            h.app.run("browser.visibility", hidden).unwrap();
        }
    };
    let shown = |h: &Harness, bodies: &[String]| bodies.iter().filter(|b| h.app.session.body_visible(b)).count();
    let counts = |h: &Harness| (shown(h, &in_a), shown(h, &in_b), shown(h, &["Own".to_string()]));
    let click = |h: &mut Harness, target: &Target| {
        let item = context_menu::items(&h.app, target).into_iter().find(|i| i.id == "ui.showAllBodies").expect("something is hidden there");
        let undo = h.app.session.undo.len();
        context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        assert_eq!(h.app.session.undo.len(), undo + 1, "one step");
        item
    };
    let offered = |h: &Harness, target: &Target| context_menu::items(&h.app, target).iter().any(|i| i.id == "ui.showAllBodies");
    let (on_a, on_b) = (Target::Occurrence { path: vec![a_at] }, Target::Occurrence { path: vec![b_at] });

    hide(&mut h);
    assert_eq!(counts(&h), (1, 0, 0), "A2 alone is left of A, nothing of B");
    let item = click(&mut h, &on_a);
    assert_eq!(counts(&h), (4, 0, 0), "all of A and of what is in it, and nothing else");
    assert!(item.tip.as_deref().is_some_and(|tip| !tip.is_empty()), "the menu says what it is for");
    assert!(!offered(&h, &on_a) && offered(&h, &on_b), "nothing is hidden in A any more");

    // Both selected: both.
    hide(&mut h);
    h.app.session.selection = vec![Sel::Occurrence { path: vec![a_at] }, Sel::Occurrence { path: vec![b_at] }];
    click(&mut h, &on_b);
    assert_eq!(counts(&h), (4, 2, 0), "both components, not the design's own body");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(counts(&h), (1, 0, 0), "one Undo hides again what was hidden, and nothing else");

    // Both picked as components, asked on the one with nothing hidden in it: both.
    h.app.session.selection.clear();
    click(&mut h, &on_a);
    let of = |at: u64| h.app.session.doc.occurrences.iter().find(|o| o.id == at).unwrap().component;
    let (a, b) = (of(a_at), of(b_at));
    assert!(!offered(&h, &Target::Component { id: a }), "alone it has nothing to bring back");
    h.app.tree.picked_components = vec![a, b];
    click(&mut h, &Target::Component { id: a });
    assert_eq!(counts(&h), (4, 2, 0), "both picked components");
    h.app.tree.picked_components.clear();

    // The design's own row: everything.
    h.app.session.selection.clear();
    hide(&mut h);
    click(&mut h, &Target::Component { id: 0 });
    assert_eq!(counts(&h), (4, 2, 1));

    // The command refuses what it has no meaning for.
    for wrong in [
        json!({"folder": "bodies", "paths": [[a_at]], "visible": false}),
        json!({"folder": "bodies", "paths": [[a_at]], "visible": true, "isolate": true}),
        json!({"folder": "sketches", "paths": [[a_at]], "visible": true}),
    ] {
        assert!(h.app.session.execute("browser.visibility", &wrong).is_err(), "{wrong}");
    }
    assert_eq!(counts(&h), (4, 2, 1), "and changes nothing");
}

/// #5164: dragging a placement row onto another moves it into that component. The command
/// underneath is `occurrence.reparent`, which keeps the placement's world position. Dragging it
/// back onto the design row moves it out to the design.
#[test]
fn dragging_an_occurrence_row_onto_another_moves_it_into_that_component() {
    let mut h = Harness::new();
    // These rows are read with every placement open, as placements started before #9274.
    h.app.preferences.browser_components_open = true;
    // Component A with a body, at the design root.
    let a = h.app.run("component.create", json!({"name":"A"})).unwrap();
    let (_a_comp, a_occ) = (a["component"].as_u64().unwrap(), a["occurrence"].as_u64().unwrap());
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    // Back to the design root so B is a sibling of A, not a child of it.
    h.app.run("component.activate", json!({"component":0})).unwrap();
    // Component B with a body, at the design root.
    let b = h.app.run("component.create", json!({"name":"B"})).unwrap();
    let (b_comp, b_occ) = (b["component"].as_u64().unwrap(), b["occurrence"].as_u64().unwrap());
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[30,0,0]})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.frames(3);

    // Both rows sit at the root. Drag A's row onto B's row.
    let from = crate::scenario::handle_at(&format!("row:occurrence:{a_occ}")).unwrap();
    let to = crate::scenario::handle_at(&format!("row:occurrence:{b_occ}")).unwrap();
    let drag = h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":to.x,"y1":to.y,"steps":12}));
    assert_eq!(drag["ok"], true);
    h.frames(2);

    // A's occurrence is now a child of B's occurrence.
    let o = h.app.session.doc.occurrences.iter().find(|o| o.id == a_occ).unwrap();
    assert_eq!(o.parent, b_comp, "A's occurrence moved into component B");
    assert_eq!(h.app.session.doc.occurrences.iter().find(|o| o.id == b_occ).unwrap().parent, 0, "B's occurrence stays at the design");

    // Drag A's row, now under B, back onto the design row.
    let design = crate::scenario::handle_at("row:Untitled").unwrap();
    let from = crate::scenario::handle_at(&format!("row:occurrence:{b_occ}/{a_occ}")).unwrap();
    let drag = h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":design.x,"y1":design.y,"steps":12}));
    assert_eq!(drag["ok"], true);
    h.frames(2);
    let o = h.app.session.doc.occurrences.iter().find(|o| o.id == a_occ).unwrap();
    assert_eq!(o.parent, 0, "A's occurrence moved back out to the design");
}

#[test]
fn dragging_two_selected_placements_keeps_their_world_positions_and_undoes_both() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let [first, second, parent] = ["Pin", "Plate", "Fixture"].map(|name| {
        let out = h.app.run("component.create", json!({"name": name, "activate": false, "grounded": false})).unwrap();
        out["occurrence"].as_u64().unwrap()
    });
    for (id, offset) in [(first, [12, 3, 0]), (second, [-4, 8, 2])] {
        h.app.run("occurrence.move", json!({"occurrence": id, "translate": offset, "capture": true})).unwrap();
    }
    let fixture_frame = [0, -1, 0, 30, 1, 0, 0, -10, 0, 0, 1, 5];
    h.app.run("occurrence.move", json!({"occurrence": parent, "to_matrix": fixture_frame, "capture": true})).unwrap();
    let before = [first, second].map(|id| h.app.session.occurrence_placement(&[id]).unwrap().world);
    let row = |id| json!({"occurrence": [id]});
    h.settle();
    h.step(&json!({"click": row(first)})).unwrap();
    h.step(&json!({"click": row(second), "ctrl": true})).unwrap();
    assert_eq!(h.app.session.selection.len(), 2);

    let undo = h.app.session.undo.len();
    h.step(&json!({"drag": [row(first), row(parent)]})).unwrap();
    for (id, world) in [first, second].into_iter().zip(before) {
        assert_eq!(h.app.session.occurrence_placement(&[parent, id]).unwrap().world, world);
    }
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    for (id, world) in [first, second].into_iter().zip(before) {
        assert_eq!(h.app.session.occurrence_placement(&[id]).unwrap().world, world);
    }
}

#[test]
fn dragging_a_selected_child_and_its_parent_keeps_the_child_nested() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let branch = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["occurrence"].as_u64().unwrap();
    let child = h.app.run("component.create", json!({"name": "Screw", "activate": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let dest = h.app.run("component.create", json!({"name": "Fixture", "activate": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("browser.collapse_all", json!({})).unwrap();
    h.settle();
    click(&mut h, &[branch], "fold");
    let selection = [Sel::Occurrence { path: vec![branch, child] }, Sel::Occurrence { path: vec![branch] }];
    h.app.run("select.set", json!({"items": selection})).unwrap();
    h.step(&json!({"drag": [{"occurrence": [branch, child]}, {"occurrence": [dest]}]})).unwrap();
    assert!(h.app.session.occurrence_placement(&[dest, branch, child]).is_ok());
}

#[test]
fn shared_child_instances_cannot_be_dragged_to_one_position() {
    let (mut h, component, first, second) = fixture();
    let child =
        h.app.run("component.create", json!({"parent": component, "name": "Pin", "activate": false})).unwrap()["occurrence"].as_u64().unwrap();
    let mut drag = super::PlacementDrag { paths: vec![vec![first, child]] };
    assert!(super::occurrence_can_land(&h.app, &drag, 0));
    drag.paths.push(vec![second, child]);
    assert!(!super::occurrence_can_land(&h.app, &drag, 0));
}

/// Dropping a placement row on the top of a sibling's row puts it before that sibling, in the
/// order saved with the design; the rows follow. (The middle of a row moves it into that
/// component, as above.)
#[test]
fn dragging_an_occurrence_row_onto_the_top_of_a_sibling_reorders_them() {
    let mut h = Harness::new();
    let mut placed = Vec::new();
    for name in ["A", "B", "C"] {
        placed.push(h.app.run("component.create", json!({"name":name})).unwrap()["occurrence"].as_u64().unwrap());
        h.app.run("component.activate", json!({"component":0})).unwrap();
    }
    let [a, b, c] = [placed[0], placed[1], placed[2]];
    h.frames(3);
    let row = |id: u64| crate::scenario::handle_at(&format!("row:occurrence:{id}")).unwrap();
    let (from, to) = (row(c), row(a));
    assert_eq!(h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":to.x,"y1":to.y - 10.0,"steps":12}))["ok"], true);
    h.frames(3);
    let saved = &h.app.session.doc.browser_order["0/components"];
    assert_eq!(*saved, [c, a, b].map(|id| solidcraft_engine::doc::BrowserEntry::item(&id.to_string())));
    assert!(row(c).y < row(a).y && row(a).y < row(b).y, "the rows follow the saved order");
    assert!(h.app.session.doc.occurrences.iter().all(|o| o.parent == 0), "none moved into another");
}

/// #44529: the bottom of the last sibling's row puts a placement after it, so it can be the last
/// one: whether that row is folded or open, in the design and inside a component. The bottom of a
/// row that isn't the last still moves the placement into it.
#[test]
fn dragging_an_occurrence_row_onto_the_bottom_of_the_last_sibling_puts_it_last() {
    let mut h = Harness::new();
    let holder = h.app.run("component.create", json!({"name": "Holder"})).unwrap();
    let (holder, holder_at) = (holder["component"].as_u64().unwrap(), holder["occurrence"].as_u64().unwrap());
    let add = |h: &mut Harness, parent: u64, name: &str| {
        let made = h.app.run("component.create", json!({"parent": parent, "name": name, "activate": false})).unwrap();
        made["occurrence"].as_u64().unwrap()
    };
    let inner = ["D", "E", "F"].map(|name| add(&mut h, holder, name));
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let outer = ["A", "B"].map(|name| add(&mut h, 0, name));
    h.app.run("browser.collapse_all", json!({})).unwrap();
    h.settle();
    let row = |path: &str| crate::scenario::handle_at(&format!("row:occurrence:{path}")).unwrap();
    let drag = |h: &mut Harness, from: &str, to: &str| {
        let (from, to) = (row(from), row(to));
        assert_eq!(h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":to.x,"y1":to.y + 10.0,"steps":12}))["ok"], true);
        h.frames(3);
    };
    let entries = |ids: &[u64]| ids.iter().map(|id| solidcraft_engine::doc::BrowserEntry::item(&id.to_string())).collect::<Vec<_>>();
    let [a, b] = outer;
    // A folded last row.
    drag(&mut h, &a.to_string(), &b.to_string());
    assert_eq!(h.app.session.doc.browser_order["0/components"], entries(&[holder_at, b, a]));
    // An open last row, here of a component without parts: after it and all it holds.
    click(&mut h, &[a], "fold");
    h.settle();
    drag(&mut h, &b.to_string(), &a.to_string());
    assert_eq!(h.app.session.doc.browser_order["0/components"], entries(&[holder_at, a, b]));
    click(&mut h, &[a], "fold");
    h.settle();
    // Inside a component.
    click(&mut h, &[holder_at], "fold");
    h.settle();
    let [d, e, f] = inner;
    drag(&mut h, &format!("{holder_at}/{d}"), &format!("{holder_at}/{f}"));
    assert_eq!(h.app.session.doc.browser_order[&format!("{holder}/components")], entries(&[e, f, d]));
    assert!(row(&format!("{holder_at}/{f}")).y < row(&format!("{holder_at}/{d}")).y, "the rows follow the saved order");
    let parent = |h: &Harness, id: u64| h.app.session.doc.occurrences.iter().find(|o| o.id == id).unwrap().parent;
    assert!([d, e, f].iter().all(|id| parent(&h, *id) == holder) && [a, b].iter().all(|id| parent(&h, *id) == 0), "none moved into another");
    // With the last row among the dragged ones, the last row that stays takes them after it.
    let c = add(&mut h, 0, "C");
    h.app.run("select.set", json!({"items": [Sel::Occurrence { path: vec![a] }, Sel::Occurrence { path: vec![c] }]})).unwrap();
    h.settle();
    drag(&mut h, &a.to_string(), &b.to_string());
    assert_eq!(h.app.session.doc.browser_order["0/components"], entries(&[holder_at, b, a, c]));
    assert!([a, b, c].iter().all(|id| parent(&h, *id) == 0), "none moved into another");
    // Not the last one: its bottom still takes the placement in.
    drag(&mut h, &holder_at.to_string(), &b.to_string());
    assert_ne!(parent(&h, holder_at), 0);
}

#[test]
fn dragging_selected_occurrence_rows_onto_the_top_of_a_sibling_reorders_them_together() {
    let mut h = Harness::new();
    let mut placed = Vec::new();
    for name in ["A", "B", "C", "D"] {
        placed.push(h.app.run("component.create", json!({"name":name})).unwrap()["occurrence"].as_u64().unwrap());
        h.app.run("component.activate", json!({"component":0})).unwrap();
    }
    let [a, b, c, d] = [placed[0], placed[1], placed[2], placed[3]];
    h.app.run("select.set", json!({"items": [Sel::Occurrence { path: vec![b] }, Sel::Occurrence { path: vec![d] }]})).unwrap();
    h.frames(3);

    let row = |id: u64| crate::scenario::handle_at(&format!("row:occurrence:{id}")).unwrap();
    let undo = h.app.session.undo.len();
    let (from, to) = (row(d), row(a));
    assert_eq!(h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":to.x,"y1":to.y - 10.0,"steps":12}))["ok"], true);
    h.frames(3);

    let expected = [b, d, a, c].map(|id| solidcraft_engine::doc::BrowserEntry::item(&id.to_string())).to_vec();
    assert_eq!(h.app.session.doc.browser_order.get("0/components"), Some(&expected), "both selected rows move before A");
    assert_eq!(h.app.session.undo.len(), undo + 1, "flat sibling reorder is a single undo step");
    assert!(row(b).y < row(d).y && row(d).y < row(a).y && row(a).y < row(c).y, "the selected rows keep their relative order");
    assert!(h.app.session.doc.occurrences.iter().all(|o| o.parent == 0), "none moved into another");

    // Reordering siblings displayed in non-ascending id order keeps their displayed order.
    h.app.run("browser.order", json!({"folder": "components", "order": [b.to_string(), a.to_string(), c.to_string(), d.to_string()]})).unwrap();
    h.app.run("select.set", json!({"items": [Sel::Occurrence { path: vec![b] }, Sel::Occurrence { path: vec![a] }]})).unwrap();
    h.frames(3);
    let undo = h.app.session.undo.len();
    let (from, to) = (row(a), row(d));
    assert_eq!(h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":to.x,"y1":to.y - 10.0,"steps":12}))["ok"], true);
    h.frames(3);
    let expected = [c, b, a, d].map(|id| solidcraft_engine::doc::BrowserEntry::item(&id.to_string())).to_vec();
    assert_eq!(h.app.session.doc.browser_order.get("0/components"), Some(&expected), "dragged siblings keep displayed order");
    assert_eq!(h.app.session.undo.len(), undo + 1, "flat sibling reorder remains a single undo step");
}

/// #10218: the design's Sketches folder offers Move Sketches to the Part They're On for its
/// sketches; the one drawn on the part's face goes to the part, the one on XY stays, and the
/// status bar says so.
#[test]
fn sketches_folder_moves_its_sketches_to_the_part_they_are_on() {
    let (mut h, component, occurrence) = crate::test_support::component_box();
    h.app.session.auto_project = false;
    let world = h.app.session.world_state().unwrap();
    let body = world.bodies.iter().find(|b| h.app.session.doc.model_body_component(b) == component).unwrap().name.clone();
    let face = world.body(&body).unwrap().body.faces(0.01).unwrap().into_iter().max_by(|a, b| a.centroid.z.total_cmp(&b.centroid.z)).unwrap();
    let pick = json!({"face":[face.centroid.x,face.centroid.y,face.centroid.z],"body":body,"index":face.index,"path":[occurrence]});
    let on_face = h.app.run("sketch.create", json!({"name":"OnFace","plane":pick})).unwrap()["sketch"].as_u64().unwrap();
    h.app.finish_sketch();
    let on_xy = h.app.run("sketch.create", json!({"name":"OnXY","plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.finish_sketch();
    let target = Target::Folder { component: 0, folder: "sketches".into(), scope: "c0".into() };
    let items = context_menu::items(&h.app, &target);
    let item = items.iter().find(|i| i.id == "component.move_sketches.to_parts").expect("on the Sketches folder's menu");
    // Ids, as numbers: a string would be a sketch's name first.
    assert_eq!(item.params.as_ref().unwrap()["sketches"], json!([on_face, on_xy]));
    context_menu::run_item(&mut h.app, item, egui::Pos2::ZERO);
    assert_eq!(h.app.session.doc.feature(on_face).unwrap().component, component);
    assert_eq!(h.app.session.doc.feature(on_xy).unwrap().component, 0);
    let (status, _, error) = h.app.status.clone().unwrap();
    assert!(!error && status.contains("Moved 1") && status.contains("1 stayed") && status.contains("not on a part's face"), "{status}");
    assert!(context_menu::items(&h.app, &Target::Sketch { id: on_xy }).iter().any(|i| i.id == "component.move_sketches.to_parts"));
}

/// Dragging a sketch onto a part moves that sketch when another one is named like its id: the
/// drag sends ids as numbers, and a string would be a sketch's name first (#9748).
#[test]
fn dragging_a_sketch_onto_a_part_moves_it_when_another_is_named_like_its_id() {
    let (mut h, component, _) = crate::test_support::component_box();
    let dragged = h.app.run("sketch.create", json!({"name":"Dragged","plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.finish_sketch();
    let other = h.app.run("sketch.create", json!({"name":"Other","plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.finish_sketch();
    h.app.run("timeline.rename", json!({"feature": other, "name": dragged.to_string()})).unwrap();
    super::apply_drop(&mut h.app, super::DropAction::Component { to: component, folder: "sketches", keys: vec![dragged.to_string()], path: None });
    assert_eq!(h.app.session.doc.feature(dragged).unwrap().component, component);
    assert_eq!(h.app.session.doc.feature(other).unwrap().component, 0);
}

/// The one resolution order at the dialog resolver sites: a construction feature by name first,
/// then a component origin item key (`plane_by_name`, `axis_of`; the viewport's `named_plane`
/// reads planes through `plane_by_name`). A feature named like a datum key stays reachable, and
/// without the feature the same key is the datum at the placement.
#[test]
fn resolver_order_is_feature_first_at_every_site() {
    use cad_values::Vec3;
    use solidcraft_engine::geom::prelude::*;
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let occurrence = h.app.session.doc.occurrences.iter().find(|o| o.component != 0).unwrap().id;
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[100,0,0]})).unwrap();
    // The features are created in the active component, and `component.create` made Part active:
    // back to the root, so the features sit at the root origin while the same keys as datum items
    // sit at the placement - that separation is what proves the resolver order below.
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    // The datum half of the fixture reads the Browser's eyes (`plane_by_name`, `axis_of` offer a
    // component origin only when its Origin folder is shown), so the folder is shown for it.
    h.app.run("browser.visibility", json!({"tree_folders":[solidcraft_engine::origins::folder(&[occurrence])],"visible":true})).unwrap();
    let axis_key = solidcraft_engine::origins::key(&[occurrence], "X");
    // Through two points, so the fixture pins the order, not the two-planes direction convention.
    h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[5,0,0]},"name":axis_key})).unwrap();
    let plane_key = solidcraft_engine::origins::key(&[occurrence], "XY");
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":"2 mm","name":plane_key})).unwrap();
    // A feature first: the axis where the feature is now (the root origin), the plane the feature
    // makes - not the placement's datum of the same key.
    assert_eq!(crate::dialogs::axis_of(&h.app, &Sel::Axis { name: axis_key, feature: None }), Some((Vec3::ZERO, Vec3::X)));
    let pl = crate::dialogs::plane_by_name(&h.app.session, &plane_key).unwrap();
    assert!(pl.origin.dist(Vec3::new(0., 0., 2.)) < 1e-8, "{pl:?}");
    // Without the feature, the same key is the component origin's, at the placement.
    let pl = crate::dialogs::plane_by_name(&h.app.session, &solidcraft_engine::origins::key(&[occurrence], "XZ")).unwrap();
    assert!(pl.origin.dist(Vec3::new(100., 0., 0.)) < 1e-8, "{pl:?}");
    assert_eq!(
        crate::dialogs::axis_of(&h.app, &Sel::Axis { name: solidcraft_engine::origins::key(&[occurrence], "Y"), feature: None }),
        Some((Vec3::new(100., 0., 0.), Vec3::Y))
    );
}

/// Case-only name collisions (#7313 review, the defaults check): a construction feature named
/// like a datum key but spelled in another case still answers first — the lookup is the
/// case-insensitive one `find_feature` does — for the chip, the viewport styling and the
/// sketch-flow resolvers (`plane_by_name`, `axis_of`), with the placement's Origin folder shown
/// and with it hidden. A key no feature's name collides with is still the datum while the
/// folder is shown, and dark once it is hidden, under either spelling.
#[test]
fn case_only_name_collisions_keep_the_feature_first() {
    use cad_values::Vec3;
    use solidcraft_engine::geom::prelude::*;
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let occurrence = h.app.session.doc.occurrences.iter().find(|o| o.component != 0).unwrap().id;
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[100,0,0]})).unwrap();
    // The features are created in the active component, and `component.create` made Part active:
    // back to the root, so the features sit at the root origin while the same keys as datum items
    // sit at the placement.
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let plane_key = solidcraft_engine::origins::key(&[occurrence], "XZ");
    let axis_key = solidcraft_engine::origins::key(&[occurrence], "X");
    let free_key = solidcraft_engine::origins::key(&[occurrence], "YZ");
    // Two features whose names are the keys' letters in another case; none is named like
    // `free_key`.
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":"2 mm","name":plane_key.to_ascii_lowercase()})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[5,0,0]},"name":axis_key.to_ascii_lowercase()})).unwrap();
    // Shown: a colliding key stays the feature's under either spelling. The datum branch may
    // not answer a case-variant spelling of a feature's name; the feature itself is reached by
    // its own stored spelling, as feature names always were.
    h.app.run("browser.visibility", json!({"tree_folders":[solidcraft_engine::origins::folder(&[occurrence])],"visible":true})).unwrap();
    let names = h.app.preferences.origin_plane_names;
    assert_eq!(crate::viewport::component_origin_item(&h.app, &axis_key), None, "{axis_key}: the case-variant feature keeps construction styling");
    assert_eq!(crate::dialogs::component_origin_label(&h.app.session, names, &plane_key), None, "{plane_key}: the chip keeps the feature's name");
    assert!(crate::dialogs::plane_by_name(&h.app.session, &plane_key).is_none(), "{plane_key}: the datum does not shadow the feature");
    assert_eq!(
        crate::dialogs::axis_of(&h.app, &Sel::Axis { name: axis_key.clone(), feature: None }),
        None,
        "{axis_key}: the datum does not shadow the feature"
    );
    let pl = crate::dialogs::plane_by_name(&h.app.session, &plane_key.to_ascii_lowercase()).unwrap();
    assert!(pl.origin.dist(Vec3::new(0., 0., 2.)) < 1e-8, "{pl:?}");
    assert_eq!(crate::dialogs::axis_of(&h.app, &Sel::Axis { name: axis_key.to_ascii_lowercase(), feature: None }), Some((Vec3::ZERO, Vec3::X)));
    // A key no feature collides with is the datum at the placement, under either spelling.
    let pl = crate::dialogs::plane_by_name(&h.app.session, &free_key).unwrap();
    assert!(pl.origin.dist(Vec3::new(100., 0., 0.)) < 1e-8, "{pl:?}");
    let pl = crate::dialogs::plane_by_name(&h.app.session, &free_key.to_ascii_lowercase()).unwrap();
    assert!(pl.origin.dist(Vec3::new(100., 0., 0.)) < 1e-8, "{pl:?}");
    // Hidden: the same colliding keys stay the feature's, and the free key's datum goes dark
    // under both spellings — hiding the folder never changes what the features answer to.
    h.app.run("browser.visibility", json!({"tree_folders":[solidcraft_engine::origins::folder(&[occurrence])],"visible":false})).unwrap();
    assert_eq!(crate::viewport::component_origin_item(&h.app, &axis_key), None, "{axis_key}: the feature keeps its styling with the folder hidden");
    assert!(crate::dialogs::plane_by_name(&h.app.session, &plane_key).is_none(), "{plane_key}");
    assert!(crate::dialogs::plane_by_name(&h.app.session, &free_key).is_none(), "{free_key}: the hidden folder's plane is not offered");
    assert!(
        crate::dialogs::plane_by_name(&h.app.session, &free_key.to_ascii_lowercase()).is_none(),
        "{free_key}: neither is a case-variant spelling of it"
    );
    let pl = crate::dialogs::plane_by_name(&h.app.session, &plane_key.to_ascii_lowercase()).unwrap();
    assert!(pl.origin.dist(Vec3::new(0., 0., 2.)) < 1e-8, "{pl:?}");
    assert_eq!(crate::dialogs::axis_of(&h.app, &Sel::Axis { name: axis_key.to_ascii_lowercase(), feature: None }), Some((Vec3::ZERO, Vec3::X)));
}

/// A construction feature keeps its own label and styling when its name shares a datum key's
/// shape (#7313 review): the chip says the feature's name and the viewport styles it as
/// construction geometry, so a construction point by such a name stays drawn. Without the
/// feature, the same key is the datum: the chip names the placement, and the item reads like
/// the design Origin's.
#[test]
fn construction_features_keep_their_labels_and_styling() {
    use solidcraft_engine::origins;
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let occurrence = h.app.session.doc.occurrences.iter().find(|o| o.component != 0).unwrap().id;
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[100,0,0]})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let plane_key = origins::key(&[occurrence], "XY");
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":"2 mm","name":plane_key.clone()})).unwrap();
    h.app
        .run("construct.point.vertex", json!({"point":{"construct_point":origins::key(&[occurrence],"O")},"name":origins::key(&[occurrence],"X")}))
        .unwrap();
    // The feature answers to its own name first, as the resolvers do: the chip keeps the
    // feature's name, and the viewport styles the plane and the point as construction geometry.
    let names = h.app.preferences.origin_plane_names;
    assert_eq!(crate::dialogs::component_origin_label(&h.app.session, names, &plane_key), None, "the feature's chip keeps its name");
    assert_eq!(
        crate::viewport::component_origin_item(&h.app, &origins::key(&[occurrence], "X")),
        None,
        "the feature keeps construction styling and stays drawn"
    );
    // Without a feature of the same key, the key is the datum: the chip names the placement,
    // and the item reads like the design Origin's.
    let xz = origins::key(&[occurrence], "XZ");
    assert!(crate::dialogs::component_origin_label(&h.app.session, names, &xz).is_some(), "{xz}");
    assert_eq!(crate::viewport::component_origin_item(&h.app, &xz), Some("XZ"));
    // The design's own origin keeps its bare name: not a placement's item, feature or not.
    assert_eq!(crate::viewport::component_origin_item(&h.app, "XY"), None);
}

/// #18716: several components selected are kept with Save Named Selection from their menu; the
/// Browser lists the selection in a Named Selections folder, and its Select picks all of them
/// again after the selection has changed. Update replaces what it holds.
#[test]
fn save_selection_lists_a_named_selection_whose_select_picks_the_components_again() {
    use crate::scenario::handle_at;
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut placed = Vec::new();
    for name in ["LED1", "LED2", "USB"] {
        placed.push(h.app.run("component.create", json!({"name": name})).unwrap()["occurrence"].as_u64().unwrap());
        h.app.run("component.activate", json!({"component": 0})).unwrap();
    }
    h.settle();
    assert!(handle_at("row:Named Selections").is_none(), "no folder while the design has none");
    let target = Target::Occurrence { path: vec![placed[0]] };
    let save = |h: &Harness| context_menu::items(&h.app, &target).into_iter().find(|i| i.id == "named_selection.save");
    assert!(save(&h).is_none(), "nothing selected, nothing to save");
    let all: Vec<Sel> = placed.iter().map(|o| Sel::Occurrence { path: vec![*o] }).collect();
    h.app.session.selection = all.clone();
    let item = save(&h).expect("Save Named Selection is offered");
    for folder in [Target::Analysis, Target::NamedViews] {
        let offered = context_menu::items(&h.app, &folder).iter().any(|i| i.id == "named_selection.save");
        assert!(!offered, "not on a folder's menu");
    }
    context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    let name = h.app.session.doc.named_selections.first().map(|x| x.name.clone()).expect("the selection is kept");
    assert_eq!(name, "Selection1 – 3 components");
    h.settle();
    assert!(handle_at("row:Named Selections").is_some(), "the folder shows");
    assert!(handle_at(&format!("row:{name}")).is_some(), "the named selection is listed");
    // Select picks all three again.
    h.app.session.selection = vec![Sel::Occurrence { path: vec![placed[1]] }];
    let menu = context_menu::items(&h.app, &Target::NamedSelection { name: name.clone() });
    let select = menu.iter().find(|i| i.id == "named_selection.apply").unwrap();
    context_menu::run_item(&mut h.app, select, egui::Pos2::ZERO);
    assert_eq!(h.app.session.selection, all);
    // Update keeps what is selected now.
    h.app.session.selection = vec![Sel::Occurrence { path: vec![placed[2]] }];
    let menu = context_menu::items(&h.app, &Target::NamedSelection { name: name.clone() });
    let update = menu.iter().flat_map(|i| &i.children).find(|i| i.id == "named_selection.update").unwrap();
    context_menu::run_item(&mut h.app, update, egui::Pos2::ZERO);
    assert_eq!(h.app.session.doc.named_selections[0].items.len(), 1);
}

/// The menu of a named selection stays four rows long: replacing its items and adding the selected
/// ones, which only a selection a feature follows needs, are both under Update.
#[test]
fn both_ways_to_update_a_named_selection_are_in_a_submenu() {
    let edge = |y: f64| json!([{"type": "edge", "body": "Block", "point": [20, y, 20]}]);
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"})).unwrap();
    h.app.run("named_selection.save", json!({"name": "Rim", "items": edge(0.0)})).unwrap();
    // The rows (label, enabled) of the menu, then those under Update.
    let rows = |h: &Harness| {
        let of = |items: &[Item]| items.iter().filter(|i| !i.is_sep()).map(|i| (i.label.clone(), i.enabled)).collect::<Vec<_>>();
        let menu = context_menu::items(&h.app, &Target::NamedSelection { name: "Rim".into() });
        let under: Vec<Item> = menu.iter().flat_map(|i| i.children.clone()).collect();
        (of(&menu), of(&under))
    };
    let expected = |update: bool, replace: bool, add: bool| {
        let row = |label: &str, on: bool| (label.to_string(), on);
        (
            vec![row("Select", true), row("Update with Selection", update), row("Rename", true), row("Delete", true)],
            vec![row("Replace Items", replace), row("Add Selected Items", add)],
        )
    };
    h.app.session.selection.clear();
    assert_eq!(rows(&h), expected(false, false, false), "nothing selected");
    h.app.run("select.set", json!({"items": edge(30.0)})).unwrap();
    assert_eq!(rows(&h), expected(true, true, false), "no feature follows it");
    h.app.run("solid.chamfer", json!({"edges": {"selection": "Rim"}, "distance": 2})).unwrap();
    h.app.run("select.set", json!({"items": edge(30.0)})).unwrap();
    assert_eq!(rows(&h), expected(true, true, true), "a chamfer follows it");
    for (label, items) in [("Add Selected Items", 2), ("Replace Items", 1)] {
        let menu = context_menu::items(&h.app, &Target::NamedSelection { name: "Rim".into() });
        let item = menu.iter().flat_map(|i| &i.children).find(|i| i.label == label).unwrap();
        context_menu::run_item(&mut h.app, item, egui::Pos2::ZERO);
        assert_eq!(h.app.session.doc.named_selections[0].items.len(), items, "{label}");
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("select.set", json!({"items": edge(30.0)})).unwrap();
    }
}

/// Select on a named selection whose saved parts are gone says how many it did not select.
#[test]
fn select_on_a_named_selection_says_how_many_of_its_items_are_gone() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut placed = Vec::new();
    let mut components = Vec::new();
    for name in ["LED1", "LED2", "USB"] {
        let made = h.app.run("component.create", json!({"name": name})).unwrap();
        placed.push(made["occurrence"].as_u64().unwrap());
        components.push(made["component"].as_u64().unwrap());
        h.app.run("component.activate", json!({"component": 0})).unwrap();
    }
    h.app.session.selection = placed.iter().map(|o| Sel::Occurrence { path: vec![*o] }).collect();
    h.app.run("named_selection.save", json!({"name": "Electronics"})).unwrap();
    let select = |h: &mut Harness| {
        let menu = context_menu::items(&h.app, &Target::NamedSelection { name: "Electronics".into() });
        let select = menu.iter().find(|i| i.id == "named_selection.apply").unwrap();
        h.app.status = None;
        context_menu::run_item(&mut h.app, select, egui::Pos2::ZERO);
        h.app.status.clone().map(|(text, _, error)| (text, error))
    };
    assert_eq!(select(&mut h), None, "everything saved is still there");
    h.app.run("component.delete", json!({"component": components[0]})).unwrap();
    h.app.run("component.delete", json!({"component": components[1]})).unwrap();
    let said = "Electronics: saved items not selected, as they can no longer be found in the design: 2.";
    assert_eq!(select(&mut h), Some((said.to_string(), false)));
    assert!(h.app.messages.iter().any(|m| m.text == said), "kept in Messages");
    assert_eq!(h.app.session.selection, vec![Sel::Occurrence { path: vec![placed[2]] }]);
}

/// #33830: the Select icon on a named selection picks its parts and leaves the keyboard
/// free, so Isolate (Ctrl+I) works on that selection.
#[test]
fn isolate_works_after_the_select_button_on_a_named_selection() {
    use crate::test_support::click;
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut placed = Vec::new();
    for name in ["LED1", "LED2", "USB"] {
        placed.push(h.app.run("component.create", json!({"name": name})).unwrap()["occurrence"].as_u64().unwrap());
        h.app.run("component.activate", json!({"component": 0})).unwrap();
    }
    let kept = vec![Sel::Occurrence { path: vec![placed[0]] }, Sel::Occurrence { path: vec![placed[1]] }];
    h.app.session.selection = kept.clone();
    h.app.run("named_selection.save", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.settle();
    click(&mut h, "namedselection:0:select");
    assert_eq!(h.app.session.selection, kept, "Select picks the saved parts again");
    assert!(!h.ctx.egui_wants_keyboard_input(), "the Select button does not hold the keyboard");
    h.call("ui.key", json!({"key": "I", "cmd": true}));
    h.frames(2);
    assert!(h.app.session.visibility.before_isolate.is_some(), "Isolate ran");
    assert!(!h.app.session.occurrence_hidden(&[placed[0]]) && !h.app.session.occurrence_hidden(&[placed[1]]));
    assert!(h.app.session.occurrence_hidden(&[placed[2]]), "the part that was not in the selection is hidden");
}

/// A part inside an assembly, active, with a closed sketch of its own on XY: (harness, assembly,
/// part).
fn nested_part_active() -> (Harness, u64, u64) {
    let mut h = Harness::new();
    let assembly = h.app.run("component.create", json!({"name":"Assembly","grounded":false})).unwrap()["component"].as_u64().unwrap();
    let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["component"].as_u64().unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.ui.tab = "MODEL".into();
    h.settle();
    (h, assembly, part)
}

/// While a component other than the design is active, the MODEL tab ends with Activate Parent,
/// which goes up one level a click; with the design active the group is gone (#18516).
#[test]
fn activate_parent_is_on_the_model_tab_only_while_a_component_is_active() {
    let (mut h, assembly, _) = nested_part_active();
    let group = || crate::scenario::rect_of("panel:MODEL:ACTIVE COMPONENT");
    assert!(group().is_some(), "the part is active");
    crate::test_support::click(&mut h, "button:component.activate.parent");
    assert_eq!(h.app.session.active_component, assembly);
    assert!(group().is_some(), "the assembly is active");
    crate::test_support::click(&mut h, "button:component.activate.parent");
    assert_eq!(h.app.session.active_component, 0);
    assert!(group().is_none(), "the design is active: nothing to return from");
    assert!(crate::scenario::handle_at("button:component.activate.parent").is_none());
}

/// A double-click on empty space in the view goes up one level, as Activate Parent does: only
/// where nothing is under the pointer, with no window or sketch open, no key held, and
/// "Double-click components" on (#18516).
#[test]
fn a_double_click_in_empty_space_returns_to_the_parent() {
    let (mut h, assembly, part) = nested_part_active();
    let cam = h.app.cam;
    let rect = h.app.viewport.rect.unwrap();
    let proj = crate::viewport::projection(&h.app, rect);
    let drawable = h.app.viewport.layout.as_ref().unwrap().drawable;
    let empty = [(0.3, 0.7), (0.7, 0.7), (0.3, 0.3), (0.7, 0.3), (0.5, 0.85)]
        .into_iter()
        .map(|(x, y)| drawable.left_top() + egui::vec2(drawable.width() * x, drawable.height() * y))
        .find(|p| crate::viewport::pick(&h.app, &proj, *p).is_empty() && !crate::shell::covered(&h.app, *p))
        .expect("a spot in the view with nothing under it");
    let double = |h: &mut Harness, extra: serde_json::Value| {
        // Past egui's double-click window, so this is a new double-click and not a triple.
        h.frames(40);
        h.app.cam = cam;
        let mut click = json!({"x": empty.x, "y": empty.y, "double": true});
        click.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        h.call("ui.click", click);
        crate::test_support::play(h);
    };
    // Something under the pointer (the part's own sketch): it stays active.
    h.step(&json!({"click":{"world":[10,10,0]},"double":true})).unwrap();
    crate::test_support::play(&mut h);
    assert_eq!(h.app.session.active_component, part, "a double-click on the sketch");
    // The preference off, a window open, a sketch open, or Shift held: nothing changes.
    h.app.preferences.double_click_components = false;
    double(&mut h, json!({}));
    assert_eq!(h.app.session.active_component, part, "the preference is off");
    h.app.preferences.double_click_components = true;
    h.app.start("solid.box");
    h.frames(4);
    assert!(h.app.dialog.is_some());
    double(&mut h, json!({}));
    assert_eq!(h.app.session.active_component, part, "a window is open");
    crate::dialogs::cancel(&mut h.app);
    h.settle();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    double(&mut h, json!({}));
    assert_eq!(h.app.session.active_component, part, "a sketch is open");
    h.app.run("sketch.cancel", json!({})).unwrap();
    h.settle();
    double(&mut h, json!({"shift": true}));
    assert_eq!(h.app.session.active_component, part, "Shift is held");
    // Up one level a double-click, then the design, where a double-click does nothing.
    double(&mut h, json!({}));
    assert_eq!(h.app.session.active_component, assembly);
    double(&mut h, json!({}));
    assert_eq!(h.app.session.active_component, 0);
    double(&mut h, json!({}));
    assert_eq!(h.app.session.active_component, 0);
    assert!(h.app.messages.iter().all(|m| !m.error), "no refusal is shown for the design");
}

/// While the view moves, the pick under the pointer isn't taken, so nothing is under it as far as
/// the view knows: a double-click then is not one in empty space, and the part stays active (#18516).
#[test]
fn a_double_click_while_the_view_moves_keeps_the_part_active() {
    let (mut h, _, part) = nested_part_active();
    let mut still = solidcraft_viewport::CameraAnim::new(h.app.cam, h.app.cam, h.app.now);
    still.duration = 1e9;
    h.app.cam_anim = Some(still);
    h.step(&json!({"click":{"world":[10,10,0]},"double":true})).unwrap();
    crate::test_support::play(&mut h);
    assert!(h.app.cam_anim.is_some(), "the view is still moving");
    assert_eq!(h.app.session.active_component, part, "a double-click on the sketch while the view moves");
}

#[test]
fn nested_component_move_with_capture_false_preserves_world_expression_and_rebuilds() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "dx", "expression": "15 mm"})).unwrap();
    let outer = h.app.run("component.create", json!({"name": "Outer", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name": "Inner", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "InnerBox"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": outer, "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();

    crate::dialogs_move::open_on_occurrence(&mut h.app, vec![outer, inner], false);
    h.settle();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("capture".into(), json!(false));
        if let crate::dialogs::Kind::Move { x, .. } = &mut d.kind {
            *x = "dx".into();
        }
    }
    press_ok(&mut h);
    assert!(h.app.session.pending_moves.contains_key(&inner));
    let bounds = |h: &Harness| h.app.session.world_state().unwrap().body("InnerBox").unwrap().mesh().bounds();
    let b1 = bounds(&h);
    assert!((b1.min.x - 5.0).abs() < 1e-5 && (b1.max.x - 15.0).abs() < 1e-5, "moved along world +X: {b1:?}");

    let cap = h.app.run("component.capture_position", json!({})).unwrap();
    let cp_id = cap["feature"].as_u64().unwrap();
    let solidcraft_engine::doc::FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert_eq!(moves[0].space, solidcraft_engine::doc::MoveSpace::World);
    assert_eq!(moves[0].translate[0], "dx");

    h.app.run("parameters.change", json!({"name": "dx", "expression": "30 mm"})).unwrap();
    let b2 = bounds(&h);
    assert!((b2.min.x - 20.0).abs() < 1e-5 && (b2.max.x - 30.0).abs() < 1e-5, "rebuilt along world +X: {b2:?}");
}

#[test]
fn create_copy_on_component_with_expression_uses_solid_move() {
    let (mut h, _, first, _) = fixture();
    h.app.run("parameters.add", json!({"name": "dx", "expression": "20 mm"})).unwrap();
    crate::dialogs_move::open_on_occurrence(&mut h.app, vec![first], false);
    h.settle();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("copy".into(), json!(true));
        if let crate::dialogs::Kind::Move { x, .. } = &mut d.kind {
            *x = "dx".into();
        }
    }
    let cmds = crate::dialogs_move::commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "solid.move");
    assert_eq!(cmds[0].1["copy"], json!(true));
    assert_eq!(cmds[0].1["translate"], json!(["dx", "0 mm", "0 mm"]));
}

/// #22710: a sub-assembly whose part is defined in another component owns no bodies, but its
/// placement shows that part. Its menu offers this placement's Isolate, and Zoom to Selection and
/// Export are on, all aimed at the placement. A placement that shows nothing can be isolated too
/// (#31979), so a new part is built with the rest out of the way; its Zoom to Selection stays off.
#[test]
fn a_subassembly_of_parts_defined_elsewhere_can_be_isolated_and_zoomed_to() {
    let mut h = Harness::new();
    let a = h.app.run("component.create", json!({"name":"Slide drive","grounded":false})).unwrap();
    let a_component = a["component"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let b = h.app.run("component.create", json!({"name":"Corner pulley","grounded":false})).unwrap();
    let (b_occurrence, b_component) = (b["occurrence"].as_u64().unwrap(), b["component"].as_u64().unwrap());
    // The pulley is made in Slide drive and placed twice there; one placement then moves to Corner
    // pulley. Slide drive keeps the other, so the pulley stays defined there, as a part shared by
    // two sub-assemblies is.
    h.app.run("component.activate", json!({"component": a_component})).unwrap();
    let part = h.app.run("component.create", json!({"name":"Pulley","grounded":false})).unwrap();
    let (part_occurrence, part_component) = (part["occurrence"].as_u64().unwrap(), part["component"].as_u64().unwrap());
    h.app.run("solid.box", json!({"length":5,"width":5,"height":5})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("occurrence.copy", json!({"occurrence": part_occurrence, "translate": [20, 0, 0]})).unwrap();
    h.app.run("occurrence.reparent", json!({"occurrence": part_occurrence, "parent": b_component})).unwrap();
    assert!(h.app.session.doc.component_within(part_component, a_component), "the pulley is still defined in Slide drive");
    assert!(context_menu::component_bodies(&h.app, b_component).is_empty(), "so Corner pulley owns no body");
    let path = vec![b_occurrence];
    assert!(!h.app.session.occurrence_bodies(&path, true).unwrap_or_default().is_empty(), "but its placement shows one");

    let items = context_menu::items(&h.app, &Target::Occurrence { path: path.clone() });
    let find =
        |id: &str| items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no {id} in {:?}", items.iter().map(|i| &i.id).collect::<Vec<_>>()));
    let isolate = find("ui.isolateOccurrence");
    assert!(isolate.enabled);
    assert_eq!(isolate.params.as_ref().unwrap()["path"], json!(path));
    let zoom = find("ui.zoomTo");
    assert!(zoom.enabled);
    assert_eq!(zoom.params.as_ref().unwrap()["items"], json!([Sel::Occurrence { path: path.clone() }]));
    let export = items.iter().flat_map(|i| i.children.iter()).find(|c| c.id == "ui.export").unwrap();
    assert!(export.enabled && export.params.as_ref().unwrap()["bodies"].as_array().is_some_and(|b| !b.is_empty()));
    assert!(items.iter().find(|i| i.children.iter().any(|c| c.id == "ui.export")).is_some_and(|g| g.enabled), "and its flyout row");

    // Isolate does what it says: only the pulley's placement stays on screen.
    context_menu::run_item(&mut h.app, isolate, egui::Pos2::ZERO);
    assert!(h.app.session.visibility.before_isolate.is_some(), "isolated");

    // An empty part has nothing to zoom to, but is isolated as its placement (#31979).
    h.app.run("browser.visibility", json!({"visible": true, "unisolate": true})).unwrap();
    let created = h.app.run("component.create", json!({"name":"Empty","grounded":false})).unwrap();
    let (empty, empty_component) = (created["occurrence"].as_u64().unwrap(), created["component"].as_u64().unwrap());
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let items = context_menu::items(&h.app, &Target::Occurrence { path: vec![empty] });
    assert!(items.iter().find(|i| i.id == "ui.zoomTo").is_some_and(|z| !z.enabled));
    let isolate = items.iter().find(|i| i.id == "ui.isolateOccurrence").expect("an empty placement's Isolate");
    assert!(isolate.enabled);
    assert_eq!(isolate.params.as_ref().unwrap()["path"], json!([empty]));
    // The component's own menu isolates the same placement.
    let of_component = context_menu::items(&h.app, &Target::Component { id: empty_component });
    let same = of_component.iter().find(|i| i.id == "ui.isolateOccurrence").expect("an empty component's Isolate");
    assert_eq!(same.params.as_ref().unwrap()["path"], json!([empty]));

    // It hides every other placement and keeps the empty one; Exit Isolation brings them back.
    let others = [vec![b_occurrence], vec![a["occurrence"].as_u64().unwrap()]];
    context_menu::run_item(&mut h.app, isolate, egui::Pos2::ZERO);
    assert!(h.app.session.visibility.before_isolate.is_some(), "isolated");
    assert!(!h.app.session.occurrence_hidden(&[empty]), "the empty part stays");
    assert!(others.iter().all(|path| h.app.session.occurrence_hidden(path)), "the others are hidden");
    h.app.run("browser.unisolate", json!({})).unwrap();
    assert!(others.iter().all(|path| !h.app.session.occurrence_hidden(path)), "and back");

    // A second placement of the empty part isolates itself, not the first; with both selected,
    // either row's Isolate keeps both.
    let second = h.app.run("occurrence.copy", json!({"occurrence": empty, "translate": [30, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let isolate_of = |h: &Harness, path: &[u64]| {
        let items = context_menu::items(&h.app, &Target::Occurrence { path: path.to_vec() });
        items.iter().find(|i| i.id == "ui.isolateOccurrence").expect("Isolate").params.clone().unwrap()
    };
    assert_eq!(isolate_of(&h, &[second])["path"], json!([second]));
    assert_eq!(isolate_of(&h, &[empty])["path"], json!([empty]));
    h.app.session.selection = vec![Sel::Occurrence { path: vec![empty] }, Sel::Occurrence { path: vec![second] }];
    assert_eq!(isolate_of(&h, &[second])["paths"], json!([[empty], [second]]));

    // The key does the same on the selected placement.
    h.app.session.selection = vec![Sel::Occurrence { path: vec![empty] }];
    h.app.run("browser.isolate", json!({})).unwrap();
    assert!(!h.app.session.occurrence_hidden(&[empty]) && others.iter().all(|path| h.app.session.occurrence_hidden(path)));
}

/// Left and Right in the Browser go out of and into a placement, as in a file tree: on the open
/// part Left first closes it, then selects the assembly holding it; Left again closes the assembly,
/// Right opens it and Right again goes in to its first row, the Origin folder, which selects
/// nothing. Down goes on to the part, and Left comes out to the assembly once more. From the
/// closed assembly Left goes on out to the design's own row, which picks the design.
#[test]
fn left_goes_out_to_the_assembly_holding_a_part_and_right_goes_back_in() {
    let mut h = Harness::new();
    h.app.preferences.browser_components_open = true;
    h.app.preferences.navigation.look_at_anim = false;
    let outer = h.app.run("component.create", json!({"name":"Assembly"})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.frames(3);
    let key = |h: &mut Harness, key: &str| {
        h.step(&json!({"key": key})).unwrap();
        h.frames(2);
    };
    let assembly = vec![Sel::Occurrence { path: vec![outer] }];
    click(&mut h, &[outer, inner], "row");
    let part = vec![Sel::Occurrence { path: vec![outer, inner] }];
    assert_eq!(h.app.session.selection, part);
    assert!(!h.app.tree.collapsed.contains(&super::occurrence_key(&[outer, inner])), "the part starts open");
    key(&mut h, "ArrowLeft");
    assert!(h.app.tree.collapsed.contains(&super::occurrence_key(&[outer, inner])), "Left closes the open part first");
    assert_eq!(h.app.session.selection, part);
    key(&mut h, "ArrowLeft");
    assert_eq!(h.app.session.selection, assembly, "then goes out to the assembly");
    key(&mut h, "ArrowLeft");
    assert!(crate::scenario::handle_at(&format!("row:occurrence:{outer}/{inner}")).is_none(), "Left closes it: the part's row is hidden");
    assert_eq!(h.app.session.selection, assembly, "closing keeps the selection");
    key(&mut h, "ArrowRight");
    assert!(crate::scenario::handle_at(&format!("row:occurrence:{outer}/{inner}")).is_some(), "Right opens it");
    key(&mut h, "ArrowRight");
    assert_eq!(h.app.session.selection, assembly, "Right goes in to the Origin folder, which selects nothing");
    key(&mut h, "ArrowDown");
    assert_eq!(h.app.session.selection, part, "Down goes on from the folder to the part");
    key(&mut h, "ArrowLeft");
    assert_eq!(h.app.session.selection, assembly, "and Left comes out again");
    key(&mut h, "ArrowLeft");
    assert!(crate::scenario::handle_at(&format!("row:occurrence:{outer}/{inner}")).is_none(), "Left closes the assembly");
    key(&mut h, "ArrowLeft");
    assert_eq!(h.app.tree.picked_components, [0], "out to the design's row, which picks the design as a click does");
    assert!(h.app.session.selection.is_empty());
    assert!(crate::scenario::handle_at(&format!("row:occurrence:{outer}")).is_some(), "the design's row stays open");
}

/// Left from a body goes out to the folder holding it and stops there, so the folder can be closed
/// with Left again; the selection stays on the body until Left goes on out to the part.
#[test]
fn left_from_a_body_stops_on_its_folder_and_closes_it() {
    let mut h = Harness::new();
    h.app.preferences.browser_components_open = true;
    h.app.preferences.navigation.look_at_anim = false;
    let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[20,0,0]})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.frames(3);
    let key = |h: &mut Harness, key: &str| {
        h.step(&json!({"key": key})).unwrap();
        h.frames(2);
    };
    assert!(crate::scenario::handle_at("row:Body2").is_some(), "the second body's row is shown");
    h.step(&json!({"click": {"handle": "row:Body2"}})).unwrap();
    h.frames(2);
    let body = h.app.session.selection.clone();
    assert_eq!(body.len(), 1, "one body selected: {body:?}");
    key(&mut h, "ArrowLeft");
    assert_eq!(h.app.session.selection, body, "on the Bodies folder the body stays selected");
    key(&mut h, "ArrowLeft");
    assert!(crate::scenario::handle_at("row:Body2").is_none(), "Left again closes the folder");
    assert_eq!(h.app.session.selection, body);
    key(&mut h, "ArrowLeft");
    assert_eq!(h.app.session.selection, vec![Sel::Occurrence { path: vec![part] }], "then goes out to the part");
}

/// An arrow key with Cmd/Ctrl held lands on a row as a plain key does: back on the design's row,
/// picked already, it keeps it picked, where a Ctrl click would unpick it.
#[test]
fn ctrl_with_an_arrow_key_never_unpicks_the_row_it_lands_on() {
    let mut h = Harness::new();
    h.app.preferences.browser_components_open = true;
    h.app.preferences.navigation.look_at_anim = false;
    let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.frames(3);
    let key = |h: &mut Harness, key: &str, ctrl: bool| {
        h.step(&json!({"key": key, "ctrl": ctrl, "cmd": ctrl})).unwrap();
        h.frames(2);
    };
    click(&mut h, &[part], "row");
    key(&mut h, "ArrowLeft", false);
    key(&mut h, "ArrowLeft", false);
    assert_eq!(h.app.tree.picked_components, [0], "out to the design's row");
    // The Browser takes the keys with Ctrl held: Ctrl+Up back onto the row picks it.
    key(&mut h, "ArrowDown", true);
    h.app.tree.picked_components.clear();
    key(&mut h, "ArrowUp", true);
    assert_eq!(h.app.tree.picked_components, [0], "Ctrl+Up picks the design's row");
    key(&mut h, "ArrowDown", true);
    key(&mut h, "ArrowUp", true);
    assert_eq!(h.app.tree.picked_components, [0], "Ctrl+Up back onto it keeps it picked");
}

/// #29270: a part's origin axis, picked by its Browser row while the part's Origin folder is off
/// (as it is by default), drives the sketch Mirror, the sketch Rectangular Pattern and the
/// Rectangular Pattern of bodies. The part is turned a quarter about Z, so its X axis runs along
/// the world's Y and the sketch's own x.
#[test]
fn a_parts_hidden_origin_axis_mirrors_and_patterns() {
    use crate::dialogs::apply_commands;
    let mut h = Harness::new();
    let created = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[60,40,0],"axis":[0,0,1],"angle":"90 deg"})).unwrap();
    h.frames(2);
    assert!(h.app.session.visibility.shown_component_origins.is_empty(), "the part's Origin is off");
    let axis = |item: &str| Sel::Axis { name: solidcraft_engine::origins::key(&[occurrence], item), feature: None };
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,3],[15,8]],"ids":["source"]})).unwrap();
    let source = Sel::SketchCurve { id: "source".into(), sketch: None };
    let picked = |h: &mut Harness, command: &str, items: Vec<Vec<Sel>>| {
        h.app.start(command);
        h.frames(1);
        let d = h.app.dialog.as_mut().expect("the dialog");
        for (input, items) in d.inputs.iter_mut().zip(items) {
            input.items = items;
        }
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
        h.app.dialog = None;
        commands
    };
    // Mirror about the part's Y axis: the command brings it into the sketch.
    let (command, params) = picked(&mut h, "sketch.mirror", vec![vec![source.clone()], vec![axis("Y")]]).unwrap().remove(0);
    assert_eq!((command.as_str(), &params["line"]), ("sketch.mirror", &json!({"axis": solidcraft_engine::origins::key(&[occurrence], "Y")})));
    let out = h.app.run(&command, params).unwrap();
    assert_eq!(out["curves"].as_array().map(Vec::len), Some(1), "{out}");
    // The sketch pattern along the part's X axis: the sketch's own x.
    let (command, params) = picked(&mut h, "sketch.pattern.rectangular", vec![vec![source], vec![axis("X")]]).unwrap().remove(0);
    assert_eq!(command, "sketch.pattern.rectangular");
    let dir = params["dir"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    assert!((dir[0] - 1.0).abs() < 1e-9 && dir[1].abs() < 1e-9, "{params}");
    h.app.run("sketch.finish", json!({})).unwrap();
    // The bodies' pattern along the part's X axis: the world's Y.
    let body = h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap()["bodies"][0].as_str().unwrap().to_string();
    let (command, params) = picked(&mut h, "solid.pattern.rectangular", vec![vec![Sel::Body { name: body }], vec![axis("X")]]).unwrap().remove(0);
    assert_eq!(command, "solid.pattern.rectangular");
    let dir = params["dir1"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    assert!(dir[0].abs() < 1e-9 && (dir[1] - 1.0).abs() < 1e-9 && dir[2].abs() < 1e-9, "{params}");
    assert!(h.app.session.visibility.shown_component_origins.is_empty(), "the folder stays off");
}
