use super::*;
use solidcraft_doc::{FeatureKind, SpoiledImports, with_spoiled_imports};

/// Compute All on a design whose STEP file now reads as a body nothing can use (an edge at
/// 1.2 mm, over the 1 mm a body's record can hold, as in #37093), or no longer reads: the import
/// keeps its shape, says so, and what is built on it builds. A second Compute All, a save and a
/// reopening keep it too, and once the file reads well the note goes.
#[test]
fn compute_all_keeps_an_import_whose_file_reads_as_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let step = dir.path().join("block.step");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut s, "file.export_step", json!({"path": step}));
    for how in [SpoiledImports::LooseEdge, SpoiledImports::File] {
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": step}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 2}));
        // a quarter round of radius 2 along the 10 mm edge
        let want = 12000.0 - 10.0 * (4.0 - std::f64::consts::PI);
        let import = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap().id;
        let built = |s: &mut Session, when: &str, noted: bool| {
            let got = volume(s);
            assert!((got - want).abs() < 1e-6, "{how:?}, {when}: {got} against {want}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{how:?}, {when}: {:?}", s.model.results);
            let said = s.model.result(import).unwrap().warning.clone().unwrap_or_default();
            assert_eq!(said.contains("keeps the shape it had"), noted, "{how:?}, {when}: {said}");
            assert!(!said.contains("needs repair"), "{how:?}, {when}: {said}");
            // The body's own note keeps its warning mark in the Browser.
            if matches!(how, SpoiledImports::LooseEdge) {
                let st = s.model.state();
                let notes = solidcraft_doc::import_defects::body_issues(&s.model, &st.bodies[0]);
                assert_eq!(notes.iter().any(|i| solidcraft_doc::import_defects::needs_attention(i)), noted, "{when}: {notes:?}");
            }
        };
        built(&mut s, "inserted", false);
        with_spoiled_imports(how, || {
            for when in ["computed once", "computed twice"] {
                run(&mut s, "timeline.compute_all", json!({}));
                built(&mut s, when, true);
            }
        });
        // Compute All reads the file again where the process's cache of recent reads no longer
        // holds it (other tests read files of their own, and some empty it), and the read's check
        // of its parts runs on after the import shows. A save while it runs keeps the model as
        // unchecked, and opening the file evaluates the design again (#20133), without the note.
        // This save is made once the check has ended.
        for (_, checks) in s.model.running_import_checks() {
            checks.wait();
        }
        s.settle_import_checks();
        let path = dir.path().join("kept.sc");
        run(&mut s, "file.save", json!({"path": path, "overwrite": true}));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        built(&mut s, "reopened", true);
        with_spoiled_imports(how, || run(&mut s, "timeline.compute_all", json!({})));
        built(&mut s, "reopened and computed", true);
        run(&mut s, "timeline.compute_all", json!({}));
        built(&mut s, "read well again", false);
    }
}

/// Another file is another part: updated to a file that reads as nothing usable, the import does
/// not show the old file's shape as if it were the new one's.
#[test]
fn an_import_never_shows_another_files_shape() {
    let dir = tempfile::tempdir().unwrap();
    let step = |length: i32| {
        let path = dir.path().join(format!("{length}.step"));
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": length, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "file.export_step", json!({"path": path}));
        std::fs::read_to_string(path).unwrap()
    };
    let first = dir.path().join("first.step");
    std::fs::write(&first, step(40)).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": first}));
    let mut doc = (*s.doc).clone();
    let import = doc.features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
    let id = import.id;
    let FeatureKind::Import { step: text, .. } = &mut import.kind else { panic!("the import is no longer one") };
    *text = step(50).into();
    let mut model = s.model.clone();
    with_spoiled_imports(SpoiledImports::LooseEdge, || model.evaluate(&doc));
    let said = model.result(id).unwrap().warning.clone().unwrap_or_default();
    assert!(!said.contains("keeps the shape it had"), "{said}");
}

/// An import suppressed while its file reads as nothing comes back in its shape: suppressing it
/// left it with no result to keep.
#[test]
fn an_import_brought_back_from_suppressed_keeps_its_shape() {
    let dir = tempfile::tempdir().unwrap();
    let step = dir.path().join("block.step");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut s, "file.export_step", json!({"path": step}));
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step}));
    let import = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap().name.clone();
    run(&mut s, "timeline.suppress", json!({"feature": import, "suppressed": true}));
    with_spoiled_imports(SpoiledImports::LooseEdge, || {
        run(&mut s, "timeline.compute_all", json!({}));
        run(&mut s, "timeline.suppress", json!({"feature": import, "suppressed": false}));
        run(&mut s, "timeline.compute_all", json!({}));
    });
    let got = volume(&mut s);
    assert!((got - 12000.0).abs() < 1e-6, "{got}: {:?}", s.model.results);
}
