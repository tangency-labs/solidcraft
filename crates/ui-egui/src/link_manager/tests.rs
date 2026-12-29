//! Exercise the window's drop route, asynchronous checks and handoff to the live assembly.
#![cfg(not(target_arch = "wasm32"))]

use super::Manager;
use crate::scenario::Harness;
use serde_json::json;
use solidcraft_engine::Session;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

fn manager(h: &Harness) -> &Manager {
    h.app.link_manager.as_deref().expect("the link manager stays open")
}

fn settle(h: &mut Harness) {
    let began = Instant::now();
    loop {
        h.frame();
        let m = manager(h);
        if m.job.is_none() && m.drops.is_empty() {
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(120), "still waiting for the link manager: {}", m.notice);
        std::thread::sleep(Duration::from_millis(1));
    }
    h.frames(3);
}

/// Make two different designs, save the assembly, then move the whole source folder.
fn moved_parts() -> (Harness, [u64; 2]) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.language = "en".into();
    let old = h.dir.join("Original");
    fs::create_dir_all(&old).unwrap();
    let components =
        [("Plate", "solid.box", json!({"length": 40, "width": 20, "height": 5})), ("Pin", "solid.cylinder", json!({"radius": 3, "height": 12}))].map(
            |(name, command, params)| {
                let file = old.join(format!("{name}.sc"));
                let mut part = solidcraft_engine_app::session();
                part.execute(command, &params).unwrap();
                part.execute("file.save", &json!({"path": file})).unwrap();
                h.app.run("component.insert_design", json!({"path": file, "name": name})).unwrap()["component"].as_u64().unwrap()
            },
        );
    h.app.run("file.save", json!({"path": h.dir.join("Fixture.sc")})).unwrap();
    fs::rename(old, h.dir.join("Moved")).unwrap();
    h.app.start("component.relocate");
    settle(&mut h);
    let m = manager(&h);
    assert_eq!(m.list.rows.len(), 2, "{}", m.notice);
    assert!(m.list.rows.iter().all(|r| r.state == "missing" && r.target.is_none()));
    (h, components)
}

fn index(m: &Manager, component: u64) -> usize {
    m.list.rows.iter().position(|r| r.component == component).expect("listed component")
}

#[derive(Debug)]
struct Dropped(PathBuf);
impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.0).map_err(|e| e.to_string())
    }
}
fn drop_on(h: &mut Harness, component: u64, files: &[&Path]) {
    let m = manager(h);
    let i = index(m, component);
    let rect = m.row_rects.iter().find(|(_, id)| *id == i).expect("row painted in the last frame").0;
    assert!(rect.is_positive() && m.area.unwrap().contains(rect.center()));
    let handles = files.iter().map(|file| Arc::new(Dropped(file.to_path_buf())) as egui::DroppedFileHandle).collect();
    let tabs = h.app.docs.count();
    h.drop_files(rect.center(), handles);
    settle(h);
    assert_eq!(h.app.docs.count(), tabs, "a drop on the manager must not open another tab");
}

fn check_candidate(h: &Harness, component: u64, expected: &Path, valid: bool) {
    let m = manager(h);
    let i = index(m, component);
    assert!(m.list.selected().contains(&i));
    assert_eq!(m.list.rows[i].target.as_deref().map(Path::new), Some(expected));
    let result = m.list.rows[i].check.as_ref().expect("the validation worker replied for this row");
    assert_eq!(result.is_ok(), valid, "{result:?}");
}

fn capture(h: &mut Harness) {
    let Some(dir) = std::env::var_os("SC_LINK_CAPTURES") else { return };
    let dir = PathBuf::from(dir);
    fs::create_dir_all(&dir).unwrap();
    let example = dir.join("Example");
    fs::create_dir_all(example.join("Moved")).unwrap();
    for name in ["Fixture.sc", "Moved/Pin.sc", "Moved/Plate.sc"] {
        fs::copy(h.dir.join(name), example.join(name)).unwrap();
    }
    h.frame_with(vec![egui::Event::PointerGone]);
    h.frames(3);
    h.picture().save(dir.join("manage-links-before-apply.png")).unwrap();
}

