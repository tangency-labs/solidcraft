use cad_geom::det::DetMath;
use serde_json::json;

use super::*;
use crate::scenario::Harness;

/// A 40 × 30 rectangle sketched on XY.
/// An app with a tool library file of its own, so tests do not share one.
fn lab() -> Harness {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("solidcraft-ui-tools-{}-{n}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut h = Harness::new();
    h.app.manufacture.library = Some(path.to_string_lossy().to_string());
    h
}

/// Defines the library's next tool from the toolbar: a 6 mm end mill at 10000 rev/min and 600 mm/min.
fn define_tool(h: &mut Harness) {
    fill(h, "cam.tool.define", |f| {
        let Form::Tool(tool) = f else { panic!("not a tool form") };
        assert!(tool.library && !tool.editing);
        tool.spindle_rpm = "10000".into();
        tool.feed = "600".into();
    });
}

fn sketched() -> Harness {
    let mut h = lab();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Pocket"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h
}

/// Starts `id` from the toolbar, lets `edit` fill the form in, and presses OK.
fn fill(h: &mut Harness, id: &str, edit: impl FnOnce(&mut Form)) {
    h.app.start(id);
    assert!(h.app.manufacture.open || h.app.manufacture.tools_open, "{id} opens its window");
    edit(h.app.manufacture.form.as_mut().unwrap_or_else(|| panic!("{id} has no form")));
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error, None, "{id}");
    assert!(h.app.manufacture.form.is_none(), "the form closes when its command succeeds");
}

#[test]
fn toolbar_forms_make_a_job_and_its_toolpath_is_drawn() {
    let mut h = sketched();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});
    // The form starts on the newest sketch and the first tool; only the depth is typed.
    fill(&mut h, "cam.op.pocket", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        assert_eq!((op.sketch.as_str(), op.tool.as_str()), ("Pocket", "1"));
        op.bottom = "-3 mm".into();
    });
    let m = &h.app.session.doc.manufacture;
    assert_eq!((m.tools.len(), m.setups.len(), m.setups[0].operations.len()), (1, 1, 1));

    h.frames(3);
    assert!(h.widget("Toolpaths").is_some() && h.widget("Pocket1  (pocket, T1)").is_some(), "the window lists the operation");
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let drawn = segments(&h.app, &proj);
    assert!(drawn.iter().any(|s| s.2) && drawn.iter().any(|s| !s.2), "cuts and rapids are drawn: {}", drawn.len());
    // The 6 mm tool's outer pass is 3 mm inside the 40 × 30 pocket, 3 mm down.
    let low = paths(&mut h.app).iter().flatten().filter(|p| p.1).fold([f64::INFINITY; 3], |m, p| [m[0].min(p.0.x), m[1].min(p.0.y), m[2].min(p.0.z)]);
    assert!((low[0] - 3.0).abs() < 1e-6 && (low[1] - 3.0).abs() < 1e-6 && (low[2] + 3.0).abs() < 1e-9, "{low:?}");

    // Hidden toolpaths are not drawn; a closed window draws none either.
    h.app.manufacture.show_paths = false;
    assert!(segments(&h.app, &proj).is_empty());
    h.app.manufacture.show_paths = true;
    h.app.manufacture.open = false;
    assert!(segments(&h.app, &proj).is_empty());
}

#[test]
fn disable_an_operation_and_recalculate_cam_paths() {
    let mut h = sketched();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});
    fill(&mut h, "cam.op.pocket", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        op.bottom = "-3 mm".into();
    });
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert!(!segments(&h.app, &proj).is_empty());
    h.step(&json!({"widget": "Disable"})).unwrap();
    h.frames(2);
    assert!(h.app.session.doc.manufacture.setups[0].operations[0].disabled);
    assert!(h.widget("Disabled").is_some() && h.widget("Enable").is_some());
    assert!(segments(&h.app, &proj).is_empty());
    h.step(&json!({"widget": "Enable"})).unwrap();
    h.frames(2);
    h.app.manufacture.show_paths = false;
    h.app.manufacture.show_setups = false;
    h.app.manufacture.cache = None;
    let revision = h.app.session.revision;
    h.step(&json!({"widget": "Recalculate All"})).unwrap();
    assert_eq!(h.app.session.revision, revision);
    assert!(h.app.manufacture.show_paths);
    assert!(h.app.manufacture.cache.as_ref().is_some_and(|(_, paths, _, _)| paths.len() == 1));
}

#[test]
fn toolpath_follows_the_design_and_errors_stay_in_the_window() {
    let mut h = sketched();
    h.app.run("parameters.add", json!({"name": "depth", "expression": "2 mm"})).unwrap();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});
    fill(&mut h, "cam.op.pocket", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        op.bottom = "-depth".into();
    });
    let lowest = |h: &mut Harness| paths(&mut h.app).iter().flatten().map(|p| p.0.z).fold(f64::INFINITY, f64::min);
    assert_eq!(lowest(&mut h), -2.0);
    h.app.run("parameters.change", json!({"name": "depth", "expression": "4 mm"})).unwrap();
    assert_eq!(lowest(&mut h), -4.0);

    // A form the engine refuses stays open with the reason.
    h.app.start("cam.op.pocket");
    if let Some(Form::Op(op)) = &mut h.app.manufacture.form {
        op.tool = "7".into();
    }
    apply(&mut h.app);
    assert!(h.app.manufacture.error.as_deref().is_some_and(|e| e.contains("no tool 7")), "{:?}", h.app.manufacture.error);
    assert!(h.app.manufacture.form.is_some());
    // So does one that is not a number.
    if let Some(Form::Op(op)) = &mut h.app.manufacture.form {
        op.feed = "fast".into();
    }
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error.as_deref(), Some("The feed must be a number"));
    assert_eq!(h.app.session.doc.manufacture.setups[0].operations.len(), 1);
    h.frames(2);
}

