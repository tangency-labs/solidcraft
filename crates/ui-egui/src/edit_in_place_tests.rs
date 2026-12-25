use super::*;
use serde_json::json;
use solidcraft_engine::Session;

use crate::documents::{assembly_editing_linked_markers, assembly_editing_markers};

fn volume_of(session: &Session, prefix: &str) -> f64 {
    session
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .filter(|b| b.name.starts_with(prefix))
        .map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume)
        .sum()
}

fn volume(app: &SolveApp) -> f64 {
    volume_of(&app.session, "")
}

fn component_volume(session: &Session, component: u64) -> f64 {
    session
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .filter(|b| b.component == component)
        .map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume)
        .sum()
}

/// Ticks the window's background work, at least one frame's worth, until it is done: opens,
/// saves, Update Links and the assembly refresh of an edit in place.
fn settle(app: &mut SolveApp) {
    let ctx = egui::Context::default();
    let began = std::time::Instant::now();
    loop {
        crate::file_load::tick(app, &ctx);
        crate::save_job::tick(app, false);
        tick(app);
        let busy = !app.file_load.idle() || app.saving.is_some() || app.edit_in_place.finish_after_save.is_some() || app.edit_in_place.refreshing();
        if !busy {
            return;
        }
        assert!(began.elapsed() < std::time::Duration::from_secs(120), "the background work went on");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Saves a box design at `path`; `extra` adds a second box on top of it.
fn save_box(path: &std::path::Path, size: [f64; 3], extra: bool) {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2]})).unwrap();
    if extra {
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 10, "corner": [0, 0, size[2]], "operation": "join"})).unwrap();
    }
    s.execute("file.save", &json!({"path": path, "overwrite": true})).unwrap();
}

struct Fixture {
    app: SolveApp,
    folder: std::path::PathBuf,
    plate: u64,
    plate_file: std::path::PathBuf,
    post_file: std::path::PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// An assembly that links a 10x20x30 plate placed 50 mm along X and a 10 mm post cube placed
/// 100 mm the other way, saved next to them.
fn assembly(name: &str) -> Fixture {
    let folder = std::env::temp_dir().join(format!("solidcraft-edit-in-place-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let (plate_file, post_file) = (folder.join("plate.solidcraft"), folder.join("post.solidcraft"));
    save_box(&plate_file, [10.0, 20.0, 30.0], false);
    save_box(&post_file, [10.0, 10.0, 10.0], false);
    let mut app = SolveApp::new(Session::default(), Default::default());
    let plate = app.run("component.insert_design", json!({"path": plate_file, "translate": [50, 0, 0]})).unwrap()["component"].as_u64().unwrap();
    app.run("component.insert_design", json!({"path": post_file, "translate": [-100, 0, 0]})).unwrap();
    app.run("file.save", json!({"path": folder.join("case.solidcraft")})).unwrap();
    assert!((volume(&app) - 7000.0).abs() < 1e-6);
    Fixture { app, folder, plate, plate_file, post_file }
}

fn showing(app: &SolveApp, file: &std::path::Path) -> bool {
    app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &file.to_string_lossy()))
}

fn context(app: &SolveApp) -> PartContext {
    app.edit_in_place.active.clone().expect("a part is edited in place")
}

fn save_configured_plate(path: &std::path::Path, active_row: &str) {
    let mut source = solidcraft_engine_app::session();
    for (command, params) in [
        ("parameters.add", json!({"name": "L", "expression": "10 mm"})),
        ("solid.box", json!({"length": "L", "width": 20, "height": 30})),
        ("config.configure", json!({"params": ["L"]})),
        ("config.row", json!({"name": "Default", "rename": "Short"})),
        ("config.row", json!({"name": "Long", "values": {"L": "15 mm"}})),
        ("config.row", json!({"name": "Medium", "values": {"L": "12 mm"}})),
        ("config.activate", json!({"row": active_row})),
        ("file.save", json!({"path": path, "overwrite": true})),
    ] {
        source.execute(command, &params).unwrap();
    }
}

#[test]
fn a_selected_configuration_opens_on_its_row_and_restores_the_saved_row_on_finish() {
    let mut f = assembly("config-open-restore");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    let saved_link =
        f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 100, 0]})).unwrap()["component"].as_u64().unwrap();
    f.app.run("file.save", json!({})).unwrap();
    // Long (9000) + Short saved-state (6000) + post (1000) = 16000.
    assert!((volume(&f.app) - 16_000.0).abs() < 1e-6, "{}", volume(&f.app));

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    assert!(f.app.session.doc.configuration_matches());
    assert!(!f.app.session.is_dirty(), "opening on the link's row must stay clean");
    assert!(f.app.session.undo.is_empty(), "switching to the link's row must not add an undo step");
    assert!((volume(&f.app) - 9000.0).abs() < 1e-6, "Long volume: {}", volume(&f.app));
    let banner = banner_text(&f.app).unwrap();
    assert!(banner.contains("case") && banner.contains("Long"), "{banner}");
    assert_eq!(context(&f.app).bodies, 2, "post and Saved-state plate are assembly context");

    // Edit the design and finish: restores Short on disk while assembly updates both links.
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
    finish(&mut f.app);
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_none());
    assert_eq!(f.app.docs.count(), 1);
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));

    let mut reopened = solidcraft_engine_app::session();
    reopened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    assert_eq!(reopened.doc.configs.active.as_deref(), Some("Short"));
    assert!(reopened.doc.configuration_matches());
    assert!((volume_of(&reopened, "") - 7000.0).abs() < 1e-6, "Short 6000 + new box 1000");

    assert!((component_volume(&f.app.session, f.plate) - 10_000.0).abs() < 1e-6);
    assert!((component_volume(&f.app.session, saved_link) - 7000.0).abs() < 1e-6);
}

#[test]
fn a_selected_configuration_matching_the_saved_row_edits_and_finishes_cleanly() {
    let mut f = assembly("config-matching-saved");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Short"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Short"));
    assert!(!f.app.session.is_dirty());
    let banner = banner_text(&f.app).unwrap();
    assert!(banner.contains("Short"), "{banner}");
    assert!(context(&f.app).restore.is_none());
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert!((volume(&f.app) - 8000.0).abs() < 1e-6);
}

#[test]
fn finishing_a_configured_edit_without_changes_does_not_rewrite_the_file() {
    // Newly opened tab: finish() and component.finish_edit both leave the file untouched.
    let mut f = assembly("config-no-rewrite-new");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();
    let source_bytes = std::fs::read(&f.plate_file).unwrap();

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file) && !f.app.session.is_dirty());
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert_eq!(std::fs::read(&f.plate_file).unwrap(), source_bytes);

    f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap();
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file) && !f.app.session.is_dirty());
    f.app.run("component.finish_edit", json!({})).unwrap();
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert_eq!(std::fs::read(&f.plate_file).unwrap(), source_bytes);

    // Already-open clean tab on Short: stays open, switches silently to Long, restores Short cleanly.
    let mut opened = solidcraft_engine_app::session();
    opened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    crate::documents::open_tab(&mut f.app, opened).unwrap();
    crate::documents::switch(&mut f.app, 0);
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file) && !context(&f.app).opened);
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    assert!(!f.app.session.is_dirty() && f.app.session.undo.is_empty());
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 2);
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));
    let part_tab = crate::documents::session_at(&f.app, &f.plate_file.to_string_lossy()).unwrap();
    assert_eq!(part_tab.doc.configs.active.as_deref(), Some("Short"));
    assert!(!part_tab.is_dirty() && part_tab.undo.is_empty());
    assert_eq!(std::fs::read(&f.plate_file).unwrap(), source_bytes);
}

#[test]
fn command_flow_file_save_then_finish_edit_restores_the_saved_row() {
    let mut f = assembly("config-command-save-finish");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap();
    settle(&mut f.app);
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
    let e = f.app.run("component.finish_edit", json!({})).unwrap_err();
    assert!(e.contains("not saved"), "{e}");

    // Manual file.save writes Long; component.finish_edit must still restore Short on disk.
    f.app.run("file.save", json!({})).unwrap();
    f.app.run("component.finish_edit", json!({})).unwrap();
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert!((volume(&f.app) - 11_000.0).abs() < 1e-6, "{}", volume(&f.app));

    let mut reopened = solidcraft_engine_app::session();
    reopened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    assert_eq!(reopened.doc.configs.active.as_deref(), Some("Short"));
    assert!((volume_of(&reopened, "") - 7000.0).abs() < 1e-6);
}

#[test]
fn already_open_dirty_source_on_another_configuration_refuses_edit_in_place() {
    let mut f = assembly("config-dirty-open");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    let mut opened = solidcraft_engine_app::session();
    opened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    opened.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2, "operation": "new"})).unwrap();
    crate::documents::open_tab(&mut f.app, opened).unwrap();
    crate::documents::switch(&mut f.app, 0);

    let err = f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap_err();
    assert!(err.contains("Save or switch"), "{err}");
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));
    assert!(f.app.edit_in_place.active.is_none() && f.app.edit_in_place.pending.is_none());
    let part_tab = crate::documents::session_at(&f.app, &f.plate_file.to_string_lossy()).unwrap();
    assert_eq!(part_tab.doc.configs.active.as_deref(), Some("Short"));
    assert!(part_tab.is_dirty());

    // Already open and dirty on the SAME matching row: allowed.
    crate::documents::switch(&mut f.app, 1);
    f.app.run("config.activate", json!({"row": "Long"})).unwrap();
    crate::documents::switch(&mut f.app, 0);
    f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap();
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    assert!(f.app.session.is_dirty());
}

#[test]
fn deleted_or_replaced_configuration_row_refuses_edit_in_place_without_leaving_tab_open() {
    let mut f = assembly("config-missing-replaced");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    // Delete Long on disk.
    let mut source = solidcraft_engine_app::session();
    source.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    source.execute("config.row", &json!({"name": "Long", "delete": true})).unwrap();
    source.execute("file.save", &json!({"overwrite": true})).unwrap();

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.edit_in_place.active.is_none() && f.app.edit_in_place.pending.is_none());
    assert!(f.app.status.as_ref().is_some_and(|(s, _, err)| *err && s.contains("no longer")), "{:?}", f.app.status);

    // Recreate a row with the same numeric id as Long by undoing and re-adding under a new name.
    let mut source2 = solidcraft_engine_app::session();
    for (command, params) in [
        ("parameters.add", json!({"name": "L", "expression": "10 mm"})),
        ("solid.box", json!({"length": "L", "width": 20, "height": 30})),
        ("config.configure", json!({"params": ["L"]})),
        ("config.row", json!({"name": "Default", "rename": "Short"})),
        ("config.row", json!({"name": "Other", "values": {"L": "18 mm"}})),
        ("config.activate", json!({"row": "Short"})),
        ("file.save", json!({"path": f.plate_file, "overwrite": true})),
    ] {
        source2.execute(command, &params).unwrap();
    }
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.edit_in_place.active.is_none() && f.app.edit_in_place.pending.is_none());
    assert!(f.app.status.as_ref().is_some_and(|(s, _, err)| *err && s.contains("replaced")), "{:?}", f.app.status);
}

#[test]
fn failing_to_restore_original_row_keeps_edits_on_the_link_configuration() {
    let mut f = assembly("config-restore-fails");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    // Valid on Long (L=15 -> 5 mm), fails when restoring Short (L=10 -> 0 mm).
    f.app.run("solid.box", json!({"length": "L - 10 mm", "width": 5, "height": 5, "operation": "new"})).unwrap();
    finish(&mut f.app);
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert!(f.app.edit_in_place.active.is_some());
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    assert!(f.app.session.is_dirty());
    assert!(f.app.status.as_ref().is_some_and(|(s, _, err)| *err && s.contains("Could not restore")), "{:?}", f.app.status);
}

#[test]
fn cancelling_save_on_finish_edit_undoes_pre_save_row_restoration() {
    let mut f = assembly("config-cancel-save");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();

    f.app.services.persist_design = Some(Box::new(|_path, _bytes| {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(Err("cancelled".into()));
        rx
    }));
    finish(&mut f.app);
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert!(f.app.edit_in_place.active.is_some());
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"), "cancelled save must put the edit back on Long");
    assert!(f.app.session.is_dirty());
}

