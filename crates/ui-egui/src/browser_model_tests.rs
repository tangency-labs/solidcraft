use std::sync::Arc;

use serde_json::json;
use solidcraft_engine::Sel;

use crate::scenario::Harness;
use crate::test_support::{click, component_box as fixture};

#[test]
fn navigating_and_selecting_reuse_placements_but_rows_read_live_view_state() {
    let (mut h, component, occurrence) = fixture();
    let first = super::model_placement(&mut h.app, &[occurrence]).unwrap();
    h.app.cam.yaw += 0.25;
    h.app.run("select.set", json!({"items":[Sel::Body{name:"Body1".into()}]})).unwrap();
    h.app.session.visibility.hidden_bodies.push("Body1".into());
    h.app.session.visibility.locked_bodies.push("Body1".into());
    let after = super::model_placement(&mut h.app, &[occurrence]).unwrap();
    assert!(Arc::ptr_eq(&first, &after), "view-only changes resolved the same placement again");
    let rows = super::entries(&h.app, component, "bodies");
    assert_eq!(rows.len(), 1);
    assert!(rows[0].selected && rows[0].locked && !rows[0].visible);
    h.frames(2);
    assert!(Arc::ptr_eq(&after, &super::model_placement(&mut h.app, &[occurrence]).unwrap()));
}

/// The component rows' defect tips are worded in the interface language: changing it alone
/// words them again.
#[test]
fn a_language_change_words_the_cached_defect_tips_again() {
    let (h, _, _) = fixture();
    let mut cache = super::cache::Cache::default();
    let sentinel = crate::ui_kit::StatusTip { head: "stale".into(), error: None, warning: None, tail: String::new() };
    {
        let _en = solidcraft_ui_text::scope("en");
        cache.prepare(&h.app);
        cache.defects.insert(u64::MAX, sentinel);
        cache.prepare(&h.app);
        assert!(cache.defects.contains_key(&u64::MAX), "nothing changed: the cache is kept");
    }
    let _ja = solidcraft_ui_text::scope("ja");
    cache.prepare(&h.app);
    assert!(!cache.defects.contains_key(&u64::MAX), "a new language words the tips again");
}

#[test]
fn pending_and_reverted_moves_replace_cached_transforms() {
    let (mut h, _, occurrence) = fixture();
    let first = super::model_placement(&mut h.app, &[occurrence]).unwrap();
    rows_find_what_the_session_finds(&mut h);
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[20,0,0],"capture":false})).unwrap();
    let moved = super::model_placement(&mut h.app, &[occurrence]).unwrap();
    assert!(!Arc::ptr_eq(&first, &moved));
    assert!((solidcraft_engine::doc::apply_point(&moved.world, cad_values::Vec3::ZERO).x - 20.0).abs() < 1e-9);
    rows_find_what_the_session_finds(&mut h);
    h.app.run("component.revert_position", json!({"occurrences":[occurrence]})).unwrap();
    let reverted = super::model_placement(&mut h.app, &[occurrence]).unwrap();
    assert!(!Arc::ptr_eq(&moved, &reverted));
    assert_eq!(first.world, reverted.world);
    rows_find_what_the_session_finds(&mut h);
}

/// #14850: what the Browser's model gives the feature rows is what the session itself gives:
/// each feature's place, mark and bodies (in each placement, and in every one), each component's
/// History rows, and each folded folder's worst mark and its message.
fn rows_find_what_the_session_finds(h: &mut crate::scenario::Harness) {
    use std::collections::BTreeSet;
    super::prepare_model(&mut h.app);
    let app = &mut h.app;
    let doc = app.session.doc.clone();
    let mut placements: Vec<Option<(u64, Vec<u64>)>> = vec![Some((0, Vec::new())), None];
    placements.extend(doc.placements().into_iter().map(|(component, path, _)| Some((component, path))));
    for feature in &doc.features {
        let id = feature.id;
        let model = app.tree.model.as_ref().unwrap();
        assert_eq!(model.position(&app.session, id), doc.feature_index(id), "{}", feature.name);
        assert_eq!(model.status(app, id), crate::timeline::feature_status(app, id), "{}", feature.name);
        for placement in &placements {
            let placement = placement.as_ref().map(|(component, path)| (*component, path.as_slice()));
            let made = app.session.feature_bodies(&[id], placement);
            assert_eq!(app.tree.model.as_mut().unwrap().feature_bodies(id, placement), made.as_slice(), "{} in {placement:?}", feature.name);
        }
    }
    let components: BTreeSet<u64> = doc.features.iter().map(|f| f.component).chain([0]).collect();
    for component in components {
        let model = app.tree.model.as_ref().unwrap();
        let listed: Vec<usize> = doc.features.iter().enumerate().filter(|(_, f)| f.component == component).map(|(i, _)| i).collect();
        assert_eq!(model.history_features(&app.session, component), listed.as_slice(), "component {component}");
        for history in [false, true] {
            let ids: Vec<u64> = doc
                .features
                .iter()
                .filter(|f| f.component == component && (history || !matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })))
                .map(|f| f.id)
                .collect();
            let worst = model.folder_status(app, component, history);
            let mark = (worst.map(|(status, _)| status), worst.and_then(|(_, id)| crate::timeline::feature_tip(app, id)));
            assert_eq!(mark, crate::timeline::worst_status(app, &ids), "component {component}, history {history}");
        }
    }
}