fn apply(h: &mut Harness) {
    let app = &mut *h.app;
    app.link_manager.as_mut().unwrap().apply(&app.session);
    settle(h);
}

fn check_sources(s: &mut Session, components: [u64; 2], files: [&Path; 2]) {
    let result = s.execute("component.links", &json!({})).unwrap();
    let links = result["links"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    for (id, expected) in components.into_iter().zip(files) {
        let link = links.iter().find(|entry| entry["component"] == id).unwrap();
        assert_eq!(Path::new(link["file"].as_str().unwrap()), expected);
        assert_eq!(link["found"], true);
        assert_eq!(link["changed"], false);
    }
}

#[test]
fn a_multi_file_drop_repairs_both_links_in_one_undo_step_and_survives_reopen() {
    let (mut h, ids @ [plate, pin]) = moved_parts();
    let plate_file = h.dir.join("Moved/Plate.sc");
    let pin_file = h.dir.join("Moved/Pin.sc");
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    // The file under the pointer is deliberately second in the batch.
    drop_on(&mut h, plate, &[&pin_file, &plate_file]);
    check_candidate(&h, plate, &plate_file, true);
    check_candidate(&h, pin, &pin_file, true);
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
    assert_eq!(h.app.session.undo.len(), undo);
    capture(&mut h);

    apply(&mut h);
    let m = manager(&h);
    assert_eq!(h.app.session.undo.len(), undo + 1, "{}", m.notice);
    assert!(m.list.rows.iter().all(|row| row.target.is_none() && !row.selected && row.state == "up_to_date"));
    assert!(m.list.rows.iter().all(|r| r.check.is_none()));
    check_sources(&mut h.app.session, ids, [&plate_file, &pin_file]);
    h.app.run("edit.undo", json!({})).unwrap();
    for id in ids {
        assert_eq!(h.app.session.doc.links[&id].path, before.links[&id].path);
    }
    h.app.run("edit.redo", json!({})).unwrap();
    check_sources(&mut h.app.session, ids, [&plate_file, &pin_file]);
    h.app.run("file.save", json!({})).unwrap();
    let mut reopened = solidcraft_engine_app::session();
    reopened.execute("doc.open", &json!({"path": h.dir.join("Fixture.sc")})).unwrap();
    check_sources(&mut reopened, ids, [&plate_file, &pin_file]);
}

#[test]
fn a_direct_drop_allows_a_rename_but_a_wrong_file_blocks_the_entire_selection() {
    let (mut h, [plate, pin]) = moved_parts();
    let renamed = h.dir.join("Moved/Base.sc");
    fs::rename(h.dir.join("Moved/Plate.sc"), &renamed).unwrap();
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    drop_on(&mut h, plate, &[&renamed]);
    check_candidate(&h, plate, &renamed, true);
    assert_eq!(manager(&h).list.selected_count(), 1);

    // Same name as the missing pin, but the design is really a copy of the plate.
    let wrong = h.dir.join("Pin.sc");
    fs::copy(&renamed, &wrong).unwrap();
    drop_on(&mut h, pin, &[&wrong]);
    check_candidate(&h, pin, &wrong, false);
    check_candidate(&h, plate, &renamed, true);
    apply(&mut h);
    assert!(manager(&h).error);
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
    assert_eq!(h.app.session.undo.len(), undo);

    let correct = h.dir.join("Moved/Pin.sc");
    drop_on(&mut h, pin, &[&correct]);
    check_candidate(&h, pin, &correct, true);
    apply(&mut h);
    assert_eq!(h.app.session.undo.len(), undo + 1, "{}", manager(&h).notice);
    check_sources(&mut h.app.session, [plate, pin], [&renamed, &correct]);
}

fn click(h: &mut Harness, label: &str) {
    let [x, y] = h.widget(label).unwrap_or_else(|| panic!("missing control {label}"));
    h.call("ui.click", json!({"x":x,"y":y}));
    settle(h);
}

#[test]
fn folder_picker_uses_one_folder_and_applies_both_only_after_confirmation() {
    let (mut h, ids @ [plate, pin]) = moved_parts();
    let base = h.app.session.doc.clone();
    let new = h.dir.join("Moved");
    let answer = new.to_string_lossy().into_owned();
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let picks = count.clone();
    h.app.services.pick_folder = Some(Box::new(move |_| {
        picks.set(picks.get() + 1);
        Box::pin(std::future::ready(Some(answer.clone())))
    }));
    click(&mut h, "Select results");
    assert_eq!(manager(&h).list.selected_count(), 2);
    click(&mut h, "Choose folder for selected…");
    assert_eq!(count.get(), 1);
    check_candidate(&h, plate, &new.join("Plate.sc"), true);
    check_candidate(&h, pin, &new.join("Pin.sc"), true);
    assert!(Arc::ptr_eq(&base, &h.app.session.doc));
    click(&mut h, "Apply selected");
    check_sources(&mut h.app.session, ids, [&new.join("Plate.sc"), &new.join("Pin.sc")]);
}

#[test]
fn delayed_worker_cannot_replace_a_newer_assembly_edit() {
    let (mut h, [plate, pin]) = moved_parts();
    let original = h.app.session.doc.clone();
    let files = [h.dir.join("Moved/Pin.sc"), h.dir.join("Moved/Plate.sc")];
    drop_on(&mut h, plate, &[&files[0], &files[1]]);
    let app = &mut *h.app;
    app.link_manager.as_mut().unwrap().apply(&app.session);
    assert!(app.link_manager.as_ref().unwrap().applying);
    app.session.execute("component.create", &json!({"name":"A newer component"})).unwrap();
    let changed = app.session.doc.clone();
    settle(&mut h);
    assert!(Arc::ptr_eq(&changed, &h.app.session.doc));
    assert!(!manager(&h).current(&h.app.session));
    for id in [plate, pin] {
        assert_eq!(original.links[&id].path, changed.links[&id].path);
    }
}

#[test]
fn japanese_manager_hides_search_results_without_changing_the_design() {
    let (mut h, _) = moved_parts();
    h.call("ui.resize", json!({"width":1340,"height":780}));
    h.app.preferences.language = "ja".into();
    let before = h.app.session.doc.clone();
    h.frames(6);
    let save = |h: &Harness, file: &str| {
        if let Some(path) = std::env::var_os("SC_LINK_CAPTURES") {
            fs::create_dir_all(&path).unwrap();
            h.picture().save(PathBuf::from(path).join(file)).unwrap();
        }
    };
    save(&h, "links-ja.png");
    let pos = manager(&h).row_rects[0].0.center();
    h.drag_files(pos, vec![egui::HoveredFile { path: Some(h.dir.join("Moved/Pin.sc")), ..Default::default() }], vec![]);
    save(&h, "links-ja-drop.png");
    assert!(h.widget("ここにドロップしてリンク先を照合").is_some());
    h.drag_files(pos, vec![], vec![]);
    h.app.link_manager.as_mut().unwrap().list.query = "Plate".into();
    h.frames(3);
    assert_eq!(manager(&h).list.visible().len(), 1);
    click(&mut h, "検索結果を非表示");
    assert_eq!(manager(&h).list.hidden_count(), 1);
    h.app.link_manager.as_mut().unwrap().list.query.clear();
    h.frames(3);
    click(&mut h, "すべて選択");
    assert_eq!(manager(&h).list.selected_count(), 1);
    click(&mut h, "再表示");
    assert_eq!(manager(&h).list.visible().len(), 2);
    assert_eq!(manager(&h).list.selected_count(), 1);
    click(&mut h, "すべて選択");
    click(&mut h, "サブフォルダも検索");
    assert!(manager(&h).recursive);
    let folder = h.dir.to_string_lossy().into_owned();
    h.app.services.pick_folder = Some(Box::new(move |_| Box::pin(std::future::ready(Some(folder.clone())))));
    click(&mut h, "移動先フォルダを指定…");
    assert_eq!(manager(&h).list.rows.iter().filter(|r| r.check.is_some()).count(), 2);
    h.frame_with(vec![egui::Event::PointerGone]);
    h.frames(4);
    save(&h, "links-ja-ready.png");
    h.call("ui.resize", json!({"width":800,"height":600}));
    h.frames(6);
    save(&h, "links-ja-small.png");
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
}

fn search_below(h: &mut Harness, folder: &Path, only: Option<u64>) {
    let app = &mut *h.app;
    let m = app.link_manager.as_mut().unwrap();
    m.recursive = true;
    m.list.select_all(only.is_none());
    if let Some(component) = only {
        let i = index(m, component);
        m.list.select(i, true, false);
    }
    let ids = m.list.selected();
    m.folder(&app.session, &ids, &folder.to_string_lossy());
    settle(h);
}

#[test]
fn recursive_search_checks_the_root_and_descendants_and_uses_the_only_matching_contents() {
    let (mut h, ids @ [plate, pin]) = moved_parts();
    let root = h.dir.join("Library");
    let deep = root.join("Assembly/Supports");
    fs::create_dir_all(&deep).unwrap();
    let plate_file = deep.join("Plate.sc");
    let pin_file = root.join("Pin.sc");
    fs::copy(h.dir.join("Moved/Plate.sc"), &plate_file).unwrap();
    fs::copy(h.dir.join("Moved/Pin.sc"), &pin_file).unwrap();
    // Neither the first name match nor the one nearest the chosen folder is sufficient.
    fs::copy(&pin_file, root.join("Plate.sc")).unwrap();
    fs::copy(&pin_file, root.join("Assembly/Plate.sc")).unwrap();
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    search_below(&mut h, &root, None);
    check_candidate(&h, plate, &plate_file, true);
    check_candidate(&h, pin, &pin_file, true);
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
    assert_eq!(h.app.session.undo.len(), undo);
    apply(&mut h);
    assert_eq!(h.app.session.undo.len(), undo + 1, "{}", manager(&h).notice);
    check_sources(&mut h.app.session, ids, [&plate_file, &pin_file]);
}

#[test]
fn recursive_search_clears_stale_candidates_only_for_the_rows_it_searches() {
    let (mut h, [plate, pin]) = moved_parts();
    let moved = h.dir.join("Moved");
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    search_below(&mut h, &moved, None);
    check_candidate(&h, plate, &moved.join("Plate.sc"), true);
    check_candidate(&h, pin, &moved.join("Pin.sc"), true);

    // Both copies match the plate. The pin still exists, but outside the new search root.
    let root = h.dir.join("Archive");
    for folder in ["Left", "Right"] {
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::copy(moved.join("Plate.sc"), dir.join("Plate.sc")).unwrap();
    }
    search_below(&mut h, &root, Some(plate));
    let m = manager(&h);
    let i = index(m, plate);
    let j = index(m, pin);
    assert!(m.list.rows[i].target.is_none());
    assert!(!matches!(m.list.rows[i].check, Some(Ok(()))));
    assert!(!m.list.rows[j].selected);
    assert_eq!(m.list.rows[j].target.as_deref().map(Path::new), Some(moved.join("Pin.sc").as_path()));
    assert!(matches!(m.list.rows[j].check, Some(Ok(()))));
    apply(&mut h);
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));

    search_below(&mut h, &root, None);
    let m = manager(&h);
    assert!(m.list.rows.iter().all(|row| row.target.is_none()));
    assert!(m.list.rows.iter().all(|r| !matches!(r.check, Some(Ok(())))));
    apply(&mut h);
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn independent_window_has_its_own_drop_queue_title_and_close_button() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    let (mut h, [plate, pin]) = moved_parts();
    let before = h.app.session.doc.clone();
    let tabs = h.app.docs.count();
    let files = [h.dir.join("Moved/Plate.sc"), h.dir.join("Moved/Pin.sc")];
    let pending = Rc::new(RefCell::new(Vec::<egui::DroppedFileHandle>::new()));
    let close = Rc::new(Cell::new(false));
    let drops = pending.clone();
    let closing = close.clone();
    h.ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
        let id = viewport.ids.this;
        assert_ne!(id, egui::ViewportId::ROOT);
        assert_eq!(viewport.builder.native_owner, Some(egui::ViewportId::ROOT));
        assert!(viewport.builder.title.as_deref().unwrap().contains("Fixture.sc"));
        let mut raw = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1050., 560.))),
            time: Some(ctx.input(|i| i.time)),
            dropped_files: drops.take(),
            ..Default::default()
        };
        let mut info = egui::ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(true), ..Default::default() };
        if closing.get() {
            info.events.push(egui::ViewportEvent::Close);
        }
        raw.viewports.insert(id, info);
        let mut cb = viewport.viewport_ui_cb;
        let mut out = ctx.run_ui(raw, |ui| cb(ui));
        out.textures_delta.clear();
    });
    h.frames(4);
    assert!(manager(&h).independent);
    assert_eq!(manager(&h).row_rects.len(), 2);
    // Main-window drops must reach the document opener even if coordinates overlap the child.
    let ctx = h.ctx.clone();
    ctx.input_mut(|input| input.raw.dropped_files.push(Arc::new(Dropped(files[0].clone()))));
    super::take_drops(&mut h.app, &ctx);
    assert_eq!(ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files)).len(), 1);
    assert!(manager(&h).drops.is_empty());
    pending.replace(files.iter().map(|path| Arc::new(Dropped(path.clone())) as egui::DroppedFileHandle).collect());
    settle(&mut h);
    check_candidate(&h, plate, &files[0], true);
    check_candidate(&h, pin, &files[1], true);
    assert_eq!(h.app.docs.count(), tabs);
    close.set(true);
    h.frames(2);
    assert!(h.app.link_manager.is_none());
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
}