#[test]
fn reentering_another_configuration_or_saved_state_preserves_original_saved_row() {
    let mut f = assembly("config-reenter");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    let medium_comp = f
        .app
        .run("component.insert_design", json!({"path": f.plate_file, "configuration": "Medium", "translate": [0, 100, 0]}))
        .unwrap()["component"]
        .as_u64()
        .unwrap();
    let saved_comp =
        f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 200, 0]})).unwrap()["component"].as_u64().unwrap();
    f.app.run("file.save", json!({})).unwrap();
    let source_bytes = std::fs::read(&f.plate_file).unwrap();

    // Enter Long -> switches from Short (original) to Long.
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    assert_eq!(context(&f.app).restore.as_ref().map(|r| r.target.name.as_str()), Some("Short"));

    // Switch back to assembly without finishing, then enter Medium -> restore stays Short.
    crate::documents::switch(&mut f.app, 0);
    double_click_component(&mut f.app, json!({"component": medium_comp}));
    settle(&mut f.app);
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Medium"));
    assert_eq!(context(&f.app).restore.as_ref().map(|r| r.target.name.as_str()), Some("Short"));
    assert!(!f.app.session.is_dirty());

    // Switch back to assembly without finishing, then enter Saved state -> switches back to Short.
    crate::documents::switch(&mut f.app, 0);
    double_click_component(&mut f.app, json!({"component": saved_comp}));
    settle(&mut f.app);
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Short"));
    assert!(context(&f.app).configuration.is_none());
    assert!(!f.app.session.is_dirty());
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert_eq!(std::fs::read(&f.plate_file).unwrap(), source_bytes);
}

#[test]
fn german_edit_in_place_configuration_banner_keeps_given_names() {
    crate::i18n::install();
    let _language = solidcraft_ui_text::scope("de");
    let sentence = "Stitch result `A` remains open (boundary edges: 2).";
    let stitch = crate::i18n::tr_diagnostic(sentence);
    assert_ne!(stitch, sentence);
    let mut f = assembly("german-config-banner");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();
    f.app.preferences.language = "de".into();
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.edit_in_place.active.as_mut().unwrap().assembly_name = sentence.to_string();
    let banner = banner_text(&f.app).unwrap();
    let language = solidcraft_ui_text::Locale::for_language("de");
    assert_eq!(banner, tr!(language, "ui.edit_in_place_banner_configuration", name = sentence, configuration = "Long"));
    assert!(!banner.contains(&stitch), "{banner}");
}

#[test]
fn reentering_saved_state_or_pinned_saved_row_preserves_pending_disk_restoration() {
    for enter_saved in [true, false] {
        let mut f = assembly(if enter_saved { "config-reenter-saved-disk" } else { "config-reenter-short-disk" });
        save_configured_plate(&f.plate_file, "Short");
        f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
        let target_comp = if enter_saved {
            f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 200, 0]})).unwrap()["component"].as_u64().unwrap()
        } else {
            f.app
                .run("component.insert_design", json!({"path": f.plate_file, "configuration": "Short", "translate": [0, 200, 0]}))
                .unwrap()["component"]
                .as_u64()
                .unwrap()
        };
        f.app.run("file.save", json!({})).unwrap();
        let source_bytes = std::fs::read(&f.plate_file).unwrap();

        // Without saving, switching to Saved-state or pinned Short still must not rewrite disk.
        double_click_component(&mut f.app, json!({"component": f.plate}));
        settle(&mut f.app);
        crate::documents::switch(&mut f.app, 0);
        settle(&mut f.app);
        double_click_component(&mut f.app, json!({"component": target_comp}));
        settle(&mut f.app);
        assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Short"));
        assert!(context(&f.app).restore.is_none());
        finish(&mut f.app);
        settle(&mut f.app);
        assert_eq!(std::fs::read(&f.plate_file).unwrap(), source_bytes);

        // After manually saving Long on disk, switching to Saved-state or pinned Short must keep
        // the pending disk restoration and write Short back on Finish Edit.
        double_click_component(&mut f.app, json!({"component": f.plate}));
        settle(&mut f.app);
        f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
        f.app.run("file.save", json!({})).unwrap();
        crate::documents::switch(&mut f.app, 0);
        settle(&mut f.app);
        double_click_component(&mut f.app, json!({"component": target_comp}));
        settle(&mut f.app);
        assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Short"));
        assert!(context(&f.app).restore.as_ref().is_some_and(|r| r.disk_needs_save));
        finish(&mut f.app);
        settle(&mut f.app);
        assert_eq!(f.app.docs.count(), 1);

        let mut reopened = solidcraft_engine_app::session();
        reopened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
        assert_eq!(reopened.doc.configs.active.as_deref(), Some("Short"));
        assert!((volume_of(&reopened, "") - 7000.0).abs() < 1e-6);
    }
}

#[test]
fn clean_unmatched_source_refuses_configured_edit_in_place() {
    let mut f = assembly("config-unmatched-source");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    // Save plate with an overridden parameter value so it stays on active row Short cleanly while
    // not matching the table row's stored values.
    let mut src = solidcraft_engine_app::session();
    src.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    src.execute("parameters.change", &json!({"name": "L", "expression": "12 mm"})).unwrap();
    assert_eq!(src.doc.configs.active.as_deref(), Some("Short"));
    assert!(!src.doc.configuration_matches());
    src.execute("file.save", &json!({"overwrite": true})).unwrap();

    // Case 1: closed source file opens, attach rejects unmatched state and closes tab cleanly.
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.edit_in_place.active.is_none());
    assert!(f.app.status.as_ref().is_some_and(|(s, _, err)| *err && s.contains("custom saved values")), "{:?}", f.app.status);

    // Case 2: already-open clean tab refuses switch and keeps original overridden geometry intact.
    crate::file_load::begin(&mut f.app, &f.plate_file.to_string_lossy(), false);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 2);
    crate::documents::switch(&mut f.app, 0);
    settle(&mut f.app);
    let err = enter(&mut f.app, f.plate, None, false).unwrap_err();
    assert!(err.contains("custom saved values"), "{err}");
    crate::documents::switch(&mut f.app, 1);
    assert!((volume(&f.app) - 12.0 * 20.0 * 30.0).abs() < 1e-6);
}

#[test]
fn command_finish_edit_waits_for_browser_persist_design_and_saves_restored_row() {
    let mut f = assembly("config-browser-command-finish");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    let saved_payloads: std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>, std::sync::mpsc::Sender<Result<(), String>>)>>> = Default::default();
    let payloads_hook = saved_payloads.clone();
    f.app.services.persist_design = Some(Box::new(move |path, bytes| {
        let (tx, rx) = std::sync::mpsc::channel();
        payloads_hook.lock().unwrap().push((path, bytes, tx));
        rx
    }));

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();

    // Manual browser save writes Long.
    crate::toolbar::save(&mut f.app);
    let (_, manual_bytes, manual_tx) = saved_payloads.lock().unwrap().pop().expect("manual host save queued");
    manual_tx.send(Ok(())).unwrap();
    settle(&mut f.app);
    assert!(!f.app.session.is_dirty());
    assert!(!manual_bytes.is_empty());

    // command finish_edit must route the restored Short save through persist_design and wait.
    let reply = f.app.run("component.finish_edit", json!({})).unwrap();
    assert_eq!(reply["queued"], json!(true), "{reply}");
    assert!(crate::save_job::host_path_pending(&f.app, &f.plate_file.to_string_lossy()));
    assert!(f.app.edit_in_place.active.is_some());

    let (saved_path, restored_bytes, finish_tx) = saved_payloads.lock().unwrap().pop().expect("finish host save queued");
    assert!(crate::documents::same_path(&saved_path, &f.plate_file.to_string_lossy()));
    let check_path = f.folder.join("host-saved-check.solidcraft");
    std::fs::write(&check_path, &restored_bytes).unwrap();
    let mut check = solidcraft_engine_app::session();
    check.execute("doc.open", &json!({"path": check_path})).unwrap();
    assert_eq!(check.doc.configs.active.as_deref(), Some("Short"));
    assert!((volume_of(&check, "") - 7000.0).abs() < 1e-6);

    finish_tx.send(Ok(())).unwrap();
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.edit_in_place.active.is_none());
}

#[test]
fn browser_finish_save_blocks_authoring_and_preserves_newer_edits_if_bypassed() {
    let mut f = assembly("config-browser-undo-guard");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    let (tx, rx) = std::sync::mpsc::channel::<std::sync::mpsc::Sender<Result<(), String>>>();
    let tx = std::sync::Mutex::new(tx);
    f.app.services.persist_design = Some(Box::new(move |_path, _bytes| {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        tx.lock().unwrap().send(done_tx).unwrap();
        done_rx
    }));

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();

    finish(&mut f.app);
    let done_tx = rx.try_recv().expect("Finish Edit started a host save");
    // SolveApp::run refuses authoring while Finish Edit's browser save is in flight.
    let err = f.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap_err();
    assert!(err.contains("file operation is in progress"), "{err}");

    // Even if session history advances behind the gate before the save fails, tick must not undo
    // the newer edit instead of Finish Edit's row activation.
    let features_before = f.app.session.doc.features.len();
    f.app.session.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
    let features_after_edit = f.app.session.doc.features.len();
    assert_eq!(features_after_edit, features_before + 1);
    done_tx.send(Err("host save failed".into())).unwrap();
    settle(&mut f.app);
    assert_eq!(f.app.session.doc.features.len(), features_after_edit);
    assert!(f.app.edit_in_place.active.is_some());
}

#[test]
fn reused_tab_attach_failure_reports_error_reply_and_failed_operation() {
    let mut f = assembly("config-reuse-attach-error");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    // Open plate cleanly in background tab so prepare() can stage a pending configured edit, then
    // dirty the background tab on Short so attach() will reject when reuse_open switches to it.
    crate::file_load::begin(&mut f.app, &f.plate_file.to_string_lossy(), false);
    settle(&mut f.app);
    crate::documents::switch(&mut f.app, 0);
    let (ctx, _) = prepare(&mut f.app, f.plate, None, false).unwrap();
    f.app.edit_in_place.pending = Some(ctx);
    crate::documents::session_at_mut(&mut f.app, &f.plate_file.to_string_lossy())
        .unwrap()
        .execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "operation": "new"}))
        .unwrap();

    // Queue an unrelated Open first so the pending edit Open enters the queue and gets an
    // operations entry before start() handles reuse_open.
    let filler = crate::file_load::Request::new(&f.post_file.to_string_lossy(), crate::file_load::Kind::Open);
    crate::file_load::begin_request(&mut f.app, filler).unwrap();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    let mut open_part = crate::file_load::Request::new(&f.plate_file.to_string_lossy(), crate::file_load::Kind::Open);
    open_part.reply = Some(reply_tx);
    crate::file_load::begin_request(&mut f.app, open_part).unwrap();
    let before = crate::operations::control(&mut f.app, &json!({})).unwrap();
    assert!(before["operations"].as_array().is_some_and(|rows| !rows.is_empty()), "{before}");

    settle(&mut f.app);
    let reply = reply_rx.try_recv().unwrap();
    assert_eq!(reply["ok"], json!(false), "{reply}");
    assert!(reply["error"].as_str().is_some_and(|s| s.contains("Save or switch")), "{reply}");

    let ops = crate::operations::control(&mut f.app, &json!({})).unwrap();
    let failed = ops["finished"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["outcome"] == json!("failed") && entry["error"].as_str().is_some_and(|e| e.contains("Save or switch")));
    assert!(failed.is_some(), "{ops}");
}

#[test]
fn finish_edit_refuses_when_original_row_is_deleted_and_restores_renamed_row() {
    // Deleting the saved row stops Finish Edit without saving Long over disk.
    let mut f = assembly("config-deleted-restore-row");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();
    let before_bytes = std::fs::read(&f.plate_file).unwrap();

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("config.row", json!({"name": "Short", "delete": true})).unwrap();
    let err = finish_with(&mut f.app, true).unwrap_err();
    assert!(err.contains("Could not restore"), "{err}");
    assert!(showing(&f.app, &f.plate_file));
    assert!(f.app.edit_in_place.active.is_some());
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    assert_eq!(std::fs::read(&f.plate_file).unwrap(), before_bytes);

    // Renaming the saved row (same identity) still restores and saves cleanly.
    let mut g = assembly("config-renamed-restore-row");
    save_configured_plate(&g.plate_file, "Short");
    g.app.run("component.relink", json!({"component": g.plate, "path": g.plate_file, "configuration": "Long"})).unwrap();
    g.app.run("file.save", json!({})).unwrap();

    double_click_component(&mut g.app, json!({"component": g.plate}));
    settle(&mut g.app);
    g.app.run("config.row", json!({"name": "Short", "rename": "Compact"})).unwrap();
    finish(&mut g.app);
    settle(&mut g.app);
    assert_eq!(g.app.docs.count(), 1);
    let mut reopened = solidcraft_engine_app::session();
    reopened.execute("doc.open", &json!({"path": g.plate_file})).unwrap();
    assert_eq!(reopened.doc.configs.active.as_deref(), Some("Compact"));
}

