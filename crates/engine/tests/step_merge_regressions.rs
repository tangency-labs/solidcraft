//! STEP export regressions found by round-tripping the robustness designs: faces the writer
//! merges must keep their whole surface, so the body reads back as the same solid.
#![cfg(feature = "solidcore")]

use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_kernel::{measure, step_export, step_import};

fn run(s: &mut Session, script: Value) {
    for c in script.as_array().into_iter().flatten() {
        let (id, p) = (c["command"].as_str().unwrap_or_default(), &c["params"]);
        if let Err(e) = s.execute(id, p) {
            panic!("{id} {p}: {e}");
        }
    }
}

/// The design's one body exports, and reads back closed with the same volume and area.
fn round_trips(s: &Session) {
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.bodies[0].body;
    let text = step_export(&[body], "test").unwrap_or_else(|e| panic!("export: {e}"));
    let imp = step_import(&text).unwrap_or_else(|e| panic!("import: {e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed && imp.warnings.is_empty(), "{:?}", imp.warnings);
    let (a, b) = (measure(body).unwrap(), measure(&imp.bodies[0].body).unwrap());
    assert!((a.volume - b.volume).abs() < 1e-3 * a.volume, "volume {} -> {}", a.volume, b.volume);
    assert!((a.area - b.area).abs() < 1e-3 * a.area, "area {} -> {}", a.area, b.area);
}

/// Robustness seed 17, shrunk: a thin three-quarter tube shelled 1 mm with its bottom open. The
/// export merged each wall's three quarter pieces into one face but kept the first piece's
/// quarter sheet as its surface; the body read back closed, with no warning, 7% too small.
#[test]
fn shelled_thin_three_quarter_tube_keeps_its_volume() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"sketch.create","params":{"plane":"XZ"}},
            {"command":"sketch.rectangle.two_point","params":{"p0":[10.0,0],"p1":[12.5,27.5]}},
            {"command":"sketch.finish","params":{}},
            {"command":"solid.revolve","params":{"angle":"270 deg","axis":"Z"}},
            {"command":"solid.shell","params":{"faces":[[-7.182422893157272,7.182422893245109,0.0]],"thickness":1.0}}
        ]),
    );
    round_trips(&s);
}

/// The same tube turned further: the merged wall leaves a gap of 60°, 30° or 10°. Its two straight
/// end edges lie either side of the gap, so the mean direction of the face's points no longer
/// points into the face, and a seam put opposite it falls inside the face. The seam belongs in the
/// middle of the gap.
#[test]
fn shelled_thin_wide_tube_keeps_its_volume() {
    for turn in [300.0_f64, 330.0, 350.0] {
        let mid = (turn / 2.0).to_radians();
        let mut s = crate::session();
        run(
            &mut s,
            json!([
                {"command":"sketch.create","params":{"plane":"XZ"}},
                {"command":"sketch.rectangle.two_point","params":{"p0":[10.0,0],"p1":[12.5,27.5]}},
                {"command":"sketch.finish","params":{}},
                {"command":"solid.revolve","params":{"angle":format!("{turn} deg"),"axis":"Z"}},
                {"command":"solid.shell","params":{"faces":[[11.0 * mid.det_cos(), 11.0 * mid.det_sin(), 0.0]],"thickness":1.0}}
            ]),
        );
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 1, "{turn} deg");
        let body = &st.bodies[0].body;
        let text = step_export(&[body], "test").unwrap_or_else(|e| panic!("{turn} deg export: {e}"));
        let imp = step_import(&text).unwrap_or_else(|e| panic!("{turn} deg import: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{turn} deg {:?}", imp.warnings);
        assert!(imp.bodies[0].closed && imp.warnings.is_empty(), "{turn} deg {:?}", imp.warnings);
        let (a, b) = (measure(body).unwrap(), measure(&imp.bodies[0].body).unwrap());
        assert!((a.volume - b.volume).abs() < 1e-3 * a.volume, "{turn} deg volume {} -> {}", a.volume, b.volume);
        assert!((a.area - b.area).abs() < 1e-3 * a.area, "{turn} deg area {} -> {}", a.area, b.area);
    }
}