fn copies(h: &Harness) -> [PathBuf; 3] {
    ["Archive", "Production", "Service"].map(|project| {
        let dir = h.dir.join("Projects").join(project).join("Parts");
        fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("Plate.sc");
        fs::copy(h.dir.join("Moved/Plate.sc"), &copy).unwrap();
        copy
    })
}

fn choice_picture(h: &mut Harness, name: &str) {
    if let Some(dir) = std::env::var_os("SC_LINK_CAPTURES") {
        fs::create_dir_all(&dir).unwrap();
        h.frame_with(vec![egui::Event::PointerGone]);
        h.frames(4);
        h.picture().save(PathBuf::from(dir).join(name)).unwrap();
    }
}

#[test]
fn three_matching_copies_with_the_same_parent_name_require_an_explicit_path() {
    let (mut h, ids @ [plate, pin]) = moved_parts();
    h.call("ui.resize", json!({"width":1280,"height":720}));
    let paths = copies(&h);
    let root = h.dir.join("Projects");
    let pin_file = root.join("Pin.sc");
    fs::copy(h.dir.join("Moved/Pin.sc"), &pin_file).unwrap();
    fs::copy(&pin_file, root.join("Plate.sc")).unwrap();
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    search_below(&mut h, &root, None);
    let i = index(manager(&h), plate);
    let row = &manager(&h).list.rows[i];
    assert!(row.target.is_none());
    assert_eq!(row.status(), "ambiguous");
    let choices = &row.matches.as_ref().unwrap().paths;
    assert_eq!(choices.iter().map(|p| Path::new(p.as_ref())).collect::<Vec<_>>(), paths.iter().map(|p| p.as_path()).collect::<Vec<_>>());
    check_candidate(&h, pin, &pin_file, true);
    choice_picture(&mut h, "choose-row.png");

    click(&mut h, "Choose (3)…");
    assert!(manager(&h).choosing.as_ref().unwrap().selected.is_none());
    click(&mut h, paths[2].to_str().unwrap());
    assert_eq!(manager(&h).choosing.as_ref().unwrap().selected, Some(2));
    click(&mut h, "Cancel");
    assert!(manager(&h).list.rows[i].target.is_none());
    click(&mut h, "Choose (3)…");
    click(&mut h, paths[0].to_str().unwrap());
    click(&mut h, "Use this file");
    check_candidate(&h, plate, &paths[0], true);
    click(&mut h, "Change copy…");
    assert_eq!(manager(&h).choosing.as_ref().unwrap().selected, Some(0));
    click(&mut h, paths[1].to_str().unwrap());
    assert!(h.widget(&Path::new("Production").join("Parts").to_string_lossy()).is_some());
    choice_picture(&mut h, "choose-path.png");
    h.call("ui.resize", json!({"width":800,"height":600}));
    choice_picture(&mut h, "choose-small.png");
    h.call("ui.resize", json!({"width":1280,"height":720}));
    h.frames(5);
    click(&mut h, "Use this file");
    check_candidate(&h, plate, &paths[1], true);
    check_candidate(&h, pin, &pin_file, true);
    assert!(h.widget(paths[1].to_str().unwrap()).is_some());
    choice_picture(&mut h, "chosen-folder.png");
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
    assert_eq!(h.app.session.undo.len(), undo);
    click(&mut h, "Apply selected");
    check_sources(&mut h.app.session, ids, [&paths[1], &pin_file]);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(manager(&h).list.rows.iter().all(|r| r.matches.is_none()));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.links[&plate].path, before.links[&plate].path);
    h.app.run("edit.redo", json!({})).unwrap();
    h.app.run("file.save", json!({})).unwrap();
    let mut reopened = solidcraft_engine_app::session();
    reopened.execute("doc.open", &json!({"path": h.dir.join("Fixture.sc")})).unwrap();
    check_sources(&mut reopened, ids, [&paths[1], &pin_file]);
}