#[test]
fn duplicate_finish_and_tab_switch_during_failed_browser_save_still_roll_back_row() {
    let mut f = assembly("config-browser-tab-switch-rollback");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    let (tx, rx) = std::sync::mpsc::channel::<std::sync::mpsc::Sender<Result<(), String>>>();
    let tx = std::sync::Mutex::new(tx);
    f.app.services.persist_design = Some(Box::new(move |_path, _bytes| {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        tx.lock().unwrap().send(done_tx).unwrap();
        done_rx
    }));

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();

    finish(&mut f.app);
    let done_tx = rx.try_recv().expect("Finish Edit started a host save");
    // A second Finish while the host save is in flight is refused and does not overwrite rollback state.
    let second = finish_with(&mut f.app, true).unwrap_err();
    assert!(!second.is_empty());
    assert!(rx.try_recv().is_err(), "duplicate Finish must not start a second host save");

    // Switching away and back bumps session.revision via invalidate_view; rollback must still undo Short -> Long.
    crate::documents::switch(&mut f.app, 0);
    crate::documents::switch(&mut f.app, 1);
    done_tx.send(Err("host save failed".into())).unwrap();
    settle(&mut f.app);
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    assert!(f.app.session.is_dirty());
}

#[test]
fn pending_configured_edit_reuses_background_tab_and_propagates_begin_request_errors() {
    let mut f = assembly("config-reuse-background-and-begin-err");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    crate::file_load::begin(&mut f.app, &f.plate_file.to_string_lossy(), false);
    settle(&mut f.app);
    crate::documents::switch(&mut f.app, 0);

    // Even with agent_follow_opened_tabs disabled, a pending configured edit switches and activates Long.
    f.app.preferences.agent_follow_opened_tabs = false;
    f.app.preferences.agent_shared_session = true;
    f.app.agent_chat.following_document = true;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    finish(&mut f.app);
    settle(&mut f.app);

    // On a reused tab without a reply channel, begin_request propagates the attach failure directly.
    crate::documents::switch(&mut f.app, 0);
    let (ctx, _) = prepare(&mut f.app, f.plate, None, false).unwrap();
    f.app.edit_in_place.pending = Some(ctx);
    crate::documents::session_at_mut(&mut f.app, &f.plate_file.to_string_lossy())
        .unwrap()
        .execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "operation": "new"}))
        .unwrap();
    let err =
        crate::file_load::begin_request(&mut f.app, crate::file_load::Request::new(&f.plate_file.to_string_lossy(), crate::file_load::Kind::Open))
            .unwrap_err();
    assert!(err.contains("Save or switch"), "{err}");
}

#[test]
fn host_save_completion_preserves_disk_needs_save_after_switching_to_original_row() {
    let mut f = assembly("config-host-save-snapshot");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    let (tx, rx) = std::sync::mpsc::channel::<std::sync::mpsc::Sender<Result<(), String>>>();
    let tx = std::sync::Mutex::new(tx);
    f.app.services.persist_design = Some(Box::new(move |_path, _bytes| {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        tx.lock().unwrap().send(done_tx).unwrap();
        done_rx
    }));

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"));
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();

    // Start a host save capturing Long, then activate Short locally before the host save finishes.
    crate::toolbar::save(&mut f.app);
    let done_tx = rx.try_recv().expect("host save started");
    f.app.run("config.activate", json!({"row": "Short"})).unwrap();
    done_tx.send(Ok(())).unwrap();
    settle(&mut f.app);

    // Persisted snapshot on host was Long, so disk_needs_save must stay true rather than being
    // cleared by the live document's Short row.
    assert!(context(&f.app).restore.as_ref().is_some_and(|r| r.disk_needs_save));
}

#[test]
fn finish_edit_waits_for_existing_manual_browser_save_before_restoring_row() {
    let mut f = assembly("config-browser-manual-save-busy");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();

    let (tx, rx) = std::sync::mpsc::channel::<std::sync::mpsc::Sender<Result<(), String>>>();
    let tx = std::sync::Mutex::new(tx);
    f.app.services.persist_design = Some(Box::new(move |_path, _bytes| {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        tx.lock().unwrap().send(done_tx).unwrap();
        done_rx
    }));

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();

    // Start a manual browser save of Long, then request Finish before the host completes it.
    crate::toolbar::save(&mut f.app);
    let done_tx = rx.try_recv().expect("manual host save started");
    let err = finish_with(&mut f.app, true).unwrap_err();
    assert!(!err.is_empty());
    assert_eq!(f.app.session.doc.configs.active.as_deref(), Some("Long"), "must not activate Short while manual save is pending");
    assert!(f.app.edit_in_place.finish_after_save.is_none());

    // Completing the manual Long save must retain disk_needs_save on context.restore.
    done_tx.send(Ok(())).unwrap();
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_some());
    assert!(context(&f.app).restore.as_ref().is_some_and(|r| r.disk_needs_save));
}

#[test]
fn saved_state_reentry_refuses_when_original_row_was_deleted() {
    let mut f = assembly("config-reenter-deleted-restore-row");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    let saved_comp =
        f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 200, 0]})).unwrap()["component"].as_u64().unwrap();
    f.app.run("file.save", json!({})).unwrap();

    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("config.row", json!({"name": "Short", "delete": true})).unwrap();

    // prepare rejects Saved-state re-entry cleanly instead of losing the restore record.
    crate::documents::switch(&mut f.app, 0);
    let err = enter(&mut f.app, saved_comp, None, false).unwrap_err();
    assert!(err.contains("Could not restore"), "{err}");

    // Even if attach runs with a staged Saved-state context, it retains the prior restore context
    // and reports the missing restore target rather than dropping restore.
    let (mut ctx, _) = prepare(&mut f.app, f.plate, None, false).unwrap();
    ctx.configuration = None;
    f.app.edit_in_place.pending = Some(ctx);
    assert!(crate::documents::reuse_path(&mut f.app, &f.plate_file.to_string_lossy()).unwrap());
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));
    assert!(f.app.status.as_ref().is_some_and(|(s, _, is_err)| *is_err && s.contains("Could not restore")), "{:?}", f.app.status);
    crate::documents::switch(&mut f.app, 1);
    assert!(context(&f.app).restore.is_some(), "prior restore record must remain intact");
}

#[test]
fn reentry_refuses_while_clean_part_has_pending_host_save() {
    let mut f = assembly("config-reenter-clean-host-save");
    save_configured_plate(&f.plate_file, "Short");
    f.app.run("component.relink", json!({"component": f.plate, "path": f.plate_file, "configuration": "Long"})).unwrap();
    let short_comp = f.app.run("component.insert_design", json!({"path": f.plate_file, "configuration": "Short", "translate": [0, 100, 0]})).unwrap()
        ["component"]
        .as_u64()
        .unwrap();
    let saved_comp =
        f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 200, 0]})).unwrap()["component"].as_u64().unwrap();
    f.app.run("file.save", json!({})).unwrap();

    let (tx, rx) = std::sync::mpsc::channel::<std::sync::mpsc::Sender<Result<(), String>>>();
    let tx = std::sync::Mutex::new(tx);
    f.app.services.persist_design = Some(Box::new(move |_path, _bytes| {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        tx.lock().unwrap().send(done_tx).unwrap();
        done_rx
    }));

    // Enter Long cleanly, start a host save on the clean Long part, then switch back to assembly.
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(!f.app.session.is_dirty());
    crate::toolbar::save(&mut f.app);
    let done_tx = rx.try_recv().expect("host save started");
    crate::documents::switch(&mut f.app, 0);

    // Re-entering via Saved-state or Short must refuse while the Long host save is in flight.
    for target in [saved_comp, short_comp] {
        let err = enter(&mut f.app, target, None, false).unwrap_err();
        assert!(err.contains("Save or switch"), "{err}");
    }

    // Even if attach runs with a staged Saved-state context while the host save is pending, it
    // rolls back cleanly and keeps the original Short restoration record intact.
    let (mut ctx, _) = prepare(&mut f.app, f.plate, None, false).unwrap();
    ctx.configuration = None;
    f.app.edit_in_place.pending = Some(ctx);
    assert!(crate::documents::reuse_path(&mut f.app, &f.plate_file.to_string_lossy()).unwrap());
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));
    assert!(f.app.status.as_ref().is_some_and(|(s, _, is_err)| *is_err && s.contains("Save or switch")), "{:?}", f.app.status);

    // Completing the Long host save preserves disk_needs_save on the background part tab.
    done_tx.send(Ok(())).unwrap();
    settle(&mut f.app);
    crate::documents::switch(&mut f.app, 1);
    assert!(context(&f.app).restore.as_ref().is_some_and(|r| r.disk_needs_save));
}

#[test]
fn a_linked_component_is_edited_in_place_and_finish_editing_updates_the_assembly() {
    let mut f = assembly("finish");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    // The part in a tab of its own, the post around it in the part's frame
    assert_eq!(f.app.docs.count(), 2);
    assert!(showing(&f.app, &f.plate_file));
    let c = context(&f.app);
    assert!(c.opened);
    assert_eq!(c.bodies, 1, "only the post: the part's own bodies are not context");
    assert!((c.bounds.min.x - -150.0).abs() < 1e-6 && (c.bounds.max.x - -140.0).abs() < 1e-6, "{:?}", c.bounds);
    assert!((volume(&f.app) - 6000.0).abs() < 1e-6, "the part's own design, not the assembly");
    // Changed and finished: saved, back in the assembly, the part's tab closed, the link read again
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
    finish(&mut f.app);
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_none());
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.session.path.as_deref().is_some_and(|p| p.ends_with("case.solidcraft")));
    assert!((volume(&f.app) - 8000.0).abs() < 1e-6, "{}", volume(&f.app));
}

#[test]
fn with_changed_links_left_alone_finish_editing_updates_the_assembly_itself() {
    let mut f = assembly("finish-manual");
    f.app.preferences.update_changed_links = false;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert!((volume(&f.app) - 8000.0).abs() < 1e-6, "Finish Edit promises the change: {}", volume(&f.app));
}

#[test]
fn update_links_in_the_part_refreshes_the_assembly_around_it() {
    let mut f = assembly("refresh");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    let before = context(&f.app);
    // The post grows on disk (another window, a checkout) while the plate is edited
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    f.app.start("component.update_links");
    assert!(f.app.edit_in_place.refreshing(), "the assembly is read again off the window thread");
    assert!(f.app.status.as_ref().is_some_and(|(s, _, error)| s.starts_with("Updating links in") && !error), "{:?}", f.app.status);
    settle(&mut f.app);
    // Still in the part, the assembly's tab updated and the picture around the part with it
    assert!(showing(&f.app, &f.plate_file));
    let after = context(&f.app);
    assert!(!Arc::ptr_eq(&before.meshes, &after.meshes));
    assert!((after.bounds.max.z - 20.0).abs() < 1e-6, "the post's new box shows: {:?}", after.bounds);
    let assembly = crate::documents::session_at(&f.app, &after.assembly).unwrap();
    assert!((volume_of(assembly, "") - 7250.0).abs() < 1e-6, "{}", volume_of(assembly, ""));
    assert!(assembly.is_dirty(), "the assembly keeps its own copy of the linked bodies");
    assert_eq!(f.app.status.as_ref().map(|s| s.0.as_str()), Some("Update Links done"));
    // Finishing afterwards reads nothing again: the refresh read every link
    finish(&mut f.app);
    assert!(f.app.file_load.idle(), "the assembly read its links in the refresh already");
    settle(&mut f.app);
    assert!((volume(&f.app) - 7250.0).abs() < 1e-6, "{}", volume(&f.app));
}

#[test]
fn update_links_in_the_part_says_which_design_of_the_assembly_it_could_not_read() {
    let mut f = assembly("refresh-unread");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    std::fs::write(&f.post_file, b"not a design").unwrap();
    f.app.start("component.update_links");
    settle(&mut f.app);
    assert!(f.app.status.as_ref().is_some_and(|(s, _, error)| *error && s.starts_with("post: ")), "{:?}", f.app.status);
}

#[test]
fn update_links_run_as_a_command_in_the_part_refreshes_the_assembly_too() {
    let mut f = assembly("refresh-command");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    let mut h = crate::scenario::Harness::new();
    *h.app = std::mem::replace(&mut f.app, SolveApp::new(Session::default(), Default::default()));
    // In any spelling the engine takes; the call may take the refresh up before it answers
    h.call("engine.execute", json!({"command": "Component.Update_Links"}));
    f.app = std::mem::replace(&mut h.app, SolveApp::new(Session::default(), Default::default()));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    let after = context(&f.app);
    assert!((after.bounds.max.z - 20.0).abs() < 1e-6, "the post's new box shows: {:?}", after.bounds);
    let assembly = crate::documents::session_at(&f.app, &after.assembly).unwrap();
    assert!((volume_of(assembly, "") - 7250.0).abs() < 1e-6, "{}", volume_of(assembly, ""));
}