/// `step-closed-surface-model-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --in
/// closed_surface_box.step --save`): imports a STEP `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`
/// holding a `SHELL_BASED_SURFACE_MODEL` of one `CLOSED_SHELL` (20 × 20 × 20 mm box, which
/// 0.69.0 read as a solid) and cuts a 10 × 10 × 20 mm corner notch (`solid.box` cut -> 6000 mm³,
/// 2200 mm², 8 faces, 18 edges).
///
/// Older designs lack `Feature::closed_surface_models` (defaults to `false`), so opening and even
/// rebuilding them from scratch keeps 0.69.0's solid reading and downstream cut intact with no
/// "came out differently" note, while freshly importing the same STEP file sets
/// `closed_surface_models: true` and reads it as a closed surface body (#35269).
#[test]
fn a_0_69_0_design_importing_a_closed_surface_model_keeps_its_solid_and_cut() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-closed-surface-model-0.69.0.sc");
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    s.execute("doc.open", &json!({"path": path})).unwrap();
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    let import_feature = s
        .doc
        .features
        .iter()
        .find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Import { .. }))
        .expect("saved design has an Import feature");
    assert!(!import_feature.closed_surface_models, "0.69.0 design has no closed_surface_models flag");
    let embedded_step = match &import_feature.kind {
        solidcraft_engine::doc::FeatureKind::Import { step, .. } => step.clone(),
        _ => unreachable!(),
    };
    assert!(embedded_step.contains("SHELL_BASED_SURFACE_MODEL(") && embedded_step.contains("CLOSED_SHELL("));

    let check_l_solid = |s: &mut Session, label: &str| {
        let m = s.execute("inspect.measure", &json!({"bodies": ["Box"]})).unwrap();
        let b = &m["bodies"][0];
        let vol = b["volume_mm3"].as_f64().unwrap_or_else(|| panic!("{label}: expected solid volume, got {m}"));
        let area = b["area_mm2"].as_f64().unwrap();
        assert!((vol - 6000.0).abs() < 1e-3, "{label}: volume {vol} vs 6000");
        assert!((area - 2200.0).abs() < 1e-3, "{label}: area {area} vs 2200");
        assert_eq!(b["faces"].as_u64(), Some(8), "{label}: {m}");
        assert_eq!(b["edges"].as_u64(), Some(18), "{label}: {m}");
        let st = s.model.state();
        let body = st.body("Box").expect("Box body");
        assert!(!body.is_surface(), "{label}: older design must keep Box as a solid");
    };

    check_l_solid(&mut s, "as opened");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "older design must reopen unchanged: {said:?}");

    // Force a full rebuild from the embedded STEP text (clearing the recent-import cache so the
    // legacy solid path actually runs from scratch).
    solidcraft_kernel::forget_recent_step_imports();
    s.execute("timeline.compute_all", &json!({})).unwrap();
    for r in &s.model.results {
        assert!(r.error.is_none(), "feature {} failed on rebuild: {:?}", r.id, r.error);
    }
    check_l_solid(&mut s, "after full rebuild");

    // Freshly importing the exact same STEP file must set `closed_surface_models: true` and read
    // the closed-shell `SHELL_BASED_SURFACE_MODEL` as a closed surface body, not a solid.
    solidcraft_kernel::forget_recent_step_imports();
    let dir = std::env::temp_dir().join(format!("solidcraft-35269-fresh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step_path = dir.join("closed_surface_box.step");
    std::fs::write(&step_path, embedded_step.as_ref()).unwrap();
    let mut fresh = crate::session();
    fresh.execute("file.insert_step", &json!({"path": step_path})).unwrap();
    let fresh_import =
        fresh.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Import { .. })).expect("fresh import feature");
    assert!(fresh_import.closed_surface_models, "new STEP import must mark closed_surface_models");
    let st = fresh.model.state();
    let box_body = st.body("Box").expect("freshly imported Box");
    assert!(box_body.is_surface() && box_body.is_closed_sheet(), "fresh import must be a closed surface body");
    let m = measure(&box_body.body).unwrap();
    assert!((m.area - 2400.0).abs() < 1e-2, "fresh surface area {} vs 2400", m.area);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `text` (a STEP file) inserted in an empty design.
