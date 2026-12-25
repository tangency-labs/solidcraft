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
        };
        built(&mut s, "inserted", false);
        with_spoiled_imports(how, || {
            for when in ["computed once", "computed twice"] {
                run(&mut s, "timeline.compute_all", json!({}));
                built(&mut s, when, true);
            }
        });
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

/// #39035: `step-two-prisms-share-a-wall-0.71.0.sc`, saved by SolidCraft 0.71.0 (`solidcraft-cli run
/// --save`), imports a surface model of two closed shells: triangular prisms on a base of 50 mm², 5 and
/// 7 mm high, one on the other, each listing the wall between them. 0.71.0 lost one copy of that wall
/// and took one prism away from the other, 350 - 250 = 100 mm³. The design opens as saved. The part
/// follows its STEP file, so it is then shown as rebuilt, 250 + 350 = 600 mm³, and the note says so.
#[test]
fn two_solids_that_share_a_wall_misread_by_0_71_0_say_that_they_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-two-prisms-share-a-wall-0.71.0.sc");
    solidcraft_kernel::forget_recent_step_imports();
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let volume = |s: &mut Session| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
    };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = volume(&mut s);
    assert!((shown - 100.0).abs() < 1e-6, "as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("part came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 600.0).abs() < 1e-6, "rebuilt: {rebuilt}");
}

/// #39017, review: a tube in a tube, two closed shells of one surface model that share the round
/// wall between them, the inner one written inside out. By hand: 1.5716 mm long, between radius
/// 3.0234 and 11.0139, is 553.796 mm³. The inner tube was taken away from the outer one, 326.734.
#[test]
fn a_tube_written_inside_out_in_another_tube_is_added_to_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-two-tubes-one-inside-out.step");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((got - 553.796).abs() < 1e-3, "{got}");
}
