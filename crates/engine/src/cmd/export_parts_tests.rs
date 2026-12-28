use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::{EngineError, Session};

type Hook = Box<dyn FnMut(usize)>;

thread_local! {
    /// Called before each file is written, with how many were written before it.
    static BEFORE_WRITE: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn before_write(written: usize) {
    BEFORE_WRITE.with_borrow_mut(|hook| {
        if let Some(hook) = hook {
            hook(written);
        }
    });
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute("file.export_parts", &p).expect_err("must be refused").to_string()
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-export-parts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The files in `dir` by name, sorted; none when there is no folder.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> =
        std::fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// A part of one box, at the design's top.
fn part(s: &mut Session, name: &str, size: [f64; 3], properties: Value) -> u64 {
    let id = run(s, "component.create", json!({"name": name, "parent": 0}))["component"].as_u64().unwrap();
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": [0, 0, 0], "body_name": name}));
    run(s, "component.activate", json!({"component": 0}));
    let mut p = properties;
    p["component"] = json!(id);
    run(s, "component.metadata.set", p);
    id
}

/// The issue's design: a base and a rib, the rib placed twice.
fn base_and_ribs() -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", [340.0, 60.0, 8.0], json!({"part_number": "P-101", "revision": "B"}));
    let rib = part(&mut s, "Rib", [40.0, 20.0, 5.0], json!({"part_number": "P-102", "revision": "C"}));
    run(&mut s, "occurrence.copy", json!({"component": rib, "translate": [300, 0, 8]}));
    s
}

/// The bounds of everything in a STEP file, to a thousandth of a millimetre.
fn bounds(path: &Path) -> [i64; 6] {
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let state = s.world_state().unwrap();
    let mut all = [i64::MAX, i64::MAX, i64::MAX, i64::MIN, i64::MIN, i64::MIN];
    for body in &state.bodies {
        let m = solidcraft_kernel::measure(&body.body).unwrap();
        let (lo, hi) = (m.bbox.min, m.bbox.max);
        for (i, v) in [lo.x, lo.y, lo.z].into_iter().enumerate() {
            all[i] = all[i].min((v * 1000.0).round() as i64);
        }
        for (i, v) in [hi.x, hi.y, hi.z].into_iter().enumerate() {
            all[i + 3] = all[i + 3].max((v * 1000.0).round() as i64);
        }
    }
    all
}

#[test]
fn each_part_gets_one_file_in_its_own_coordinates() {
    let dir = folder("example");
    let mut s = base_and_ribs();
    let before = serde_json::to_value(&s.doc).unwrap();

    let list = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy(), "dry_run": true}));
    assert!(!dir.exists(), "a dry run makes no folder");
    let done = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy()}));

    assert_eq!(files(&dir), ["P-101_revB.step", "P-102_revC.step"]);
    assert_eq!(done["files"].as_array().unwrap().len(), 2, "{done}");
    let rib = &done["files"][1];
    assert_eq!((&rib["name"], &rib["part_number"], &rib["revision"], &rib["quantity"]), (&json!("Rib"), &json!("P-102"), &json!("C"), &json!(2)));
    let paths = |r: &Value| r["files"].as_array().unwrap().iter().map(|f| f["path"].clone()).collect::<Vec<_>>();
    assert_eq!(paths(&list), paths(&done), "a dry run gives the same list");
    assert_eq!(done["skipped"], json!([]));

    let file = dir.join("P-102_revC.step");
    assert_eq!(bounds(&file), [0, 0, 0, 40_000, 20_000, 5_000], "one rib, where the part has it");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("PRODUCT('P-102'"), "the part's own number");
    assert!(!text.contains("P-101"), "nothing of the base");
    assert!(serde_json::to_value(&s.doc).unwrap() == before, "the design is as it was");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whichever of the rib's two placements is turned, the first or the last, the file has the rib as