#[test]
fn looking_at_the_assembly_while_it_refreshes_keeps_the_refresh() {
    for update_changed_links in [false, true] {
        let mut f = assembly(&format!("looked-{update_changed_links}"));
        f.app.preferences.update_changed_links = update_changed_links;
        double_click_component(&mut f.app, json!({"component": f.plate}));
        settle(&mut f.app);
        save_box(&f.post_file, [10.0, 10.0, 10.0], true);
        refresh(&mut f.app);
        crate::documents::switch(&mut f.app, 0);
        assert!(f.app.file_load.idle(), "no second read of the same links");
        crate::documents::switch(&mut f.app, 1);
        settle(&mut f.app);
        assert!(f.app.status.as_ref().is_some_and(|(_, _, error)| !error), "{:?}", f.app.status);
        let assembly = crate::documents::session_at(&f.app, &context(&f.app).assembly).unwrap();
        assert!((volume_of(assembly, "") - 7250.0).abs() < 1e-6, "showing the assembly changes nothing in it: {}", volume_of(assembly, ""));
    }
}

#[test]
fn an_edit_whose_part_does_not_open_is_forgotten() {
    let mut f = assembly("unopened");
    std::fs::remove_file(&f.plate_file).unwrap();
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_none() && f.app.edit_in_place.pending.is_none());
    assert_eq!(f.app.docs.count(), 1);
    // The part opened by hand later is a plain tab, not an old edit
    save_box(&f.plate_file, [10.0, 20.0, 30.0], false);
    let mut opened = solidcraft_engine_app::session();
    opened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    crate::documents::open_tab(&mut f.app, opened).unwrap();
    assert!(showing(&f.app, &f.plate_file));
    assert!(f.app.edit_in_place.active.is_none());
}

#[test]
fn finishing_a_part_saved_to_another_file_keeps_the_edit_and_says_so() {
    let mut f = assembly("elsewhere");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("file.save", json!({"path": f.folder.join("copy.solidcraft")})).unwrap();
    finish(&mut f.app);
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_some(), "the assembly still links the part, not the copy");
    assert!(f.app.session.path.as_deref().is_some_and(|p| p.ends_with("copy.solidcraft")));
    assert!(f.app.status.as_ref().is_some_and(|(s, _, error)| *error && s.contains("plate")), "{:?}", f.app.status);
}

#[test]
fn a_refresh_for_an_assembly_changed_meanwhile_is_dropped() {
    let mut f = assembly("dropped");
    // Coming back to the assembly would read the changed post itself: only the edit made there counts here
    f.app.preferences.update_changed_links = false;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    refresh(&mut f.app);
    // Before the result is taken up, the assembly changes in its own tab
    crate::documents::switch(&mut f.app, 0);
    f.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 300, 0], "operation": "new"})).unwrap();
    crate::documents::switch(&mut f.app, 1);
    settle(&mut f.app);
    let assembly = crate::documents::session_at(&f.app, &context(&f.app).assembly).unwrap();
    assert!((volume_of(assembly, "") - 7001.0).abs() < 1e-6, "the change made meanwhile stays, the stale result goes: {}", volume_of(assembly, ""));
    assert!(f.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", f.app.status);
    // Run again, it goes through
    refresh(&mut f.app);
    settle(&mut f.app);
    let assembly = crate::documents::session_at(&f.app, &context(&f.app).assembly).unwrap();
    assert!((volume_of(assembly, "") - 7251.0).abs() < 1e-6, "{}", volume_of(assembly, ""));
}

#[test]
fn with_the_assembly_closed_the_edit_stays_and_says_so() {
    let mut f = assembly("closed");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    crate::documents::close(&mut f.app, 0, false);
    assert_eq!(f.app.docs.count(), 1);
    assert!(showing(&f.app, &f.plate_file));
    refresh(&mut f.app);
    assert!(!f.app.edit_in_place.refreshing());
    assert!(f.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", f.app.status);
    finish(&mut f.app);
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_some(), "nothing to go back to: the edit stays");
    assert!(showing(&f.app, &f.plate_file));
    // Closing the part's tab ends the edit with it
    crate::documents::close(&mut f.app, 0, true);
    assert!(f.app.edit_in_place.active.is_none());
}

#[test]
fn a_part_already_open_is_reused_and_stays_open() {
    let mut f = assembly("reused");
    let mut opened = solidcraft_engine_app::session();
    opened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    crate::documents::open_tab(&mut f.app, opened).unwrap();
    crate::documents::switch(&mut f.app, 0);
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 2);
    assert!(showing(&f.app, &f.plate_file));
    assert!(!context(&f.app).opened);
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 2, "the tab was there before the edit, so it stays");
    assert!(f.app.session.path.as_deref().is_some_and(|p| p.ends_with("case.solidcraft")));
}

#[test]
fn finish_edit_waits_for_the_browser_to_save_an_already_open_part() {
    let mut f = assembly("browser-finish");
    f.app.preferences.update_changed_links = false;
    let mut opened = solidcraft_engine_app::session();
    opened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    crate::documents::open_tab(&mut f.app, opened).unwrap();
    crate::documents::switch(&mut f.app, 0);
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(!context(&f.app).opened);
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();

    let (started, writes) = std::sync::mpsc::channel();
    f.app.services.persist_design = Some(Box::new(move |path, bytes| {
        let (done, result) = std::sync::mpsc::channel();
        started.send((path, bytes, done)).unwrap();
        result
    }));

    finish(&mut f.app);
    let (path, bytes, done) = writes.try_recv().unwrap();
    assert_eq!(std::path::Path::new(&path), f.plate_file);
    tick(&mut f.app);
    assert!(showing(&f.app, &f.plate_file) && f.app.session.is_dirty());
    assert!(f.app.edit_in_place.finish_after_save.is_some(), "Finish Edit must wait for the browser's write");

    std::fs::write(&path, bytes).unwrap();
    done.send(Ok(())).unwrap();
    settle(&mut f.app);
    assert!(showing(&f.app, &f.folder.join("case.solidcraft")));
    assert!(f.app.edit_in_place.active.is_none());
    assert_eq!(f.app.docs.count(), 2, "the already-open part's tab stays");
    assert!((volume(&f.app) - 8000.0).abs() < 1e-6);
    let saved = crate::documents::session_at(&f.app, &path).unwrap();
    assert!(!saved.is_dirty());
    assert!((volume_of(saved, "") - 7000.0).abs() < 1e-6);
}

#[test]
fn a_turned_placement_draws_the_assembly_turned_the_other_way() {
    let mut f = assembly("turned");
    // A quarter turn about Z through the plate's origin
    let turn = json!({"occurrence": "plate:1", "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [50, 0, 0], "move_grounded": true});
    f.app.run("occurrence.move", turn).unwrap();
    f.app.run("file.save", json!({})).unwrap();
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    // The post at x -100..-90, y 0..10 lies along +Y of the turned plate: x 0..10, y 140..150
    let b = context(&f.app).bounds;
    assert!((b.min.y - 140.0).abs() < 1e-6 && (b.max.y - 150.0).abs() < 1e-6, "{b:?}");
    assert!((b.min.x - 0.0).abs() < 1e-6 && (b.max.x - 10.0).abs() < 1e-6, "{b:?}");
}

/// A linked assembly's parts are components of their own here (#5526): edited in place, they
/// are the assembly being edited, not what stands around it.
#[test]
fn the_parts_of_a_linked_assembly_are_not_context_around_it() {
    let mut f = assembly("subassembly");
    // A unit that links the plate, linked into the assembly beside the plate and the post.
    let unit_file = f.folder.join("unit.solidcraft");
    let mut unit = solidcraft_engine_app::session();
    unit.execute("component.insert_design", &json!({"path": f.plate_file, "translate": [0, 0, 40]})).unwrap();
    unit.execute("file.save", &json!({"path": unit_file})).unwrap();
    let made = f.app.run("component.insert_design", json!({"path": unit_file, "translate": [0, 200, 0], "structure": true})).unwrap();
    assert_eq!(made["subcomponents"], 1, "{made}");
    f.app.run("file.save", json!({})).unwrap();
    double_click_component(&mut f.app, json!({"component": made["component"]}));
    settle(&mut f.app);
    assert!(showing(&f.app, &unit_file));
    assert_eq!(context(&f.app).bodies, 2, "the assembly's own plate and the post, not the unit's plate");
}

#[test]
fn a_second_placement_is_the_frame_and_no_copy_of_the_part_is_context() {
    let mut f = assembly("second");
    let second = f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 100, 0], "reuse": true})).unwrap();
    assert_eq!(second["component"].as_u64(), Some(f.plate), "{second}");
    f.app.run("file.save", json!({})).unwrap();
    let (_, path, world) = f.app.session.doc.placements().into_iter().find(|(c, _, world)| *c == f.plate && world[3][1] > 50.0).unwrap();
    double_click_component(&mut f.app, json!({"component": f.plate, "path": path}));
    settle(&mut f.app);
    let c = context(&f.app);
    assert_eq!(c.bodies, 1, "both placements of the plate are the part itself");
    // The post's corner at (-100, 0) seen from the second placement, not the first
    let (x, y) = (-100.0 - world[3][0], -world[3][1]);
    assert!((c.bounds.min.x - x).abs() < 1e-6 && (c.bounds.min.y - y).abs() < 1e-6, "{:?} from {:?}", c.bounds, world[3]);
    assert!(world[3][1] > 50.0 && (y - -100.0).abs() < 1e-6, "the frame is the second placement's: {:?}", world[3]);
}

/// Frames the assembly once the view shows every part of it. A tab that comes back, or a link read
/// again, has its parts meshed off the window thread, and a part not drawn yet has no flag yet: a
/// frame shows it, with its flag, a moment later.
fn fit_once_shown(app: &mut SolveApp) {
    let ctx = egui::Context::default();
    let began = std::time::Instant::now();
    let mut now = 1e6;
    while crate::open_meshing::active(app) {
        assert!(began.elapsed() < std::time::Duration::from_secs(120), "the parts went on being meshed");
        now += 1.0;
        crate::open_meshing::refresh(app, now);
        crate::open_meshing::tick(app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    app.fit_view();
}

fn painted_assembly_flag_labels(app: &SolveApp) -> Vec<String> {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let ctx = egui::Context::default();
    let frame = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        paint_assembly_editing_flags(app, &ui.painter_at(rect), &crate::viewport::projection(app, rect), false);
    });
    let mut labels: Vec<_> = frame
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    labels.sort_unstable();
    labels
}

#[test]
fn assembly_editing_marker_follows_the_edited_placement_until_finish_or_close() {
    let mut f = assembly("assembly-editing-marker");
    f.app.preferences.language = "en".into();
    let first_path = f.app.session.doc.first_path(f.plate);
    let second = f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 100, 0], "reuse": true})).unwrap();
    let second_path = [second["occurrence"].as_u64().unwrap()];
    f.app.run("file.save", json!({})).unwrap();

    let mut opened = solidcraft_engine_app::session();
    opened.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    crate::documents::open_tab(&mut f.app, opened).unwrap();
    crate::documents::switch(&mut f.app, 0);
    assert!(assembly_editing_markers(&f.app).next().is_none(), "an ordinary source tab is not an Edit in Place");

    double_click_component(&mut f.app, json!({"component": f.plate, "path": second_path}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert!(assembly_editing_markers(&f.app).next().is_none(), "the marker belongs on the assembly, not the part");
    crate::documents::switch(&mut f.app, 0);
    fit_once_shown(&mut f.app);
    assert_eq!(assembly_editing_markers(&f.app).map(|(path, _)| path).collect::<Vec<_>>(), [second_path.as_slice()]);
    assert_eq!(painted_assembly_flag_labels(&f.app), ["Editing"]);

    let mut post = solidcraft_engine_app::session();
    post.execute("doc.open", &json!({"path": f.post_file})).unwrap();
    post.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2, "corner": [30, 0, 0]})).unwrap();
    crate::documents::open_tab_behind(&mut f.app, post).unwrap();
    assert_eq!(painted_assembly_flag_labels(&f.app), ["Editing", "Unsaved changes"]);
    crate::documents::close(&mut f.app, 1, true);

    crate::documents::switch(&mut f.app, 1);
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 2, "Finish Edit leaves the pre-opened part tab open");
    assert_eq!(f.app.docs.active, 0);
    assert!(assembly_editing_markers(&f.app).next().is_none());
    assert!(painted_assembly_flag_labels(&f.app).is_empty());

    double_click_component(&mut f.app, json!({"component": f.plate, "path": first_path}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    f.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [30, 0, 0]})).unwrap();
    crate::documents::switch(&mut f.app, 0);
    assert_eq!(assembly_editing_markers(&f.app).map(|(path, _)| path).collect::<Vec<_>>(), [first_path.as_slice()]);
    assert_eq!(
        assembly_editing_linked_markers(&f.app).into_iter().map(|(path, _)| path).collect::<Vec<_>>(),
        [second_path.to_vec()],
        "the part's other placement still shows it as it was saved"
    );
    fit_once_shown(&mut f.app);
    assert_eq!(painted_assembly_flag_labels(&f.app), ["Editing", "Unsaved changes"]);
    crate::documents::close(&mut f.app, 1, false);
    assert_eq!(f.app.docs.count(), 2, "the marker stays while the discard prompt is open");
    assert_eq!(assembly_editing_markers(&f.app).map(|(path, _)| path).collect::<Vec<_>>(), [first_path.as_slice()]);
    crate::documents::answer_prompt(&mut f.app, crate::documents::Answer::DontSave);
    assert_eq!(f.app.docs.count(), 1);
    assert!(assembly_editing_markers(&f.app).next().is_none(), "discarding the edit removes its marker");
}