#[test]
fn selected_faces_become_the_operation_s_geometry() {
    let mut h = lab();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});
    let top = cad_values::Vec3::new(30.0, 20.0, 10.0);
    h.app.session.selection = crate::dialogs::face_sel(&h.app.session, top).into_iter().collect();
    assert_eq!(h.app.session.selection.len(), 1);
    // Nothing is typed: the outline and both heights come from the face and its body.
    fill(&mut h, "cam.op.contour", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        assert_eq!((op.faces.len(), op.bottom.as_str()), (1, ""));
    });
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in paths(&mut h.app).iter().flatten().filter(|p| p.1) {
        (low, high) = (low.min(p.0.z), high.max(p.0.z));
    }
    assert!(low.abs() < 1e-9 && high <= 10.0 + 1e-9, "{low} {high}");
    h.frames(2);
    // With a face selected an open form offers to cut it; a sketch can still be used instead.
    h.app.start("cam.op.pocket");
    h.frames(2);
    assert!(h.widget("1 picked").is_some() && h.widget("Use a sketch").is_some());
}

#[test]
fn selected_profile_drives_contour_create_edit_and_all_profiles() {
    let mut h = lab();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Circles"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [8, 10], "radius": 4})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [32, 10], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Other"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [52, 10], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});

    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Circles").unwrap().id;
    let other = h.app.session.doc.features.iter().find(|f| f.name == "Other").unwrap().id;
    h.app.session.selection = vec![
        solidcraft_engine::Sel::Profile { sketch, index: 1 },
        solidcraft_engine::Sel::Profile { sketch: other, index: 0 },
        solidcraft_engine::Sel::Profile { sketch, index: 0 },
        solidcraft_engine::Sel::Profile { sketch, index: 1 },
    ];
    assert_eq!(selected_profile_group(&h.app), Some((sketch, vec![0, 1])));
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 1 }];
    h.app.start("cam.op.contour");
    let Some(Form::Op(mut form)) = h.app.manufacture.form.clone() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Circles", [1].as_slice()));

    // The selection action can switch back to the selected profile's sketch.
    form.sketch = "Other".into();
    form.profiles = vec![0];
    h.app.manufacture.form = Some(Form::Op(form));
    h.frames(2);
    h.step(&json!({"widget": "Use selected profile(s)"})).unwrap();
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Circles", [1].as_slice()));
    if let Some(Form::Op(form)) = &mut h.app.manufacture.form {
        form.bottom = "-3 mm".into();
        form.stepdown = "3 mm".into();
    }
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error, None);

    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let setup = &listed["setups"][0];
    let op = &setup["operations"][0];
    assert_eq!(op["geometry"]["profiles"], json!({"type": "indices", "indices": [1]}));
    let cut_points: Vec<_> = paths(&mut h.app).iter().flatten().filter(|p| p.1).map(|p| p.0).collect();
    assert!(!cut_points.is_empty());
    for point in cut_points {
        assert!((point.x - 32.0).det_hypot(point.y - 10.0) <= 7.05, "{point:?}");
        assert!((point.x - 8.0).det_hypot(point.y - 10.0) > 16.9, "{point:?}");
    }

    let Some(Form::Op(edit)) = edit_form(&h.app, setup, op) else { panic!("no edit form") };
    assert_eq!((edit.sketch.as_str(), edit.profiles.as_slice()), ("Circles", [1].as_slice()));
    h.app.manufacture.form = Some(Form::Op(edit));
    h.frames(2);
    h.step(&json!({"widget": "All profiles"})).unwrap();
    let Some(Form::Op(edit)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert!(edit.profiles.is_empty());
    let (id, params) = command(h.app.manufacture.form.as_ref().unwrap()).unwrap();
    assert_eq!(id, "cam.op.edit");
    assert_eq!(params["sketch"], "Circles");
    assert!(params.get("profiles").is_none(), "{params}");
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error, None);
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    assert_eq!(listed["setups"][0]["operations"][0]["geometry"]["profiles"]["type"], "all");
}

#[test]
fn starting_cam_uses_a_selected_sketch_or_the_newest_without_selection() {
    let mut h = lab();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Earlier"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Latest"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let earlier = h.app.session.doc.features.iter().find(|f| f.name == "Earlier").unwrap().id;

    for selection in [
        solidcraft_engine::Sel::Feature { id: earlier },
        solidcraft_engine::Sel::SketchCurve { id: "curve".into(), sketch: Some(earlier) },
        solidcraft_engine::Sel::ExternalSketchCurve { sketch: earlier, id: "curve".into() },
    ] {
        h.app.session.selection = vec![selection];
        h.app.start("cam.op.contour");
        let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
        assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Earlier", [].as_slice()));
    }

    h.app.session.selection = vec![solidcraft_engine::Sel::Feature { id: earlier }];
    h.app.start("cam.op.face");
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.boundary), ("Earlier", 2));

    h.app.session.selection.clear();
    h.app.start("cam.op.contour");
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Latest", [].as_slice()));
}

