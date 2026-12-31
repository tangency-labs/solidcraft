use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::{PickMode, Sel};

use crate::scenario::Harness;
use crate::viewport::Hit;

/// A 40 × 30 × 20 box `Base` with a 10 mm cube joined on top: its top face is the cube's feature's,
/// its bottom face the box's. Returns the two features' ids.
fn stacked(h: &mut Harness) -> (u64, u64) {
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Base"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 20], "operation": "join"})).unwrap();
    let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
    (ids[0], ids[1])
}

/// The face of `body` whose triangles lie highest (`top`) or lowest, as a hit.
fn face(h: &Harness, body: &str, top: bool) -> Hit {
    let st = crate::open_meshing::session_world(&h.app.session);
    let m = st.body(body).unwrap().mesh();
    let mut faces: std::collections::BTreeMap<u32, (Vec3, f64)> = Default::default();
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let [a, b, c] = m.tri(t).unwrap();
        let e = faces.entry(*f).or_insert((Vec3::ZERO, 0.0));
        e.0 += (a + b + c) / 3.0;
        e.1 += 1.0;
    }
    let (index, point) = faces
        .into_iter()
        .map(|(f, (sum, n))| (f as usize, sum / n))
        .max_by(|a, b| if top { a.1.z.total_cmp(&b.1.z) } else { b.1.z.total_cmp(&a.1.z) })
        .unwrap();
    Hit::Face { body: body.into(), index, point }
}

fn picks(h: &Harness, hit: &Hit) -> Option<Sel> {
    crate::viewport::candidate(&h.app, std::slice::from_ref(hit)).map(|(_, sel)| sel)
}

fn set_mode(h: &mut Harness, mode: PickMode) {
    h.call("engine.execute", json!({"command": "select.mode", "params": {"mode": mode}}));
    h.frames(1);
    assert_eq!(h.app.ui.pick_mode, mode);
}

/// Each mode turns a click on a face into its own kind of object (#4255); without components a
/// body is its own part and component, and the sketch mode picks no faces at all.
#[test]
fn each_mode_picks_its_object_from_a_face() {
    let mut h = Harness::new();
    let (block, cube) = stacked(&mut h);
    let (top, bottom) = (face(&h, "Base", true), face(&h, "Base", false));
    let Hit::Face { index, .. } = top else { panic!("a face") };
    set_mode(&mut h, PickMode::Faces);
    assert!(matches!(picks(&h, &top), Some(Sel::Face { index: i, .. }) if i == index));
    let body = Some(Sel::Body { name: "Base".into() });
    set_mode(&mut h, PickMode::Bodies);
    assert_eq!(picks(&h, &top), body);
    set_mode(&mut h, PickMode::Features);
    assert_eq!(picks(&h, &top), Some(Sel::Feature { id: cube }));
    assert_eq!(picks(&h, &bottom), Some(Sel::Feature { id: block }));
    for mode in [PickMode::Parts, PickMode::Components] {
        set_mode(&mut h, mode);
        assert_eq!(picks(&h, &top), body, "{mode:?}");
    }
    set_mode(&mut h, PickMode::Sketch);
    assert_eq!(picks(&h, &top), None);
}

/// Parts picks the innermost placement holding the body, Components the top-level one; a body of
/// the top-level design is still its own.
#[test]
fn parts_and_components_pick_the_placements_holding_the_body() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Frame"})).unwrap();
    h.app.run("component.create", json!({"name": "Bracket", "parent": "Frame"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 5, "body_name": "Plate"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "Loose"})).unwrap();
    let occurrences = &h.app.session.doc.occurrences;
    let frame = occurrences.iter().find(|o| o.parent == 0).unwrap().id;
    let bracket = occurrences.iter().find(|o| o.parent != 0).unwrap().id;
    let plate = h.app.session.occurrence_bodies(&[frame, bracket], false).unwrap().remove(0);
    let (placed, loose) = (face(&h, &plate, true), face(&h, "Loose", true));
    set_mode(&mut h, PickMode::Parts);
    assert_eq!(picks(&h, &placed), Some(Sel::Occurrence { path: vec![frame, bracket] }));
    assert_eq!(picks(&h, &loose), Some(Sel::Body { name: "Loose".into() }));
    set_mode(&mut h, PickMode::Components);
    assert_eq!(picks(&h, &placed), Some(Sel::Occurrence { path: vec![frame] }));
    assert_eq!(picks(&h, &loose), Some(Sel::Body { name: "Loose".into() }));
}