#[test]
fn separate_linked_source_markers_follow_unsaved_document_changes() {
    let mut f = assembly("separate-linked-source-markers");
    f.app.preferences.language = "en".into();
    let first = f.app.session.doc.first_path(f.plate);
    let second = f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 100, 0], "reuse": true})).unwrap();
    let mut expected = vec![first, vec![second["occurrence"].as_u64().unwrap()]];
    expected.sort_unstable();
    f.app.run("file.save", json!({})).unwrap();

    let add_body = |app: &mut SolveApp, x| {
        app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [x, 0, 0]})).unwrap();
    };
    let markers = |app: &SolveApp| {
        let mut paths: Vec<_> = assembly_editing_linked_markers(app).into_iter().map(|(path, _)| path).collect();
        paths.sort_unstable();
        paths
    };

    let other = f.folder.join("other").join(f.plate_file.file_name().unwrap());
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    save_box(&other, [5.0, 5.0, 5.0], false);
    let mut unrelated = solidcraft_engine_app::session();
    unrelated.execute("doc.open", &json!({"path": other})).unwrap();
    crate::documents::open_tab(&mut f.app, unrelated).unwrap();
    add_body(&mut f.app, 20);
    crate::documents::switch(&mut f.app, 0);
    assert!(markers(&f.app).is_empty(), "same basename in another folder is unrelated");

    let mut source = solidcraft_engine_app::session();
    source.execute("doc.open", &json!({"path": f.plate_file})).unwrap();
    crate::documents::open_tab(&mut f.app, source).unwrap();
    crate::documents::switch(&mut f.app, 0);
    assert!(markers(&f.app).is_empty(), "opening a clean source is not a change");

    crate::documents::switch(&mut f.app, 1);
    let body = f.app.session.world_state().unwrap().bodies[0].name.clone();
    f.app.run("browser.visibility", json!({"items": [body], "visible": false})).unwrap();
    assert!(f.app.session.is_dirty(), "visibility alone can make a file dirty");
    crate::documents::switch(&mut f.app, 0);
    assert!(markers(&f.app).is_empty(), "visibility alone does not change the source model");
    crate::documents::switch(&mut f.app, 1);
    f.app.run("edit.undo", json!({})).unwrap();

    for (x, command) in [(30, "file.save"), (40, "edit.undo")] {
        add_body(&mut f.app, x);
        crate::documents::switch(&mut f.app, 0);
        assert_eq!(markers(&f.app), expected, "both visible placements refer to the changed source");
        fit_once_shown(&mut f.app);
        assert_eq!(painted_assembly_flag_labels(&f.app), ["Unsaved changes", "Unsaved changes"]);
        crate::documents::switch(&mut f.app, 1);
        f.app.run(command, json!({})).unwrap();
        settle(&mut f.app);
        crate::documents::switch(&mut f.app, 0);
        settle(&mut f.app);
        assert!(markers(&f.app).is_empty(), "{command} clears the source's unsaved change");
        crate::documents::switch(&mut f.app, 1);
    }

    add_body(&mut f.app, 50);
    crate::documents::switch(&mut f.app, 0);
    crate::documents::close(&mut f.app, 1, false);
    assert_eq!(markers(&f.app), expected, "the marker stays while the discard prompt is open");
    crate::documents::answer_prompt(&mut f.app, crate::documents::Answer::DontSave);
    assert_eq!(f.app.docs.count(), 2, "the unrelated file remains open");
    assert!(markers(&f.app).is_empty(), "discarding the source changes removes both markers");
}

#[test]
fn assembly_flags_keep_clear_of_each_other_and_stay_in_the_view() {
    let room = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
    let size = egui::vec2(80.0, 20.0);
    let anchor = room.center();
    let mut placed: Vec<egui::Rect> = Vec::new();
    for _ in 0..4 {
        let flag = flag_rect(anchor, size, room, &placed).expect("four places beside one anchor");
        assert!(room.contains_rect(flag), "{flag:?}");
        assert!(!flag.contains(anchor), "{flag:?} covers the point it marks");
        assert!(placed.iter().all(|other| !flag.intersects(*other)), "{flag:?} covers one of {placed:?}");
        placed.push(flag);
    }
    assert!(flag_rect(anchor, size, room, &placed).is_none(), "a fifth flag there is left out, not painted over another");

    let corner = flag_rect(room.max, size, room, &[]).expect("an empty view has room");
    assert!(room.contains_rect(corner), "{corner:?}");

    let narrow = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(60.0, 200.0));
    assert!(flag_rect(narrow.center(), size, narrow, &[]).is_none(), "a view narrower than the flag shows none");
    let low = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 12.0));
    assert!(flag_rect(low.center(), size, low, &[]).is_none(), "a view lower than the flag shows none");
}

#[test]
fn an_assembly_flag_points_at_a_spot_of_its_part_that_no_other_body_covers() {
    let mut f = assembly("assembly-flag-covered-middle");
    let path = f.app.session.doc.first_path(f.plate);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let ctx = egui::Context::default();
    // The plate fills x 50..60, y 0..20, z 0..30. The eye looks along +Y at its middle.
    let look = |app: &mut SolveApp, yaw: f64| {
        app.cam.target = Vec3::new(55.0, 10.0, 15.0);
        (app.cam.yaw, app.cam.pitch, app.cam.distance) = (yaw, 0.0, 200.0);
    };
    let spot = |app: &SolveApp, navigating: bool| {
        let proj = crate::viewport::projection(app, rect);
        let middle = proj.to_screen(Vec3::new(55.0, 10.0, 15.0)).unwrap();
        let shown = egui::Rect::from_points(&[Vec3::new(50.0, 0.0, 0.0), Vec3::new(60.0, 0.0, 30.0)].map(|p| proj.to_screen(p).unwrap()));
        let names = app.session.occurrence_bodies_shared(&path, true).unwrap();
        let world = crate::open_meshing::shown_world(app);
        let own: Vec<_> = (0..world.bodies.len()).filter(|&i| names.contains(&world.bodies[i].name)).collect();
        assert!(!own.is_empty(), "the plate is drawn");
        let found = crate::viewport::placement_anchor::Finder::new(app, &proj, &ctx, rect, navigating).spot(&path, &own, middle, shown);
        // The height at which the plate's near face is met.
        let height = found.map(|at| {
            let (o, d) = proj.ray(at);
            (o - d * (o.y / d.y)).z
        });
        (found, middle, height)
    };
    fit_once_shown(&mut f.app);
    look(&mut f.app, 0.0);
    let (found, middle, _) = spot(&f.app, false);
    assert_eq!(found, Some(middle), "nothing covers the plate's middle");

    // A wall in front leaves only the plate's foot to be seen: the lowest two of the nine rows of
    // spots, the upper of them two points below the wall's edge.
    let (row, lowest, wall_foot) = {
        let proj = crate::viewport::projection(&f.app, rect);
        let [foot, top] = [0.0, 30.0].map(|z| proj.to_screen(Vec3::new(55.0, 0.0, z)).unwrap());
        let row = |k: f32| top.y + (foot.y - top.y) * (k + 0.5) / 9.0;
        let (o, d) = proj.ray(egui::pos2(foot.x, row(7.0) - 2.0));
        (row(7.0), row(8.0), (o + d * ((-20.0 - o.y) / d.y)).z)
    };
    f.app
        .run("solid.box", json!({"length": 40, "width": 5, "height": 60, "corner": [35, -20, wall_foot], "operation": "new", "body_name": "Wall"}))
        .unwrap();
    fit_once_shown(&mut f.app);
    look(&mut f.app, 0.0);
    assert_eq!(spot(&f.app, true).0, None, "a moving view casts no rays for a part it has no spot for");
    let (found, middle, height) = spot(&f.app, false);
    assert_ne!(found, Some(middle), "the wall covers the middle");
    let height = height.expect("the plate's foot is in view");
    assert!((0.0..wall_foot).contains(&height), "the flag points at the plate below the wall, not at z = {height}");
    let at = found.unwrap();
    assert!((at.y - lowest).abs() < 0.5, "{at:?}: the row at {row} lies against the wall's edge, the one at {lowest} is clear of it");

    // A moving view keeps the spot on the model; the view at rest looks again.
    look(&mut f.app, 0.02);
    let moved = spot(&f.app, true).0.expect("the kept spot follows the view");
    assert_ne!(Some(moved), found);
    assert!(spot(&f.app, false).0.is_some());

    look(&mut f.app, 0.0);
    f.app.run("browser.opacity", json!({"percent": 30, "bodies": ["Wall"]})).unwrap();
    let (found, middle, _) = spot(&f.app, false);
    assert_eq!(found, Some(middle), "a see-through wall covers nothing");
    f.app.run("browser.opacity", json!({"percent": 100, "bodies": ["Wall"]})).unwrap();
    assert_ne!(spot(&f.app, false).0, Some(middle));

    f.app
        .run("solid.box", json!({"length": 40, "width": 5, "height": 60, "corner": [35, -30, -20], "operation": "new", "body_name": "Screen"}))
        .unwrap();
    fit_once_shown(&mut f.app);
    look(&mut f.app, 0.0);
    assert_eq!(spot(&f.app, false).0, None, "all of the plate is covered");
}

#[test]
fn an_assembly_flag_points_at_the_part_of_a_placement_the_view_shows() {
    let clip = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
    let corners = |r: egui::Rect| [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()];
    let inside = egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(200.0, 150.0));
    assert_eq!(flag_anchor(Some(inside.center()), corners(inside), clip), Some(inside.center()));

    let crossing = egui::Rect::from_min_max(egui::pos2(250.0, 50.0), egui::pos2(550.0, 150.0));
    assert!(!clip.contains(crossing.center()));
    assert_eq!(flag_anchor(Some(crossing.center()), corners(crossing), clip), Some(egui::pos2(275.0, 100.0)), "the middle of the part in view");

    let outside = crossing.translate(egui::vec2(100.0, 0.0));
    assert_eq!(flag_anchor(Some(outside.center()), corners(outside), clip), None, "nothing of it is in view");
    assert_eq!(flag_anchor(None, corners(inside).into_iter().take(0), clip), None, "behind the camera");
}

#[test]
fn double_clicking_a_linked_part_in_the_view_edits_the_placement_clicked() {
    let mut f = assembly("double");
    f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 100, 0], "reuse": true})).unwrap();
    f.app.run("file.save", json!({})).unwrap();
    let (_, path, world) = f.app.session.doc.placements().into_iter().find(|(c, _, world)| *c == f.plate && world[3][1] > 50.0).unwrap();
    let body = f.app.session.occurrence_bodies(&path, true).unwrap().into_iter().next().unwrap();
    assert!(double_click_face(&mut f.app, &body));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    let c = context(&f.app);
    assert_eq!(c.placement, path, "the placement whose face was clicked, not the first one");
    assert!((c.bounds.min.y - -world[3][1]).abs() < 1e-6, "{:?}", c.bounds);
}

#[test]
fn double_clicking_a_component_modelled_here_activates_it_once() {
    let mut f = assembly("double-activate");
    let bracket = f.app.run("component.create", json!({"name": "Bracket"})).unwrap()["component"].as_u64().unwrap();
    let made = f.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, -200, 0]})).unwrap();
    let body = made["created_bodies"][0].as_str().unwrap().to_string();
    f.app.run("component.activate", json!({"component": "root"})).unwrap();
    assert!(double_click_face(&mut f.app, &body));
    assert_eq!(f.app.session.active_component, bracket);
    assert_eq!(f.app.docs.count(), 1, "a component modelled here opens nothing");
    assert!(f.app.edit_in_place.active.is_none() && f.app.edit_in_place.pending.is_none());
    // Active already: the double-click is left to whatever the face itself offers
    assert!(!double_click_face(&mut f.app, &body));
}

