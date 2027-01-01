use serde_json::json;

use crate::scenario::Harness;

fn harness() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 5})).unwrap();
    h.frames(2);
    h
}

/// The window's Save As to `name` in the harness folder, taken up, with its exports written.
fn save_as(h: &mut Harness, name: &str) -> std::path::PathBuf {
    let path = h.dir.join(name);
    crate::save_job::start(&mut h.app, "file.save_as", json!({"path": path.to_string_lossy()}));
    crate::save_job::tick(&mut h.app, true);
    super::finish(&mut h.app);
    path
}

fn beside(path: &std::path::Path, extension: &str) -> std::path::PathBuf {
    path.with_extension(extension)
}

/// The design's choice, as Design Properties' OK sets it (`document.metadata.set`).
fn choose(h: &mut Harness, formats: &[&str]) {
    h.app.run("document.metadata.set", json!({"key": "also_export", "value": formats})).unwrap();
}

/// A design is off until it says otherwise: a save writes the design and nothing else.
#[test]
fn off_by_default_a_save_writes_only_the_design() {
    let mut h = harness();
    assert!(h.app.session.doc.metadata.also_export().is_empty());
    let design = save_as(&mut h, "Plain.sc");
    assert!(design.is_file());
    for extension in ["stl", "3mf", "step"] {
        assert!(!beside(&design, extension).exists(), "{extension}");
    }
}

/// Each format the design has ticked is written beside it with its name, after Save As and
/// after Save; one not ticked is not.
#[test]
fn each_format_the_design_ticked_is_written_beside_it() {
    let mut h = harness();
    choose(&mut h, &["stl"]);
    let design = save_as(&mut h, "Bracket.sc");
    assert!(design.is_file());
    assert!(beside(&design, "stl").is_file());
    assert!(!beside(&design, "3mf").exists() && !beside(&design, "step").exists());
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
    // Save (Ctrl+S) on the design's own file, with all three ticked: each is written, the STL
    // replaced by the newer design.
    choose(&mut h, &["stl", "3mf", "step"]);
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 40, "corner": [50, 0, 0], "operation": "new"})).unwrap();
    let before = std::fs::metadata(beside(&design, "stl")).map(|m| m.len()).unwrap_or(0);
    crate::save_job::start(&mut h.app, "file.save", json!({}));
    crate::save_job::tick(&mut h.app, true);
    super::finish(&mut h.app);
    assert!(!h.app.session.is_dirty());
    for extension in ["stl", "3mf", "step"] {
        assert!(beside(&design, extension).is_file(), "{extension}");
    }
    assert!(std::fs::metadata(beside(&design, "stl")).map(|m| m.len()).unwrap_or(0) > before, "the STL has the second body");
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
}

/// The STL and the 3MF follow Save As Mesh's Flat faces choice: shaped until Compact is chosen,
/// then 12 triangles for a box. STEP is written with Compact chosen too.
#[test]
fn meshes_follow_the_flat_faces_choice_of_save_as_mesh() {
    let mut h = harness();
    choose(&mut h, &["stl", "3mf", "step"]);
    let stl_triangles = |design: &std::path::Path| {
        let bytes = std::fs::read(beside(design, "stl")).unwrap();
        u32::from_le_bytes(bytes[80..84].try_into().unwrap())
    };
    let size_3mf = |design: &std::path::Path| std::fs::metadata(beside(design, "3mf")).unwrap().len();
    let shaped = save_as(&mut h, "Shaped.sc");
    assert!(stl_triangles(&shaped) > 12, "Shaped is the default");
    h.app.preferences.save_mesh_flat_faces = "compact".into();
    let compact = save_as(&mut h, "Compact.sc");
    assert_eq!(stl_triangles(&compact), 12);
    assert!(size_3mf(&compact) < size_3mf(&shaped));
    assert!(beside(&compact, "step").is_file());
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
}