#[test]
fn applying_a_different_selected_profile_or_sketch_changes_the_form() {
    let mut h = lab();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Circles"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [8, 10], "radius": 4})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [32, 10], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Other"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [52, 10], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});

    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Circles").unwrap().id;
    let other = h.app.session.doc.features.iter().find(|f| f.name == "Other").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 1 }];
    h.app.start("cam.op.contour");
    h.frames(2);
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Circles", [1].as_slice()));

    // Another index of the same sketch replaces the selected profiles.
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.frames(2);
    h.step(&json!({"widget": "Use selected profile(s)"})).unwrap();
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Circles", [0].as_slice()));

    // A profile of another sketch switches the sketch and its profile together.
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: other, index: 0 }];
    h.frames(2);
    h.step(&json!({"widget": "Use selected profile(s)"})).unwrap();
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Other", [0].as_slice()));
}

#[test]
fn editing_applies_a_different_selected_profile_or_sketch() {
    let mut h = lab();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Circles"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [8, 10], "radius": 4})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [32, 10], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Other"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [52, 10], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});

    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Circles").unwrap().id;
    let other = h.app.session.doc.features.iter().find(|f| f.name == "Other").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 1 }];
    fill(&mut h, "cam.op.contour", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        op.bottom = "-3 mm".into();
        op.stepdown = "3 mm".into();
    });

    // Editing to another profile of the same sketch keeps the sketch and changes the indices.
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let setup = &listed["setups"][0];
    let op = &setup["operations"][0];
    let Some(Form::Op(edit)) = edit_form(&h.app, setup, op) else { panic!("no edit form") };
    assert_eq!((edit.sketch.as_str(), edit.profiles.as_slice()), ("Circles", [1].as_slice()));
    h.app.manufacture.form = Some(Form::Op(edit));
    h.frames(2);
    h.step(&json!({"widget": "Use selected profile(s)"})).unwrap();
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Circles", [0].as_slice()));
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error, None);
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let op = &listed["setups"][0]["operations"][0];
    assert_eq!(op["geometry"]["sketch"].as_u64(), Some(sketch));
    assert_eq!(op["geometry"]["profiles"], json!({"type": "indices", "indices": [0]}));
    let cut: Vec<_> = paths(&mut h.app).iter().flatten().filter(|p| p.1).map(|p| p.0).collect();
    assert!(!cut.is_empty());
    for point in &cut {
        assert!((point.x - 8.0).det_hypot(point.y - 10.0) <= 7.05, "{point:?}");
        assert!((point.x - 32.0).det_hypot(point.y - 10.0) > 16.9, "{point:?}");
    }

    // Editing to a profile of another sketch moves the operation to that sketch.
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: other, index: 0 }];
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let setup = &listed["setups"][0];
    let op = &setup["operations"][0];
    let Some(Form::Op(edit)) = edit_form(&h.app, setup, op) else { panic!("no edit form") };
    assert_eq!((edit.sketch.as_str(), edit.profiles.as_slice()), ("Circles", [0].as_slice()));
    h.app.manufacture.form = Some(Form::Op(edit));
    h.frames(2);
    h.step(&json!({"widget": "Use selected profile(s)"})).unwrap();
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Other", [0].as_slice()));
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error, None);
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let op = &listed["setups"][0]["operations"][0];
    assert_eq!(op["geometry"]["sketch"].as_u64(), Some(other));
    assert_eq!(op["geometry"]["profiles"], json!({"type": "indices", "indices": [0]}));
    let cut: Vec<_> = paths(&mut h.app).iter().flatten().filter(|p| p.1).map(|p| p.0).collect();
    assert!(!cut.is_empty());
    for point in &cut {
        assert!((point.x - 52.0).det_hypot(point.y - 10.0) <= 7.05, "{point:?}");
        assert!((point.x - 8.0).det_hypot(point.y - 10.0) > 16.9, "{point:?}");
    }
}