fn inserted(dir: &std::path::Path, text: &str) -> Session {
    let file = dir.join("part.step");
    std::fs::write(&file, text).unwrap();
    let mut s = crate::session();
    s.execute("file.insert_step", &json!({"path": file, "link": false})).unwrap();
    s
}

/// The one body of `s` packaged without its history comes back in the opened package as the same
/// B-rep, and the package's import says `why` the body is not sound.
fn packages_flat_as_it_is(s: &mut Session, dir: &std::path::Path, why: &str) {
    let package = dir.join("flat.sc");
    s.execute("file.package", &json!({"path": package, "keep_history": false})).unwrap();
    let mut opened = crate::session();
    opened.execute("doc.open", &json!({"path": package})).unwrap();
    let (was, now) = (s.model.state(), opened.model.state());
    assert_eq!((was.bodies.len(), now.bodies.len()), (1, 1));
    let (was, now) = (&was.bodies[0], &now.bodies[0]);
    assert_eq!(was.name, now.name);
    let still = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    assert!(now.body.is_moved_from(&was.body, &still), "the same faces, edges and vertices, where they were");
    assert_eq!(was.body.is_surface(), now.body.is_surface());
    let said: Vec<_> = opened.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    assert!(said.iter().any(|w| w.contains(why)), "{said:?}");
}

/// Save as Package without history, of imported bodies the kernel's check fails (#37071). Each was
/// refused: they were kept as STEP, which does not bring them back as they are.
///
/// The stepped block without one of its faces, one vertex 1 µm above its edges' ends: an open body
/// whose faces the STEP round trip makes otherwise ("does not come back the same"). The torus with
/// one of its two faces turned over: the kernel cannot measure it ("nonpositive mass or volume").
#[test]
fn flawed_imports_package_without_history_as_they_are() {
    let dir = std::env::temp_dir().join(format!("solidcraft-flat-flawed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let edited = |text: &str, edits: &[(&str, &str)]| {
        edits.iter().fold(text.to_string(), |t, (from, to)| {
            assert_eq!(t.matches(from).count(), 1, "{from}");
            t.replace(from, to)
        })
    };

    let block = include_str!("../../../tests/step-regressions/stepped_block_wide_lens.step");
    let open =
        edited(block, &[("#167,#179,#191", "#167,#191"), ("#8 = CARTESIAN_POINT('',(0.0,10.0,0.0))", "#8 = CARTESIAN_POINT('',(0.0,10.0,0.001))")]);
    let mut s = inserted(&dir, &open);
    assert!(s.model.state().bodies[0].body.is_surface(), "the block is open");
    packages_flat_as_it_is(&mut s, &dir, "needs repair");

    let torus = include_str!("../../../tests/step-regressions/torus_patch_and_rest.step");
    let mut s = inserted(&dir, &edited(torus, &[("ADVANCED_FACE('',(#76),#70,.T.)", "ADVANCED_FACE('',(#76),#70,.F.)")]));
    assert!(measure(&s.model.state().bodies[0].body).is_err(), "the kernel cannot measure the torus");
    packages_flat_as_it_is(&mut s, &dir, "needs repair");

    let _ = std::fs::remove_dir_all(&dir);
}

/// The volume of `Block`, and whether its import reads units as a new one does.
fn block(s: &mut Session) -> (f64, bool) {
    for r in &s.model.results {
        assert!(r.error.is_none(), "feature {}: {:?}", r.id, r.error);
    }
    let m = s.execute("inspect.measure", &json!({"bodies": ["Block"]})).unwrap();
    let import = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Import { .. })).expect("an Import");
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), import.complex_unit_factors)
}