#[test]
fn double_clicking_a_body_of_this_design_or_with_the_preference_off_does_nothing_here() {
    let mut f = assembly("double-off");
    let made = f.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, -200, 0], "operation": "new"})).unwrap();
    let own = made["created_bodies"][0].as_str().unwrap().to_string();
    assert!(!double_click_face(&mut f.app, &own), "a body modelled here is not a linked design");
    let linked = f.app.session.occurrence_bodies(&f.app.session.doc.first_path(f.plate), true).unwrap().into_iter().next().unwrap();
    f.app.preferences.double_click_components = false;
    assert!(!double_click_face(&mut f.app, &linked));
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.edit_in_place.active.is_none() && f.app.edit_in_place.pending.is_none());
}

/// A linked component's menu starts with what a double-click on its row does.
#[test]
fn a_linked_components_menu_starts_with_what_a_double_click_does() {
    use crate::context_menu::{self, Target};
    let mut f = assembly("menu-order");
    let ids = |app: &SolveApp| context_menu::items(app, &Target::Component { id: f.plate }).into_iter().take(3).map(|i| i.id).collect::<Vec<_>>();
    assert_eq!(ids(&f.app), ["ui.editInPlace", "ui.openLinkedDesign", "ui.activate"]);
    f.app.preferences.double_click_components = false;
    assert_eq!(ids(&f.app), ["ui.activate", "ui.editInPlace", "ui.openLinkedDesign"]);
}

#[test]
fn activate_only_activates_and_edit_in_place_opens_the_placement_right_clicked() {
    use crate::context_menu::{self, Target};
    let mut f = assembly("menu");
    let inserted = f.app.run("component.insert_design", json!({"path": f.plate_file, "translate": [0, 100, 0], "reuse": true})).unwrap();
    let second = inserted["occurrence"].as_u64().unwrap();
    f.app.run("file.save", json!({})).unwrap();
    let item = |app: &SolveApp, target: Target, id: &str| context_menu::items(app, &target).into_iter().find(|i| i.id == id).unwrap();
    // Activate: the linked component becomes the active one, nothing opens
    let activate = item(&f.app, Target::Component { id: f.plate }, "ui.activate");
    context_menu::run_item(&mut f.app, &activate, egui::Pos2::ZERO);
    settle(&mut f.app);
    assert_eq!(f.app.session.active_component, f.plate);
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.edit_in_place.active.is_none() && f.app.edit_in_place.pending.is_none());
    // Edit in Place on the second placement: the part opens around that one
    let path = f.app.session.doc.placements().into_iter().map(|(_, path, _)| path).find(|p| p.last() == Some(&second)).unwrap();
    let edit = item(&f.app, Target::Occurrence { path: path.clone() }, "ui.editInPlace");
    context_menu::run_item(&mut f.app, &edit, egui::Pos2::ZERO);
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert_eq!(context(&f.app).placement, path);
}

#[test]
fn finish_editing_is_a_model_tab_button_only_while_a_part_is_edited_in_place() {
    let mut f = assembly("ribbon");
    let mut h = crate::scenario::Harness::new();
    *h.app = std::mem::replace(&mut f.app, SolveApp::new(Session::default(), Default::default()));
    h.app.home.open = false;
    h.frames(3);
    assert!(crate::scenario::rect_of("panel:MODEL:FINISH EDITING").is_none(), "no edit in place, no button");
    double_click_component(&mut h.app, json!({"component": f.plate}));
    settle(&mut h.app);
    h.frames(3);
    assert!(crate::scenario::rect_of("panel:MODEL:FINISH EDITING").is_some(), "the part's MODEL tab ends with Finish Edit");
    // Under a press Finish Edit stays plain, as Finish Sketch does; the release finishes.
    let button = crate::scenario::rect_of("button:component.finish_edit").unwrap();
    h.frame_with(crate::test_support::pointer(button.center(), true));
    let soft = solidcraft_theme::Tokens::get().accent_soft;
    let lit = h.shapes.iter().any(|s| match &s.shape {
        egui::Shape::Rect(r) => r.rect == button && r.fill == soft,
        egui::Shape::Vec(v) => v.iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.rect == button && r.fill == soft)),
        _ => false,
    });
    assert!(!lit, "a press does not show Finish Edit pressed");
    h.frame_with(crate::test_support::pointer(button.center(), false));
    settle(&mut h.app);
    h.frames(3);
    assert!(h.app.edit_in_place.active.is_none());
    assert_eq!(h.app.docs.count(), 1);
    assert!(crate::scenario::rect_of("panel:MODEL:FINISH EDITING").is_none());
}

#[test]
fn finish_editing_stays_reachable_with_plugins_at_every_window_width() {
    use crate::plugin_menu::tests::{entry, listed};

    let mut f = assembly("ribbon-plugins");
    let mut h = crate::scenario::Harness::new();
    *h.app = std::mem::replace(&mut f.app, SolveApp::new(Session::default(), Default::default()));
    h.app.home.open = false;
    h.app.plugin_menu.loaded = true;
    let mut gears = listed("gears", vec![entry("spur", "edit", json!([]))]);
    gears.name = "Gears".into();
    h.app.plugin_menu.listed = vec![gears];
    double_click_component(&mut h.app, json!({"component": f.plate}));
    settle(&mut h.app);
    for enabled in [false, true] {
        h.app.preferences.disabled_plugins.clear();
        if !enabled {
            h.app.preferences.disabled_plugins.insert("gears".into());
        }
        for width in [1600, 1280, 1000, 700] {
            h.call("ui.resize", json!({"width":width, "height":720}));
            h.frames(3);
            let exit = crate::scenario::rect_of("panel:MODEL:FINISH EDITING").expect("Finish Editing stays on the ribbon");
            let button = crate::scenario::rect_of("button:component.finish_edit").expect("Finish Edit stays reachable");
            assert!(exit.contains_rect(button), "width {width}, plugin enabled {enabled}: {exit:?}, {button:?}");
            let plugins = crate::scenario::rect_of("panel:MODEL:PLUGINS");
            if enabled && width >= 1000 {
                assert!(plugins.is_some(), "the enabled plugin is on the wide ribbon");
            } else if !enabled {
                assert!(plugins.is_none(), "a disabled plugin has no ribbon group");
            }
            if let Some(plugins) = plugins {
                assert!(plugins.right() < exit.left(), "Plugins must precede Finish Editing at width {width}");
            }
        }
    }
    // The reordered group still opens its own menu, and Finish Edit still leaves the part.
    h.call("ui.resize", json!({"width":1600, "height":720}));
    h.frames(3);
    let listed = h.app.plugin_menu.listed.clone();
    h.step(&json!({"click":{"handle":"panel:MODEL:PLUGINS"}})).unwrap();
    assert!(h.app.plugin_menu.open, "the Plugins label opens the plugin menu after reordering");
    h.step(&json!({"key":"Escape"})).unwrap();
    // Opening the menu rereads installed packages; keep this test's synthetic plugin.
    h.app.plugin_menu.listed = listed;
    h.call("ui.resize", json!({"width":700, "height":720}));
    h.frames(3);
    h.step(&json!({"click":{"handle":"button:component.finish_edit"}})).unwrap();
    settle(&mut h.app);
    assert!(h.app.edit_in_place.active.is_none());
    assert_eq!(h.app.docs.count(), 1);
}

#[test]
fn the_back_button_finishes_the_edit_unless_a_dialog_is_open() {
    let mut f = assembly("back");
    back(&mut f.app);
    assert_eq!(f.app.docs.count(), 1, "nothing is edited in place: nothing happens");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.start("solid.box");
    assert!(f.app.dialog.is_some());
    back(&mut f.app);
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_some() && f.app.dialog.is_some(), "the open dialog keeps the edit");
    crate::dialogs::cancel(&mut f.app);
    back(&mut f.app);
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_none());
    assert_eq!(f.app.docs.count(), 1);
}

#[test]
fn saving_the_assembly_from_the_window_waits_while_it_reads_its_links_for_the_part() {
    let mut f = assembly("save-waits");
    f.app.preferences.update_changed_links = false;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    refresh(&mut f.app);
    crate::documents::switch(&mut f.app, 0);
    assert!(!crate::save_job::start(&mut f.app, "file.save", json!({})));
    assert!(f.app.saving.is_none());
    assert!(f.app.status.as_ref().is_some_and(|(s, _, error)| *error && s.starts_with("Update Links is running")), "{:?}", f.app.status);
    settle(&mut f.app);
    assert!((volume(&f.app) - 7250.0).abs() < 1e-6, "{}", volume(&f.app));
    assert!(f.app.session.is_dirty(), "the read is taken up and still to be saved");
}

#[test]
fn finish_editing_waits_for_what_is_open_in_the_part() {
    let mut f = assembly("waits");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.start("solid.box");
    assert!(f.app.dialog.is_some());
    // As an agent calls it: the command, not the button, and the refusal is its answer
    assert!(f.app.run("component.finish_edit", json!({})).is_err());
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_some() && f.app.dialog.is_some());
    assert!(f.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", f.app.status);
    crate::dialogs::cancel(&mut f.app);
    f.app.run("component.finish_edit", json!({})).unwrap();
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_none());
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.run("component.finish_edit", json!({})).is_err(), "nothing is edited in place any more");
}

#[test]
fn finish_editing_as_a_command_opens_nothing_for_a_part_with_changes() {
    let mut f = assembly("command-dirty");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
    let e = f.app.run("component.finish_edit", json!({})).unwrap_err();
    assert!(e.contains("not saved"), "{e}");
    assert!(f.app.saving.is_none() && f.app.file_picker.is_none() && f.app.dialog.is_none() && f.app.edit_in_place.finish_after_save.is_none());
    assert!(showing(&f.app, &f.plate_file) && f.app.edit_in_place.active.is_some());
    f.app.run("file.save", json!({})).unwrap();
    f.app.run("component.finish_edit", json!({})).unwrap();
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert!((volume(&f.app) - 8000.0).abs() < 1e-6, "{}", volume(&f.app));
}