#[test]
fn changing_the_sketch_dropdown_clears_stale_indices_and_applies_all_profiles() {
    let mut h = lab();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Circles"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [8, 10], "radius": 4})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [32, 10], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Other"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [52, 10], "radius": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});

    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Circles").unwrap().id;
    let other = h.app.session.doc.features.iter().find(|f| f.name == "Other").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 1 }];
    h.app.start("cam.op.contour");
    h.frames(2);
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Circles", [1].as_slice()));

    // Choosing another sketch in the dropdown clears the stale profile indices.
    h.step(&json!({"widget": "Circles"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Other"})).unwrap();
    h.frames(2);
    let Some(Form::Op(form)) = h.app.manufacture.form.as_ref() else { panic!("no operation form") };
    assert_eq!((form.sketch.as_str(), form.profiles.as_slice()), ("Other", [].as_slice()));

    // Applied, the operation cuts all profiles of the new sketch: no `profiles` is sent.
    if let Some(Form::Op(form)) = &mut h.app.manufacture.form {
        form.bottom = "-3 mm".into();
        form.stepdown = "3 mm".into();
    }
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error, None);
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let op = &listed["setups"][0]["operations"][0];
    assert_eq!(op["geometry"]["sketch"].as_u64(), Some(other));
    assert_eq!(op["geometry"]["profiles"]["type"], "all");
}

#[test]
fn edit_fills_the_form_from_the_operation_and_changes_it_in_place() {
    let mut h = sketched();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});
    fill(&mut h, "cam.op.pocket", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        op.bottom = "-3 mm".into();
    });
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let (setup, op) = (&listed["setups"][0], &listed["setups"][0]["operations"][0]);
    let Some(Form::Op(mut form)) = edit_form(&h.app, setup, op) else { panic!("no form") };
    // The form shows what the operation has, defaults included.
    assert_eq!(
        (form.name.as_str(), form.sketch.as_str(), form.tool.as_str(), form.bottom.as_str(), form.top.as_str()),
        ("Pocket1", "Pocket", "1", "-3 mm", "")
    );
    assert_eq!((form.stepover.as_str(), form.ramp_angle.as_str(), form.feed.as_str(), form.climb), ("2.4 mm", "3 deg", "600", true));
    // Unchanged, it changes nothing (and does not reset which profiles are cut).
    let before = h.app.session.doc.manufacture.clone();
    let (id, p) = command(&Form::Op(form.clone())).unwrap();
    assert_eq!(id, "cam.op.edit");
    assert!(p.get("sketch").is_none() && p.get("faces").is_none() && p["top"].is_null(), "{p}");
    h.app.manufacture.form = Some(Form::Op(form.clone()));
    apply(&mut h.app);
    assert_eq!((h.app.manufacture.error.clone(), &h.app.session.doc.manufacture), (None, &before));
    // Deeper and renamed: the same operation, changed.
    form.bottom = "-6 mm".into();
    form.name = "Deep".into();
    h.app.manufacture.form = Some(Form::Op(form));
    apply(&mut h.app);
    let ops = &h.app.session.doc.manufacture.setups[0].operations;
    assert_eq!((ops.len(), ops[0].id, ops[0].name.as_str(), ops[0].bottom.as_deref()), (1, before.setups[0].operations[0].id, "Deep", Some("-6 mm")));
    assert_eq!(paths(&mut h.app).iter().flatten().map(|p| p.0.z).fold(f64::INFINITY, f64::min), -6.0);
    h.frames(2);
    assert!(h.widget("Edit").is_some() && h.widget("Up").is_some() && h.widget("Down").is_some());
    // An open form offers the design's sketches and the library's tools.
    h.app.start("cam.op.contour");
    h.frames(2);
    assert!(h.widget("Pocket").is_some() && h.widget("T1  D6 flat endmill").is_some());
}

#[test]
fn simulate_reports_in_the_window_until_the_design_changes() {
    let mut h = lab();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});
    let top = cad_values::Vec3::new(30.0, 20.0, 10.0);
    h.app.session.selection = crate::dialogs::face_sel(&h.app.session, top).into_iter().collect();
    fill(&mut h, "cam.op.contour", |_| {});
    h.frames(2);
    h.app.start("cam.simulate");
    let (found, warnings) = h.app.manufacture.simulation.clone().expect("a simulation");
    // The tool runs round the outside of the box: it removes nothing and cuts into nothing.
    assert_eq!(found, ["Removed 0.00 cm³", "Does not cut into the part", "Leaves up to 0.00 mm on the part (0.00 cm³)"]);
    assert!(warnings.is_empty(), "{warnings:?}");
    // Nothing was cut: the whole stock is drawn as the part, its top at the box's top.
    let field = h.app.manufacture.stock.clone().expect("the cut stock");
    let tris = stock_triangles(&field);
    assert!(!tris.is_empty() && tris.iter().all(|t| t.1 == StockMark::Fine));
    let (low, high) = tris.iter().flat_map(|t| t.0).fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p.z), m.1.max(p.z)));
    assert!((low - 0.0).abs() < 1e-9 && (high - 10.0).abs() < 1e-9, "{low} {high}");
    h.frames(2);
    assert!(h.widget("Does not cut into the part").is_some() && h.widget("Simulate").is_some() && h.widget("Simulated stock").is_some());
    // Cutting inside the outline instead goes into the part, and says so.
    h.app.run("cam.op.edit", json!({"op": "Contour1", "side": "inside"})).unwrap();
    h.frames(2);
    assert!(h.app.manufacture.simulation.is_none(), "the old result went with the change");
    assert!(h.app.manufacture.stock.is_none() && !stock_shown(&h.app), "and so did the drawn stock");
    simulate(&mut h.app);
    // The stock is drawn with the cut-into columns marked, and goes when it is hidden.
    let field = h.app.manufacture.stock.clone().expect("the cut stock");
    let marks: Vec<StockMark> = stock_triangles(&field).into_iter().map(|t| t.1).collect();
    assert!(marks.contains(&StockMark::Gouge) && marks.contains(&StockMark::Fine), "{}", marks.len());
    let mut scene = crate::gpu::GpuScene::default();
    stock_scene(&h.app, &mut scene);
    // The scene's own vertex record, three a triangle.
    assert_eq!(scene.tris.len(), marks.len() * 3 * crate::gpu::TRI_SIZE);
    let (shown, stamp) = stock_key(&h.app);
    h.app.manufacture.show_stock = false;
    assert_eq!((shown, stock_key(&h.app)), (true, (false, stamp)));
    let mut scene = crate::gpu::GpuScene::default();
    stock_scene(&h.app, &mut scene);
    assert!(scene.tris.is_empty());
    h.app.manufacture.show_stock = true;
    h.frames(2);
    let (found, warnings) = h.app.manufacture.simulation.clone().unwrap();
    assert!(
        found[1].starts_with("Cuts up to 10.000 mm into the part") && warnings.iter().any(|w| w.contains("into the part")),
        "{found:?} {warnings:?}"
    );
}