/// #33773: `step-complex-inch-scaled-0.73.0.sc`, saved by SolidCraft 0.73.0 (`file.insert_step`,
/// linked, then `solid.scale` by 25.4), holds a 2 x 3 x 4 inch block whose file writes the inch's
/// conversion factor as a complex instance. 0.73.0 read the inch as 1 mm, so the block came in as
/// 24 mm³ and was scaled by hand to its real 24 x 25.4³ = 393289.536 mm³. It opens, rebuilds and
/// takes a changed file by itself at that size. Reading the file again on request gives the
/// block's real size before the scale, so 25.4³ times more after it, and says so.
#[test]
fn a_0_73_0_design_with_an_inch_part_scaled_by_hand_keeps_its_size() {
    let inch3 = 25.4f64.det_powi(3);
    let (real, twice) = (24.0 * inch3, 24.0 * inch3 * inch3);
    let near = |got: f64, want: f64| (got - want).abs() < 1e-9 * want;
    let dir = std::env::temp_dir().join(format!("solidcraft-33773-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (path, step_path) = (dir.join("scaled.sc"), dir.join("inch-block.step"));
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-complex-inch-scaled-0.73.0.sc"), &path).unwrap();
    let open = || {
        solidcraft_kernel::forget_recent_step_imports();
        let mut s = crate::session();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        s
    };

    let mut s = open();
    let (volume, anew) = block(&mut s);
    assert!(near(volume, real) && !anew, "as opened: {volume}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "it opens unchanged: {said:?}");
    s.execute("timeline.compute_all", &json!({})).unwrap();
    let (volume, anew) = block(&mut s);
    assert!(near(volume, real) && !anew, "rebuilt: {volume}");

    let text = s
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            solidcraft_engine::doc::FeatureKind::Import { step, .. } => Some(step.to_string()),
            _ => None,
        })
        .unwrap();
    assert!(text.contains("(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4)"), "{text}");

    // The file as it was: Update Links reads its units anew, one step to undo.
    std::fs::write(&step_path, &text).unwrap();
    let mut s = open();
    let kept = s.execute("component.update_links", &json!({"keep_units": true})).unwrap();
    assert_eq!(kept["updated"], json!([]), "{kept}");
    assert!(near(block(&mut s).0, real));
    let updated = s.execute("component.update_links", &json!({})).unwrap();
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    assert!(updated["warnings"].to_string().contains("take out a scale"), "{updated}");
    let (volume, anew) = block(&mut s);
    assert!(near(volume, twice) && anew, "read again: {volume}");
    let again = s.execute("component.update_links", &json!({})).unwrap();
    assert_eq!(again["updated"], json!([]), "{again}");
    s.execute("edit.undo", &json!({})).unwrap();
    let (volume, anew) = block(&mut s);
    assert!(near(volume, real) && !anew, "undone: {volume}");

    // The file changed: the refresh nobody asked for takes it and keeps the size.
    std::fs::write(&step_path, text.replacen("DATA;", "DATA;\n#9100=DIRECTION('',(1.,0.,0.));", 1)).unwrap();
    let mut s = open();
    let kept = s.execute("component.update_links", &json!({"keep_units": true})).unwrap();
    assert_eq!(kept["updated"].as_array().map(Vec::len), Some(1), "{kept}");
    let (volume, anew) = block(&mut s);
    assert!(near(volume, real) && !anew, "changed file: {volume}");

    // Inserted anew, the part has its real size.
    let mut fresh = crate::session();
    fresh.execute("file.insert_step", &json!({"path": step_path})).unwrap();
    let (volume, anew) = block(&mut fresh);
    assert!(near(volume, real) && anew, "inserted anew: {volume}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #42451: `step-short-inch-scaled-0.75.0.sc`, saved by SolidCraft 0.75.0 (`file.insert_step`,
/// linked, then `solid.scale` by 10), holds a 2 x 3 x 4 inch block whose file defines the inch over
/// `SI_UNIT(*,.CENTI.,.METRE.)`. 0.75.0 read that inch as 2.54 mm, so the block came in as
/// 24 x 2.54³ = 393.289536 mm³ and was scaled by hand to its real 393289.536 mm³. It opens,
/// rebuilds and takes a changed file by itself at that size. Reading the file again on request
/// gives the block's real size before the scale, so 10³ times more after it, and says so.
#[test]
fn a_0_75_0_design_with_an_inch_part_scaled_by_ten_keeps_its_size() {
    let (real, twice) = (393289.536, 393289536.0);
    // The volume of `Block` as it should be, and whether its import reads units as a new one does.
    let check = |s: &mut Session, want: f64, anew: bool, when: &str| {
        for r in &s.model.results {
            assert!(r.error.is_none(), "{when}: feature {}: {:?}", r.id, r.error);
        }
        let m = s.execute("inspect.measure", &json!({"bodies": ["Block"]})).unwrap();
        let volume = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < 1e-9 * want, "{when}: {volume}, not {want}");
        let import = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Import { .. })).expect("an Import");
        assert_eq!(import.short_form_units, anew, "{when}");
    };
    let dir = tempfile::tempdir().unwrap();
    let (path, step_path) = (dir.path().join("scaled.sc"), dir.path().join("inch-block.step"));
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-short-inch-scaled-0.75.0.sc"), &path).unwrap();
    let open = || {
        solidcraft_kernel::forget_recent_step_imports();
        let mut s = crate::session();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        s
    };

    let mut s = open();
    check(&mut s, real, false, "as opened");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "it opens unchanged: {said:?}");
    s.execute("timeline.compute_all", &json!({})).unwrap();
    check(&mut s, real, false, "rebuilt");
    let text = s
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            solidcraft_engine::doc::FeatureKind::Import { step, .. } => Some(step.to_string()),
            _ => None,
        })
        .unwrap();
    assert!(text.contains("=SI_UNIT(*,.CENTI.,.METRE.);"), "{text}");

    // The file as it was: Update Links reads its units anew, one step to undo.
    std::fs::write(&step_path, &text).unwrap();
    let mut s = open();
    let kept = s.execute("component.update_links", &json!({"keep_units": true})).unwrap();
    assert_eq!(kept["updated"], json!([]), "{kept}");
    check(&mut s, real, false, "units kept");
    let updated = s.execute("component.update_links", &json!({})).unwrap();
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    assert!(updated["warnings"].to_string().contains("take out a scale"), "{updated}");
    check(&mut s, twice, true, "read again");
    let again = s.execute("component.update_links", &json!({})).unwrap();
    assert_eq!(again["updated"], json!([]), "{again}");
    s.execute("edit.undo", &json!({})).unwrap();
    check(&mut s, real, false, "undone");

    // The file changed: the refresh nobody asked for takes it and keeps the size.
    std::fs::write(&step_path, text.replacen("DATA;", "DATA;\n#9100=DIRECTION('',(1.,0.,0.));", 1)).unwrap();
    let mut s = open();
    let kept = s.execute("component.update_links", &json!({"keep_units": true})).unwrap();
    assert_eq!(kept["updated"].as_array().map(Vec::len), Some(1), "{kept}");
    check(&mut s, real, false, "changed file");

    // Inserted anew, and saved and opened again, the part has its real size.
    let mut fresh = crate::session();
    fresh.execute("file.insert_step", &json!({"path": step_path})).unwrap();
    check(&mut fresh, real, true, "inserted anew");
    let saved = dir.path().join("fresh.sc");
    fresh.execute("file.save", &json!({"path": saved})).unwrap();
    solidcraft_kernel::forget_recent_step_imports();
    let mut fresh = crate::session();
    fresh.execute("doc.open", &json!({"path": saved})).unwrap();
    fresh.execute("timeline.compute_all", &json!({})).unwrap();
    check(&mut fresh, real, true, "saved and opened again");
}