#[test]
fn dropped_copies_are_checked_on_choice_and_again_on_apply() {
    let (mut h, [plate, pin]) = moved_parts();
    let paths = copies(&h);
    let pin_file = h.dir.join("Moved/Pin.sc");
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    drop_on(&mut h, plate, &[&paths[2], &paths[0], &paths[1], &paths[0], &pin_file]);
    let i = index(manager(&h), plate);
    assert!(manager(&h).list.rows[i].target.is_none());
    check_candidate(&h, pin, &pin_file, true);
    click(&mut h, "Choose (3)…");
    click(&mut h, paths[1].to_str().unwrap());
    fs::remove_file(&paths[1]).unwrap();
    click(&mut h, "Use this file");
    check_candidate(&h, plate, &paths[1], false);
    apply(&mut h);
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
    click(&mut h, "Change copy…");
    click(&mut h, paths[2].to_str().unwrap());
    click(&mut h, "Use this file");
    check_candidate(&h, plate, &paths[2], true);
    fs::copy(&pin_file, &paths[2]).unwrap();
    apply(&mut h);
    assert!(manager(&h).error);
    assert!(Arc::ptr_eq(&before, &h.app.session.doc));
    assert_eq!(h.app.session.undo.len(), undo);
    search_below(&mut h, paths[0].parent().unwrap(), Some(plate));
    check_candidate(&h, plate, &paths[0], true);
    assert!(manager(&h).list.rows[i].matches.is_none());
}

#[test]
fn clean_view_keeps_polling_and_preserves_the_live_selection_on_apply() {
    let (mut h, ids @ [plate, _]) = moved_parts();
    let new = h.dir.join("Moved");
    let id = (h.app.docs.current_tab(), h.app.view_windows.current_window());
    h.app.view_windows.clean.insert(id);
    search_below(&mut h, &new, None);
    assert!(h.widget("Apply selected").is_some());
    let app = &mut *h.app;
    app.link_manager.as_mut().unwrap().apply(&app.session);
    assert!(app.link_manager.as_ref().unwrap().applying);
    app.session.selection = vec![solidcraft_engine::Sel::Occurrence { path: vec![plate] }];
    settle(&mut h);
    assert!(matches!(&h.app.session.selection[..], [solidcraft_engine::Sel::Occurrence { path }] if path == &[plate]));
    check_sources(&mut h.app.session, ids, [&new.join("Plate.sc"), &new.join("Pin.sc")]);
}