#[test]
fn setup_form_sets_stock_origin_and_axis_and_they_are_drawn() {
    let mut h = lab();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    // With a body in the design a new setup starts on the stock's top corner; 5 mm of stock is typed.
    fill(&mut h, "cam.setup.create", |f| {
        let Form::Setup(setup) = f else { panic!("not a setup form") };
        assert_eq!((setup.origin, setup.anchors), (0, [0, 0, 2]));
        setup.side = "5 mm".into();
        setup.top = "2 mm".into();
    });
    let view = setup_views(&mut h.app).first().cloned().expect("a setup to draw");
    let close = |a: Vec3, b: [f64; 3]| a.dist(Vec3::new(b[0], b[1], b[2])) < 1e-6;
    assert!(close(view.frame[0], [-5.0, -5.0, 12.0]), "{view:?}");
    let (lo, hi) = view.stock.unwrap();
    assert!(close(lo, [0.0, 0.0, -12.0]) && close(hi, [70.0, 50.0, 0.0]), "{view:?}");
    // Twelve edges of the stock box, in the world, and the origin's three arms along the work axes.
    let (edges, arms) = setup_lines(&view);
    assert_eq!(edges.len(), 12);
    let (min, max) =
        edges.iter().flat_map(|e| [e.0, e.1]).fold((Vec3::new(1e9, 1e9, 1e9), Vec3::new(-1e9, -1e9, -1e9)), |m, p| (m.0.min(p), m.1.max(p)));
    assert!(close(min, [-5.0, -5.0, 0.0]) && close(max, [65.0, 45.0, 12.0]));
    assert!(arms.iter().all(|a| close(a.0, [-5.0, -5.0, 12.0])) && (arms[2].1 - arms[2].0).normalized().is_some_and(|d| close(d, [0.0, 0.0, 1.0])));
    h.frames(2);
    assert!(h.widget("Stock and origin").is_some());

    // Edit shows what the setup has; turned over with the origin in the middle of the part's far face.
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let Some(Form::Setup(mut form)) = setup_form(&listed["setups"][0]) else { panic!("no form") };
    assert_eq!(
        (form.name.as_str(), form.axis, form.origin, form.side.as_str(), form.top.as_str(), form.bottom.as_str()),
        ("Setup1", 0, 0, "5 mm", "2 mm", "")
    );
    form.axis = 1;
    form.origin = 1;
    form.anchors = [1, 1, 2];
    form.top = String::new();
    h.app.manufacture.form = Some(Form::Setup(form));
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error, None);
    let view = setup_views(&mut h.app).first().cloned().unwrap();
    // The underside is the top of this setup: the middle of the box's bottom face, Z pointing down in the world.
    assert!(close(view.frame[0], [30.0, 20.0, 0.0]) && close(view.frame[3], [0.0, 0.0, -1.0]), "{view:?}");
    let setup = &h.app.session.doc.manufacture.setups[0];
    assert_eq!((setup.stock.side.as_str(), setup.stock.top.as_str()), ("5 mm", "0"));
    h.frames(2);
}