/// Quitting just after a save: what the app runs as it closes (`save_job::tick` with `wait`)
/// writes the Also save as files before it returns, the save still being written or already
/// taken up.
#[test]
fn closing_the_app_writes_the_copies_of_the_last_save() {
    let mut h = harness();
    choose(&mut h, &["stl", "step"]);
    let design = h.dir.join("Quit.sc");
    crate::save_job::start(&mut h.app, "file.save_as", json!({"path": design.to_string_lossy()}));
    crate::save_job::tick(&mut h.app, true);
    assert!(h.app.also_exports.is_empty(), "still writing as the app ends");
    assert!(beside(&design, "stl").is_file() && beside(&design, "step").is_file());

    // The save taken up on an earlier frame, its copies still being written.
    std::fs::remove_file(beside(&design, "stl")).unwrap();
    let mut copy = h.app.session.scratch();
    copy.path = h.app.session.path.clone();
    super::after_save(&mut h.app, copy, None);
    assert!(h.app.saving.is_none() && !h.app.also_exports.is_empty());
    crate::save_job::tick(&mut h.app, true);
    assert!(h.app.also_exports.is_empty(), "still writing as the app ends");
    assert!(beside(&design, "stl").is_file());
}

/// An export that can't be written leaves the save done and says which format and why,
/// without a dialog.
#[test]
fn a_failed_export_says_why_and_the_save_stands() {
    let mut h = harness();
    choose(&mut h, &["stl", "step"]);
    // A folder where the STEP file would go.
    std::fs::create_dir(h.dir.join("Plate.step")).unwrap();
    let design = save_as(&mut h, "Plate.sc");
    assert!(design.is_file());
    assert!(!h.app.session.is_dirty(), "the save is done");
    assert_eq!(h.app.session.path.as_deref(), Some(design.to_string_lossy().as_ref()));
    assert!(beside(&design, "stl").is_file(), "the other format is still written");
    let (said, _, error) = h.app.status.clone().unwrap();
    assert!(error && said.contains("STEP") && said.contains("Plate.step"), "{said}");
    assert!(h.app.dialog.is_none());
}

/// Exports whose thread does not start are each said to have failed, and the file from the save
/// before is left; the next save writes them again (#44490).
#[test]
fn exports_that_cannot_start_are_said_to_have_failed() {
    let mut h = harness();
    choose(&mut h, &["stl", "step"]);
    let design = save_as(&mut h, "Plate.sc");
    let first = std::fs::read(beside(&design, "stl")).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 40, "corner": [50, 0, 0], "operation": "new"})).unwrap();
    crate::worker::refused(|| save_as(&mut h, "Plate.sc"));
    assert!(!h.app.session.is_dirty(), "the save is done");
    assert_eq!(std::fs::read(beside(&design, "stl")).unwrap(), first, "still the last save's");
    let (said, _, error) = h.app.status.clone().unwrap();
    assert!(error && said.contains("STEP") && said.contains("Plate.step") && said.contains("could not start"), "{said}");
    let messages = h.app.messages.as_text(0.0);
    assert!(messages.lines().any(|m| m.contains("STL") && m.contains("Plate.stl")), "{messages}");
    save_as(&mut h, "Plate.sc");
    assert_ne!(std::fs::read(beside(&design, "stl")).unwrap(), first, "both boxes now");
}

/// Nothing is exported for a design with no file, nor for an agent's save that names its own
/// `also_export` (the command writes those itself).
#[test]
fn no_exports_for_an_untitled_design_or_a_save_that_names_its_own() {
    let mut h = harness();
    choose(&mut h, &["stl"]);
    let untitled = h.app.session.scratch();
    assert!(untitled.path.is_none());
    super::after_save(&mut h.app, untitled, None);
    assert!(h.app.also_exports.is_empty());
    let mut named = h.app.session.scratch();
    named.path = Some(h.dir.join("Named.sc").to_string_lossy().into_owned());
    super::after_save(&mut h.app, named, Some(&json!({"also_export": ["step"]})));
    assert!(h.app.also_exports.is_empty());
    assert!(!h.dir.join("Named.stl").exists());
    // The window's own save leaves them to the worker after it, and keeps a list it was given.
    let mut params = json!({"path": "x.sc"});
    super::not_in_the_save(&mut params);
    assert_eq!(params["also_export"], json!([]));
    let mut given = json!({"also_export": ["stl"]});
    super::not_in_the_save(&mut given);
    assert_eq!(given["also_export"], json!(["stl"]));
}