/// it was modelled.
#[test]
fn a_part_file_does_not_depend_on_how_the_part_is_placed() {
    for turned in [0, 1] {
        let dir = folder(&format!("turned-{turned}"));
        let mut s = base_and_ribs();
        let ribs: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.name.starts_with("Rib")).map(|o| o.id).collect();
        assert_eq!(ribs.len(), 2);
        run(&mut s, "occurrence.move", json!({"occurrence": ribs[turned], "axis": [0, 0, 1], "angle": "90 deg"}));
        let done = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy(), "components": ["Rib"]}));
        assert_eq!(done["files"][0]["quantity"], json!(2), "{done}");
        assert_eq!(files(&dir), ["P-102_revC.step"], "only the part asked for");
        assert_eq!(bounds(&dir.join("P-102_revC.step")), [0, 0, 0, 40_000, 20_000, 5_000]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn bought_and_reference_parts_get_no_file_and_are_listed() {
    let dir = folder("bought");
    let mut s = base_and_ribs();
    part(&mut s, "Motor", [10.0, 10.0, 10.0], json!({"part_number": "M-1", "revision": "A", "bom_type": "purchased"}));
    part(&mut s, "Table", [500.0, 500.0, 1.0], json!({"part_number": "T-1", "revision": "A", "bom_type": "reference"}));
    let done = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy()}));
    assert_eq!(files(&dir), ["P-101_revB.step", "P-102_revC.step"]);
    let skipped: Vec<(&str, &str)> =
        done["skipped"].as_array().unwrap().iter().map(|x| (x["name"].as_str().unwrap(), x["reason"].as_str().unwrap())).collect();
    assert_eq!(skipped, [("Motor", "a purchased part"), ("Table", "a reference part")]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_inseparable_part_is_one_file_with_its_pieces() {
    let dir = folder("welded");
    let mut s = Session::default();
    let frame = part(&mut s, "Frame", [10.0, 10.0, 10.0], json!({"part_number": "F-1", "revision": "A", "bom_type": "inseparable"}));
    let leg = part(&mut s, "Leg", [10.0, 10.0, 50.0], json!({"part_number": "F-2", "revision": "A"}));
    let placed = s.doc.occurrences.iter().find(|o| o.component == leg).unwrap().id;
    run(&mut s, "occurrence.reparent", json!({"occurrence": placed, "parent": frame}));
    let done = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy()}));
    assert_eq!(files(&dir), ["F-1_revA.step"], "{done}");
    assert_eq!(bounds(&dir.join("F-1_revA.step")), [0, 0, 0, 10_000, 10_000, 50_000], "the leg is in it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two part numbers that differ only in a character no file name has: both files would be
/// `P_102_revA.step`, and `overwrite` must not let one take the other's place.
#[test]
fn two_parts_with_one_file_name_are_both_named_and_nothing_is_written() {
    let dir = folder("clash");
    let mut s = Session::default();
    part(&mut s, "Left", [10.0, 10.0, 10.0], json!({"part_number": "P?102", "revision": "A"}));
    part(&mut s, "Right", [20.0, 10.0, 10.0], json!({"part_number": "P:102", "revision": "A"}));
    for overwrite in [false, true] {
        let why = refused(&mut s, json!({"folder": dir.to_string_lossy(), "overwrite": overwrite}));
        assert!(why.contains("Left") && why.contains("Right") && why.contains("P_102_revA.step"), "{why}");
        assert!(!dir.exists(), "nothing written");
    }
    let list = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy(), "dry_run": true}));
    assert_eq!(list["problems"].as_array().unwrap().len(), 1, "{list}");
    // A template that tells them apart.
    run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy(), "name": "{part_number} {component}"}));
    assert_eq!(files(&dir), ["P_102 Left.step", "P_102 Right.step"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_part_without_a_number_is_named_before_anything_is_written() {
    let dir = folder("numberless");
    let mut s = base_and_ribs();
    part(&mut s, "Clip", [5.0, 5.0, 5.0], json!({"revision": "A"}));
    let why = refused(&mut s, json!({"folder": dir.to_string_lossy()}));
    assert!(why.contains("Clip has no part_number"), "{why}");
    assert!(!dir.exists());
    let why = refused(&mut s, json!({"folder": dir.to_string_lossy(), "name": "{number}"}));
    assert!(why.contains("{number}") && why.contains("part_number"), "an unknown word lists the known ones: {why}");
}

#[test]
fn a_file_already_there_is_replaced_only_with_overwrite() {
    let dir = folder("overwrite");
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("P-102_revC.step");
    std::fs::write(&old, "old").unwrap();
    let mut s = base_and_ribs();
    let why = refused(&mut s, json!({"folder": dir.to_string_lossy()}));
    assert!(why.contains("P-102_revC.step") && why.contains("overwrite"), "{why}");
    assert_eq!(files(&dir), ["P-102_revC.step"], "the base isn't written either");
    assert_eq!(std::fs::read(&old).unwrap(), b"old");
    run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy(), "overwrite": true}));
    assert_eq!(files(&dir), ["P-101_revB.step", "P-102_revC.step"]);
    assert_ne!(std::fs::read(&old).unwrap(), b"old");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The last file can't be written (a folder has its name): what was there stays, and the error