/// A flawed import reads the same whoever reads its file (#41932). The insert reads it outside any
/// feature, and the timeline takes that read while it is among the few kept ones. Once it is not,
/// as in the next session, the rebuild reads the file itself: that read left the check of the
/// repaired part to the end of the feature, which refused it, and the body was gone.
///
/// The stepped block without one of its faces, one vertex 1 µm above its edges' ends.
#[test]
fn a_flawed_import_is_kept_when_the_rebuild_reads_its_file_again() {
    let dir = tempfile::tempdir().unwrap();
    let block = include_str!("../../../tests/step-regressions/stepped_block_wide_lens.step");
    let mut open = block.to_string();
    for (from, to) in [("#167,#179,#191", "#167,#191"), ("#8 = CARTESIAN_POINT('',(0.0,10.0,0.0))", "#8 = CARTESIAN_POINT('',(0.0,10.0,0.001))")] {
        assert_eq!(open.matches(from).count(), 1, "{from}");
        open = open.replace(from, to);
    }
    let mut s = inserted(dir.path(), &open);
    let design = dir.path().join("open.sc");
    s.execute("file.save", &json!({"path": design})).unwrap();
    let mut reopened = crate::session();
    reopened.execute("doc.open", &json!({"path": design})).unwrap();
    let still = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    for (which, s) in [("inserted", &mut s), ("reopened", &mut reopened)] {
        let was = s.model.state();
        let said: Vec<_> = s.model.results.iter().map(|r| r.warning.clone()).collect();
        solidcraft_kernel::forget_recent_step_imports();
        s.execute("timeline.compute_all", &json!({})).unwrap();
        for r in &s.model.results {
            assert!(r.error.is_none(), "{which}: {:?}", r.error);
        }
        let now = s.model.state();
        assert_eq!((was.bodies.len(), now.bodies.len()), (1, 1), "{which}");
        assert!(now.bodies[0].body.is_surface(), "{which}: the block is open");
        assert!(now.bodies[0].body.is_moved_from(&was.bodies[0].body, &still), "{which}: the same faces, edges and vertices");
        assert_eq!(s.model.results.iter().map(|r| r.warning.clone()).collect::<Vec<_>>(), said, "{which}");
    }
}