#[test]
fn feature_indices_follow_component_edits_and_undo() {
    let (mut h, component, occurrence) = fixture();
    super::prepare_model(&mut h.app);
    assert!(super::model_feature_indices(&h.app, 0, true).is_empty());
    rows_find_what_the_session_finds(&mut h);
    h.app.run("sketch.create", json!({"plane":"XY", "name":"Root sketch"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    super::prepare_model(&mut h.app);
    assert_eq!(super::entries(&h.app, 0, "sketches")[0].label, "Root sketch");
    assert!(super::entries(&h.app, component, "sketches").is_empty());
    rows_find_what_the_session_finds(&mut h);
    h.app.run("component.activate", json!({"component":component})).unwrap();
    h.app.run("sketch.create", json!({"plane":"YZ", "name":"Part sketch"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    super::prepare_model(&mut h.app);
    assert_eq!(super::entries(&h.app, component, "sketches")[0].label, "Part sketch");
    assert_eq!(super::entries(&h.app, 0, "sketches").len(), 1);
    rows_find_what_the_session_finds(&mut h);
    h.app.run("edit.undo", json!({})).unwrap();
    super::prepare_model(&mut h.app);
    assert!(super::entries(&h.app, component, "sketches").is_empty());
    assert_eq!(super::entries(&h.app, 0, "sketches").len(), 1);
    rows_find_what_the_session_finds(&mut h);

    // #14850: a box made in the design and one more in the part, placed twice, then rolled back,
    // suppressed, and with results changed in place.
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let plate = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":component})).unwrap();
    h.app.run("solid.box", json!({"length":4,"width":4,"height":4,"corner":[20,0,0],"body_name":"Lug"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("occurrence.copy", json!({"occurrence":occurrence,"translate":[50,0,0]})).unwrap();
    rows_find_what_the_session_finds(&mut h);
    h.app.run("timeline.roll_to", json!({"position":1})).unwrap();
    rows_find_what_the_session_finds(&mut h);
    h.app.run("timeline.roll_to", json!({})).unwrap();
    h.app.run("timeline.suppress", json!({"feature":plate,"suppressed":true})).unwrap();
    rows_find_what_the_session_finds(&mut h);
    h.app.run("timeline.suppress", json!({"feature":plate,"suppressed":false})).unwrap();
    rows_find_what_the_session_finds(&mut h);
    // In place, with the same model, which found the results already: an error and a warning
    // set, and two results swapped, so their places are no longer where the model found them.
    let results = &mut h.app.session.model.results;
    assert!(results.len() > 2, "the last result, which holds the model's state, stays where it is");
    results.iter_mut().find(|r| r.id == plate).unwrap().error = Some("the blend is larger than the neighbouring faces".into());
    results[0].warning = Some("edge 3 no longer exists; using the edge at the picked point".into());
    results.swap(0, 1);
    rows_find_what_the_session_finds(&mut h);
    assert!(h.app.tree.model.as_ref().unwrap().matches(&h.app.session), "the same model read the results changed in place");
}

#[test]
fn body_index_and_placements_follow_geometry_undo_and_document_identity() {
    let (mut h, component, occurrence) = fixture();
    let first = super::model_placement(&mut h.app, &[occurrence]).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"occurrence":occurrence,"translate":[50,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let second = super::model_placement(&mut h.app, &[copy]).unwrap();
    assert_ne!(first.path, second.path);
    assert_ne!(first.bodies[0].world, second.bodies[0].world);
    assert_eq!(super::model_children(&h.app, 0), [occurrence, copy]);
    h.app.run("component.activate", json!({"component":component})).unwrap();
    h.app.run("solid.box", json!({"length":2,"width":2,"height":2,"corner":[20,0,0]})).unwrap();
    let changed = super::model_placement(&mut h.app, &[occurrence]).unwrap();
    assert_eq!(changed.bodies.len(), 2);
    assert_eq!(super::entries(&h.app, component, "bodies").len(), 2);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(super::model_placement(&mut h.app, &[occurrence]).unwrap().bodies.len(), 1);
    assert_eq!(super::entries(&h.app, component, "bodies").len(), 1);
    // A separate session can have the same revision and the same occurrence ids.
    h.app.session = solidcraft_engine::Session::default();
    assert!(super::model_placement(&mut h.app, &[occurrence]).is_none());
    assert!(super::model_children(&h.app, 0).is_empty());
    assert!(super::entries(&h.app, component, "bodies").is_empty());
}

/// #3005: a face picked in the viewport, on the second placement of a part whose rows are
/// closed: that placement opens down to its body's row (which the browser lights for the pick,
/// #3009); the first placement stays closed.
#[test]
fn a_face_picked_in_the_viewport_opens_the_browser_to_its_placements_body() {
    let (mut h, _, occurrence) = fixture();
    let copy = h.app.run("occurrence.copy", json!({"occurrence":occurrence,"translate":[50,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let first = super::model_placement(&mut h.app, &[occurrence]).unwrap().bodies[0].world.clone();
    let second = super::model_placement(&mut h.app, &[copy]).unwrap().bodies[0].world.clone();
    h.app.ui.show_browser = true;
    let (one, two) = (super::occurrence_key(&[occurrence]), super::occurrence_key(&[copy]));
    h.app.tree.collapsed.extend([one.clone(), two.clone(), format!("{two}/bodies")]);
    h.frames(2);
    assert!(
        !h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{second}")),
        "the body's row is closed away"
    );
    let face = Sel::Face { body: second.clone(), index: 0, point: cad_values::Vec3::new(55.0, 5.0, 10.0) };
    crate::viewport::select(&mut h.app, Some(face), false, false);
    assert_eq!(h.app.tree.reveal.as_deref(), Some(second.as_str()));
    h.frames(2);
    assert!(h.app.tree.reveal.is_none(), "revealed");
    assert!(!h.app.tree.collapsed.contains(&two) && !h.app.tree.collapsed.contains(&format!("{two}/bodies")));
    assert!(h.app.tree.collapsed.contains(&one), "the other placement stays as it was");
    assert!(
        h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{second}")),
        "the row is drawn"
    );
    assert!(
        !h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{first}")),
        "the other placement's row stays closed away"
    );
}

/// #42105: with "Open rows to what is picked in the view" off in the Browser's ⋯ menu, a face or a
/// component picked in the view leaves every row as it was, closed or open, and nothing scrolls. The
/// closed placement that holds the pick is marked, and Find in Browser still opens it.
#[test]
fn a_pick_in_the_viewport_leaves_the_rows_when_the_option_is_off() {
    let (mut h, _, occurrence) = fixture();
    let copy = h.app.run("occurrence.copy", json!({"occurrence":occurrence,"translate":[50,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let second = super::model_placement(&mut h.app, &[copy]).unwrap().bodies[0].world.clone();
    h.app.ui.show_browser = true;
    let (one, two) = (super::occurrence_key(&[occurrence]), super::occurrence_key(&[copy]));
    super::set_open(&mut h.app, &one, true, true);
    super::set_open(&mut h.app, &two, true, false);
    let toggle = |h: &Harness| super::menu_toggles(&h.app).into_iter().find(|(id, ..)| *id == "open-to-pick").unwrap();
    assert_eq!(toggle(&h), ("open-to-pick", "prefs.browser_open_to_pick", true), "on by default, as before");
    super::menu_action(&mut h.app, "open-to-pick").unwrap();
    assert!(!toggle(&h).2 && !h.app.preferences.browser_open_to_pick, "a click turns it off");
    h.frames(2);
    let drawn = |h: &Harness| h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.clone();
    let rows = drawn(&h);
    assert!(!rows.contains(&format!("b:{second}")), "the second placement is closed");

    let face = Sel::Face { body: second.clone(), index: 0, point: cad_values::Vec3::new(55.0, 5.0, 10.0) };
    for pick in [face, Sel::Occurrence { path: vec![copy] }] {
        crate::viewport::select(&mut h.app, Some(pick.clone()), false, false);
        assert_eq!(h.app.session.selection, std::slice::from_ref(&pick), "picked all the same");
        assert!(h.app.tree.reveal.is_none() && h.app.tree.reveal_occurrence.is_none(), "nothing to scroll to: {pick:?}");
        h.frames(3);
        assert_eq!(drawn(&h), rows, "the rows stay as they were: {pick:?}");
    }
    // The row that holds a picked face's body is marked, closed as it is.
    let face = Sel::Face { body: second.clone(), index: 0, point: cad_values::Vec3::new(55.0, 5.0, 10.0) };
    crate::viewport::select(&mut h.app, Some(face), false, false);
    h.frames(2);
    assert!(super::Lit::of(&mut h.app).paths.contains(&vec![copy]), "the closed placement is marked");

    super::reveal_body(&mut h.app, &second);
    h.frames(3);
    assert!(drawn(&h).contains(&format!("b:{second}")), "Find in Browser opens it");
}

/// #8768: by default the Browser's folders start open, as before, and placements as "Components
/// start open" says (#9274): with it on, a placement lists its body at once. Browser rows start
/// closed (Preferences › Layout) closes the rows nobody opened, placements too whatever
/// "Components start open" says, and turning it off again opens them.
#[test]
fn browser_rows_start_closed_closes_placements_even_with_components_start_open() {
    let (mut h, _, occurrence) = fixture();
    assert!(!h.app.preferences.browser_rows_start_closed, "off by default");
    assert_eq!(h.call("ui.prefs", json!({"browser_components_open": true}))["ok"], true);
    let body = super::model_placement(&mut h.app, &[occurrence]).unwrap().bodies[0].world.clone();
    let row = format!("b:{body}");
    h.app.ui.show_browser = true;
    h.frames(2);
    assert!(
        h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&row),
        "the placement starts open and lists its body"
    );
    assert_eq!(h.call("ui.prefs", json!({"browser_rows_start_closed": true}))["ok"], true);
    h.frames(2);
    assert!(
        !h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&row),
        "with the preference on, the placement starts closed"
    );
    assert_eq!(h.call("ui.prefs", json!({"browser_rows_start_closed": false}))["ok"], true);
    h.frames(2);
    assert!(h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&row), "off again, it is open again");
}

/// #25420: enabling "Browser rows start closed" keeps initial rows collapsed without disabling 3D
/// viewport selection reveal (`reveal_pick`) or ancestor highlighting (`Lit::of`).
#[test]
fn a_pick_in_the_viewport_reveals_its_body_even_while_rows_start_closed() {
    let (mut h, _, occurrence) = fixture();
    assert_eq!(h.call("ui.prefs", json!({"browser_rows_start_closed": true}))["ok"], true);
    let copy = h.app.run("occurrence.copy", json!({"occurrence":occurrence,"translate":[50,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let first = super::model_placement(&mut h.app, &[occurrence]).unwrap().bodies[0].world.clone();
    let second = super::model_placement(&mut h.app, &[copy]).unwrap().bodies[0].world.clone();
    h.app.ui.show_browser = true;
    h.frames(2);
    assert!(!super::is_open(&h.app, &super::occurrence_key(&[occurrence]), false), "first placement starts closed");
    assert!(!super::is_open(&h.app, &super::occurrence_key(&[copy]), false), "second placement starts closed");

    let point = cad_values::Vec3::new(55.0, 5.0, 10.0);
    crate::viewport::select(&mut h.app, Some(Sel::Face { body: second.clone(), index: 0, point }), false, false);
    assert_eq!(h.app.tree.reveal.as_deref(), Some(second.as_str()), "3D pick schedules reveal");
    h.frames(3);
    assert!(h.app.tree.reveal.is_none(), "the revealed body row was drawn and scrolled to");
    let order = &h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order;
    assert!(order.contains(&format!("b:{second}")), "picked body is revealed in the Browser");
    assert!(!order.contains(&format!("b:{first}")), "other placements remain closed");
    h.app.viewport.hover = None;
    assert_eq!(super::Lit::of(&mut h.app).paths, [vec![copy]], "ancestor placement is marked");
}

/// #8768: while the Browser's rows start closed, a new design's Bodies and Sketches folders list
/// nothing until their arrow opens them, and Find in Browser opens the Bodies folder that holds
/// the body it finds.
#[test]
fn with_rows_starting_closed_a_designs_folders_open_with_their_arrow_or_find_in_browser() {
    let mut h = crate::scenario::Harness::new();
    assert_eq!(h.call("ui.prefs", json!({"browser_rows_start_closed": true}))["ok"], true);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Sketch1"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
    h.app.ui.show_browser = true;
    h.frames(2);
    let drawn = |label: &str| super::drawn_rows().iter().any(|row| row.0 == label);
    let body_row = "b:Block".to_string();
    assert!(drawn("Bodies") && drawn("Sketches"), "the folders are listed");
    assert!(!super::is_open(&h.app, "c0/bodies", false) && !super::is_open(&h.app, "c0/sketches", false));
    assert!(
        !h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&body_row),
        "the body's row is closed away"
    );
    assert!(!drawn("Sketch1"), "so is the sketch's");
    click(&mut h, "fold:Sketches");
    h.frames(1);
    assert!(drawn("Sketch1"), "the arrow opens the Sketches folder");
    assert!(
        !h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&body_row),
        "the Bodies folder stays closed"
    );

    crate::context_menu::run_item(&mut h.app, &crate::ui_kit::Item::action("ui.findBrowser", "", "").with(json!({"body":"Block"})), egui::Pos2::ZERO);
    h.frames(2);
    assert!(super::is_open(&h.app, "c0/bodies", false), "Find in Browser opens the Bodies folder");
    assert!(
        h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&body_row) && h.app.tree.reveal.is_none(),
        "and scrolls to the body's row"
    );
}

/// Hovering a placement row lights its whole subtree: the subtree is walked once per model, not
/// on every frame the pointer stays on the row (#3892: a nested STEP assembly cost a frame per
/// thousand placements while the pointer was over the tree, even with the rows collapsed).
#[test]
fn hovering_a_collapsed_nested_placement_walks_its_subtree_once() {
    let mut h = crate::scenario::Harness::new();
    let sub = h.app.run("component.create", json!({"name":"Sub"})).unwrap();
    let (sub_component, sub_occurrence) = (sub["component"].as_u64().unwrap(), sub["occurrence"].as_u64().unwrap());
    let leaf = h.app.run("component.create", json!({"name":"Leaf"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("component.activate", json!({"component":sub_component})).unwrap();
    for i in 1..6 {
        h.app.run("occurrence.copy", json!({"component":leaf,"translate":[i as f64 * 20.0, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("occurrence.copy", json!({"component":sub_component,"translate":[0, 40, 0]})).unwrap();
    let path = vec![sub_occurrence];
    h.app.tree.collapsed.insert(super::occurrence_key(&path));
    h.frames(3);
    let at = crate::scenario::handle_at(&format!("row:occurrence:{sub_occurrence}")).unwrap();
    h.call("ui.move", json!({"x":at.x,"y":at.y}));
    let walked = h.app.session.occurrence_bodies_shared(&path, true).unwrap();
    assert_eq!(walked.len(), 6, "{walked:?}");
    assert_eq!(h.app.viewport.hover_bodies, walked.to_vec(), "the row lights its placement's bodies and every one below it");
    h.frames(10);
    assert_eq!(h.app.viewport.hover_bodies, walked.to_vec());
    assert!(Arc::ptr_eq(&walked, &h.app.session.occurrence_bodies_shared(&path, true).unwrap()), "frames on the same row walk nothing again");
    // An edit is a new model: the row lights the subtree that is there now.
    h.app.run("component.activate", json!({"component":sub_component})).unwrap();
    h.app.run("occurrence.copy", json!({"component":leaf,"translate":[0, 80, 0]})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.call("ui.move", json!({"x":at.x,"y":at.y + 1.0}));
    assert_eq!(h.app.viewport.hover_bodies.len(), 7);
}

/// An open curve turned round is a surface body and the Bodies folder shows it as one, and so is
/// a closed profile turned all the way round (#21969: a surface operation's result is a surface,
/// closed or not); a box is a solid.
#[test]
fn bodies_folder_tells_surfaces_from_solids() {
    let mut h = crate::scenario::Harness::new();
    let mut run = |id: &str, p: serde_json::Value| {
        h.app.run(id, p).unwrap();
    };
    run("sketch.create", json!({"plane":"XY", "name":"S"}));
    run("sketch.line", json!({"points":[[3, 0], [3, 4]], "ids":["side"]}));
    run("sketch.rectangle.two_point", json!({"p0":[5, 0], "p1":[7, 3]}));
    run("sketch.finish", json!({}));
    run("surface.revolve", json!({"sketch":"S", "curves":["side"], "axis":"y", "body_name":"Tube"}));
    run("surface.revolve", json!({"sketch":"S", "profiles":[0], "axis":"y", "body_name":"Ring"}));
    run("solid.box", json!({"length":2, "width":2, "height":2, "corner":[20, 0, 0]}));
    super::prepare_model(&mut h.app);
    let icons: Vec<(String, &str)> = super::entries(&h.app, 0, "bodies").into_iter().map(|e| (e.key, e.icon)).collect();
    assert_eq!(icons.len(), 3, "{icons:?}");
    assert_eq!(icons[..2], [("Tube".to_string(), "surface"), ("Ring".to_string(), "surface")]);
    assert_eq!(icons[2].1, "body", "the box is a solid");
}

#[test]
fn swap_visibility_keeps_sketch_rows_and_viewport_in_step() {
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name":"Part"})).unwrap();
    let component = part["component"].as_u64().unwrap();
    let own = part["occurrence"].as_u64().unwrap();
    let mut sketches = Vec::new();
    for x in [0, 10] {
        sketches.push(h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap());
        h.app.run("sketch.point", json!({"point":[x, 1]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"occurrence":own,"translate":[36,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("browser.visibility", json!({"items":[sketches[1]],"visible":false})).unwrap();
    h.app.run("browser.visibility", json!({"paths":[[own]],"visible":false})).unwrap();
    let rows = super::entries(&h.app, component, "sketches");
    h.app.run("browser.swap_visibility", json!({})).unwrap();
    assert_eq!(rows.len(), 2);
    let design = crate::context_menu::Target::Component { id: 0 };
    assert!(
        crate::context_menu::entries(&h.app, &design).iter().any(|item| {
            item.id == "browser.visibility" && item.params.as_ref().is_some_and(|p| p["folder"] == "sketches" && p["visible"] == true)
        })
    );
    let world = h.app.session.world_state().unwrap();
    for (row, &id) in rows.iter().zip(&sketches) {
        assert!(row.is_visible(&h.app, Some(&[own])));
        assert!(crate::viewport::visible_sketches(&h.app).contains(&id));
        let show_copy = id == sketches[1];
        assert_eq!(row.is_visible(&h.app, Some(&[copy])), show_copy);
        assert_eq!(!crate::viewport::sketch_copies_shown(&h.app, &world, id).is_empty(), show_copy);
    }
}

#[test]
fn construction_rows_include_points_and_axes() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("construct.point.vertex", json!({"point":{"point":[20,15,10]},"name":"Point1"})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,0,30]},"name":"Axis1"})).unwrap();
    for cached in [false, true] {
        if cached {
            super::prepare_model(&mut h.app);
        }
        let rows = super::entries(&h.app, 0, "construction");
        assert_eq!(rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Point1", "Axis1"]);
        for row in &rows {
            assert!(row.visible && row.sel.is_some() && row.target.is_some());
        }
    }
    let rows = super::entries(&h.app, 0, "construction");
    for row in &rows {
        super::pick_from_browser(&mut h.app, row.sel.clone().unwrap(), None);
        assert!(super::entries(&h.app, 0, "construction").iter().find(|r| r.label == row.label).unwrap().selected);
        let items = crate::context_menu::items(&h.app, row.target.as_ref().unwrap());
        for id in ["ui.rename", "ui.delete", "ui.editFeature", "ui.originPart"] {
            assert!(items.iter().any(|i| i.id == id), "{} lacks {id}", row.label);
        }
        assert!(!items.iter().any(|i| i.id == "sketch.create"));
    }
    h.app.session.visibility.hidden_origin.push("Point1".into());
    assert!(!super::entries(&h.app, 0, "construction")[0].visible);
    // The cached rows outlive a visibility change (Show/Hide Reference Geometry, #18131): their
    // eyes read the session, as a plane's does, not what the row held when it was built.
    h.app.session.visibility.hidden_origin.push("Axis1".into());
    for row in &rows {
        assert!(!row.is_visible(&h.app, None), "{} still shows an open eye", row.label);
    }
    h.app.session.visibility.hidden_origin.clear();
    for row in &rows {
        assert!(row.is_visible(&h.app, None), "{} still shows a closed eye", row.label);
    }
    h.app.run("selection.delete", json!({"items": rows.iter().map(|r| r.sel.clone().unwrap()).collect::<Vec<_>>()})).unwrap();
    super::prepare_model(&mut h.app);
    assert!(super::entries(&h.app, 0, "construction").is_empty());
}

#[test]
fn render_browser_swatch_resolves_face_body_component_then_physical_material() {
    let (mut h, component, _) = fixture();
    crate::render_workspace::enter(&mut h.app, true).unwrap();
    let swatch = |h: &crate::scenario::Harness| crate::render_workspace::scene::decoration(&h.app, &["Body1".into()]);
    h.app.run("material.assign", json!({"bodies":["Body1"],"material":"Brass"})).unwrap();
    assert_eq!(swatch(&h).name, "Brass");
    h.app.run("appearance.assign", json!({"components":[component.to_string()],"appearance":"ABS - Red"})).unwrap();
    assert_eq!(swatch(&h).name, "ABS - Red");
    h.app.run("appearance.assign", json!({"bodies":["Body1"],"appearance":"ABS - Blue"})).unwrap();
    assert_eq!(swatch(&h).name, "ABS - Blue");
    let point = cad_values::Vec3::new(0.0, 5.0, 5.0);
    h.app.run("appearance.assign", json!({"body":"Body1","faces":[point],"appearance":"ABS - Red"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let body = state.body("Body1").unwrap();
    let face = solidcraft_engine::doc::appearance::face_index_at(body, point).unwrap();
    h.app.run("select.set", json!({"items":[Sel::Face{body:"Body1".into(),index:face,point}]})).unwrap();
    let resolved = swatch(&h);
    assert_eq!(resolved.name, "ABS - Red");
    assert_eq!(resolved.swatch, Some(egui::Color32::from_rgb(196, 40, 40)));
    assert_eq!(resolved.count, "1 face");
    h.app.run("select.clear", json!({})).unwrap();
    assert_eq!(swatch(&h).name, "ABS - Blue");
}

fn body_names(app: &crate::SolveApp) -> Vec<String> {
    app.dialog
        .as_ref()
        .and_then(|d| d.inputs.first())
        .map(|i| {
            i.items
                .iter()
                .filter_map(|s| match s {
                    Sel::Body { name } => Some(name.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The bodies the open Move/Copy would move, a picked component's bodies included.
/// The bodies Move/Copy moves: those picked and those of the components picked (which move by
/// their placement), as its preview draws them moved.
fn move_bodies(app: &crate::SolveApp) -> Vec<String> {
    let Some(d) = app.dialog.as_ref() else { return Vec::new() };
    crate::dialogs::preview_commands(app, d)
        .ok()
        .and_then(|cmds| cmds.into_iter().find(|(id, _)| id == "solid.move"))
        .and_then(|(_, p)| p["bodies"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()))
        .unwrap_or_default()
}

fn two_bodies(h: &mut crate::scenario::Harness) {
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Left"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "body_name": "Right"})).unwrap();
}

fn open_move(h: &mut crate::scenario::Harness) {
    h.app.run("select.clear", json!({})).unwrap();
    h.app.tree.picked_components.clear();
    h.app.start("solid.move");
    assert!(h.app.dialog.is_some(), "Move/Copy opens");
    assert!(body_names(&h.app).is_empty(), "nothing was selected, so the body list starts empty");
}

/// #4771: with Move/Copy open, each body clicked in the browser joins the body list.
/// Ctrl-click toggles one body and leaves the others.
#[test]
fn browser_move_copy_takes_each_body_clicked_in_the_tree() {
    let mut h = crate::scenario::Harness::new();
    two_bodies(&mut h);
    open_move(&mut h);
    h.frames(2);
    click(&mut h, "row:Left");
    assert_eq!(body_names(&h.app), vec!["Left".to_string()]);
    h.step(&json!({"click": {"handle": "row:Right"}, "ctrl": true})).unwrap();
    h.frames(2);
    let names = body_names(&h.app);
    assert!(names.contains(&"Left".into()) && names.contains(&"Right".into()), "{names:?}");
    h.step(&json!({"click": {"handle": "row:Left"}, "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(body_names(&h.app), vec!["Right".to_string()]);
    assert!(h.app.session.selection.is_empty(), "the click fills the dialog and does not replace the selection");
}

/// #4771: one click on a body group, or on the Bodies folder, selects that whole set.
/// The fold arrow still collapses the row.
#[test]
fn browser_move_copy_takes_a_group_or_the_bodies_folder_in_one_click() {
    let mut h = crate::scenario::Harness::new();
    two_bodies(&mut h);
    let group = h.app.run("browser.group", json!({"component": 0, "folder": "bodies", "name": "Pair", "items": ["Left", "Right"]})).unwrap();
    let group = group["group"].as_u64().unwrap();
    open_move(&mut h);
    h.frames(2);
    click(&mut h, "row:Pair");
    let names = body_names(&h.app);
    assert!(names.contains(&"Left".into()) && names.contains(&"Right".into()), "{names:?}");
    assert!(!h.app.tree.collapsed.contains(&format!("c0/g{group}")), "the group label selects; it does not fold");
    click(&mut h, "row:Pair");
    assert!(body_names(&h.app).is_empty(), "clicking the group again clears those bodies");
    click(&mut h, "fold:Pair");
    assert!(h.app.tree.collapsed.contains(&format!("c0/g{group}")), "the arrow still folds the group");
    assert!(body_names(&h.app).is_empty());

    h.app.tree.collapsed.clear();
    h.frames(2);
    click(&mut h, "row:Bodies");
    let names = body_names(&h.app);
    assert!(names.contains(&"Left".into()) && names.contains(&"Right".into()), "{names:?}");
    assert!(!h.app.tree.collapsed.contains("c0/bodies"), "the Bodies label selects; it does not fold");
    click(&mut h, "fold:Bodies");
    assert!(h.app.tree.collapsed.contains("c0/bodies"));
}

/// #36443: Move/Copy in a body group's menu opens with every body of the group and of the groups
/// inside it, whatever was selected before.
#[test]
fn move_copy_in_a_body_groups_menu_takes_every_body_in_the_group() {
    use crate::context_menu::{Target, entries, run_item};
    use solidcraft_engine::doc::ids::ObjectId;
    let mut h = crate::scenario::Harness::new();
    two_bodies(&mut h);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "Other"})).unwrap();
    let mut group = |params: serde_json::Value| ObjectId::from_json(&h.app.run("browser.group", params).unwrap()["group"]).unwrap();
    let outer = group(json!({"component": 0, "folder": "bodies", "name": "Set", "items": ["Left"]}));
    group(json!({"component": 0, "folder": "bodies", "name": "Inner", "items": ["Right"], "parent": outer}));
    let empty = group(json!({"component": 0, "folder": "bodies", "name": "Empty", "items": []}));
    let item = |app: &crate::SolveApp, id| {
        entries(app, &Target::Group { id, scope: "c0".into() }).into_iter().find(|i| i.label == "Move/Copy").expect("the group's menu has Move/Copy")
    };

    h.app.run("select.set", json!({"items": [{"type": "body", "name": "Other"}]})).unwrap();
    let entry = item(&h.app, outer);
    assert!(entry.enabled);
    run_item(&mut h.app, &entry, egui::pos2(0.0, 0.0));
    assert_eq!(body_names(&h.app), ["Left", "Right"], "the group's bodies, and not the one selected before");
    h.app.dialog = None;

    // A component picked before lets go too: its bodies are not in the group.
    h.app.run("component.from_bodies", json!({"bodies": ["Other"]})).unwrap();
    let leg = h.app.session.doc.components.last().unwrap().id;
    assert!(!crate::browser::bodies_of_component(&h.app, leg).is_empty(), "the component has a body of its own");
    h.app.run("select.clear", json!({})).unwrap();
    h.app.tree.picked_components = vec![leg];
    let mut entry = item(&h.app, outer);
    run_item(&mut h.app, &entry, egui::pos2(0.0, 0.0));
    assert_eq!(move_bodies(&h.app), ["Left", "Right"], "the group's bodies, and not those of the component picked before");
    h.app.dialog = None;

    // A body's own menu still takes a component picked together with the body.
    h.app.run("select.set", json!({"items": [{"type": "body", "name": "Left"}]})).unwrap();
    h.app.tree.picked_components = vec![leg];
    let body = entries(&h.app, &Target::Body { name: "Left".into() }).into_iter().find(|i| i.label == "Move/Copy").unwrap();
    run_item(&mut h.app, &body, egui::pos2(0.0, 0.0));
    assert_eq!(move_bodies(&h.app).len(), 2, "the body and the component's body: {:?}", move_bodies(&h.app));
    h.app.dialog = None;

    // More bodies than a selection holds: Move/Copy says so and does not open on the old selection.
    h.app.run("select.set", json!({"items": [{"type": "body", "name": "Left"}]})).unwrap();
    entry.params = Some(json!({"bodies": vec!["Left"; 10_001]}));
    run_item(&mut h.app, &entry, egui::pos2(0.0, 0.0));
    assert!(h.app.dialog.is_none(), "nothing opens on a selection the group did not make");
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "and the refusal is shown");

    // A hidden group still moves; the menu is how its bodies are reached.
    h.app.run("browser.visibility", json!({"tree_folders": [format!("c0/g{outer}")], "visible": false})).unwrap();
    let entry = item(&h.app, outer);
    run_item(&mut h.app, &entry, egui::pos2(0.0, 0.0));
    assert_eq!(body_names(&h.app), ["Left", "Right"]);
    h.app.dialog = None;

    assert!(!item(&h.app, empty).enabled, "an empty group has nothing to move");
    h.app.session.visibility.locked_bodies.push("Right".into());
    assert!(!item(&h.app, outer).enabled, "a locked body keeps the set from moving, as for several selected bodies");
}

/// #4771: one click on a component adds every body it owns. The design row does the same.
#[test]
fn browser_move_copy_takes_a_component_clicked_in_the_tree() {
    let (mut h, _, occurrence) = fixture();
    let owned = h.app.session.occurrence_bodies(&[occurrence], true).unwrap();
    assert!(!owned.is_empty(), "the component has a body to move");
    open_move(&mut h);
    h.frames(2);
    click(&mut h, &format!("row:occurrence:{occurrence}"));
    assert_eq!(move_bodies(&h.app), owned, "the component's bodies are the Move/Copy selection");
    assert!(crate::dialogs_move::moving(&h.app).is_some(), "the open dialog stays and moves the component by its placement");

    h.app.dialog = None;
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(2);
    click(&mut h, "row:Untitled");
    assert_eq!(h.app.tree.picked_components, vec![0]);
    h.app.start("solid.move");
    let names = move_bodies(&h.app);
    assert!(names.iter().any(|n| owned.contains(n)), "Move/Copy starts from the component picked in the tree: {names:?}");
}

/// M and the Move/Copy command both start from a body that is already selected, and from a
/// component picked in the tree. One selected component placement still moves as a component.
#[test]
fn browser_move_copy_starts_from_the_selected_body_or_component() {
    let mut h = crate::scenario::Harness::new();
    two_bodies(&mut h);
    let both = json!({"items": [Sel::Body { name: "Left".into() }, Sel::Body { name: "Right".into() }]});
    h.app.run("select.set", both.clone()).unwrap();
    crate::keymap::press(&mut h.app, "M", false);
    let names = body_names(&h.app);
    assert!(names.contains(&"Left".into()) && names.contains(&"Right".into()), "M uses the selected bodies: {names:?}");
    // Starting the command takes the selection into the dialog, so the toolbar is tried
    // with the bodies selected again.
    h.app.dialog = None;
    h.app.run("select.set", both).unwrap();
    h.app.start("solid.move");
    let names = body_names(&h.app);
    assert!(names.contains(&"Left".into()) && names.contains(&"Right".into()), "the Move/Copy button uses the same selection: {names:?}");

    h.app.dialog = None;
    h.frames(2);
    click(&mut h, "row:Untitled");
    crate::keymap::press(&mut h.app, "M", false);
    let names = body_names(&h.app);
    assert!(names.contains(&"Left".into()) && names.contains(&"Right".into()), "M uses the component picked in the tree: {names:?}");

    let (mut placed, _, occurrence) = fixture();
    placed.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [occurrence]}]})).unwrap();
    crate::keymap::press(&mut placed.app, "M", false);
    assert_eq!(crate::dialogs_move::moving(&placed.app), Some(vec![occurrence]), "one selected component moves by its placement");
}

/// Shift-click adds every body between the two rows.
#[test]
fn browser_shift_click_adds_the_bodies_in_between_to_move_copy() {
    let mut h = crate::scenario::Harness::new();
    two_bodies(&mut h);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "Far"})).unwrap();
    open_move(&mut h);
    h.frames(2);
    h.step(&json!({"click": {"handle": "row:Left"}})).unwrap();
    h.frames(1);
    h.step(&json!({"click": {"handle": "row:Far"}, "shift": true})).unwrap();
    h.frames(1);
    let names = body_names(&h.app);
    assert!(names.contains(&"Left".into()) && names.contains(&"Right".into()) && names.contains(&"Far".into()), "{names:?}");
}

/// A canvas picked in the Browser is no part of the selection, so a click that picks something else
/// instead lets it go: Delete then takes what was clicked, and the canvas stays. A Ctrl-click adds
/// to it.
#[test]
fn a_click_on_anything_else_lets_go_of_a_canvas_picked_in_the_browser() {
    let bodies = |h: &Harness| h.app.session.world_state().unwrap().bodies.len();
    // What is clicked, how, and how many of the two bodies Delete then leaves.
    let clicks: [(&str, fn(&mut Harness), usize); 10] = [
        ("a row", |h| click(h, "row:Left"), 1),
        (
            "a right-click on a row",
            |h| {
                h.step(&json!({"click": {"handle": "row:Left"}, "button": "right"})).unwrap();
                h.frames(3);
                crate::context_menu::close(&mut h.app);
            },
            1,
        ),
        (
            "a range of rows",
            |h| {
                h.step(&json!({"click": {"handle": "row:Left"}, "ctrl": true})).unwrap();
                h.step(&json!({"click": {"handle": "row:Right"}, "shift": true})).unwrap();
                h.frames(3);
            },
            0,
        ),
        ("the design's row", |h| click(h, "row:Untitled"), 2),
        ("a plane's row", |h| super::pick_from_browser(&mut h.app, Sel::Plane { name: "XY".into(), feature: None }, None), 2),
        ("a body in the view", |h| crate::viewport::select(&mut h.app, Some(Sel::Body { name: "Left".into() }), false, false), 1),
        ("the empty view", |h| crate::viewport::select(&mut h.app, None, false, false), 2),
        ("a feature in the History bar", |h| click(h, "timeline:Left box"), 1),
        (
            "a range in the History bar",
            |h| {
                h.step(&json!({"click": {"handle": "timeline:Left box"}, "ctrl": true})).unwrap();
                h.step(&json!({"click": {"handle": "timeline:Right box"}, "shift": true})).unwrap();
                h.frames(3);
            },
            0,
        ),
        (
            "Escape",
            |h| {
                h.step(&json!({"key": "Escape"})).unwrap();
                h.frames(2);
            },
            2,
        ),
    ];
    let with_the_canvas_picked = || {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        for (name, x) in [("Left", 0), ("Right", 30)] {
            let feature = format!("{name} box");
            h.app
                .run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name, "name": feature}))
                .unwrap();
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(png.get_ref()), "width": 40, "name": "Photo"})).unwrap();
        h.frames(3);
        click(&mut h, "row:Photo");
        assert_eq!((h.app.tree.picked_canvases.len(), bodies(&h)), (1, 2));
        h
    };
    for (what, pick_instead, left) in clicks {
        let mut h = with_the_canvas_picked();
        pick_instead(&mut h);
        assert!(h.app.tree.picked_canvases.is_empty(), "{what}: the canvas is let go");
        crate::delete::delete_selection(&mut h.app);
        assert_eq!((h.app.session.doc.canvases.len(), bodies(&h)), (1, left), "{what}: Delete takes what was clicked, and leaves the canvas");
        let kept_right = h.app.session.world_state().unwrap().bodies.iter().any(|body| body.name == "Right");
        assert_eq!(kept_right, left > 0, "{what}: the body left is the one not clicked");
    }

    let mut h = with_the_canvas_picked();
    h.app.run("named_selection.save", json!({"name": "Kept", "items": [{"type": "body", "name": "Left"}]})).unwrap();
    super::apply_named_selection(&mut h.app, "Kept");
    assert!(h.app.tree.picked_canvases.is_empty(), "a named selection lets go too");

    // The other way round: a right-click on the canvas picks it alone.
    let mut h = with_the_canvas_picked();
    click(&mut h, "row:Left");
    h.step(&json!({"click": {"handle": "row:Photo"}, "button": "right"})).unwrap();
    h.frames(3);
    crate::context_menu::close(&mut h.app);
    crate::delete::delete_selection(&mut h.app);
    assert_eq!((h.app.session.doc.canvases.len(), bodies(&h)), (0, 2), "Delete takes the canvas right-clicked, not the body picked before");

    let mut h = with_the_canvas_picked();
    h.step(&json!({"click": {"handle": "row:Left"}, "ctrl": true})).unwrap();
    crate::delete::delete_selection(&mut h.app);
    assert_eq!((h.app.session.doc.canvases.len(), bodies(&h)), (0, 1), "a Ctrl-click adds to the canvas: Delete takes both");

    let mut h = with_the_canvas_picked();
    h.step(&json!({"click": {"handle": "timeline:Left box"}, "ctrl": true, "shift": true})).unwrap();
    crate::delete::delete_selection(&mut h.app);
    assert_eq!((h.app.session.doc.canvases.len(), bodies(&h)), (0, 1), "so does a first Ctrl+Shift-click in the History bar");

    let mut h = with_the_canvas_picked();
    super::pick_from_browser(&mut h.app, Sel::Plane { name: "XY".into(), feature: None }, Some(&super::How::Toggle));
    assert_eq!(h.app.tree.picked_canvases.len(), 1, "a Ctrl-click on a plane's row keeps the canvas too");
}

#[test]
fn split_body_browser_adds_another_plane_only_with_the_add_key() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Block".into() }];
    h.app.start("solid.split_body");
    let plane = |name: &str| Sel::Plane { name: name.into(), feature: None };
    super::pick_from_browser(&mut h.app, plane("XY"), Some(&super::How::Only));
    super::pick_from_browser(&mut h.app, plane("XZ"), Some(&super::How::Only));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, [plane("XZ")]);
    super::pick_from_browser(&mut h.app, plane("YZ"), Some(&super::How::Toggle));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, [plane("XZ"), plane("YZ")]);
}

/// #4452: Combine's active input takes the body, then the next one does. A browser click is the
/// same pick as a click in the view, so the first body is the target and the next is a tool.
#[test]
fn combine_takes_bodies_clicked_in_the_browser() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"})).unwrap();
    h.app.run("solid.box", json!({"corner": [10, 10, 10], "length": 20, "width": 20, "height": 20, "body_name": "Cutter"})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.combine");
    h.frames(2);
    h.step(&json!({"click": {"browser": "Block"}})).unwrap();
    h.frames(1);
    h.step(&json!({"click": {"browser": "Cutter"}})).unwrap();
    h.frames(1);
    let d = h.app.dialog.as_ref().expect("Combine stays open");
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Block".into() }], "target: {:?}", d.inputs);
    assert_eq!(d.inputs[1].items, vec![Sel::Body { name: "Cutter".into() }], "tools: {:?}", d.inputs);
    assert!(h.app.session.selection.is_empty(), "the browser click does not replace the selection");
}

/// With Move/Copy closed, a body click still selects that body, and a group or folder click
/// still folds.
#[test]
fn browser_rows_still_fold_or_select_when_move_copy_is_not_open() {
    let mut h = crate::scenario::Harness::new();
    two_bodies(&mut h);
    let group = h.app.run("browser.group", json!({"component": 0, "folder": "bodies", "name": "Pair", "items": ["Left", "Right"]})).unwrap();
    let group = group["group"].as_u64().unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(2);
    click(&mut h, "row:Left");
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.selection, vec![Sel::Body { name: "Left".into() }]);
    click(&mut h, "row:Pair");
    assert!(h.app.tree.collapsed.contains(&format!("c0/g{group}")), "a group click folds when no command wants bodies");
    click(&mut h, "row:Bodies");
    assert!(h.app.tree.collapsed.contains("c0/bodies"));
}

/// A part placed twice lists its features under each placement, and each row is keyed by its
/// own placement (`o:<id>/f:<feature>`): the eye, a click and a double-click on the second
/// placement's feature row act on the second placement, not the first. The rows shared one key
/// `f:<feature>` before, so the second placement's clicks landed on the first's row.
#[test]
fn a_part_placed_twice_feature_rows_act_on_the_placement_clicked() {
    let mut h = crate::scenario::Harness::new();
    let part = h.app.run("component.create", json!({"name":"Part"})).unwrap();
    let component = part["component"].as_u64().unwrap();
    let first = part["occurrence"].as_u64().unwrap();
    let plate = h.app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[60,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.ui.show_browser = true;
    for occurrence in [first, second] {
        let scope = super::occurrence_key(&[occurrence]);
        super::open_path(&mut h.app, &[occurrence]);
        h.app.tree.open_row(&scope);
        h.app.tree.expanded.insert(format!("{scope}/features"));
    }
    h.frames(2);
    let scope = super::occurrence_key(&[second]);
    let bodies_of = |h: &Harness, occurrence: u64| h.app.session.feature_bodies(&[plate], Some((component, &[occurrence])));
    let hidden = |h: &Harness, occurrence: u64| {
        let names = bodies_of(h, occurrence);
        assert!(!names.is_empty(), "placement {occurrence} has the plate");
        names.iter().all(|name| h.app.session.visibility.hidden_bodies.contains(name))
    };
    assert_ne!(bodies_of(&h, first), bodies_of(&h, second), "each placement has its own plate");

    // The eye on the second placement's row hides the second plate only.
    h.step(&json!({"click": {"handle": format!("eye:browser-feature:{scope}:{plate}")}})).unwrap();
    h.frames(2);
    assert!(hidden(&h, second), "the second placement's plate is hidden");
    assert!(!hidden(&h, first), "the first placement's plate stays shown");
    h.step(&json!({"click": {"handle": format!("eye:browser-feature:{scope}:{plate}")}})).unwrap();
    h.frames(2);
    assert!(!hidden(&h, second), "a second eye click shows it again");

    // A click selects the feature from the second placement's row.
    h.step(&json!({"click": {"handle": format!("row:browser-feature:{scope}:{plate}")}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, [Sel::Feature { id: plate }]);
    assert_eq!(h.app.session.active_component, 0, "a plain click only selects");

    // A double-click edits the feature in the second placement.
    h.step(&json!({"click": {"handle": format!("row:browser-feature:{scope}:{plate}")}, "double": true})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some_and(|(id, _)| id == plate)), "the editor opened");
    assert_eq!(h.app.session.active_component, component);
    assert_eq!(h.app.session.active_occurrence_path.as_deref(), Some([second].as_slice()), "the placement clicked, not the first");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);

    // Row keys: a placement's row is `<placement>/f:<id>` and still names the feature.
    assert_eq!(super::sel_of_key(&format!("{scope}/f:{plate}")), Some(Sel::Feature { id: plate }));
    assert_eq!(super::sel_of_key(&format!("f:{plate}")), Some(Sel::Feature { id: plate }));
}

#[test]
fn feature_editor_browser_rows_follow_the_marker_and_return_after_cancel() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":10,"name":"Depth"})).unwrap();
    let feature = h.app.session.doc.find_feature("Depth").unwrap().id;
    h.app.run("sketch.create", json!({"plane":"YZ","name":"Later sketch"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":20,"name":"Later plane"})).unwrap();
    super::prepare_model(&mut h.app);
    assert_eq!(super::entries(&h.app, 0, "sketches").len(), 2);
    assert_eq!(super::entries(&h.app, 0, "construction").len(), 1);
    h.app.edit_feature(feature);
    // Both the fallback queries and the cached index must follow rollback.
    assert_eq!(super::entries(&h.app, 0, "sketches").iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), ["Base"]);
    assert!(super::entries(&h.app, 0, "construction").is_empty());
    assert!(super::entries(&h.app, 0, "bodies").is_empty());
    super::prepare_model(&mut h.app);
    assert_eq!(super::entries(&h.app, 0, "sketches").len(), 1);
    assert!(super::entries(&h.app, 0, "construction").is_empty());
    crate::dialogs::cancel(&mut h.app);
    super::prepare_model(&mut h.app);
    assert_eq!(super::entries(&h.app, 0, "sketches").len(), 2);
    assert_eq!(super::entries(&h.app, 0, "construction").len(), 1);
    assert_eq!(super::entries(&h.app, 0, "bodies").len(), 1);
}

/// The sketch being edited is marked in the user's language, not with an English "(editing)",
/// and its default name reads as the browser shows it elsewhere.
#[test]
fn the_edited_sketch_is_marked_in_the_users_language() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Sketch1"})).unwrap();
    let _japanese = solidcraft_ui_text::scope("ja");
    let rows = super::entries(&h.app, 0, "sketches");
    assert_eq!(rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["スケッチ1  (編集中)"]);
}

/// A design saved before groups could nest or be ordered shows the browser it always did: the
/// groups in creation order, each with its items, above the loose items, which follow the saved
/// order and leave the ones it does not name to the end. That layout is spelled out here and
/// compared with the rows drawn now, including a saved order that still names a grouped item.
#[test]
fn a_design_saved_before_nested_groups_keeps_its_browser_order() {
    use super::cache::Row;
    const BODIES: [&str; 5] = ["Plate", "Washer", "Bolt", "Nut", "Cap"];
    fn drawn(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Item(e) => e.key.clone(),
                Row::Group(g) => format!("{{{}: {}}}", g.label, drawn(&g.rows).join(",")),
            })
            .collect()
    }
    let cases: [(&[(&str, &[&str])], &[&str]); 3] = [
        (&[("Fasteners", &["Bolt", "Nut"])], &[]),
        (&[("Fasteners", &["Bolt", "Nut"])], &["Washer", "Bolt", "Cap"]),
        (&[("Zeta", &["Plate"]), ("Alpha", &["Cap", "Washer"])], &["Cap", "Nut"]),
    ];
    for (groups, saved) in cases {
        let mut h = crate::scenario::Harness::new();
        for (i, name) in BODIES.iter().enumerate() {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[i as f64 * 20.0, 0, 0],"body_name":name})).unwrap();
        }
        for (name, items) in groups {
            h.app.run("browser.group", json!({"component":0,"folder":"bodies","name":name,"items":items})).unwrap();
        }
        if !saved.is_empty() {
            h.app.run("browser.order", json!({"folder":"bodies","order":saved})).unwrap();
        }
        // The old layout: groups in creation order, then the loose items by their saved place.
        let mut expected: Vec<String> = groups.iter().map(|(n, items)| format!("{{{n}: {}}}", items.join(","))).collect();
        let mut loose: Vec<&str> = BODIES.into_iter().filter(|b| !groups.iter().any(|(_, items)| items.contains(b))).collect();
        loose.sort_by_key(|b| saved.iter().position(|s| s == b).unwrap_or(usize::MAX));
        expected.extend(loose.into_iter().map(String::from));
        let rows = super::arrange(&h.app.session.doc, 0, "bodies", "c0", super::entries(&h.app, 0, "bodies"));
        assert_eq!(drawn(&rows), expected, "groups {groups:?}, saved order {saved:?}");
    }
}

/// Both lists in the command reply exceed the old UI truncation point (#33144).
#[test]
fn expand_and_collapse_all_apply_every_key_in_a_large_reply() {
    let mut h = Harness::new();
    let doc = h.app.session.doc_mut();
    let mut parent = 0;
    for name in ["Room", "Rack", "Part"] {
        let component = doc.add_component_unplaced(Some(name), parent).unwrap();
        for _ in 0..22 {
            doc.add_occurrence(component, parent, solidcraft_engine::doc::IDENTITY).unwrap();
        }
        parent = component;
    }
    for (command, open) in [("browser.expand_all", true), ("browser.collapse_all", false)] {
        let reply = h.app.run(command, json!({})).unwrap();
        for field in ["open_by_default", "closed_by_default"] {
            let keys = reply[field].as_array().unwrap();
            assert!(keys.len() > 10_000);
            for key in keys {
                let key = key.as_str().unwrap();
                assert_eq!(h.app.tree.expanded.contains(key), open, "{command}: {key}");
                assert_eq!(h.app.tree.collapsed.contains(key), !open, "{command}: {key}");
            }
        }
        assert!(!h.app.tree.collapsed.contains("c0"));
        // Saved and restored, the folds past the first 10,000 keys are the same too.
        let folds = (h.app.tree.expanded.clone(), h.app.tree.collapsed.clone());
        let prefs = h.app.prefs();
        h.app.load_prefs(&prefs);
        assert!((&h.app.tree.expanded, &h.app.tree.collapsed) == (&folds.0, &folds.1), "{command}: the saved folds differ");
    }
}

/// The preferences keep the Browser's folds whole or not at all (#33144). The web app's storage
/// refuses a value that is too large, and then no setting is saved: folds over the size that is
/// saved are left out, the other settings are saved as ever, and the session keeps every fold.
#[test]
fn folds_over_the_saved_size_are_left_out_of_the_preferences_and_the_rest_is_saved() {
    use super::SAVED_FOLD_BYTES;
    let lists = |prefs: &serde_json::Value| prefs["browser_collapsed"].to_string().len() + prefs["browser_expanded"].to_string().len();
    let restart = |prefs: &str, grid: bool| {
        let mut next = Harness::new();
        next.app.ui.show_grid = !grid;
        next.app.tree.expanded.insert("namedviews".into());
        next.app.load_prefs(prefs);
        assert_eq!(next.app.ui.show_grid, grid, "the other settings are restored");
        (std::mem::take(&mut next.app.tree.collapsed), std::mem::take(&mut next.app.tree.expanded))
    };
    let mut h = Harness::new();
    let none: serde_json::Value = serde_json::from_str(&h.app.prefs()).unwrap();

    // Thirteen characters, the quotes and the comma: 16 bytes a key, so 65,536 keys are the size.
    let key = |i: usize| format!("o:{i:011}");
    let count = SAVED_FOLD_BYTES / 16;
    h.app.tree.collapsed = (0..count / 2).map(key).collect();
    h.app.tree.expanded = (count / 2..count).map(key).collect();
    let folds = (h.app.tree.collapsed.clone(), h.app.tree.expanded.clone());
    let at = h.app.prefs();
    // Two pairs of brackets, and no comma after the last key of each list.
    assert_eq!(lists(&serde_json::from_str(&at).unwrap()), SAVED_FOLD_BYTES + 2);
    assert!(restart(&at, h.app.ui.show_grid) == folds, "at the size every fold is saved and restored");

    // One more row opened is over the size: no fold is saved, a setting changed since is.
    h.app.tree.expanded.insert("c0/features".into());
    h.app.ui.show_grid = !h.app.ui.show_grid;
    let over = h.app.prefs();
    let saved: serde_json::Value = serde_json::from_str(&over).unwrap();
    let mut expected = none;
    expected["grid"] = json!(h.app.ui.show_grid);
    assert!(saved == expected, "the preferences of an app with no folds and the grid changed");
    assert_eq!(h.app.tree.collapsed.len() + h.app.tree.expanded.len(), count + 1, "the session keeps its folds");
    assert!(restart(&over, h.app.ui.show_grid) == Default::default(), "the next start shows the rows as they start");

    // Lists over the size, as an earlier version saved them, restore no fold either.
    let mut earlier = saved;
    earlier["browser_collapsed"] = json!(h.app.tree.collapsed);
    earlier["browser_expanded"] = json!(h.app.tree.expanded);
    assert!(restart(&earlier.to_string(), h.app.ui.show_grid) == Default::default());

    // A key counts as it is written: a control character takes six bytes, so these are 64 a key.
    let key = |i: usize| format!("{}{i:07}", "\u{1}".repeat(9));
    let count = SAVED_FOLD_BYTES / 64;
    h.app.tree.collapsed = (0..count).map(key).collect();
    h.app.tree.expanded.clear();
    assert_eq!(lists(&serde_json::from_str(&h.app.prefs()).unwrap()), SAVED_FOLD_BYTES + 3);
    h.app.tree.collapsed.insert(key(count));
    assert_eq!(lists(&serde_json::from_str(&h.app.prefs()).unwrap()), 4, "two empty lists");
}

/// #9274: placements start closed, so a large assembly opens as a short list. Opening one shows
/// its own placements still closed, and closing and reopening it leaves them as they were.
/// Expand All opens them, and the "Components start open" preference opens every one as before.
#[test]
fn placements_start_closed_and_the_preference_opens_them_as_before() {
    fn drawn(h: &mut crate::scenario::Harness) -> Vec<(Vec<u64>, bool)> {
        h.frames(2);
        super::drawn_occurrences().into_iter().map(|(path, _, _, open)| (path, open)).collect()
    }
    let mut h = crate::scenario::Harness::new();
    // Tall enough that Expand All, which opens Document Settings and the folders above the
    // placements too, leaves every placement row on screen (rows out of view are not drawn).
    h.call("ui.resize", json!({"width": 1600, "height": 1400}));
    h.app.ui.show_browser = true;
    let sub = h.app.run("component.create", json!({"name":"Sub"})).unwrap();
    let outer = vec![sub["occurrence"].as_u64().unwrap()];
    let leaf = h.app.run("component.create", json!({"name":"Leaf"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let inner = vec![outer[0], leaf];
    let fold = format!("fold:occurrence:{}", outer[0]);

    assert_eq!(drawn(&mut h), [(outer.clone(), false)], "only the top placement is listed, closed");
    click(&mut h, &fold);
    assert_eq!(drawn(&mut h), [(outer.clone(), true), (inner.clone(), false)], "the placement inside stays closed");
    click(&mut h, &fold);
    assert_eq!(drawn(&mut h), [(outer.clone(), false)]);
    click(&mut h, &fold);
    assert_eq!(drawn(&mut h), [(outer.clone(), true), (inner.clone(), false)], "reopening shows it as it was");

    h.app.run("browser.expand_all", json!({})).unwrap();
    assert_eq!(drawn(&mut h), [(outer.clone(), true), (inner.clone(), true)], "Expand All opens every placement");
    h.app.run("browser.collapse_all", json!({})).unwrap();
    assert_eq!(drawn(&mut h), [(outer.clone(), false)], "Collapse All closes them again");

    h.app.tree.collapsed.clear();
    h.app.tree.expanded.clear();
    h.call("ui.prefs", json!({"browser_components_open": true}));
    assert!(h.app.preferences.browser_components_open);
    assert_eq!(drawn(&mut h), [(outer.clone(), true), (inner, true)], "the preference opens every placement, as before #9274");
    click(&mut h, &fold);
    assert_eq!(drawn(&mut h), [(outer, false)], "and its arrow still closes one");
}

/// #9274: Find in Browser opens the placements, closed from the start, down to the body's row.
#[test]
fn find_in_browser_opens_placements_that_start_closed() {
    let (mut h, _, occurrence) = fixture();
    h.app.ui.show_browser = true;
    let body = super::model_placement(&mut h.app, &[occurrence]).unwrap().bodies[0].world.clone();
    h.frames(2);
    assert!(!super::is_open(&h.app, &super::occurrence_key(&[occurrence]), true), "the placement starts closed");
    super::reveal_body(&mut h.app, &body);
    h.frames(3);
    assert!(super::is_open(&h.app, &super::occurrence_key(&[occurrence]), true));
    assert!(
        h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{body}")),
        "the body's row is drawn"
    );
}

/// #11547: a selected face lit its body's row only while the pointer was over the model. With the
/// pointer off the model, the body's row keeps the faint bar of a row that holds something lit,
/// without the selection colour: the body itself is not selected.
#[test]
fn a_body_keeps_a_faint_bar_while_one_of_its_faces_is_selected() {
    let (mut h, component, occurrence) = fixture();
    let body = super::model_placement(&mut h.app, &[occurrence]).unwrap().bodies[0].world.clone();
    let point = cad_values::Vec3::new(0.0, 5.0, 5.0);
    let state = crate::open_meshing::session_world(&h.app.session);
    let face = solidcraft_engine::doc::appearance::face_index_at(state.body(&body).unwrap(), point).unwrap();
    let row = |app: &mut crate::SolveApp| {
        let lit = super::Lit::of(app);
        lit.row(app, &super::entries(app, component, "bodies")[0])
    };
    // The row of the placement the body is in.
    let placement = |app: &mut crate::SolveApp| {
        let lit = super::Lit::of(app);
        lit.placement(&app.session.doc, &[occurrence], component)
    };
    h.app.run("select.set", json!({"items":[Sel::Face{body:body.clone(),index:face,point}]})).unwrap();
    h.app.viewport.hover = None;
    assert_eq!(row(&mut h.app), (false, super::Mark::Branch), "a face of the body selected, the pointer off the model");
    assert_eq!(placement(&mut h.app), super::Mark::Branch, "the placement holding the body keeps its faint bar too");
    h.app.run("select.set", json!({"items":[Sel::Body{name:body}]})).unwrap();
    assert_eq!(row(&mut h.app), (true, super::Mark::Here), "the body itself selected");
    h.app.run("select.clear", json!({})).unwrap();
    assert_eq!(row(&mut h.app), (false, super::Mark::None), "nothing selected");
    assert_eq!(placement(&mut h.app), super::Mark::None, "and its placement is clear");
}

/// #19153: hovering a body, feature, construction item, or origin plane highlights its
/// ancestor folders (and placement/component) with the faint branch bar on the left.
#[test]
fn browser_hovering_item_highlights_ancestor_branch() {
    let mut h = Harness::new();
    let box_res = h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"})).unwrap();
    let feature_id = box_res["feature"].as_u64().unwrap();
    let plane_res = h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "OffsetPlane"})).unwrap();
    let plane_id = plane_res["feature"].as_u64().unwrap();
    let axis_res = h.app.run("construct.axis.two_points", json!({"a": {"vertex": [0, 0, 0]}, "b": {"vertex": [0, 0, 20]}, "name": "ZAxis"})).unwrap();
    let axis_id = axis_res["feature"].as_u64().unwrap();
    let point_res = h.app.run("construct.point.vertex", json!({"point": {"vertex": [20, 20, 20]}, "name": "CornerPoint"})).unwrap();
    let point_id = point_res["feature"].as_u64().unwrap();

    // 1. Hovering a body via app.viewport.hover_bodies:
    h.app.viewport.hover_bodies = vec!["Cube".into()];
    let lit = super::Lit::of(&mut h.app);
    assert!(lit.any(), "lit.any() is true when hover_bodies is populated");
    let bodies = super::entries(&h.app, 0, "bodies");
    assert_eq!(lit.branch(&h.app, &bodies), super::Mark::Branch, "Bodies folder gets Mark::Branch when body is hovered");
    assert_eq!(lit.thing(&super::Thing::Body("Cube".into())), (false, true), "single body is lit as hovered");

    // Hovering multiple bodies (e.g. hovering a component row in the Browser) does not treat
    // the first body as specifically hovered, avoiding false lighting of the first body row:
    h.app.viewport.hover_bodies = vec!["Cube".into(), "Cube2".into()];
    let lit_multi = super::Lit::of(&mut h.app);
    assert_eq!(lit_multi.thing(&super::Thing::Body("Cube".into())), (false, false), "first body row is not lit when multiple bodies are hovered");

    h.app.viewport.hover_bodies.clear();

    // 2. Hovering an origin plane via app.viewport.hover_plane:
    h.app.viewport.hover_plane = Some("XY".into());
    let lit = super::Lit::of(&mut h.app);
    assert!(lit.any(), "lit.any() is true when hover_plane is populated");
    assert_eq!(lit.thing(&super::Thing::Plane("XY".into())), (false, true), "XY plane is hovered");
    h.app.viewport.hover_plane = None;

    // 3. Hovering a non-sketch feature (e.g. solid.box) via app.viewport.hover_feature:
    h.app.viewport.hover_feature = Some(feature_id);
    let lit = super::Lit::of(&mut h.app);
    assert!(lit.any(), "lit.any() is true when hover_feature is populated");
    assert_eq!(lit.thing(&super::Thing::Feature(feature_id)), (false, true), "solid feature is hovered as Thing::Feature");
    assert!(lit.components.contains(&0), "root component is in lit.components");
    h.app.viewport.hover_feature = None;

    // 4. Hovering a construction plane/axis/point via app.viewport.hover_feature:
    for (id, thing) in [
        (plane_id, super::Thing::Plane("OffsetPlane".into())),
        (axis_id, super::Thing::Axis("ZAxis".into())),
        (point_id, super::Thing::Point("CornerPoint".into())),
    ] {
        h.app.viewport.hover_feature = Some(id);
        let lit = super::Lit::of(&mut h.app);
        assert!(lit.any(), "lit.any() is true for construction feature {id}");
        assert_eq!(lit.thing(&thing), (false, true), "construction thing is hovered for feature {id}");
        let construction = super::entries(&h.app, 0, "construction");
        assert_eq!(lit.branch(&h.app, &construction), super::Mark::Branch, "Construction folder gets Mark::Branch for {id}");
        h.app.viewport.hover_feature = None;
    }
}

/// A design small enough to name in a frame names its placements in that frame, and names them
/// again after an edit: what is drawn is never a stale placement.
#[test]
fn a_small_designs_placements_are_named_in_the_frame_that_asks() {
    let (mut h, _, occurrence) = fixture();
    crate::browser::prepare_body_paths(&mut h.app);
    assert!(h.app.tree.model.as_ref().unwrap().body_paths_ready(), "a small design names them in the frame");
    let body = super::model_placement(&mut h.app, &[occurrence]).unwrap().bodies[0].world.clone();
    assert_eq!(crate::browser::placed_body_path(&h.app, &body), Some(vec![occurrence]));
    // An edit makes a new model: its placements are named again, never the old ones.
    let copy = h.app.run("occurrence.copy", json!({"occurrence": occurrence, "translate": [50, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let copied = super::model_placement(&mut h.app, &[copy]).unwrap().bodies[0].world.clone();
    assert!(!h.app.tree.model.as_ref().unwrap().body_paths_ready(), "the new model has not named its placements yet");
    assert_eq!(crate::browser::placed_body_path(&h.app, &copied), None, "the old model's names are not answered for the new one");
    crate::browser::prepare_body_paths(&mut h.app);
    assert_eq!(crate::browser::placed_body_path(&h.app, &copied), Some(vec![copy]), "the new copy's path");
    assert_eq!(crate::browser::placed_body_path(&h.app, &body), Some(vec![occurrence]), "the first copy's path is unchanged");
}

/// A large assembly names its placements beside the window: the frame that asks answers nothing
/// and does not name them, so a hover never waits for the walk — naming every placement in a
/// frame froze the window for 14 s on a 100-printer assembly. The Browser's answer is
/// there, and the same, once the worker lands.
#[test]
fn a_large_assemblys_placements_are_named_beside_the_window() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Wheel"})).unwrap();
    h.app.run("component.from_bodies", json!({"bodies": ["Wheel"]})).unwrap();
    h.app
        .run(
            "solid.pattern.rectangular",
            json!({"components": ["Wheel"], "dir1": [1, 0, 0], "count1": 55, "spacing1": 20, "dir2": [0, 1, 0], "count2": 55, "spacing2": 20}),
        )
        .unwrap();
    let world = h.app.session.world_state().unwrap();
    let bodies: Vec<String> = world.bodies.iter().map(|b| b.name.clone()).collect();
    assert!(bodies.len() > crate::browser::model::BODY_PATHS_AT_ONCE, "{} bodies", bodies.len());
    // One copy keeps the component's bare name; every other is named by its placement.
    let placed = bodies.iter().find(|name| name.as_str() != "Wheel").cloned().expect("a repeated copy, named by its placement");
    drop(world);
    // Hold the worker before it walks, so "not yet" is the state the frame really sees, not a race
    // with a fast walk (it flaked when the worker landed before the frame's own poll).
    let (open, gate) = std::sync::mpsc::channel();
    super::model::BODY_PATHS_GATE.with(|held| *held.borrow_mut() = Some(gate));
    crate::browser::prepare_body_paths(&mut h.app);
    assert!(super::model::BODY_PATHS_GATE.with(|held| held.borrow().is_none()), "the walk went to a worker");
    assert!(!h.app.tree.model.as_ref().unwrap().body_paths_ready(), "the frame names nothing: the walk runs beside it");
    assert!(crate::browser::placed_body_path(&h.app, &placed).is_none(), "nothing to mark yet");
    // Another frame while the walk is still running returns without it.
    crate::browser::prepare_body_paths(&mut h.app);
    assert!(!h.app.tree.model.as_ref().unwrap().body_paths_ready(), "a frame never waits for the walk");
    open.send(()).unwrap();
    // It lands a frame or two later.
    let mut ready = false;
    for _ in 0..2000 {
        h.frame();
        if h.app.tree.model.as_ref().unwrap().body_paths_ready() {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(ready, "the walk landed beside the window");
    let path = crate::browser::placed_body_path(&h.app, &placed).expect("the placed body's path");
    let placement = h.app.session.occurrence_placement(&path).unwrap();
    assert!(placement.bodies.iter().any(|b| b.world == placed), "{placed} is named at {path:?}");
}

/// Building the Browser's body-by-component index uses `Document::model_body_components` (one
/// pass over features and bodies) and groups every body into its exact owning component.
#[test]
fn body_rename_reuses_the_browser_history_index() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "base": [20, 0, 0], "operation": "new"})).unwrap();
    let feature = h.app.session.doc.features[0].id;
    super::prepare_model(&mut h.app);
    let model = h.app.tree.model.as_mut().unwrap();
    assert_eq!(model.position(&h.app.session, feature), Some(0));
    assert_eq!(model.feature_bodies(feature, Some((0, &[]))), ["Body1"]);
    let builds = super::model::PLACES_BUILT.with(std::cell::Cell::get);

    for (command, params, name) in
        [("body.rename", json!({"body": "Body1", "name": "Panel"}), "Panel"), ("edit.undo", json!({}), "Body1"), ("edit.redo", json!({}), "Panel")]
    {
        h.app.run(command, params).unwrap();
        super::prepare_model(&mut h.app);
        let model = h.app.tree.model.as_mut().unwrap();
        assert_eq!(model.position(&h.app.session, feature), Some(0));
        assert_eq!(model.feature_bodies(feature, Some((0, &[]))), [name]);
        assert_eq!(super::model::PLACES_BUILT.with(std::cell::Cell::get), builds, "{command} rebuilt the history index");
    }
}

#[test]
fn browser_model_groups_multi_component_bodies_identically() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "RootBox"})).unwrap();
    h.app.run("component.create", json!({"name": "Alpha", "grounded": false})).unwrap();
    let alpha = h.app.session.active_component;
    for k in 0..4 {
        h.app.run("solid.cylinder", json!({"radius": 2, "height": 6, "base": [k * 10, 0, 0], "body_name": format!("A{k}")})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("component.create", json!({"name": "Beta", "grounded": false})).unwrap();
    let beta = h.app.session.active_component;
    for k in 0..3 {
        h.app.run("solid.cylinder", json!({"radius": 2, "height": 6, "base": [k * 10, 20, 0], "body_name": format!("B{k}")})).unwrap();
    }
    let model = super::model::Model::new(&h.app.session);
    let state = h.app.session.model.state();
    for (i, body) in state.bodies.iter().enumerate() {
        let owner = h.app.session.doc.model_body_component(body);
        assert!(model.bodies.get(&owner).is_some_and(|list| list.contains(&i)), "body {} missing from component {owner}", body.name);
    }
    assert_eq!(model.bodies.get(&0).map(Vec::len), Some(1));
    assert_eq!(model.bodies.get(&alpha).map(Vec::len), Some(4));
    assert_eq!(model.bodies.get(&beta).map(Vec::len), Some(3));
}

#[test]
fn clicking_a_nested_occurrence_in_the_viewport_reveals_its_row_without_opening_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.ui.show_browser = true;
    let sub_a = h.app.run("component.create", json!({"name": "SubA"})).unwrap()["occurrence"].as_u64().unwrap();
    let part_a = h.app.run("component.create", json!({"name": "PartA"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "PlateA"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let sub_b = h.app.run("component.create", json!({"name": "SubB"})).unwrap()["occurrence"].as_u64().unwrap();
    let part_b = h.app.run("component.create", json!({"name": "PartB"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "PlateB"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();

    let path_a = vec![sub_a, part_a];
    let path_b = vec![sub_b, part_b];
    let key_sub_a = super::occurrence_key(&[sub_a]);
    let key_part_a = super::occurrence_key(&path_a);
    let key_sub_b = super::occurrence_key(&[sub_b]);
    let key_part_b = super::occurrence_key(&path_b);
    let body_a = h.app.session.occurrence_bodies(&path_a, false).unwrap()[0].clone();
    h.frames(2);
    assert!(!super::is_open(&h.app, &key_sub_a, true) && !super::is_open(&h.app, &key_sub_b, true));

    crate::viewport::select(&mut h.app, Some(Sel::Occurrence { path: path_a.clone() }), false, false);
    assert_eq!(h.app.tree.reveal_occurrence.as_ref(), Some(&path_a));
    assert!(h.app.tree.reveal.is_none());
    assert!(super::is_open(&h.app, &key_sub_a, true), "ancestor placement opens");
    assert!(!super::is_open(&h.app, &key_part_a, true), "clicked placement itself stays closed");
    assert!(!h.app.tree.expanded.contains(&format!("{key_part_a}/bodies")), "target Bodies folder is not expanded");
    h.frames(2);
    assert!(h.app.tree.reveal_occurrence.is_none(), "occurrence reveal acknowledged once presented");
    assert!(super::drawn_occurrences().iter().any(|(path, _, _, open)| path == &path_a && !*open), "clicked nested placement row is drawn closed");
    assert!(
        !h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{body_a}")),
        "body inside the clicked placement stays hidden"
    );
    let sub_a_comp = h.app.session.doc.occurrences.iter().find(|o| o.id == sub_a).unwrap().component;
    let lit = super::Lit::of(&mut h.app);
    assert_eq!(lit.placement(&h.app.session.doc, &[sub_a], sub_a_comp), super::Mark::Branch);

    // Selecting another nested component closes the previously auto-opened ancestor cleanly.
    crate::viewport::select(&mut h.app, Some(Sel::Occurrence { path: path_b.clone() }), false, false);
    assert_eq!(h.app.tree.reveal_occurrence.as_ref(), Some(&path_b));
    assert!(!super::is_open(&h.app, &key_sub_a, true), "previous auto-opened ancestor closes again");
    assert!(!h.app.tree.collapsed.contains(&key_sub_a), "auto-closing does not mark an untouched ancestor as user-collapsed");
    assert!(super::is_open(&h.app, &key_sub_b, true), "new ancestor opens");
    assert!(!super::is_open(&h.app, &key_part_b, true), "new target stays closed");
    h.frames(2);
    assert!(h.app.tree.reveal_occurrence.is_none());
    assert!(super::drawn_occurrences().iter().any(|(path, _, _, open)| path == &path_b && !*open));
    assert!(!super::drawn_occurrences().iter().any(|(path, ..)| path == &path_a));

    // An ancestor opened by hand stays open across later viewport component picks.
    click(&mut h, &format!("fold:occurrence:{sub_a}"));
    assert!(super::is_open(&h.app, &key_sub_a, true));
    crate::viewport::select(&mut h.app, Some(Sel::Occurrence { path: path_b }), false, false);
    assert!(super::is_open(&h.app, &key_sub_a, true), "hand-opened ancestor stays open");
}

#[test]
fn clicking_an_off_screen_occurrence_scrolls_it_into_view() {
    let mut h = crate::scenario::Harness::new();
    h.app.ui.show_browser = true;
    let first = h.app.run("component.create", json!({"name": "Part"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let mut last = first;
    for i in 1..=80 {
        last = h.app.run("occurrence.copy", json!({"occurrence": first, "translate": [20.0 * f64::from(i), 0, 0]})).unwrap()["occurrence"]
            .as_u64()
            .unwrap();
    }
    h.frames(2);
    let target = vec![last];
    assert!(!super::drawn_occurrences().iter().any(|(path, ..)| path == &target), "target placement starts below the scroll clip");

    crate::viewport::select(&mut h.app, Some(Sel::Occurrence { path: target.clone() }), false, false);
    assert_eq!(h.app.tree.reveal_occurrence.as_ref(), Some(&target));
    assert!(!super::is_open(&h.app, &super::occurrence_key(&target), true), "target placement stays closed");

    let arrived = (0..240).any(|_| {
        h.frames(1);
        super::drawn_occurrences().iter().any(|(path, _, _, open)| path == &target && !*open) && h.app.tree.reveal_occurrence.is_none()
    });
    assert!(arrived, "the off-screen placement row was never scrolled into view and acknowledged");
}

#[test]
fn reveal_pick_follows_shared_panel_open_state_over_show_browser_flag() {
    let mut h = crate::scenario::Harness::new();
    h.app.ui.show_browser = true;
    let outer = h.app.run("component.create", json!({"name": "Outer"})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name": "Inner"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let path = vec![outer, inner];
    let outer_key = super::occurrence_key(&[outer]);
    h.frames(2);
    assert!(super::panel_open(&h.app));

    // Shared panel host still reports the Browser open even if the legacy window flag differs.
    h.app.ui.show_browser = false;
    assert!(super::panel_open(&h.app));
    crate::viewport::select(&mut h.app, Some(Sel::Occurrence { path: path.clone() }), false, false);
    assert_eq!(h.app.tree.reveal_occurrence.as_ref(), Some(&path));
    assert!(super::is_open(&h.app, &outer_key, true));
    assert!(!super::is_open(&h.app, &super::occurrence_key(&path), true));

    h.app.ui.show_browser = true;
    h.frames(2);
    assert!(h.app.tree.reveal_occurrence.is_none());

    // Closing the shared panel prevents reveal_pick even if show_browser is still true.
    super::close_shared_panel(&mut h.app, "browser");
    assert!(!super::panel_open(&h.app));
    h.app.tree.close_row(&outer_key);
    crate::viewport::select(&mut h.app, Some(Sel::Occurrence { path }), false, false);
    assert!(h.app.tree.reveal_occurrence.is_none());
    assert!(!super::is_open(&h.app, &outer_key, true));
}

#[test]
fn clicking_an_occurrence_reveals_its_ancestors_even_while_rows_start_closed() {
    let mut h = crate::scenario::Harness::new();
    assert_eq!(h.call("ui.prefs", json!({"browser_rows_start_closed": true}))["ok"], true);
    let outer = h.app.run("component.create", json!({"name": "Outer"})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name": "Inner"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let path = vec![outer, inner];
    let outer_key = super::occurrence_key(&[outer]);
    h.app.ui.show_browser = true;
    h.frames(2);
    assert!(!super::is_open(&h.app, &outer_key, false));

    crate::viewport::select(&mut h.app, Some(Sel::Occurrence { path: path.clone() }), false, false);
    assert_eq!(h.app.tree.reveal_occurrence.as_ref(), Some(&path));
    assert!(super::is_open(&h.app, &outer_key, false));
    assert!(!super::is_open(&h.app, &super::occurrence_key(&path), false));
    assert_eq!(super::Lit::of(&mut h.app).paths, std::slice::from_ref(&path));
    h.frames(2);
    assert!(h.app.tree.reveal_occurrence.is_none());
}

/// Helper: collect all painted text strings from the last Harness frame.
fn painted_texts(h: &Harness) -> Vec<String> {
    let mut texts = Vec::new();
    for shape in &h.shapes {
        crate::test_support::each_shape(&shape.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape {
                texts.push(text.galley.job.text.clone());
            }
        });
    }
    texts
}

/// Build a small synthetic assembly with a plain plate, a circular pattern of 6 screws, and a
/// same-component mirrored bracket (returns `(plate_occ, screw_source, screw_copies, bracket_source, bracket_mirror)`).
fn synthetic_pattern_and_mirror_assembly(h: &mut Harness) -> (u64, u64, Vec<u64>, u64, u64) {
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    let plate = h.app.run("component.create", json!({"name": "Plate"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 100, "width": 100, "height": 8, "corner": [-50, -50, 0], "body_name": "PlateBody"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();

    let screw = h.app.run("component.create", json!({"name": "Screw"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 6, "width": 6, "height": 16, "corner": [32, -3, 8], "body_name": "ScrewBody"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let pat = h.app.run("solid.pattern.circular", json!({"components": ["Screw"], "axis": "Z", "count": 6})).unwrap();
    let pat_feature = pat["feature"].as_u64().unwrap();
    let screw_copies: Vec<u64> = h
        .app
        .session
        .doc
        .feature(pat_feature)
        .and_then(|f| match &f.kind {
            solidcraft_engine::doc::FeatureKind::Pattern { occurrences, .. } => Some(occurrences.clone()),
            _ => None,
        })
        .expect("circular pattern occurrences");
    assert_eq!(screw_copies.len(), 5, "6 total instances = 1 source + 5 copies");

    let bracket = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 12, "width": 12, "height": 12, "corner": [24, -6, 8], "body_name": "BracketBody"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let mirrored = h.app.run("component.mirror", json!({"components": ["Bracket"], "plane": "YZ", "as": "instance"})).unwrap();
    let bracket_mirror = mirrored["occurrences"][0].as_u64().unwrap();

    (plate, screw, screw_copies, bracket, bracket_mirror)
}

#[test]
fn browser_hides_component_pattern_and_mirror_copies_by_default_and_shows_count() {
    let mut h = Harness::new();
    let (plate, screw, screw_copies, bracket, bracket_mirror) = synthetic_pattern_and_mirror_assembly(&mut h);
    // An independent manual copy stays visible, and an opposite-hand mirror (distinct component) stays visible.
    let manual_copy = h.app.run("occurrence.copy", json!({"occurrence": plate, "translate": [140, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let opp_mirror = h.app.run("component.mirror", json!({"components": ["Bracket"], "plane": "XZ", "as": "opposite_hand"})).unwrap()["occurrences"]
        [0]
    .as_u64()
    .unwrap();

    // Preference defaults to ON.
    let prefs = h.call("ui.prefs", json!({}));
    assert_eq!(prefs["result"]["browser_hide_pattern_copies"], json!(true), "default ON: {prefs}");

    h.frames(4);
    let visible_paths: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    assert!(visible_paths.contains(&vec![plate]), "plate source visible: {visible_paths:?}");
    assert!(visible_paths.contains(&vec![manual_copy]), "manual copy stays visible: {visible_paths:?}");
    assert!(visible_paths.contains(&vec![screw]), "screw source visible: {visible_paths:?}");
    assert!(visible_paths.contains(&vec![bracket]), "bracket source visible: {visible_paths:?}");
    assert!(visible_paths.contains(&vec![opp_mirror]), "opposite-hand mirror stays visible: {visible_paths:?}");
    for copy in &screw_copies {
        assert!(!visible_paths.contains(&vec![*copy]), "pattern copy {copy} hidden by default: {visible_paths:?}");
    }
    assert!(!visible_paths.contains(&vec![bracket_mirror]), "same-component mirror copy hidden by default: {visible_paths:?}");

    let texts = painted_texts(&h);
    assert!(texts.iter().any(|t| t == "×6"), "screw source row shows ×6 count: {texts:?}");
    assert!(texts.iter().any(|t| t == "×2"), "bracket source row shows ×2 count: {texts:?}");

    // Turning the preference OFF restores every copy row and removes the collapsed counts.
    assert_eq!(h.call("ui.prefs", json!({"browser_hide_pattern_copies": false}))["ok"], true);
    h.frames(4);
    let expanded_paths: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    for copy in &screw_copies {
        assert!(expanded_paths.contains(&vec![*copy]), "pattern copy {copy} visible when pref is off: {expanded_paths:?}");
    }
    assert!(expanded_paths.contains(&vec![bracket_mirror]), "mirror copy visible when pref is off: {expanded_paths:?}");
    let texts_off = painted_texts(&h);
    assert!(!texts_off.iter().any(|t| t == "×6" || t == "×2"), "no collapsed count badges when pref is off: {texts_off:?}");

    // Turning it back ON immediately collapses copies again.
    assert_eq!(h.call("ui.prefs", json!({"browser_hide_pattern_copies": true}))["ok"], true);
    h.frames(4);
    let collapsed_again: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    for copy in &screw_copies {
        assert!(!collapsed_again.contains(&vec![*copy]), "pattern copy {copy} hidden again");
    }
    assert!(!collapsed_again.contains(&vec![bracket_mirror]), "mirror copy hidden again");
}

/// Double-clicking a face of a hidden copy makes that copy's own placement active: its source's row
/// is the one marked, so the tree still shows where a new sketch will go.
#[test]
fn browser_marks_the_source_row_when_a_hidden_copy_is_active() {
    let mut h = Harness::new();
    let (_, screw, screw_copies, bracket, bracket_mirror) = synthetic_pattern_and_mirror_assembly(&mut h);
    let marked = |h: &mut Harness| {
        h.frames(4);
        super::ACTIVE_PLACEMENT_ROWS.with(|rows| rows.borrow_mut().clear());
        h.frames(1);
        let mut rows = super::ACTIVE_PLACEMENT_ROWS.with(|rows| rows.borrow().clone());
        rows.dedup();
        rows
    };
    for (copy, source) in [(screw_copies[2], screw), (bracket_mirror, bracket)] {
        let component = h.app.session.doc.occurrences.iter().find(|o| o.id == copy).unwrap().component;
        h.app.run("component.activate", json!({"component": component, "occurrence": copy, "path": [copy]})).unwrap();
        assert_eq!(h.app.session.active_occurrence_path.as_deref(), Some([copy].as_slice()), "the copy itself is active");

        assert_eq!(h.call("ui.prefs", json!({"browser_hide_pattern_copies": true}))["ok"], true);
        assert_eq!(marked(&mut h), [vec![source]], "hidden, the copy is marked on its source's row");

        assert_eq!(h.call("ui.prefs", json!({"browser_hide_pattern_copies": false}))["ok"], true);
        assert_eq!(marked(&mut h), [vec![copy]], "listed, the copy is marked on its own row");
    }
}

#[test]
fn browser_revealing_or_picking_hidden_pattern_copy_resolves_to_source_row() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    // Nested subassembly: SubAsm -> Pin (patterned inside SubAsm) and SubAsm itself patterned at root.
    let sub_created = h.app.run("component.create", json!({"name": "SubAsm"})).unwrap();
    let sub_comp = sub_created["component"].as_u64().unwrap();
    let sub_source = sub_created["occurrence"].as_u64().unwrap();
    let pin_source = h.app.run("component.create", json!({"name": "Pin", "parent": sub_comp, "parent_path": [sub_source]})).unwrap()["occurrence"]
        .as_u64()
        .unwrap();
    h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 10, "body_name": "PinBody"})).unwrap();
    h.app.run("component.activate", json!({"component": sub_comp, "occurrence": sub_source})).unwrap();
    let inner_pat =
        h.app.run("solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10})).unwrap()["feature"]
            .as_u64()
            .unwrap();
    let pin_copy = h
        .app
        .session
        .doc
        .feature(inner_pat)
        .and_then(|f| match &f.kind {
            solidcraft_engine::doc::FeatureKind::Pattern { occurrences, .. } => occurrences.first().copied(),
            _ => None,
        })
        .expect("inner pin pattern copy");
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let outer_pat =
        h.app.run("solid.pattern.rectangular", json!({"components": ["SubAsm"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 40})).unwrap()["feature"]
            .as_u64()
            .unwrap();
    let sub_copy = h
        .app
        .session
        .doc
        .feature(outer_pat)
        .and_then(|f| match &f.kind {
            solidcraft_engine::doc::FeatureKind::Pattern { occurrences, .. } => occurrences.first().copied(),
            _ => None,
        })
        .expect("outer subassembly pattern copy");
    h.frames(4);

    let hidden_path = vec![sub_copy, pin_copy];
    let source_path = vec![sub_source, pin_source];
    let sub_source_key = super::occurrence_key(&[sub_source]);
    assert!(!super::is_open(&h.app, &sub_source_key, true), "subassembly starts closed");

    // Clicking the hidden copy in 3D keeps 3D selection on the copy while revealing & lighting the source row.
    crate::viewport::select(&mut h.app, Some(Sel::Occurrence { path: hidden_path.clone() }), false, false);
    assert_eq!(h.app.session.selection, vec![Sel::Occurrence { path: hidden_path.clone() }], "3D selection stays on the picked copy");
    assert_eq!(h.app.tree.reveal_occurrence.as_ref(), Some(&source_path), "reveal resolves hidden copy path to source row");
    assert!(super::is_open(&h.app, &sub_source_key, true), "source ancestor expanded");
    assert_eq!(super::Lit::of(&mut h.app).paths, vec![source_path.clone()], "Lit tracks source row");

    h.frames(4);
    assert!(h.app.tree.reveal_occurrence.is_none(), "source row acknowledged reveal cleanly");
    let visible_paths: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    assert!(visible_paths.contains(&source_path), "source nested row is drawn");
    assert!(!visible_paths.contains(&hidden_path), "no ghost row for hidden nested copy");
    assert!(!visible_paths.contains(&vec![sub_copy]), "no ghost row for hidden outer copy");

    // Revealing a body inside a hidden copy resolves to the source occurrence's body without panic.
    let hidden_body = h.app.session.occurrence_bodies(&hidden_path, true).unwrap().into_iter().next().expect("hidden copy body");
    let source_body = h.app.session.occurrence_bodies(&source_path, true).unwrap().into_iter().next().expect("source body");
    super::reveal_body(&mut h.app, &hidden_body);
    assert_eq!(h.app.tree.reveal.as_deref(), Some(source_body.as_str()), "body reveal maps hidden copy body to source body");
    h.frames(4);
    assert!(h.app.tree.reveal.is_none(), "source body acknowledged reveal cleanly");
}

#[test]
fn component_list_keeps_all_pattern_and_mirror_occurrences_when_browser_hides_copies() {
    let mut h = Harness::new();
    let (_plate, screw, screw_copies, bracket, bracket_mirror) = synthetic_pattern_and_mirror_assembly(&mut h);
    h.frames(4);

    // Browser hides pattern & mirror copies by default.
    let drawn: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    assert_eq!(drawn.len(), 3, "Browser shows 3 source rows (Plate, Screw, Bracket), got {drawn:?}");

    // Engine / MCP `component.list` MUST still list every single occurrence unchanged.
    let list = h.app.run("component.list", json!({})).unwrap();
    let root_children: Vec<u64> = list["components"].as_array().unwrap().iter().find(|c| c["id"] == 0).unwrap()["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_u64().unwrap())
        .collect();
    assert_eq!(root_children.len(), 9, "component.list still returns all 9 occurrences (1 plate + 6 screws + 2 brackets): {root_children:?}");
    assert!(root_children.contains(&screw));
    for copy in &screw_copies {
        assert!(root_children.contains(copy), "component.list keeps pattern copy {copy}");
    }
    assert!(root_children.contains(&bracket));
    assert!(root_children.contains(&bracket_mirror), "component.list keeps mirror copy {bracket_mirror}");

    // World state still has all 9 bodies.
    let world = h.app.session.world_state().unwrap();
    assert_eq!(world.bodies.len(), 9, "world geometry keeps all 9 placed bodies");
}

#[test]
fn browser_handles_chained_and_multiple_patterns_on_same_source() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    let stud = h.app.run("component.create", json!({"name": "Stud"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 6, "width": 6, "height": 12, "corner": [20, 0, 0], "body_name": "StudBody"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();

    // Pattern 1: rectangular 3 copies (1 source + 2 copies)
    let pat1 =
        h.app.run("solid.pattern.rectangular", json!({"components": ["Stud"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 15})).unwrap()["feature"]
            .as_u64()
            .unwrap();
    // Pattern 2: second pattern referencing the same source (adds 2 more copies -> 5 total)
    let pat2 =
        h.app.run("solid.pattern.rectangular", json!({"components": ["Stud"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 15})).unwrap()["feature"]
            .as_u64()
            .unwrap();
    // Plus a mirror of the source (+1 copy -> 6 total)
    let mirror =
        h.app.run("component.mirror", json!({"components": ["Stud"], "plane": "YZ", "as": "instance"})).unwrap()["occurrences"][0].as_u64().unwrap();

    h.frames(4);
    let visible: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    assert_eq!(visible, vec![vec![stud]], "only the single source row is shown: {visible:?}");
    assert!(!visible.contains(&vec![mirror]));
    assert!(painted_texts(&h).iter().any(|t| t == "×6"), "combined count shows ×6");

    // Suppressing pat2 excludes its inactive copies from the count (now 1 + 2 + 1 = ×4).
    h.app.run("timeline.suppress", json!({"feature": pat2, "suppressed": true})).unwrap();
    h.frames(4);
    let visible_suppressed: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    assert_eq!(visible_suppressed, vec![vec![stud]]);
    assert!(painted_texts(&h).iter().any(|t| t == "×4"), "suppressed pattern copies excluded from count (expected ×4)");

    // Suppressing pat1 too leaves only the mirror copy (1 + 1 = ×2).
    h.app.run("timeline.suppress", json!({"feature": pat1, "suppressed": true})).unwrap();
    h.frames(4);
    assert!(painted_texts(&h).iter().any(|t| t == "×2"), "only active mirror copy remains (expected ×2)");
}

/// Render crisp BEFORE (`browser_hide_pattern_copies = false`) and AFTER (`true`) PNG screenshots
/// of the Browser tree on the synthetic assembly when `SOLIDCRAFT_BROWSER_PATTERN_COPIES_EVIDENCE`
/// is set.
#[test]
#[ignore = "writes before/after Browser PNG screenshots when SOLIDCRAFT_BROWSER_PATTERN_COPIES_EVIDENCE is set"]
fn capture_browser_pattern_copies_evidence() {
    let dir =
        std::env::var("SOLIDCRAFT_BROWSER_PATTERN_COPIES_EVIDENCE").expect("set SOLIDCRAFT_BROWSER_PATTERN_COPIES_EVIDENCE to the output folder");
    std::fs::create_dir_all(&dir).unwrap();

    for (hide, filename) in [(false, "browserpatterncopies-before.png"), (true, "browserpatterncopies-after.png")] {
        let mut h = Harness::new();
        h.app.preferences.language = "en".into();
        let _ = synthetic_pattern_and_mirror_assembly(&mut h);
        assert_eq!(h.call("ui.prefs", json!({"browser_hide_pattern_copies": hide}))["ok"], true);
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.frames(6);

        h.ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&h.ctx);
        h.ctx.set_pixels_per_point(2.0);
        let mut textures = std::collections::HashMap::new();
        let mut output = None;
        for frame in 0..8 {
            let mut drawn = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| h.app.ui(ui),
            );
            crate::ui_kit::test_textures_update(&mut textures, &drawn.textures_delta);
            drawn.textures_delta.clear();
            output = Some(drawn);
        }
        let output = output.unwrap();
        let card = crate::scenario::rect_of("browser:card").expect("browser:card rect");
        let bounds = card.expand(12.0).intersect(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0)));
        let image = crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures);
        image.save(std::path::Path::new(&dir).join(filename)).unwrap();
    }
}

#[test]
fn browser_search_reveals_hidden_pattern_copy_and_recollapses_when_cleared() {
    let mut h = Harness::new();
    let (_plate, _screw, screw_copies, _bracket, _bracket_mirror) = synthetic_pattern_and_mirror_assembly(&mut h);
    h.frames(4);

    let copy_id = screw_copies[0];
    let copy_name = h.app.session.doc.occurrences.iter().find(|o| o.id == copy_id).expect("pattern copy occurrence").name.clone();
    let hidden: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    assert!(!hidden.contains(&vec![copy_id]), "copy {copy_id} starts hidden before search: {hidden:?}");
    assert!(painted_texts(&h).iter().any(|t| t == "×6"));

    // Filtering by an individual copy's name must reveal its row rather than showing 1 hit / 0 rows.
    h.app.tree.search.show();
    h.app.tree.search.text = copy_name;
    h.frames(4);
    let during_search: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    assert!(during_search.contains(&vec![copy_id]), "copy {copy_id} row must be drawn during search: {during_search:?}");

    // Clearing the search re-collapses pattern copies under their source and restores ×6.
    h.app.tree.search.clear();
    h.frames(4);
    let after_clear: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    assert!(!after_clear.contains(&vec![copy_id]), "copy {copy_id} collapses again after search clear: {after_clear:?}");
    assert!(painted_texts(&h).iter().any(|t| t == "×6"), "×6 badge returns after search clear");
}

#[test]
fn render_source_row_keeps_hidden_copy_count_alongside_face_appearance_count() {
    let mut h = Harness::new();
    h.app.preferences.language = "en".into();
    let (_plate, screw, _screw_copies, _bracket, _bracket_mirror) = synthetic_pattern_and_mirror_assembly(&mut h);
    crate::render_workspace::enter(&mut h.app, true).unwrap();

    let screw_bodies = h.app.session.occurrence_bodies(&[screw], true).unwrap();
    assert!(!screw_bodies.is_empty());
    let point = cad_values::Vec3::new(35.0, 0.0, 24.0);
    h.app.run("appearance.assign", json!({"body": screw_bodies[0], "faces": [[point.x, point.y, point.z]], "appearance": "ABS - Red"})).unwrap();
    h.frames(4);

    let texts = painted_texts(&h);
    assert!(texts.iter().any(|t| t == "×6 · 1 face"), "Render source row keeps ×6 alongside face count: {texts:?}");
}

/// A copy put in a Browser group its source is not in keeps its row, so the group shows what it
/// holds and the source counts only the copies it stands for. A copy in its source's group is
/// hidden like any other, and picking that group still takes its body.
#[test]
fn a_copy_grouped_apart_from_its_source_keeps_its_row() {
    let mut h = Harness::new();
    let (_plate, screw, copies, bracket, mirror) = synthetic_pattern_and_mirror_assembly(&mut h);
    let keys = |ids: &[u64]| ids.iter().map(u64::to_string).collect::<Vec<_>>();
    h.app.run("browser.group", json!({"folder": "components", "name": "Spares", "items": keys(&copies[..2])})).unwrap();
    h.app.run("browser.group", json!({"folder": "components", "name": "Brackets", "items": keys(&[bracket, mirror])})).unwrap();
    h.frames(4);
    let drawn: Vec<Vec<u64>> = super::drawn_occurrences().into_iter().map(|(path, ..)| path).collect();
    for id in [copies[0], copies[1], screw, bracket] {
        assert!(drawn.contains(&vec![id]), "{id} has a row: {drawn:?}");
    }
    for id in [copies[2], copies[3], copies[4], mirror] {
        assert!(!drawn.contains(&vec![id]), "{id} is under its source: {drawn:?}");
    }
    let texts = painted_texts(&h);
    assert!(texts.iter().any(|t| t == "×4") && !texts.iter().any(|t| t == "×6"), "the screw stands for itself and three copies: {texts:?}");

    let mut cache = super::cache::Cache::default();
    cache.prepare(&h.app);
    let group = |name: &str| {
        cache.root.component_rows.iter().find_map(|r| match r {
            super::cache::ComponentRow::Group(g) if g.label == name => Some((g.count, g.placements())),
            _ => None,
        })
    };
    assert_eq!(group("Spares"), Some((2, vec![&[copies[0]][..], &[copies[1]][..]])));
    assert_eq!(group("Brackets"), Some((1, vec![&[bracket][..], &[mirror][..]])), "one row, both placements");
}

/// A row dragged to another place saves an order that still names the hidden copies where they
/// were, so turning the preference off shows them there and not at the end.
#[test]
fn dragging_a_row_keeps_the_saved_place_of_the_hidden_copies() {
    let mut h = Harness::new();
    let (plate, screw, copies, bracket, mirror) = synthetic_pattern_and_mirror_assembly(&mut h);
    let entries = |ids: &[u64]| ids.iter().map(|id| solidcraft_engine::doc::BrowserEntry::item(&id.to_string())).collect::<Vec<_>>();
    let mut before = vec![plate, screw];
    before.extend(&copies);
    before.extend([mirror, bracket]);
    let order: Vec<String> = before.iter().map(u64::to_string).collect();
    h.app.run("browser.order", json!({"folder": "components", "order": order})).unwrap();
    h.frames(4);

    let row = |id: u64| crate::scenario::handle_at(&format!("row:occurrence:{id}")).unwrap();
    let (from, to) = (row(bracket), row(plate));
    assert_eq!(h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y - 10.0, "steps": 12}))["ok"], true);
    h.frames(4);

    let mut after = vec![bracket, plate, screw];
    after.extend(&copies);
    after.push(mirror);
    assert_eq!(h.app.session.doc.browser_order.get("0/components"), Some(&entries(&after)), "only the bracket moved");
}