/// tells the files written from the one that failed.
#[test]
fn a_file_that_cannot_be_written_leaves_what_was_there_and_says_what_was_written() {
    let dir = folder("fails");
    let mut s = base_and_ribs();
    part(&mut s, "Cap", [5.0, 5.0, 5.0], json!({"part_number": "P-103", "revision": "A"}));
    let blocked = dir.join("P-103_revA.step");
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(blocked.join("kept.txt"), "kept").unwrap();
    let why = refused(&mut s, json!({"folder": dir.to_string_lossy(), "overwrite": true}));
    assert!(why.contains("P-103_revA.step"), "{why}");
    let (_, written) = why.split_once("written before that").expect("says what was written");
    assert!(written.contains("P-101_revB.step") && written.contains("P-102_revC.step"), "{why}");
    assert_eq!(std::fs::read(blocked.join("kept.txt")).unwrap(), b"kept");
    let made = std::fs::read(dir.join("P-101_revB.step")).unwrap();
    refused(&mut s, json!({"folder": dir.to_string_lossy()}));
    assert_eq!(std::fs::read(dir.join("P-101_revB.step")).unwrap(), made, "a second try without overwrite changes nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A bolt of two bodies that a body pattern in the assembly repeats four times: the bill of materials
/// counts four bolts, and the file has one, both of its bodies.
#[test]
fn a_part_repeated_as_bodies_is_one_part_in_its_file() {
    let dir = folder("pattern");
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Bolt", "parent": 0}));
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 4, "base": [10, 10, 0], "operation": "new", "body_name": "Head"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 12, "base": [10, 10, -12], "operation": "new", "body_name": "Shank"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": made["component"], "part_number": "BOLT-M4", "revision": "A"}));
    let bolt = &made["occurrence"];
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Head", "Shank"], "placements": [[bolt], [bolt]], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20}),
    );
    let done = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy()}));
    assert_eq!(done["files"][0]["quantity"], json!(4), "{done}");
    assert_eq!(bounds(&dir.join("BOLT-M4_revA.step")), [6_000, 6_000, -12_000, 14_000, 14_000, 4_000], "one bolt, head and shank");

    // Welded into a frame, all four are in the frame's one file.
    let frame = part(&mut s, "Frame", [100.0, 20.0, 3.0], json!({"part_number": "F-1", "revision": "A", "bom_type": "inseparable"}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": bolt, "parent": frame}));
    let done = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy()}));
    assert_eq!(done["files"].as_array().unwrap().len(), 1, "{done}");
    assert_eq!(bounds(&dir.join("F-1_revA.step")), [0, 0, -12_000, 100_000, 20_000, 4_000]);
    let text = std::fs::read_to_string(dir.join("F-1_revA.step")).unwrap();
    assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 9, "the frame and four bolts of two bodies");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_dry_run_says_that_there_is_no_part_to_export() {
    let dir = folder("empty");
    let mut s = Session::default();
    let list = run(&mut s, "file.export_parts", json!({"folder": dir.to_string_lossy(), "dry_run": true}));
    assert!(list["problems"][0].as_str().unwrap().contains("no part to export"), "{list}");
    let why = refused(&mut s, json!({"folder": dir.to_string_lossy()}));
    assert!(why.contains("no part to export"), "{why}");
}

/// Another program puts a file at a part's name while the files are made: without `overwrite` it
/// stays as it is.
#[test]
fn a_file_that_turns_up_during_the_export_is_not_replaced() {
    let dir = folder("race");
    let mut s = base_and_ribs();
    let late = dir.join("P-102_revC.step");
    let theirs = late.clone();
    BEFORE_WRITE.set(Some(Box::new(move |written| {
        if written == 1 {
            std::fs::write(&theirs, "theirs").unwrap();
        }
    })));
    let why = refused(&mut s, json!({"folder": dir.to_string_lossy()}));
    BEFORE_WRITE.set(None);
    assert_eq!(std::fs::read(&late).unwrap(), b"theirs", "{why}");
    let (failed, written) = why.split_once("written before that").expect("says what was written");
    assert!(failed.contains("P-102_revC.step") && written.contains("P-101_revB.step"), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cancel before the first file leaves nothing; Cancel between two files says which one is there.
#[test]
fn a_cancelled_export_says_which_files_it_wrote() {
    for after in [0, 1] {
        let dir = folder(&format!("cancel-{after}"));
        let mut s = base_and_ribs();
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        let cancel = progress.clone();
        BEFORE_WRITE.set(Some(Box::new(move |written| {
            if written == after {
                cancel.cancel();
            }
        })));
        let p = json!({"folder": dir.to_string_lossy()});
        let why = solidcraft_doc::progress::watch(progress, || s.execute("file.export_parts", &p)).unwrap_err();
        BEFORE_WRITE.set(None);
        if after == 0 {
            assert!(matches!(why, EngineError::Cancelled(_)), "{why}");
            assert!(files(&dir).is_empty());
        } else {
            let why = why.to_string();
            assert!(why.contains("cancelled") && why.contains("P-101_revB.step") && !why.contains("P-102"), "{why}");
            assert_eq!(files(&dir), ["P-101_revB.step"]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A script's export runs on a copy of the design, which has no file of its own: the design's file
/// is still not one a part may replace.
#[test]
fn a_copy_of_the_design_does_not_replace_the_design_s_file() {
    let dir = folder("own");
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = base_and_ribs();
    let own = dir.join("P-101_revB.step");
    s.path = Some(own.to_string_lossy().into_owned());
    std::fs::write(&own, "the design").unwrap();
    let why = refused(&mut s.scratch(), json!({"folder": dir.to_string_lossy(), "overwrite": true}));
    assert!(why.contains("this design's own"), "{why}");
    assert_eq!(std::fs::read(&own).unwrap(), b"the design");
    let _ = std::fs::remove_dir_all(&dir);
}