/// `loose-step-part-0.69.0.sc`, saved by SolidCraft 0.69.0 (`file.insert_step`), and
/// `loose-step-part-0.70.0.sc`, the same design opened and saved again by 0.70.0: a 9 x 7.2 x
/// 3.6 mm box with a hole of radius 1.5 through it, two of its corners 0.7 mm off their edges.
/// It comes in as surfaces, five of its seven faces: the two ends with the hole, the hole's wall
/// and two sides. On the exact box those are 2 (9 x 7.2 - 2.25 pi) + 10.8 pi + 9 x 3.6 + 7.2 x 3.6
/// = 207.71 mm²; the moved corners change that by less than 0.7 mm times the 4 x 7.2 mm of edges
/// that end at them on those faces. 0.70.0 rebuilt the part with an edge tolerance over the 1 mm
/// a body may have: it was drawn, but could not be measured and none of its faces picked.
#[test]
fn a_loose_step_part_saved_by_an_older_version_can_be_measured() {
    use std::f64::consts::PI;
    let exact = 2.0 * (9.0 * 7.2 - 2.25 * PI) + 10.8 * PI + 9.0 * 3.6 + 7.2 * 3.6;
    solidcraft_kernel::rigor::following_designs(|| {
        for file in ["loose-step-part-0.69.0.sc", "loose-step-part-0.70.0.sc"] {
            solidcraft_kernel::forget_recent_step_imports();
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
            let mut s = crate::session();
            s.execute("doc.open", &json!({"path": path})).unwrap();
            let area = |s: &mut Session, when: &str| {
                let m = s.execute("inspect.measure", &json!({})).unwrap();
                let b = &m["bodies"][0];
                assert_eq!(b["faces"].as_u64(), Some(5), "{file} {when}: {m}");
                assert_eq!(b["closed"].as_bool(), Some(false), "{file} {when}: {m}");
                let area = b["area_mm2"].as_f64().unwrap_or_else(|| panic!("{file} {when}: {m}"));
                assert!((area - exact).abs() < 0.7 * 4.0 * 7.2, "{file} {when}: {area} vs {exact}");
                area
            };
            let opened = area(&mut s, "as opened");
            s.settle_recheck(true);
            let rechecked = area(&mut s, "after the recheck");
            assert!((rechecked - opened).abs() < 1e-9 * exact, "{file}: {rechecked} vs {opened}");
            solidcraft_kernel::forget_recent_step_imports();
            s.execute("timeline.compute_all", &json!({})).unwrap();
            let rebuilt = area(&mut s, "rebuilt");
            assert!((rebuilt - opened).abs() < 1e-9 * exact, "{file}: {rebuilt} vs {opened}");
        }
    });
}