/// The Parts mode and Render's Ctrl-drop share one walk (#6426 had its own): each copy of a
/// repeated, nested placement is its own part, and a body of the top-level design is its own.
#[test]
fn every_copy_of_a_repeated_nested_placement_is_its_own_part() {
    let mut h = Harness::new();
    let frame = h.app.run("component.create", json!({"name": "Frame"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("component.create", json!({"name": "Bracket", "parent": "Frame"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 5, "body_name": "Plate"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.copy", json!({"component": "Bracket", "parent": "Frame", "translate": [30, 0, 0]})).unwrap();
    h.app.run("occurrence.copy", json!({"component": frame, "translate": [0, 50, 0]})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0], "body_name": "Loose"})).unwrap();
    crate::browser::prepare_body_paths(&mut h.app);
    let bodies: Vec<String> = crate::open_meshing::session_world(&h.app.session).bodies.iter().map(|b| b.name.clone()).collect();
    let parts: Vec<Sel> = bodies.iter().map(|b| crate::selection_mode::part_of(&h.app, b)).collect();
    let paths: std::collections::BTreeSet<Vec<u64>> =
        parts.iter().filter_map(|p| if let Sel::Occurrence { path } = p { Some(path.clone()) } else { None }).collect();
    assert_eq!(paths.len(), 4, "two Brackets in each of two Frames: {paths:?}");
    assert!(paths.iter().all(|p| p.len() == 2), "{paths:?}");
    assert!(parts.contains(&Sel::Body { name: "Loose".into() }));
}

/// The selection filter narrows the mode: "Faces" off still lets a whole-object mode pick through
/// a face (as "Select bodies" did), edges and vertices belong to Faces & edges alone, and the
/// sketch kinds apply in every mode.
#[test]
fn the_filter_narrows_the_mode() {
    let mut h = Harness::new();
    stacked(&mut h);
    let top = face(&h, "Base", true);
    let edge = Hit::Edge { body: "Base".into(), index: 0, mid: Vec3::ZERO, point: Vec3::ZERO };
    let curve = Hit::SketchCurve { sketch: 1, id: "c1".into(), straight: true, point: Vec3::ZERO, ink_frame: None };
    let allowed = |h: &Harness, hit: &Hit| crate::pick_policy::idle_takes(&h.app, hit);
    h.app.ui.pick_off = vec!["faces".into()];
    set_mode(&mut h, PickMode::Faces);
    assert!(!allowed(&h, &top) && allowed(&h, &edge));
    for mode in [PickMode::Bodies, PickMode::Features, PickMode::Parts, PickMode::Components] {
        set_mode(&mut h, mode);
        assert!(allowed(&h, &top) && !allowed(&h, &edge), "{mode:?}");
    }
    h.app.ui.pick_off = vec!["edges".into()];
    set_mode(&mut h, PickMode::Faces);
    assert!(allowed(&h, &top) && !allowed(&h, &edge));
    set_mode(&mut h, PickMode::Sketch);
    assert!(!allowed(&h, &top) && !allowed(&h, &edge) && allowed(&h, &curve));
    // Sketch geometry is a sketch's own: no plane, axis or construction point.
    let plane = Hit::Plane { name: "XY".into(), point: Vec3::ZERO, feature: None };
    for construction in
        [plane.clone(), Hit::Axis { name: "Z".into(), feature: None }, Hit::ConstructionPoint { name: "Point1".into(), feature: None }]
    {
        assert!(!allowed(&h, &construction), "{construction:?}");
    }
    set_mode(&mut h, PickMode::Faces);
    assert!(allowed(&h, &plane), "every other mode picks a plane");
    set_mode(&mut h, PickMode::Sketch);
    h.app.ui.pick_off = vec!["sketch_curves".into()];
    assert!(!allowed(&h, &curve));
}

/// `select.mode`, `ui.set` (`pickMode`, and the older `pickBodies`) and `ui.inspect` reach the one
/// setting, which is saved with the preferences; an older "select bodies" opens as Bodies.
#[test]
fn the_mode_through_commands_ui_set_and_saved_preferences() {
    let mut h = Harness::new();
    set_mode(&mut h, PickMode::Features);
    assert_eq!(h.call("ui.inspect", json!({}))["result"]["ui"]["pickMode"], "features");
    assert!(h.app.run("select.mode", json!({"mode": "edges"})).is_err());
    assert_eq!(h.app.ui.pick_mode, PickMode::Features);
    h.call("ui.set", json!({"pickMode": "parts"}));
    assert_eq!(h.app.ui.pick_mode, PickMode::Parts);
    h.call("ui.set", json!({"pickBodies": true}));
    assert_eq!(h.app.ui.pick_mode, PickMode::Bodies);
    h.call("ui.set", json!({"pickBodies": false}));
    assert_eq!(h.app.ui.pick_mode, PickMode::Faces);
    // The older flags are each about one mode: true picks it, components before bodies; false goes back to Faces &
    // edges only from its own mode; a `pickMode` beside them wins.
    for (set, from, to) in [
        (json!({"pickComponents": true}), PickMode::Faces, PickMode::Parts),
        (json!({"pickComponents": true, "pickBodies": true}), PickMode::Faces, PickMode::Parts),
        (json!({"pickComponents": false}), PickMode::Parts, PickMode::Faces),
        (json!({"pickComponents": false}), PickMode::Bodies, PickMode::Bodies),
        (json!({"pickBodies": false}), PickMode::Parts, PickMode::Parts),
        (json!({"pickComponents": true, "pickMode": "features"}), PickMode::Faces, PickMode::Features),
    ] {
        set_mode(&mut h, from);
        h.call("ui.set", set.clone());
        assert_eq!(h.app.ui.pick_mode, to, "{set} from {from:?}");
    }
    // An older flag that isn't true or false is refused, as any `ui.set` value of the wrong kind is,
    // and changes nothing.
    set_mode(&mut h, PickMode::Features);
    for set in [json!({"pickBodies": "true"}), json!({"pickComponents": 1}), json!({"pickBodies": null, "tab": "MODEL"})] {
        let reply = h.call("ui.set", set.clone());
        assert_eq!(reply["ok"], false, "{set}: {reply}");
        assert_eq!(h.app.ui.pick_mode, PickMode::Features, "{set}");
    }
    let reopened = |prefs: &str| {
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.load_prefs(prefs);
        app.ui.pick_mode
    };
    for mode in PickMode::ALL {
        h.app.ui.pick_mode = mode;
        assert_eq!(reopened(&h.app.prefs()), mode);
    }
    assert_eq!(reopened(r#"{"pick_bodies": true}"#), PickMode::Bodies);
    assert_eq!(reopened(r#"{"pick_bodies": false}"#), PickMode::Faces);
    assert_eq!(reopened(r#"{"pick_mode": "dim", "pick_bodies": true}"#), PickMode::Faces);
}

/// The navigation bar's selection-mode slot (#6585): a menu row runs `select.mode`, and the slot
/// shows the mode's icon, a small button like its neighbours (owner, 12-09). The menu lists the five modes that pick from the model, then
/// sketch geometry.
#[test]
fn the_bar_slot_switches_the_mode_and_shows_it() {
    let mut h = Harness::new();
    h.frames(2);
    let slot = crate::navigation_bar::find("selection_mode").unwrap();
    for mode in [PickMode::Components, PickMode::Sketch, PickMode::Faces] {
        let log = h.app.session.log.len();
        h.step(&json!({"click": {"handle": "nav:slot:selection_mode"}})).unwrap();
        let rows: Vec<f32> = PickMode::ALL
            .iter()
            .map(|m| crate::scenario::handle_at(&format!("nav:selection:{}", crate::selection_mode::id(*m))).unwrap().y)
            .collect();
        assert!(rows.is_sorted(), "the menu lists the modes in order: {rows:?}");
        h.step(&json!({"click": {"handle": format!("nav:selection:{}", crate::selection_mode::id(mode))}})).unwrap();
        assert_eq!(h.app.ui.pick_mode, mode);
        let label = solidcraft_engine::find_command("select.mode").unwrap().label;
        let echo = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language).format("ui.command_done", &[("command", label)]);
        assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "{mode:?}: select.mode was not run");
        let icon = crate::navigation_slots::selection_mode_icons().find(|(m, _)| *m == mode).unwrap().1;
        assert_eq!(slot.current_icon(crate::navigation_slots::value(&h.app.ui, slot)), icon);
        // Icon only by default: the button's text is the slot's name, which its tooltip shows with the mode's.
        assert_eq!(crate::navigation_bar_view::slot_text(&h.app, slot), h.app.tr_by_id(slot.label));
    }
    // Render picks through its own filter, and an open sketch its own geometry: the slot leaves
    // the bar in both.
    let on_bar = |h: &mut Harness| {
        h.frames(2);
        crate::scenario::handle_at("nav:slot:selection_mode").is_some()
    };
    assert!(on_bar(&mut h));
    crate::render_workspace::enter(&mut h.app, true).unwrap();
    assert!(!on_bar(&mut h));
    crate::render_workspace::enter(&mut h.app, false).unwrap();
    assert!(on_bar(&mut h));
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    assert!(!on_bar(&mut h));
}

/// The pointer lights what a click would pick: the hovered face's feature, its body; nothing
/// whole while a dialog is open.
#[test]
fn hover_lights_what_a_click_would_pick() {
    let mut h = Harness::new();
    let (_, cube) = stacked(&mut h);
    let top = face(&h, "Base", true);
    set_mode(&mut h, PickMode::Features);
    name_under(&mut h, &top);
    let shown = |h: &Harness, sel: Sel| crate::viewport::displayed_selection(&h.app, &sel);
    let lit = crate::selection_mode::hovered(&h.app, Some(&top));
    assert!(!lit.is_empty() && lit.iter().all(|s| matches!(s, Sel::Face { .. })), "{lit:?}");
    assert_eq!(lit, shown(&h, Sel::Feature { id: cube }));
    set_mode(&mut h, PickMode::Bodies);
    assert_eq!(crate::selection_mode::hovered(&h.app, Some(&top)), shown(&h, Sel::Body { name: "Base".into() }));
    set_mode(&mut h, PickMode::Faces);
    assert!(crate::selection_mode::hovered(&h.app, Some(&top)).is_empty());
    set_mode(&mut h, PickMode::Bodies);
    h.step(&json!({"start": "solid.fillet"})).unwrap();
    h.frames(1);
    assert!(h.app.dialog.is_some());
    assert!(crate::selection_mode::hovered(&h.app, Some(&top)).is_empty());
}

/// Puts the pointer on `hit` and has the face names its light needs worked out, as the frames after
/// do.
fn name_under(h: &mut Harness, hit: &Hit) {
    crate::timeline::finish_naming();
    h.app.viewport.hover = Some(hit.clone());
    crate::timeline::name_followed(&h.app);
    crate::timeline::finish_naming();
}

/// In the Features mode the pointer over a body nobody named, as after a command, works out no
/// face names: nothing lights at first, then the faces of the face's own feature once a thread has
/// worked the names out, the pointer holding still. A click does not settle for less meanwhile: it
/// takes the face's own feature, not the one that made the body.
#[test]
fn hovering_in_the_features_mode_does_not_name_a_body_nobody_named() {
    use solidcraft_engine::doc::naming::{face_names, face_names_ready};
    let plate = || {
        let mut h = Harness::new();
        set_mode(&mut h, PickMode::Features);
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Base"})).unwrap();
        h.app.run("solid.hole", json!({"position": [30, 20, 10], "diameter": 8, "depth": "10 mm"})).unwrap();
        // Exact names of the cut can already be resolved when its evaluation is cached. An in-place
        // Move keeps its naming history instead of detaching it for the cache, so the hover meets a
        // genuinely unnamed body while the hole stays the wall's maker.
        h.app.run("solid.move", json!({"bodies": ["Base"], "translate": [1, 0, 0]})).unwrap();
        let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
        crate::timeline::finish_naming();
        // The body's own feature is the one that last changed it; the hole still made the wall.
        let block = crate::open_meshing::session_world(&h.app.session).body("Base").unwrap().feature;
        (h, block, ids[1])
    };
    // The hole's wall, found on another plate, so nobody asks these for their names.
    let (twin, _, made) = plate();
    let twin = crate::open_meshing::session_world(&twin.app.session);
    let index = face_names(twin.body("Base").unwrap())
        .iter()
        .position(|name| solidcraft_engine::doc::persistent_name::made_by(name) == Some(made))
        .expect("the hole's wall");
    let wall = Hit::Face { body: "Base".into(), index, point: Vec3::new(35.0, 20.0, 5.0) };
    let named = |h: &Harness| face_names_ready(crate::open_meshing::session_world(&h.app.session).body("Base").unwrap()).is_some();

    let (mut h, _, hole) = plate();
    h.app.viewport.hover = Some(wall.clone());
    assert!(!named(&h), "nobody named the body");
    assert!(crate::selection_mode::hovered(&h.app, Some(&wall)).is_empty(), "nothing lights while the feature is not known");
    let known = crate::viewport::followed_names_known(&h.app);
    assert!(!named(&h), "the hover worked the names out");
    assert!(crate::timeline::name_followed(&h.app), "a thread works them out, and the window keeps drawing");
    crate::timeline::finish_naming();
    assert!(named(&h));
    assert_ne!(crate::viewport::followed_names_known(&h.app), known, "the highlight is made again");
    let lit = crate::selection_mode::hovered(&h.app, Some(&wall));
    assert!(!lit.is_empty(), "the feature's faces light");
    assert_eq!(lit, crate::viewport::displayed_selection(&h.app, &Sel::Feature { id: hole }));

    let (h, block, hole) = plate();
    let hover = crate::selection_mode::whole_pick(&h.app, "Base", index, crate::selection_mode::For::Hover);
    assert_eq!(hover, Some(Sel::Feature { id: block }), "the body's feature stands in under the pointer");
    assert!(!named(&h));
    assert_eq!(picks(&h, &wall), Some(Sel::Feature { id: hole }), "a click takes the face's own");
}

/// A real click on the model selects the mode's object; Select Other offers a body behind a face
/// only in Faces & edges (a whole-object mode already turns the face into one).
#[test]
fn a_click_and_select_other_follow_the_mode() {
    let mut h = Harness::new();
    let (block, _) = stacked(&mut h);
    h.call("ui.view", json!({"view": "front"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.frames(2);
    // Low on the front face: the block's own face, below the cube.
    let r = h.app.viewport.rect.unwrap();
    let p = egui::pos2(r.center().x, r.center().y + r.height() * 0.15);
    // Body rows: Faces & edges adds one behind the face; Bodies' own pick is one; Features has none.
    let body_rows = |h: &Harness| {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        crate::select_other::rows(&h.app, &proj, p).iter().filter(|row| matches!(row.sel, Sel::Body { .. })).count()
    };
    for (mode, want, rows) in [
        (PickMode::Faces, None, 1),
        (PickMode::Bodies, Some(Sel::Body { name: "Base".into() }), 1),
        (PickMode::Features, Some(Sel::Feature { id: block }), 0),
    ] {
        set_mode(&mut h, mode);
        h.app.session.selection.clear();
        // A click of its own, past the double-click window: a double-click on a face opens the
        // editor of its feature.
        h.frames(30);
        h.call("ui.click", json!({"x": p.x, "y": p.y}));
        let picked = h.app.session.selection.first().cloned();
        match &want {
            None => assert!(matches!(picked, Some(Sel::Face { .. })), "{mode:?}: {picked:?}"),
            Some(w) => assert_eq!(picked.as_ref(), Some(w), "{mode:?}"),
        }
        assert_eq!(body_rows(&h), rows, "{mode:?}");
    }
}

#[test]
fn pick_filters_count_toggle_and_reset_without_changing_the_mode() {
    let mut app = crate::SolveApp::new(Default::default(), Default::default());
    assert_eq!((app.ui.pick_mode, super::filters_off(&app)), (PickMode::Faces, 0), "faces, edges and vertices are all pickable by default");
    super::toggle_filter(&mut app, "vertices");
    super::toggle_filter(&mut app, "dimensions");
    assert_eq!(super::filters_off(&app), 2);
    super::toggle_filter(&mut app, "vertices");
    assert_eq!(super::filters_off(&app), 1);
    super::set(&mut app, PickMode::Bodies);
    assert_eq!(super::filters_off(&app), 1, "a mode keeps the filters it narrows by");
    app.ui.lasso_select = true;
    super::reset_filters(&mut app);
    assert_eq!((super::filters_off(&app), app.ui.lasso_select, app.ui.pick_mode), (0, false, PickMode::Bodies));
}

/// Pick only in this sketch (#29459): off, every pick is as before; on, a pick in the edited sketch
/// keeps only its own curves, points and profiles and an origin axis that is its own x or y. Tools
/// that reach into the model and dialogs other than the sketch's own still pick everything.
#[test]
fn pick_only_in_this_sketch_keeps_picks_to_the_edited_sketch() {
    use crate::sketch_pick_scope::{applies, keep_inside};
    use cad_values::Vec2;
    let mut h = Harness::new();
    stacked(&mut h);
    let other = h.app.run("sketch.create", json!({"plane": "XZ"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [10, 10]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let own = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.frames(1);
    assert_eq!(crate::sketch_view::active_sketch(&h.app), Some(own));
    let curve = |sketch| Hit::SketchCurve { sketch, id: "l1".into(), straight: true, point: Vec3::ZERO, ink_frame: None };
    let axis = |name: &str| Hit::Axis { name: name.into(), feature: None };
    let top = face(&h, "Base", true);
    let all = vec![
        curve(own),
        Hit::SketchPoint { sketch: own, id: "origin".into(), at: Vec2::ZERO },
        Hit::Profile { sketch: own, index: 0 },
        axis("X"),
        axis("Z"),
        Hit::Axis { name: "X".into(), feature: Some(1) },
        curve(other),
        top.clone(),
        Hit::Edge { body: "Base".into(), index: 0, mid: Vec3::ZERO, point: Vec3::ZERO },
        Hit::Vertex { body: "Base".into(), point: Vec3::ZERO },
        Hit::Plane { name: "XZ".into(), point: Vec3::ZERO, feature: None },
    ];
    assert_eq!(keep_inside(&h.app, None, all.clone()), all, "off by default");
    h.app.preferences.sketch_picks_inside_only = true;
    assert_eq!(keep_inside(&h.app, None, all.clone()), all[..4].to_vec());

    // A real pick over the box's top face finds the face only with the option off.
    h.call("ui.view", json!({"view": "fit"}));
    h.frames(2);
    let at = h.at(&json!({"world": [30, 20, 20]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let pos = egui::pos2(at[0] as f32, at[1] as f32);
    assert!(!crate::viewport::pick(&h.app, &proj, pos).iter().any(|hit| matches!(hit, Hit::Face { .. })));
    h.app.preferences.sketch_picks_inside_only = false;
    assert!(crate::viewport::pick(&h.app, &proj, pos).iter().any(|hit| matches!(hit, Hit::Face { .. })));
    h.app.preferences.sketch_picks_inside_only = true;

    // Drawing tools stay inside; tools and dialogs that take model geometry reach it.
    h.app.start("sketch.line");
    h.frames(1);
    assert!(applies(&h.app, h.app.tool.as_ref()));
    h.app.start("sketch.include_3d");
    h.frames(1);
    assert!(!applies(&h.app, h.app.tool.as_ref()));
    h.app.tool = None;
    h.app.start("sketch.project");
    h.frames(1);
    assert!(h.app.dialog.is_some());
    assert!(!applies(&h.app, None));
    h.app.dialog = None;

    // In a sketch on the box's top face the model's X axis isn't the sketch's own.
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"face": [30, 20, 20]}, "project_edges": false})).unwrap();
    h.frames(1);
    assert_eq!(keep_inside(&h.app, None, vec![axis("X"), top]), Vec::<Hit>::new());
}

/// Pick only in this sketch (#29459): Include 3D Geometry still picks another sketch's point when
/// its click is handled (the tool is then out of `app.tool`), and an idle click takes the edited
/// sketch's own point even where another sketch's point lies nearer.
#[test]
fn pick_only_in_this_sketch_lets_include_3d_reach_out_and_keeps_the_own_point() {
    let mut h = Harness::new();
    let src = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let theirs = h.app.run("sketch.point", json!({"point": [25, 15]})).unwrap()["point"].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();
    let dst = h.app.run("sketch.create", json!({"plane": "XY", "offset": 60})).unwrap()["sketch"].as_u64().unwrap();
    h.app.preferences.sketch_picks_inside_only = true;
    h.app.cam.yaw = 0.6;
    h.app.cam.pitch = 0.5;
    h.app.cam.target = Vec3::new(25.0, 15.0, 30.0);
    h.app.cam.distance = 180.0;
    h.app.start("sketch.include_3d");
    h.frames(2);
    let at = h.at(&json!({"world": [25, 15, 0]})).unwrap();
    h.call("ui.click", json!({"x": at[0], "y": at[1]}));
    h.frames(2);
    let wires = |h: &Harness| crate::open_meshing::session_world(&h.app.session).sketch(dst).unwrap().sketch.wires.len();
    assert_eq!(wires(&h), 1, "Include 3D Geometry takes the other sketch's point with the option on");
    h.app.tool = None;

    // Another sketch's point nearer the pointer than the edited sketch's own one.
    h.app.run("sketch.finish", json!({})).unwrap();
    let own_sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let own = h.app.run("sketch.point", json!({"point": [25.8, 15]})).unwrap()["point"].as_str().unwrap().to_string();
    h.frames(2);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let screen = |p: Vec3| proj.to_screen(p).unwrap();
    let (s_theirs, s_own) = (screen(Vec3::new(25.0, 15.0, 0.0)), screen(Vec3::new(25.8, 15.0, 0.0)));
    let apart = s_theirs.distance(s_own);
    assert!((3.0..6.0).contains(&apart), "the two points are {apart} px apart");
    let pos = s_theirs + (s_theirs - s_own).normalized() * 1.0;
    let first = |h: &Harness| {
        crate::viewport::pick(&h.app, &proj, pos).into_iter().find_map(|hit| match hit {
            Hit::SketchPoint { sketch, id, .. } => Some((sketch, id)),
            _ => None,
        })
    };
    h.app.preferences.sketch_picks_inside_only = false;
    assert_eq!(first(&h), Some((src, theirs)), "off: the nearer point of the other sketch");
    h.app.preferences.sketch_picks_inside_only = true;
    assert_eq!(first(&h), Some((own_sketch, own)), "on: the sketch's own point");
}

/// Pick only in this sketch (#29459): a click inside the edited sketch's profile takes it, though
/// another sketch's smaller profile there would otherwise win.
#[test]
fn pick_only_in_this_sketch_takes_its_own_profile_under_a_smaller_one() {
    let mut h = Harness::new();
    let other = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [25, 15], "radius": 3})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let own = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [25, 15], "radius": 10})).unwrap();
    h.call("ui.view", json!({"view": "fit"}));
    h.frames(2);
    let at = h.at(&json!({"world": [26.5, 15, 0]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let profile = |h: &Harness| {
        crate::viewport::pick(&h.app, &proj, egui::pos2(at[0] as f32, at[1] as f32)).into_iter().find_map(|hit| match hit {
            Hit::Profile { sketch, .. } => Some(sketch),
            _ => None,
        })
    };
    assert_eq!(profile(&h), Some(other), "off: the smaller profile of the other sketch");
    h.app.preferences.sketch_picks_inside_only = true;
    assert_eq!(profile(&h), Some(own), "on: the sketch's own profile");
}

/// A sketch tool that does nothing with a model face leaves the face under the pointer unlit; a
/// face under a tool that takes faces lights as before. An edge is lit only under a tool that
/// takes edges, not under one that places points.
#[test]
fn a_face_is_lit_under_a_sketch_tool_only_when_the_tool_takes_faces() {
    let mut h = Harness::new();
    stacked(&mut h);
    let top = face(&h, "Base", true);
    let edge = Hit::Edge { body: "Base".into(), index: 0, mid: Vec3::ZERO, point: Vec3::ZERO };
    let lights = |h: &Harness, hit: &Hit| crate::pick_policy::lights(&h.app, hit);
    assert!(lights(&h, &top), "no tool");
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    assert!(lights(&h, &top), "a sketch with no tool");
    for cmd in ["sketch.line", "sketch.trim", "sketch.dimension", "sketch.constraint.parallel"] {
        h.app.start(cmd);
        h.frames(1);
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some(cmd));
        assert!(!lights(&h, &top), "{cmd}");
        assert_eq!(lights(&h, &edge), cmd != "sketch.line", "{cmd}");
    }
    // Project takes faces: its window's input decides the pick, and the face is lit.
    h.app.start("sketch.project");
    h.frames(1);
    assert!(h.app.tool.is_some() || h.app.dialog.is_some(), "Project started");
    assert!(lights(&h, &top) && lights(&h, &edge));
    // The tools that click model geometry keep their faces; the ones that click the sketch don't.
    assert!(crate::sketch_tools::picks_model("sketch.include_3d") && crate::sketch_tools::picks_model("sketch.project_to_surface"));
    assert!(!crate::sketch_tools::picks_model("sketch.trim") && !crate::sketch_tools::picks_model("sketch.ellipse"));
}

/// A tool that places points on a 2D sketch lights neither a body's edge nor a profile's outline,
/// which its points never snap along, but still lights the corners they do snap to.
#[test]
fn a_drawing_tool_lights_only_what_its_points_snap_to() {
    let mut h = Harness::new();
    stacked(&mut h);
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let edge = Hit::Edge { body: "Base".into(), index: 0, mid: Vec3::ZERO, point: Vec3::ZERO };
    let vertex = Hit::Vertex { body: "Base".into(), point: Vec3::ZERO };
    let profile = Hit::Profile { sketch, index: 0 };
    let lights = |h: &Harness, hit: &Hit| crate::pick_policy::lights(&h.app, hit);
    assert!(lights(&h, &edge) && lights(&h, &profile), "a sketch with no tool");
    for cmd in ["sketch.line", "sketch.rectangle.two_point", "sketch.circle.center", "sketch.ellipse", "sketch.spline.fit_point"] {
        h.app.start(cmd);
        h.frames(1);
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some(cmd));
        assert!(!lights(&h, &edge), "{cmd}: edge");
        assert!(!lights(&h, &profile), "{cmd}: profile");
        assert!(lights(&h, &vertex), "{cmd}: vertex");
    }
}