/// A second save of the same design while the first one's exports are being written waits for
/// them, and only the newest waiting one is kept.
#[test]
fn a_newer_save_of_the_same_design_waits_for_the_one_writing() {
    let mut h = harness();
    choose(&mut h, &["stl"]);
    let path = h.dir.join("Queue.sc").to_string_lossy().into_owned();
    for _ in 0..3 {
        let mut copy = h.app.session.scratch();
        copy.path = Some(path.clone());
        super::after_save(&mut h.app, copy, None);
    }
    assert_eq!(h.app.also_exports.len(), 1, "one design, one export at a time");
    assert!(h.app.also_exports[0].waiting.is_some());
    super::finish(&mut h.app);
    assert!(h.app.also_exports.is_empty());
    assert!(h.dir.join("Queue.stl").is_file());
}

/// The three checkboxes are rows of Design Properties, off for a design without the choice;
/// ticking them and OK saves the choice in the design in one undo step, and the next save
/// follows it. Unticking them all removes it.
#[test]
fn design_properties_sets_the_designs_choice() {
    let mut h = harness();
    h.app.preferences.language = "en".into();
    crate::design_properties::open(&mut h.app);
    h.frames(2);
    for label in ["Also save as STL", "Also save as 3MF", "Also save as STEP"] {
        assert!(h.widget(label).is_some(), "{label}");
    }
    assert_eq!(h.app.design_properties.as_ref().unwrap().also, [false; 3]);
    let undo = h.app.session.undo.len();
    h.step(&json!({"click": {"handle": "design_properties:also_save_stl"}})).unwrap();
    h.frames(1);
    h.step(&json!({"click": {"handle": "design_properties:also_save_step"}})).unwrap();
    h.frames(1);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert_eq!(h.app.session.doc.metadata.also_export(), ["stl", "step"]);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    let design = save_as(&mut h, "Chosen.sc");
    assert!(beside(&design, "stl").is_file() && beside(&design, "step").is_file() && !beside(&design, "3mf").exists());
    crate::design_properties::open(&mut h.app);
    h.frames(2);
    assert_eq!(h.app.design_properties.as_ref().unwrap().also, [true, false, true]);
    h.step(&json!({"click": {"handle": "design_properties:also_save_stl"}})).unwrap();
    h.frames(1);
    h.step(&json!({"click": {"handle": "design_properties:also_save_step"}})).unwrap();
    h.frames(1);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert_eq!(h.app.session.doc.metadata.get("also_export"), None);
}

/// Deferred exports spawned by `after_save` (including queued `waiting` jobs) enforce the VFS
/// scope that was active when `after_save` was called, even after the worker runs outside that
/// lexical scope.
#[test]
fn after_save_enforces_callers_vfs_scope_on_worker() {
    let mut h = harness();
    choose(&mut h, &["stl"]);
    let allowed = h.dir.join("allowed");
    let outside = h.dir.join("outside");
    std::fs::create_dir_all(&allowed).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let design = outside.join("Escaped.sc").to_string_lossy().into_owned();
    let scope = solidcraft_engine::io::vfs::PathScope::new([allowed]);
    solidcraft_engine::io::vfs::scoped(Some(scope), || {
        for _ in 0..2 {
            let mut copy = h.app.session.scratch();
            copy.path = Some(design.clone());
            super::after_save(&mut h.app, copy, None);
        }
    });
    super::finish(&mut h.app);
    assert!(h.app.also_exports.is_empty());
    assert!(!outside.join("Escaped.stl").exists(), "deferred export must not escape caller's allow_paths");
    let (said, _, error) = h.app.status.clone().expect("refused export reports an error status");
    assert!(error && said.contains("STL"), "{said}");
}