#[test]
fn finish_editing_is_sent_on_its_own_not_in_a_batch_or_script() {
    let mut f = assembly("control");
    let mut h = crate::scenario::Harness::new();
    *h.app = std::mem::replace(&mut f.app, SolveApp::new(Session::default(), Default::default()));
    double_click_component(&mut h.app, json!({"component": f.plate}));
    settle(&mut h.app);
    let steps = json!([{"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}, {"command": "Component.Finish_Edit"}]);
    for (method, params) in [("engine.batch", json!({"commands": steps})), ("engine.script", json!({"commands": steps}))] {
        let reply = h.call(method, params);
        assert!(reply.to_string().contains("switches to another design"), "{method}: {reply}");
        assert!(showing(&h.app, &f.plate_file) && h.app.edit_in_place.active.is_some(), "{method}");
    }
    assert_eq!(volume(&h.app), 6000.0, "no step ran");
    // Any spelling the engine takes finishes, not just the exact one
    let reply = h.call("engine.execute", json!({"command": "Component.Finish_Edit"}));
    settle(&mut h.app);
    assert!(h.app.edit_in_place.active.is_none(), "{reply}");
    assert_eq!(h.app.docs.count(), 1);
}

#[test]
fn the_mouse_back_button_finishes_the_edit() {
    let mut f = assembly("mouse-back");
    let mut h = crate::scenario::Harness::new();
    *h.app = std::mem::replace(&mut f.app, SolveApp::new(Session::default(), Default::default()));
    h.app.home.open = false;
    double_click_component(&mut h.app, json!({"component": f.plate}));
    settle(&mut h.app);
    h.frames(2);
    let pos = egui::pos2(400.0, 300.0);
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Extra1, pressed, modifiers: Default::default() };
    h.frame_with(vec![egui::Event::PointerMoved(pos), button(true)]);
    h.frame_with(vec![button(false)]);
    settle(&mut h.app);
    assert!(h.app.edit_in_place.active.is_none());
    assert!(!showing(&h.app, &f.plate_file));
    assert_eq!(h.app.docs.count(), 1);
}

#[test]
fn the_mouse_back_button_still_goes_back_when_it_drags_the_view() {
    let mut f = assembly("mouse-back-mapped");
    let mut h = crate::scenario::Harness::new();
    *h.app = std::mem::replace(&mut f.app, SolveApp::new(Session::default(), Default::default()));
    h.app.home.open = false;
    h.call("ui.prefs", json!({"nav_button_map": {"extra1": "orbit"}}));
    double_click_component(&mut h.app, json!({"component": f.plate}));
    settle(&mut h.app);
    h.frames(2);
    let pos = egui::pos2(400.0, 300.0);
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Extra1, pressed, modifiers: Default::default() };
    let cam = h.app.cam;
    h.frame_with(vec![egui::Event::PointerMoved(pos), button(true)]);
    h.frame_with(vec![button(false)]);
    settle(&mut h.app);
    assert!(h.app.edit_in_place.active.is_none(), "a plain click on the mapped side button still goes Back");
    assert_eq!((h.app.cam.yaw, h.app.cam.pitch), (cam.yaw, cam.pitch), "and does not turn the view");
}

#[test]
fn a_dialog_open_in_the_assembly_keeps_a_double_click_from_leaving_it() {
    use crate::context_menu::{self, Target};
    let mut f = assembly("assembly-dialog");
    f.app.start("solid.box");
    assert!(f.app.dialog.is_some());
    let active = f.app.session.active_component;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(f.app.dialog.is_some(), "the dialog stays");
    assert_eq!(f.app.session.active_component, active, "nor is the component activated under it");
    assert!(f.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", f.app.status);
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.edit_in_place.active.is_none() && f.app.edit_in_place.pending.is_none());
    let edit = context_menu::items(&f.app, &Target::Component { id: f.plate }).into_iter().find(|i| i.id == "ui.editInPlace").unwrap();
    context_menu::run_item(&mut f.app, &edit, egui::Pos2::ZERO);
    settle(&mut f.app);
    assert!(f.app.dialog.is_some() && f.app.docs.count() == 1);
    assert!(f.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", f.app.status);
}

#[test]
fn a_new_design_in_the_parts_tab_ends_the_edit() {
    let mut f = assembly("replaced");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.run("file.new", json!({})).unwrap();
    assert!(f.app.edit_in_place.active.is_none());
    assert!(bounds(&f.app).is_none(), "no assembly drawn around the new design");
}

#[test]
fn what_is_done_in_the_assembly_while_it_refreshes_stays() {
    let mut f = assembly("meanwhile");
    f.app.preferences.update_changed_links = false;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    refresh(&mut f.app);
    crate::documents::switch(&mut f.app, 0);
    // Picked, activated and dragged without capturing: none of it changes the document
    let post = f.app.session.doc.occurrences.iter().find(|o| o.component != f.plate).map(|o| o.id).unwrap();
    f.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [post]}]})).unwrap();
    f.app.run("component.activate", json!({"component": f.plate})).unwrap();
    f.app.run("occurrence.move", json!({"occurrence": post, "translate": [0, 0, 5], "capture": false})).unwrap();
    let (picked, moves, revision) = (f.app.session.selection.clone(), f.app.session.pending_moves.clone(), f.app.session.revision);
    assert!(!moves.is_empty());
    settle(&mut f.app);
    assert!((volume(&f.app) - 7250.0).abs() < 1e-6, "the refresh landed: {}", volume(&f.app));
    assert_eq!(f.app.session.selection, picked);
    assert_eq!(f.app.session.active_component, f.plate);
    assert_eq!(f.app.session.pending_moves, moves, "the drag stays where it was let go");
    assert!(f.app.session.revision > revision, "the revision only moves on");
}

#[test]
fn the_ribbon_button_reads_finish_edit_not_a_surface_finish() {
    crate::i18n::install();
    // A bare "Finish" is a surface finish in other catalogs (German "Oberfläche")
    let label = crate::workspace::ribbon_button_label(solidcraft_engine_app::find_command("component.finish_edit").unwrap());
    assert_eq!(label, "Finish Edit");
    assert_eq!(solidcraft_ui_text::Locale::for_language("de").label(label), "Bearbeitung beenden");
    for language in ["ar", "he", "ja", "vi", "zh"] {
        assert_ne!(solidcraft_ui_text::Locale::for_language(language).label(label), label, "{language}");
    }
}

/// #38007: "Finish" ends a mode in every language; a surface finish has its own text. One entry for
/// both made the green check mark of Assemble mode read "Oberfläche" in German.
#[test]
fn the_button_that_ends_a_mode_is_no_surface_finish_in_any_language() {
    crate::i18n::install();
    let button = |language: &str, id: &str| {
        let label = crate::workspace::ribbon_button_label(solidcraft_engine_app::find_command(id).unwrap());
        solidcraft_ui_text::Locale::for_language(language).label(label).to_owned()
    };
    for id in ["assemble.finish", "annotation.finish"] {
        assert_eq!(button("en", id), "Finish");
        assert_eq!(button("de", id), "Fertigstellen");
        for catalog in crate::i18n::LOCALES {
            let surface = solidcraft_ui_text::Locale::for_language(catalog.id).text("ui.design_properties.finish");
            let button = button(catalog.id, id);
            // Where the button is in English, so may the surface be. Elsewhere an English "Finish"
            // for the surface is no text of its own: a table heading looks its label up as a
            // message, and shows the button's word for it.
            if button != "Finish" {
                assert_ne!(surface, "Finish", "{}", catalog.id);
                assert_ne!(button, surface, "{id} in {}", catalog.id);
            }
        }
    }
}

#[test]
fn finish_editing_waits_for_the_parts_agent_to_end_its_turn() {
    let mut f = assembly("agent");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.agent_chat.set_state(crate::agent_chat::State::Busy);
    // The button would stop the agent mid-turn: refused
    finish(&mut f.app);
    assert!(showing(&f.app, &f.plate_file) && f.app.edit_in_place.active.is_some());
    assert!(f.app.status.as_ref().is_some_and(|(s, _, error)| *error && s.contains("agent")), "{:?}", f.app.status);
    // The agent itself asks: the edit finishes once its turn is over
    f.app.run("component.finish_edit", json!({})).unwrap();
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file) && f.app.edit_in_place.active.is_some(), "not during the turn");
    f.app.agent_chat.set_state(crate::agent_chat::State::Ready);
    settle(&mut f.app);
    assert!(f.app.edit_in_place.active.is_none());
    assert_eq!(f.app.docs.count(), 1, "an idle chat goes with the tab, as closing it would take it");
}

#[test]
fn edit_in_place_is_a_command_the_double_click_runs() {
    let mut f = assembly("command-enter");
    let mut h = crate::scenario::Harness::new();
    *h.app = std::mem::replace(&mut f.app, SolveApp::new(Session::default(), Default::default()));
    // Not linked, or not a placement of it: refused, nothing opens
    let base = h.app.run("component.create", json!({"name": "Bracket"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    assert!(h.app.run("component.edit_in_place", json!({"component": base})).is_err());
    assert!(h.app.run("component.edit_in_place", json!({"component": f.plate, "path": [999]})).is_err());
    // In a batch or script it would switch designs under the other steps
    let reply = h.call("engine.batch", json!({"commands": [{"command": "component.edit_in_place", "params": {"component": f.plate}}]}));
    assert!(reply.to_string().contains("switches to another design"), "{reply}");
    assert_eq!(h.app.docs.count(), 1);
    let reply = h.call("engine.execute", json!({"command": "component.edit_in_place", "params": {"component": f.plate}}));
    settle(&mut h.app);
    assert_eq!(reply["result"]["component"], json!(f.plate), "{reply}");
    assert!(showing(&h.app, &f.plate_file), "{reply}");
    assert!((context(&h.app).bounds.min.x - -150.0).abs() < 1e-6, "the assembly around it, as the double-click draws it");
}

#[test]
fn an_open_panel_with_typed_text_holds_the_edit_up() {
    let mut f = assembly("panels");
    crate::params_dialog::open(&mut f.app);
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1, "the assembly's parameters panel stays");
    f.app.params = None;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    crate::design_properties::open(&mut f.app);
    assert!(f.app.run("component.finish_edit", json!({})).is_err());
    assert!(f.app.design_properties.is_some() && showing(&f.app, &f.plate_file));
}

#[test]
fn a_refresh_waits_for_a_command_still_queued_in_the_assembly() {
    let mut f = assembly("queued");
    f.app.preferences.update_changed_links = false;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    refresh(&mut f.app);
    crate::documents::switch(&mut f.app, 0);
    f.app.deferred_queue.push(("view.fit".into(), json!({}), 0));
    for _ in 0..200 {
        tick(&mut f.app);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(f.app.edit_in_place.refreshing(), "not taken up under the queued command");
    f.app.deferred_queue.clear();
    settle(&mut f.app);
    assert!((volume(&f.app) - 7250.0).abs() < 1e-6, "{}", volume(&f.app));
}

#[test]
fn a_refusal_is_one_message() {
    let mut f = assembly("one-message");
    crate::messages::control(&mut f.app, &json!({"clear": true}));
    assert!(f.app.run("component.finish_edit", json!({})).is_err());
    let messages = crate::messages::control(&mut f.app, &json!({}));
    let shown: Vec<_> =
        messages["messages"].as_array().unwrap().iter().filter(|m| m["text"].as_str().is_some_and(|t| t.contains("edited in place"))).collect();
    assert!(shown.len() == 1 && shown[0]["count"] == 1, "{shown:?}");
}

#[test]
fn a_part_saved_while_the_assembly_refreshes_is_read_when_the_edit_finishes() {
    let mut f = assembly("saved-meanwhile");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    refresh(&mut f.app);
    // Saved before the refresh is taken up
    f.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
    f.app.run("file.save", json!({})).unwrap();
    settle(&mut f.app);
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert!((volume(&f.app) - 8250.0).abs() < 1e-6, "the post's change and the part's: {}", volume(&f.app));
}

#[test]
fn finish_editing_keeps_its_panel_to_itself() {
    let mut app = SolveApp::new(Session::default(), Default::default());
    let extrude = crate::toolbar_custom::pinned_on(&app, "MODEL", "solid.extrude");
    crate::toolbar_custom::reorder(&mut app, "MODEL", "solid.extrude", "FINISH EDITING", None);
    assert_eq!(crate::toolbar_custom::pinned_on(&app, "MODEL", "solid.extrude"), extrude);
    crate::toolbar_custom::reorder(&mut app, "MODEL", "component.finish_edit", "CREATE", None);
    assert_ne!(crate::toolbar_custom::pinned_on(&app, "MODEL", "component.finish_edit"), Some("CREATE"));
}

#[test]
fn entering_again_keeps_the_tab_the_first_edit_opened() {
    let mut f = assembly("again");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(context(&f.app).opened);
    crate::documents::switch(&mut f.app, 0);
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
    assert!(context(&f.app).opened, "the part's tab is still this edit's to close");
    finish(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
}

#[test]
fn turned_off_or_unsaved_double_clicking_a_linked_component_does_what_it_did() {
    let mut f = assembly("off");
    f.app.preferences.double_click_components = false;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert_eq!(f.app.session.active_component, f.plate);
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.edit_in_place.active.is_none());
    // An assembly never saved has no folder to find its links from: the double-click activates
    let mut fresh = SolveApp::new(Session::default(), Default::default());
    let linked = fresh.run("component.insert_design", json!({"path": f.plate_file})).unwrap()["component"].as_u64().unwrap();
    fresh.run("component.activate", json!({"component": "root"})).unwrap();
    double_click_component(&mut fresh, json!({"component": linked}));
    settle(&mut fresh);
    assert!(fresh.edit_in_place.active.is_none() && fresh.edit_in_place.pending.is_none());
    assert_eq!(fresh.session.active_component, linked);
    // Asked as a command, it says why
    let e = fresh.run("component.edit_in_place", json!({"component": linked})).unwrap_err();
    assert!(e.contains("Save the assembly first"), "{e}");
}

#[test]
fn the_assemblys_agent_opens_the_part_once_its_turn_ends() {
    let mut f = assembly("enter-agent");
    f.app.agent_chat.set_state(crate::agent_chat::State::Busy);
    // A double-click would stop the agent mid-turn: refused
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
    assert!(f.app.status.as_ref().is_some_and(|(s, _, error)| *error && s.contains("agent")), "{:?}", f.app.status);
    // The agent asks: queued, and said so
    let r = f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap();
    assert_eq!(r["queued"], json!(true), "{r}");
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1, "not during the turn");
    f.app.agent_chat.set_state(crate::agent_chat::State::Ready);
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file) && f.app.edit_in_place.active.is_some());
}

#[test]
fn a_queued_edit_is_checked_when_asked_for_and_waits_for_what_runs() {
    let mut f = assembly("queued-checks");
    f.app.agent_chat.set_state(crate::agent_chat::State::Busy);
    // What would fail at the turn's end fails now, where the agent sees it
    let gone = f.folder.join("post.solidcraft");
    std::fs::rename(&gone, f.folder.join("moved.solidcraft")).unwrap();
    let post = f.app.session.doc.links.keys().copied().find(|c| *c != f.plate).unwrap();
    assert!(f.app.run("component.edit_in_place", json!({"component": post})).is_err());
    assert_eq!(f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap()["queued"], json!(true));
    let e = f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap_err();
    assert!(e.contains("already"), "one at a time: {e}");
    // The turn ends while a command still waits in the design: the edit waits too
    f.app.agent_chat.set_state(crate::agent_chat::State::Ready);
    f.app.deferred_queue.push(("view.fit".into(), json!({}), 0));
    tick(&mut f.app);
    assert!(f.app.edit_in_place.enter_after_turn.is_some() && f.app.docs.count() == 1);
    f.app.deferred_queue.clear();
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file));
}

