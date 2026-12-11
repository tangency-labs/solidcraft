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

/// All three are off by default: a save writes the design and nothing else.
#[test]
fn off_by_default_a_save_writes_only_the_design() {
    let mut h = harness();
    let p = &h.app.preferences;
    assert!(!p.also_save_stl && !p.also_save_3mf && !p.also_save_step);
    assert!(super::formats(p).is_empty());
    let design = save_as(&mut h, "Plain.sc");
    assert!(design.is_file());
    for extension in ["stl", "3mf", "step"] {
        assert!(!beside(&design, extension).exists(), "{extension}");
    }
}

/// Each format ticked is written beside the design with its name, after Save As and after
/// Save; one not ticked is not.
#[test]
fn each_ticked_format_is_written_beside_the_design() {
    let mut h = harness();
    h.app.preferences.also_save_stl = true;
    let design = save_as(&mut h, "Bracket.sc");
    assert!(design.is_file());
    assert!(beside(&design, "stl").is_file());
    assert!(!beside(&design, "3mf").exists() && !beside(&design, "step").exists());
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
    // Save (Ctrl+S) on the design's own file, with all three on: each is written, the STL
    // replaced by the newer design.
    h.app.preferences.also_save_3mf = true;
    h.app.preferences.also_save_step = true;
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

/// An export that can't be written leaves the save done and says which format and why,
/// without a dialog.
#[test]
fn a_failed_export_says_why_and_the_save_stands() {
    let mut h = harness();
    h.app.preferences.also_save_step = true;
    h.app.preferences.also_save_stl = true;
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

/// Nothing is exported for a design with no file, nor for an agent's save that names its own
/// `also_export` (the command writes those itself).
#[test]
fn no_exports_for_an_untitled_design_or_a_save_that_names_its_own() {
    let mut h = harness();
    h.app.preferences.also_save_stl = true;
    let untitled = h.app.session.scratch();
    assert!(untitled.path.is_none());
    super::after_save(&mut h.app, untitled, None);
    assert!(h.app.also_exports.is_empty());
    let mut named = h.app.session.scratch();
    named.path = Some(h.dir.join("Named.sc").to_string_lossy().into_owned());
    super::after_save(&mut h.app, named, Some(&json!({"also_export": ["step"]})));
    assert!(h.app.also_exports.is_empty());
    assert!(!h.dir.join("Named.stl").exists());
}

/// A second save of the same design while the first one's exports are being written waits for
/// them, and only the newest waiting one is kept.
#[test]
fn a_newer_save_of_the_same_design_waits_for_the_one_writing() {
    let mut h = harness();
    h.app.preferences.also_save_stl = true;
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

/// The three checkboxes are in Preferences › General › Files, off, and ticking one turns that
/// format on, as `ui.prefs` reads it.
#[test]
fn the_checkboxes_are_files_preferences() {
    let mut h = harness();
    h.call("ui.prefs", json!({"language": "en", "open": "General"}));
    h.frames(5);
    for (handle, on) in
        [("prefs:also_save_stl", (true, false, false)), ("prefs:also_save_3mf", (true, true, false)), ("prefs:also_save_step", (true, true, true))]
    {
        crate::prefs::reveal_preference(&mut h, handle);
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.frames(2);
        let p = &h.app.preferences;
        assert_eq!((p.also_save_stl, p.also_save_3mf, p.also_save_step), on, "{handle}");
    }
    assert_eq!(h.call("ui.prefs", json!({}))["result"]["also_save_step"], json!(true));
}