#[test]
fn facing_boundary_and_posting_one_operation_or_the_setup() {
    let mut h = lab();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 10, "name": "Patch"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |f| {
        let Form::Setup(setup) = f else { panic!("not a setup form") };
        setup.side = "5 mm".into();
        setup.top = "1 mm".into();
        setup.origin = 2;
    });
    let span = |h: &mut Harness, op: usize| {
        let cuts = paths(&mut h.app)[op].iter().filter(|p| p.1).fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |m, p| {
            ([m.0[0].min(p.0.x), m.0[1].min(p.0.y)], [m.1[0].max(p.0.x), m.1[1].max(p.0.y)])
        });
        [cuts.0[0], cuts.0[1], cuts.1[0], cuts.1[1]].map(|c| (c * 1e6).round() / 1e6)
    };
    // With a body in the design, facing starts on the stock, over it by the tool's radius.
    fill(&mut h, "cam.op.face", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        assert_eq!((op.boundary, op.limit, op.margin.as_str()), (0, 0, ""));
    });
    assert_eq!(span(&mut h, 0), [-8.0, -5.0, 68.0, 45.0]);
    h.frames(2);
    assert!(h.widget("Post Process  (rs274)").is_some() && h.widget("Post").is_some());

    // Edit: the part instead, staying 1 mm inside its outline.
    let edit = |h: &mut Harness, change: &dyn Fn(&mut OpForm)| {
        let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
        let Some(Form::Op(mut form)) = edit_form(&h.app, &listed["setups"][0], &listed["setups"][0]["operations"][0]) else { panic!("no form") };
        change(&mut form);
        h.app.manufacture.form = Some(Form::Op(form));
        apply(&mut h.app);
        assert_eq!(h.app.manufacture.error, None);
    };
    edit(&mut h, &|f| {
        assert_eq!((f.boundary, f.limit), (0, 0));
        f.boundary = 1;
        f.limit = 1;
        f.margin = "1 mm".into();
    });
    assert_eq!(span(&mut h, 0), [4.0, 4.0, 56.0, 36.0]);
    // A sketch's box, over it by 2 mm; the form shows what the operation has.
    edit(&mut h, &|f| {
        assert_eq!((f.boundary, f.limit, f.margin.as_str()), (1, 1, "1 mm"));
        f.boundary = 2;
        f.sketch = "Patch".into();
        f.limit = 0;
        f.margin = "2 mm".into();
    });
    assert_eq!(span(&mut h, 0), [8.0, 11.0, 32.0, 19.0]);
    // Unchanged, an edit changes nothing; emptied, the margin goes back to the tool's radius.
    let before = h.app.session.doc.manufacture.clone();
    edit(&mut h, &|_| {});
    assert_eq!(h.app.session.doc.manufacture, before);
    edit(&mut h, &|f| f.margin = String::new());
    assert_eq!(span(&mut h, 0), [7.0, 10.0, 33.0, 20.0]);

    // One operation's program, and the setup's.
    fill(&mut h, "cam.op.contour", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        op.sketch = "Patch".into();
        op.bottom = "8 mm".into();
    });
    let dir = std::env::temp_dir().join(format!("solidcraft-post-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (one, all) = (dir.join("one.ngc"), dir.join("all.ngc"));
    let (setup, op) = (h.app.session.doc.manufacture.setups[0].id, h.app.session.doc.manufacture.setups[0].operations[1].id);
    post_to(&mut h.app, setup, Some(op), &one.to_string_lossy());
    post_to(&mut h.app, setup, None, &all.to_string_lossy());
    assert_eq!(h.app.manufacture.error, None);
    let (one, all) = (std::fs::read_to_string(one).unwrap(), std::fs::read_to_string(all).unwrap());
    assert!(one.contains("(Contour1:") && !one.contains("(Face1:") && all.contains("(Face1:") && all.contains("(Contour1:"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn tool_library_is_the_machine_s_and_fills_operation_forms() {
    let mut h = lab();
    fill(&mut h, "cam.tool.define", |f| {
        let Form::Tool(tool) = f else { panic!("not a tool form") };
        tool.description = "Rougher".into();
        tool.flutes = "3".into();
        tool.spindle_rpm = "18000".into();
        tool.feed = "1500".into();
        tool.stepdown = "1.5".into();
        tool.stepover = "2".into();
    });
    assert!(h.app.manufacture.tools_open && !h.app.manufacture.open);
    // The tool is the machine's, not this design's.
    assert!(h.app.session.doc.manufacture.tools.is_empty());
    h.frames(2);
    assert!(h.widget("TOOL LIBRARY").is_some() && h.widget("T1  Rougher").is_some() && h.widget("18000").is_some() && h.widget("New Tool").is_some());
    // 1500 mm/min at 18000 rev/min with 3 flutes is 0.0278 mm a tooth; no form is open until one is asked for.
    assert!(h.widget("0.0278").is_some() && h.widget("Pick a tool to change or remove it").is_some());
    assert!(
        h.app.manufacture.form.is_none()
            && h.widget("NEW TOOL").is_none()
            && h.widget("Diameter").is_some_and(|_| h.widget("Flute length").is_none())
    );
    // Picking the tool offers what can be done with it.
    h.app.manufacture.selected_tool = Some((true, 1));
    h.frames(2);
    assert!(h.widget("Edit").is_some() && h.widget("Remove").is_some() && h.widget("Pick a tool to change or remove it").is_none());
    // Edit fills the form from the tool; an emptied feed is cleared, the number stays.
    let library = library_listing(&mut h.app, true);
    let Some(Form::Tool(mut form)) = tool_form(&library["tools"][0], true) else { panic!("no form") };
    assert_eq!(
        (form.number.as_str(), form.diameter.as_str(), form.flutes.as_str(), form.feed.as_str(), form.plunge_feed.as_str(), form.stepover.as_str()),
        ("1", "6 mm", "3", "1500", "", "2")
    );
    assert_eq!(form.chip_load, "0.0278");
    form.plunge_feed = "400".into();
    h.app.manufacture.form = Some(Form::Tool(form.clone()));
    apply(&mut h.app);
    assert_eq!(h.app.manufacture.error, None);
    // Speed, flutes, chip load and feed move together.
    let (mut feed, mut chip) = ("1500".to_string(), "0.0278".to_string());
    link_chip_load("18000", Some(3.0), &mut feed, &mut chip, false, false, true);
    assert_eq!(feed, "1501.2", "a typed chip load gives the feed");
    chip = "0.02".into();
    link_chip_load("18000", Some(4.0), &mut feed, &mut chip, true, false, false);
    assert_eq!((feed.as_str(), chip.as_str()), ("1440", "0.02"), "another flute count at the same chip load");
    feed = "720".into();
    link_chip_load("18000", Some(4.0), &mut feed, &mut chip, false, true, false);
    assert_eq!(chip, "0.01", "a typed feed gives the chip load");
    link_chip_load("", Some(4.0), &mut feed, &mut chip, false, true, false);
    assert_eq!((feed.as_str(), chip.as_str()), ("720", "0.01"), "nothing to work out without a speed");
    // A new tool given a chip load and no feed gets its feed from the engine: 20000 × 2 × 0.015.
    fill(&mut h, "cam.tool.define", |f| {
        let Form::Tool(tool) = f else { panic!("not a tool form") };
        tool.number = "40".into();
        tool.spindle_rpm = "20000".into();
        tool.chip_load = "0.015".into();
    });
    let library = library_listing(&mut h.app, true);
    assert_eq!(library["tools"][1]["feed"], 600.0);
    run(&mut h.app, "cam.library.remove", json!({"number": 40})).unwrap();

    // An operation form shows the tool's speed, feeds, stepdown and stepover, to keep or change.
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Pocket"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    fill(&mut h, "cam.setup.create", |_| {});
    fill(&mut h, "cam.op.pocket", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        assert_eq!((op.tool.as_str(), op.spindle_rpm.as_str(), op.feed.as_str(), op.plunge_feed.as_str()), ("1", "18000", "1500", "400"));
        assert_eq!((op.flutes, op.chip_load.as_str()), (3, "0.0278"));
        assert_eq!((op.stepdown.as_str(), op.stepover.as_str()), ("1.5 mm", "2 mm"));
        // This operation runs slower; the tool keeps its own feed.
        op.feed = "900".into();
        op.bottom = "-3 mm".into();
    });
    let op = &h.app.session.doc.manufacture.setups[0].operations[0];
    assert_eq!((op.spindle_rpm, op.cut_feed, op.plunge_feed, op.stepdown.as_str()), (18000.0, 900.0, 400.0, "1.5 mm"));
    // The design took a copy of the tool, which the library window says.
    assert_eq!(h.app.session.doc.manufacture.tool(1).and_then(|t| t.feed), Some(1500.0));
    h.frames(2);
    assert!(h.widget("in this design").is_some() && h.widget("Tool Library…").is_some());

    // A second tool with other data: choosing it in an open form brings its data in.
    fill(&mut h, "cam.tool.define", |f| {
        let Form::Tool(tool) = f else { panic!("not a tool form") };
        assert_eq!(tool.number, "2");
        tool.diameter = "4 mm".into();
        tool.spindle_rpm = "20000".into();
        tool.feed = "700".into();
    });
    h.app.start("cam.op.contour");
    h.frames(1);
    if let Some(Form::Op(op)) = &mut h.app.manufacture.form {
        assert_eq!(op.feed, "1500");
        op.tool = "2".into();
    }
    h.frames(2);
    let Some(Form::Op(op)) = &h.app.manufacture.form else { panic!("the form closed") };
    assert_eq!((op.spindle_rpm.as_str(), op.feed.as_str(), op.stepdown.as_str()), ("20000", "700", ""));

    // The library's tool changes: this design is offered the update and takes it.
    let library = library_listing(&mut h.app, true);
    let Some(Form::Tool(mut form)) = tool_form(&library["tools"][0], true) else { panic!("no form") };
    form.feed = "1600".into();
    h.app.manufacture.form = Some(Form::Tool(form));
    apply(&mut h.app);
    h.frames(2);
    assert!(h.widget("changed since this design copied it").is_some());
    h.app.manufacture.selected_tool = Some((true, 1));
    h.frames(2);
    assert!(h.widget("Update this design").is_some());
    assert_eq!(h.app.session.doc.manufacture.tool(1).and_then(|t| t.feed), Some(1500.0));
    run(&mut h.app, "cam.tool.update", json!({"number": 1})).unwrap();
    assert_eq!(h.app.session.doc.manufacture.tool(1).and_then(|t| t.feed), Some(1600.0));
    // A tool made only in this design is listed apart and can join the library.
    h.app.run("cam.tool.define", json!({"number": 30, "kind": "drill", "diameter": 3})).unwrap();
    h.app.manufacture.form = None;
    h.frames(2);
    assert!(h.widget("Only in this design").is_some());
    h.app.manufacture.selected_tool = Some((false, 30));
    h.frames(2);
    assert!(h.widget("Add to library").is_some());
    run(&mut h.app, "cam.library.add", json!({"number": 30})).unwrap();
    assert_eq!(library_listing(&mut h.app, true)["tools"].as_array().map(Vec::len), Some(3));
}

#[test]
fn v_tool_form_and_vcarve_form_build_the_right_command() {
    let mut h = sketched();
    h.app.run("cam.tool.define", json!({"number": 1, "kind": "v", "diameter": 6, "included_angle": 90})).unwrap();

    // A V tool's form shows and sends its included angle and tip diameter.
    let tool = json!({"number": 1, "kind": "v_bit", "diameter": 6, "flute_length": 3, "included_angle": 90, "tip_diameter": 0});
    let form = tool_form(&tool, false).unwrap();
    let Form::Tool(t) = &form else { panic!("not a tool form") };
    assert_eq!(t.kind, 3);
    assert_eq!((t.included_angle.as_str(), t.tip_diameter.as_str()), ("90", "0"));
    let (id, p) = command(&form).unwrap();
    assert_eq!(id, "cam.tool.define");
    assert_eq!(p["kind"], "v");
    assert_eq!(p["included_angle"], 90.0);
    assert_eq!(p["tip_diameter"], 0.0);

    // A v-carve form sends depth_limit and step, and never the phase 2-3 fields.
    h.app.start("cam.op.vcarve");
    let form = h.app.manufacture.form.clone().expect("v-carve form");
    let Form::Op(op) = &form else { panic!("not an operation form") };
    assert_eq!(op.kind, OpKind::VCarve);
    let mut op = op.as_ref().clone();
    op.tool = "1".into();
    op.depth_limit = "3 mm".into();
    let (id, p) = command(&Form::Op(Box::new(op))).unwrap();
    assert_eq!(id, "cam.op.vcarve");
    assert_eq!(p["depth_limit"], "3 mm");
    for key in ["clearance_tool", "clearance_stock", "clearance_stepover", "clearance_stepdown", "inlay", "gap"] {
        assert!(!p.as_object().unwrap().contains_key(key), "{key}");
    }
}

#[test]
fn an_operations_heights_become_plane_views_for_the_panel() {
    let mut h = sketched();
    define_tool(&mut h);
    fill(&mut h, "cam.setup.create", |_| {});
    fill(&mut h, "cam.op.pocket", |f| {
        let Form::Op(op) = f else { panic!("not an operation form") };
        op.bottom = "-5 mm".into();
    });
    h.app.manufacture.show_planes = true;
    let _ = paths(&mut h.app);
    let planes = &h.app.manufacture.cache.as_ref().expect("a toolpath cache").3;
    assert_eq!(planes.len(), 1, "one distinct set of heights");
    assert_eq!(planes[0].heights, [10.0, 2.0, 0.0, -5.0]);
}

#[test]
fn manufacturing_is_entered_from_the_workspace_switcher_and_shows_its_ribbon_tab() {
    let mut h = lab();
    assert!(!crate::toolbar::TABS.contains(&"MANUFACTURE"), "no Manufacturing ribbon tab");
    let entered = h.call("ui.workspace", json!({"workspace": "manufacturing"}));
    assert!(entered["error"].is_null(), "{entered}");
    assert_eq!(entered["result"]["workspace"], json!("manufacturing"));
    assert_eq!(h.app.ui.tab, crate::workspace::MANUFACTURING_TAB);
    assert!(h.app.manufacture.open, "the Manufacturing panel opens with the workspace");
    // The workspace's ribbon shows its one Manufacture tab, so the CAM commands are on it.
    assert_eq!(crate::toolbar::builtin_ribbon_tabs(&h.app), [crate::workspace::MANUFACTURING_TAB]);
    h.frames(2);
    let catalog = h.app.ribbon_catalog(&h.ctx).expect("the ribbon catalog");
    let sections = crate::toolbar::tab_sections(&catalog.root, crate::workspace::MANUFACTURING_TAB);
    assert!(!sections.is_empty(), "the ribbon has the Manufacturing panels");

    let left = h.call("ui.workspace", json!({"workspace": "design"}));
    assert!(left["error"].is_null(), "{left}");
    assert_eq!(left["result"]["workspace"], json!("design"));
    assert!(!h.app.manufacture.open, "leaving the workspace closes the panel");
    assert_ne!(h.app.ui.tab, crate::workspace::MANUFACTURING_TAB);
}

#[test]
fn manufacture_tab_shows_every_cam_command_with_a_drawn_icon() {
    assert!(!crate::toolbar::TABS.contains(&"MANUFACTURE"), "Manufacturing is a workspace, not a ribbon tab");
    let specs = solidcraft_engine::command_specs();
    let on_tab: Vec<_> = specs.iter().filter(|c| c.tab == "MANUFACTURE").collect();
    assert_eq!(
        on_tab.len(),
        13,
        "cam.op.edit and the removals are reached from the window; cam.list, cam.engagement, cam.op.vcarve and cam.op.engagement_driven are on the tab"
    );
    for c in on_tab {
        assert!(crate::toolbar::panels("MANUFACTURE").contains(&c.panel), "{}: panel {}", c.id, c.panel);
        // The window's actions use the generic list, measure and play icons; every other command
        // on the tab draws its own CAM icon.
        let generic = [("cam.list", "list"), ("cam.engagement", "measure"), ("cam.simulate", "play")];
        assert!(c.icon.starts_with("cam_") || generic.contains(&(c.id, c.icon)), "{}: icon {}", c.id, c.icon);
        let mut h = lab();
        h.app.start(c.id);
        assert_eq!(
            (h.app.manufacture.open, h.app.manufacture.tools_open),
            (!c.id.starts_with("cam.library."), c.id.starts_with("cam.library.")),
            "{}",
            c.id
        );
        h.frames(2);
    }
}

#[test]
fn engagement_driven_form_sends_its_own_inputs_and_edits_them() {
    let mut h = sketched();
    h.app.run("cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6, "spindle_rpm": 10000, "feed": 600})).unwrap();
    h.app.run("cam.setup.create", json!({})).unwrap();
    // It is on the Manufacture tab, under Milling, and its icon is its own.
    let specs = solidcraft_engine::command_specs();
    let spec = solidcraft_engine::find_command("cam.op.engagement_driven").expect("registered");
    assert_eq!((spec.tab, spec.panel, spec.icon), ("MANUFACTURE", "MILLING", "cam_clearing"));
    let (milling, _) = crate::workspace::layout("MANUFACTURE", "MILLING", &specs).expect("a Milling section");
    assert!(milling.iter().any(|c| c.id == "cam.op.engagement_driven"));

    // The tab's button starts its form, which sends the engaged arc and the allowances it holds.
    h.app.start("cam.op.engagement_driven");
    let form = h.app.manufacture.form.clone().expect("engagement-driven form");
    let Form::Op(op) = &form else { panic!("not an operation form") };
    assert_eq!(op.kind, OpKind::Clearing);
    let mut op = op.as_ref().clone();
    op.bottom = "-3 mm".into();
    op.max_arc = "60 deg".into();
    op.min_cut = "0.5 mm".into();
    op.wall_allowance = "0.2 mm".into();
    op.ramp_angle = "10 deg".into();
    let (id, p) = command(&Form::Op(Box::new(op))).unwrap();
    assert_eq!(id, "cam.op.engagement_driven");
    assert_eq!((p["max_arc"].as_str(), p["min_cut"].as_str()), (Some("60 deg"), Some("0.5 mm")));
    assert_eq!((p["wall_allowance"].as_str(), p["ramp_angle"].as_str()), (Some("0.2 mm"), Some("10 deg")));
    assert_eq!(p["climb"].as_bool(), Some(true));

    // Run for real, then the row's Edit fills the form from the operation it made.
    h.app.run("cam.op.engagement_driven", p).unwrap();
    let listed = h.app.session.execute("cam.list", &json!({})).unwrap();
    let setup = listed["setups"][0].clone();
    let op = setup["operations"][0].clone();
    assert_eq!(op["kind"].as_str(), Some("engagement-driven"));
    let form = edit_form(&h.app, &setup, &op).expect("the operation has a form");
    let Form::Op(op) = &form else { panic!("not an operation form") };
    assert_eq!(op.kind, OpKind::Clearing);
    assert_eq!((op.max_arc.as_str(), op.wall_allowance.as_str()), ("60 deg", "0.2 mm"));
}