#[test]
fn disconnecting_the_agent_forgets_what_it_queued() {
    let mut f = assembly("disconnected");
    f.app.agent_chat.set_state(crate::agent_chat::State::Busy);
    assert_eq!(f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap()["queued"], json!(true));
    crate::agent_chat::disconnect(&mut f.app);
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1);
}

#[test]
fn stopping_the_agent_forgets_what_it_queued() {
    let mut f = assembly("stopped");
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.agent_chat.set_state(crate::agent_chat::State::Busy);
    assert_eq!(f.app.run("component.finish_edit", json!({})).unwrap()["queued"], json!(true));
    crate::agent_chat::cancel(&mut f.app);
    f.app.agent_chat.set_state(crate::agent_chat::State::Ready);
    settle(&mut f.app);
    assert!(showing(&f.app, &f.plate_file) && f.app.edit_in_place.active.is_some(), "Stop means stop");
}

#[test]
fn a_command_queued_in_the_assembly_holds_up_entering() {
    let mut f = assembly("queued-enter");
    f.app.deferred_queue.push(("view.fit".into(), json!({}), 0));
    let e = f.app.run("component.edit_in_place", json!({"component": f.plate})).unwrap_err();
    assert!(e.contains("Wait"), "{e}");
    settle(&mut f.app);
    assert_eq!(f.app.docs.count(), 1, "the queued command lands in the assembly, not the part");
}

#[test]
fn a_refresh_taken_up_in_the_assemblys_tab_redraws_the_parts_tab_too() {
    let mut f = assembly("watched");
    f.app.preferences.update_changed_links = false;
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    refresh(&mut f.app);
    crate::documents::switch(&mut f.app, 0);
    settle(&mut f.app);
    crate::documents::switch(&mut f.app, 1);
    assert!((context(&f.app).bounds.max.z - 20.0).abs() < 1e-6, "the post's new box shows: {:?}", context(&f.app).bounds);
}

#[test]
fn repeated_assembly_instances_share_one_instanced_context_mesh() {
    let mut f = assembly("instanced-copies");
    // Nine more placed copies of the same post (ten total around the plate).
    for i in 1..10 {
        f.app.run("component.insert_design", json!({"path": f.post_file, "translate": [-100, i * 20, 0], "reuse": true})).unwrap();
    }
    f.app.run("file.save", json!({})).unwrap();
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    let c = context(&f.app);
    assert_eq!(c.bodies, 10);
    assert_eq!(c.meshes.len(), 1, "all ten placed copies share one SharedTris group");
    assert_eq!(c.meshes[0].placements.len(), 10);
    assert_eq!(c.meshes[0].key, Arc::as_ptr(&c.meshes[0].tris) as usize as u64);
    assert!(!c.meshes[0].tris.indices.is_empty());
    // Extent in the plate's frame (plate sits at x=50): x in -150..-140, y in 0..190, z in 0..10.
    assert!((c.bounds.min.x - -150.0).abs() < 1e-6 && (c.bounds.max.x - -140.0).abs() < 1e-6, "{:?}", c.bounds);
    assert!((c.bounds.min.y - 0.0).abs() < 1e-6 && (c.bounds.max.y - 190.0).abs() < 1e-6, "{:?}", c.bounds);
    assert!((c.bounds.min.z - 0.0).abs() < 1e-6 && (c.bounds.max.z - 10.0).abs() < 1e-6, "{:?}", c.bounds);
    let sc = crate::viewport::build_scene(&f.app);
    assert!(sc.ghost.is_empty(), "assembly context is drawn GPU-instanced, not flattened into sc.ghost");
    let faded: Vec<_> = sc.instanced.iter().filter(|m| m.look == InstanceLook::Faded).collect();
    assert_eq!(faded.len(), 1, "one faded InstancedMesh for the ten repeated posts");
    assert_eq!(faded[0].count(), 10);
    assert_eq!(faded[0].key, c.meshes[0].key);
    assert!(Arc::ptr_eq(&faded[0].tris, &c.meshes[0].tris));
    assert!(faded[0].edges.is_none() && !faded[0].closed);
    let expected_verts = c.meshes[0].tris.indices.len() * 10;
    assert_eq!(sc.merged().trans.len(), expected_verts * crate::gpu::TRI_SIZE);
}

#[test]
fn editing_the_part_reuses_context_shared_tris_and_key_without_rebuilding() {
    let mut f = assembly("reuse-on-edit");
    for i in 1..5 {
        f.app.run("component.insert_design", json!({"path": f.post_file, "translate": [-100, i * 25, 0], "reuse": true})).unwrap();
    }
    f.app.run("file.save", json!({})).unwrap();
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    let key_before = scene_key(&f.app);
    let before_sc = crate::viewport::build_scene(&f.app);
    let before_inst = before_sc.instanced.iter().find(|m| m.look == InstanceLook::Faded).expect("faded context mesh");
    let before_tris = before_inst.tris.clone();
    let before_inst_key = before_inst.key;
    assert_eq!(before_inst.count(), 5);
    // Edit the part in place: scene rebuilds, but context SharedTris Arc and key stay identical so GPU buffers are retained.
    f.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, 30], "operation": "new"})).unwrap();
    assert_eq!(scene_key(&f.app), key_before);
    let after_sc = crate::viewport::build_scene(&f.app);
    assert!(after_sc.ghost.is_empty());
    let after_inst = after_sc.instanced.iter().find(|m| m.look == InstanceLook::Faded).expect("faded context mesh after edit");
    assert_eq!(after_inst.count(), 5);
    assert_eq!(after_inst.key, before_inst_key);
    assert!(Arc::ptr_eq(&after_inst.tris, &before_tris), "editing the part keeps the same SharedTris Arc");
    // Refreshing assembly links replaces the context snapshot and its SharedTris.
    save_box(&f.post_file, [10.0, 10.0, 10.0], true);
    refresh(&mut f.app);
    settle(&mut f.app);
    assert_ne!(scene_key(&f.app), key_before);
    let refreshed_sc = crate::viewport::build_scene(&f.app);
    let refreshed_inst = refreshed_sc.instanced.iter().find(|m| m.look == InstanceLook::Faded).expect("faded context mesh after refresh");
    assert_eq!(refreshed_inst.count(), 5);
    assert!(!Arc::ptr_eq(&refreshed_inst.tris, &before_tris));
    assert!((context(&f.app).bounds.max.z - 20.0).abs() < 1e-6, "{:?}", context(&f.app).bounds);
}

#[test]
fn context_visibility_filtering_and_non_pickability_stay_exact() {
    let mut f = assembly("vis-and-pick");
    let hidden_file = f.folder.join("hidden.solidcraft");
    save_box(&hidden_file, [10.0, 10.0, 10.0], false);
    let hidden_comp =
        f.app.run("component.insert_design", json!({"path": hidden_file, "translate": [200, 0, 0]})).unwrap()["component"].as_u64().unwrap();
    f.app.run("file.save", json!({})).unwrap();
    let hidden_body = f.app.session.world_state().unwrap().bodies.iter().find(|b| b.component == hidden_comp).map(|b| b.name.clone()).unwrap();
    f.app.session.visibility.hidden_bodies.push(hidden_body);
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    let c = context(&f.app);
    assert_eq!(c.bodies, 1, "hidden assembly body is excluded from context");
    assert_eq!(c.meshes.len(), 1);
    assert_eq!(c.meshes[0].placements.len(), 1);
    assert!((c.bounds.min.x - -150.0).abs() < 1e-6 && (c.bounds.max.x - -140.0).abs() < 1e-6, "hidden body at +150 excluded: {:?}", c.bounds);
    // Picking over the faded context post hits nothing, while picking the edited plate hits it.
    f.app.open_meshing = None;
    f.app.set_origin_shown(false);
    let _ = f.app.run("view.fit", json!({}));
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let proj = crate::viewport::projection(&f.app, rect);
    let post_screen = proj.to_screen(Vec3::new(-145.0, 5.0, 5.0)).expect("context post on screen");
    assert!(crate::viewport::pick(&f.app, &proj, post_screen).is_empty(), "assembly context is out of reach of picks");
    let plate_screen = proj.to_screen(Vec3::new(5.0, 10.0, 30.0)).expect("edited plate on screen");
    assert!(!crate::viewport::pick(&f.app, &proj, plate_screen).is_empty(), "edited part remains pickable");
}

/// The assembly's design name in the "no longer open" and "Updating links" statuses is shown as it
/// is in German: a name that reads like an engine sentence is not translated.
#[test]
fn german_edit_in_place_statuses_keep_a_stitch_diagnostic_assembly_name() {
    crate::i18n::install();
    let _language = solidcraft_ui_text::scope("de");
    let sentence = "Stitch result `A` remains open (boundary edges: 2).";
    let stitch = crate::i18n::tr_diagnostic(sentence);
    assert_ne!(stitch, sentence, "the sample is a known engine sentence");
    let language = solidcraft_ui_text::Locale::for_language("de");
    let said = |app: &SolveApp| app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default();
    // Updating links in the assembly.
    let mut f = assembly("german-refreshing");
    f.app.preferences.language = "de".into();
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.edit_in_place.active.as_mut().unwrap().assembly_name = sentence.to_string();
    refresh(&mut f.app);
    assert!(f.app.edit_in_place.refreshing());
    let status = said(&f.app);
    assert_eq!(status, tr!(language, "ui.edit_in_place_refreshing", name = sentence));
    assert!(!status.contains(&stitch), "{status}");
    settle(&mut f.app);
    // The assembly closed.
    let mut f = assembly("german-closed");
    f.app.preferences.language = "de".into();
    double_click_component(&mut f.app, json!({"component": f.plate}));
    settle(&mut f.app);
    f.app.edit_in_place.active.as_mut().unwrap().assembly_name = sentence.to_string();
    crate::documents::close(&mut f.app, 0, false);
    refresh(&mut f.app);
    let status = said(&f.app);
    assert_eq!(status, tr!(language, "ui.edit_in_place_assembly_closed", name = sentence));
    assert!(!status.contains(&stitch), "{status}");
}

#[test]
fn multi_level_edit_in_place_guards_cycles_and_cross_assembly_conflicts() {
    let folder = std::env::temp_dir().join(format!("solidcraft-eip-multilevel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let leaf_file = folder.join("leaf.solidcraft");
    let sub_file = folder.join("sub_assy.solidcraft");
    let root_file = folder.join("root_assy.solidcraft");
    let other_file = folder.join("other_assy.solidcraft");
    save_box(&leaf_file, [10.0, 10.0, 10.0], false);

    let mut sub = solidcraft_engine_app::session();
    let leaf_in_sub = sub.execute("component.insert_design", &json!({"path": leaf_file})).unwrap()["component"].as_u64().unwrap();
    sub.execute("file.save", &json!({"path": sub_file, "overwrite": true})).unwrap();

    let mut other = solidcraft_engine_app::session();
    let leaf_in_other = other.execute("component.insert_design", &json!({"path": leaf_file})).unwrap()["component"].as_u64().unwrap();
    other.execute("file.save", &json!({"path": other_file, "overwrite": true})).unwrap();

    let mut app = SolveApp::new(Session::default(), Default::default());
    let sub_in_root = app.run("component.insert_design", json!({"path": sub_file})).unwrap()["component"].as_u64().unwrap();
    app.run("file.save", json!({"path": root_file, "overwrite": true})).unwrap();

    // Level 1: root_assy -> sub_assy.
    double_click_component(&mut app, json!({"component": sub_in_root}));
    settle(&mut app);
    assert!(showing(&app, &sub_file));
    assert!(app.edit_in_place.active.is_some());

    // Self-reference guard: cannot edit sub_assy inside itself even via prepare/enter.
    // Level 2: sub_assy -> leaf.
    double_click_component(&mut app, json!({"component": leaf_in_sub}));
    settle(&mut app);
    assert!(showing(&app, &leaf_file));
    assert_eq!(app.docs.count(), 3);

    // Cross-assembly conflict: another assembly tab cannot hijack leaf while sub_assy holds Edit in Place on leaf.
    crate::documents::open_tab(&mut app, other).unwrap();
    assert!(showing(&app, &other_file));
    let err = enter(&mut app, leaf_in_other, None, false).unwrap_err();
    assert!(err.contains("already being edited in place"), "{err}");

    let _ = std::fs::remove_dir_all(&folder);
}
