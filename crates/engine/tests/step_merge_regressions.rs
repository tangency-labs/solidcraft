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

/// A 1.2 mm pipe whose path is rounded to 5 decimals, so its lines and arcs meet a microradian off
/// and its faces are splines (#33469). Its own STEP file read back with a straight length turned
/// about an axis 1e8 mm away: "needs repair" (Face Near missing Seam), and slow or impossible to
/// measure. The whole path, and its second line and arc alone. A pipe holds its section times
/// its path's length (Pappus), and the paths are 27.274781 and 8.891597 mm long.
#[test]
fn a_pipe_with_nearly_tangent_joints_reads_back_as_it_was_written() {
    let line = |a: [f64; 3], b: [f64; 3]| json!({"command": "sketch.line3d", "params": {"points": [a, b]}});
    let arc = |a: [f64; 3], m: [f64; 3], b: [f64; 3]| json!({"command": "sketch.arc3d", "params": {"start": a, "through": m, "end": b}});
    let (b, c) = ([19.3, -20.0, 40.0], [23.3, -18.01695, 36.52617]);
    let (d, e) = ([23.3, -15.16632, 31.53253], [23.3, -12.74663, 29.65698]);
    let path = [
        line([10.0, -20.0, 40.0], b),
        arc(b, [22.12842712474619, -19.41917886648559, 38.98253756192501], c),
        line(c, d),
        arc(d, [23.3, -14.143012729031701, 30.35410124499375], e),
        line(e, [23.3, -10.04561, 28.91908]),
    ];
    for (part, length) in [(&path[..], 27.274_781_344), (&path[2..4], 8.891_597_292)] {
        let mut s = crate::session();
        let mut script = vec![json!({"command": "sketch.create3d", "params": {"name": "Path"}})];
        script.extend(part.iter().cloned());
        script.push(json!({"command": "sketch.finish", "params": {}}));
        let wires: Vec<String> = (1..=part.len()).map(|i| format!("w{i}")).collect();
        script.push(json!({"command": "solid.pipe", "params": {"path_sketch": "Path", "path": wires, "diameter": "1.2 mm", "body_name": "Wire"}}));
        run(&mut s, Value::Array(script));
        let volume = measure(&s.model.state().bodies[0].body).unwrap().volume;
        let exact = std::f64::consts::PI * 0.36 * length;
        assert!((volume - exact).abs() < 1e-6 * exact, "{volume} vs {exact}");
        round_trips(&s);
    }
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

/// `step-folded-spline-offset-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI after
/// importing a STEP `OFFSET_SURFACE` of a parabolic B-spline arch (`R = 2.0`) offset past its
/// curvature (`d = -2.5`), which 0.69.0 imported as a folded 1-face sheet `P` (`1.13556 mm²`,
/// #33611). Opened now, the exchange pending version re-imports the embedded STEP blob, refuses
/// the folded offset, reports `P came out differently` while keeping the saved body, and records
/// the fold refusal on the import feature.
#[test]
fn a_folded_spline_offset_step_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-folded-spline-offset-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    let area = |s: &Session| {
        let body = &s.model.state().bodies[0].body;
        measure(body).unwrap().area
    };
    let saved = area(&opened);
    assert!((saved - 1.1355609533725548).abs() < 1e-5, "shown as 0.69.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert_eq!(opened.model.state().bodies.len(), 1, "kept as saved");
    assert!((area(&opened) - saved).abs() < 1e-6, "kept area matches saved");
    let import_id = opened.doc.features.iter().find(|f| f.name == "P").unwrap().id;
    let err = opened.model.result(import_id).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err.contains("fold") || err.contains("curvature"), "expected fold refusal on re-import, got: {err:?}");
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

/// #33773: `step-two-shapes-complex-inch-scaled-0.75.0.sc`, saved by SolidCraft 0.75.0
/// (`file.insert_step`, linked, then `solid.scale` of both bodies by 25.4). Its file writes the inch
/// as a complex instance and gives its 1.6 x 1.2 x 0.4 inch block twice, the second time as an
/// alternative shape. 0.75.0 made a body of each shape; a new read takes one. With the file
/// unchanged, Update Links leaves the design as it is: read anew, it would lose the second body,
/// which the scale works on. Once the file changed it is read anew, at its real size.
#[test]
fn update_links_leaves_both_shapes_of_a_0_75_0_inch_part_while_its_file_is_the_same() {
    let real = 1.6 * 1.2 * 0.4 * 25.4f64.det_powi(3);
    let near = |got: f64, want: f64| (got - want).abs() < 1e-9 * want;
    let dir = tempfile::tempdir().unwrap();
    let (path, step_path) = (dir.path().join("scaled.sc"), dir.path().join("two-shapes.step"));
    let fixture = "src/tests/fixtures/step-two-shapes-complex-inch-scaled-0.75.0.sc";
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(fixture), &path).unwrap();
    let open = || {
        solidcraft_kernel::forget_recent_step_imports();
        let mut s = crate::session();
        s.execute("doc.open", &json!({"path": path})).unwrap();
        s
    };
    let volumes = |s: &mut Session| -> Vec<(String, f64)> {
        let m = s.execute("inspect.measure", &json!({})).unwrap();
        m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().into(), b["volume_mm3"].as_f64().unwrap())).collect()
    };
    let text = open()
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            solidcraft_engine::doc::FeatureKind::Import { step, .. } => Some(step.to_string()),
            _ => None,
        })
        .unwrap();
    assert!(text.contains("'alternative shape representation'"), "{text}");

    std::fs::write(&step_path, &text).unwrap();
    let mut s = open();
    for again in 0..2 {
        let updated = s.execute("component.update_links", &json!({})).unwrap();
        assert_eq!(updated["updated"], json!([]), "{again}: {updated}");
        assert!(updated["warnings"].to_string().contains("left at the size it was saved with"), "{again}: {updated}");
        s.execute("timeline.compute_all", &json!({})).unwrap();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{again}");
        let bodies = volumes(&mut s);
        assert_eq!(bodies.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Block", "Block (2)"]);
        assert!(bodies.iter().all(|(_, volume)| near(*volume, real)), "{again}: {bodies:?}");
    }

    std::fs::write(&step_path, text.replacen("DATA;", "DATA;\n#99100=DIRECTION('',(1.,0.,0.));", 1)).unwrap();
    let mut s = open();
    let updated = s.execute("component.update_links", &json!({})).unwrap();
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    assert!(updated["warnings"].to_string().contains("take out a scale"), "{updated}");
    let bodies = volumes(&mut s);
    assert!(matches!(bodies.as_slice(), [(_, volume)] if near(*volume, real)), "{bodies:?}");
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
/// Where the kernel closes it, it has the other two sides too: a solid of seven faces, by the same
/// sum 58.32 mm² more, moved by less than 0.7 mm times the 6 x 7.2 mm of edges now ending there.
/// Its volume is then at most the exact box's, 9 x 7.2 x 3.6 - 2.25 pi x 3.6 = 207.833 mm³, and at
/// least that of a box whose walls run straight to the two moved corners, (8.350, -0.260) at the top
/// and (8.527, 6.684) at the bottom: 3.6 (63.6285 + 4 x 62.2284 + 60.7751) / 6 less the hole, 198.543.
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
                let closed = b["closed"].as_bool().unwrap();
                assert_eq!(b["faces"].as_u64(), Some(if closed { 7 } else { 5 }), "{file} {when}: {m}");
                let (exact, edges) = if closed { (exact + 9.0 * 3.6 + 7.2 * 3.6, 6.0) } else { (exact, 4.0) };
                let area = b["area_mm2"].as_f64().unwrap_or_else(|| panic!("{file} {when}: {m}"));
                assert!((area - exact).abs() < 0.7 * edges * 7.2, "{file} {when}: {area} vs {exact}");
                if closed {
                    let volume = b["volume_mm3"].as_f64().unwrap_or_else(|| panic!("{file} {when}: {m}"));
                    assert!((198.54..207.84).contains(&volume), "{file} {when}: {volume}");
                }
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

/// #33611 review: a STEP solid topped by an `OFFSET_SURFACE` of a bicubic B-spline with a gentle
/// crown and a sharp boss at (30, 20) (`z = -(x - 20)^2 / 160 + 3 exp(-((x - 30)^2 + (y - 20)^2)
/// / 12.5)`, offset -3 mm) must import closed with its true volume when a round hole or an
/// L-shaped outline removes the boss, while refusing the offset face when the boss lies inside
/// the face.
#[test]
fn step_offset_spline_with_hole_or_l_outline_around_bend_imports_with_true_volume() {
    use std::f64::consts::TAU;

    // 40 x 30 mm bicubic spline with 2 mm spans and control points at the Greville abscissae.
    let u_knots: Vec<f64> = [0.0, 0.0, 0.0].into_iter().chain((0..=20).map(|i| 2.0 * i as f64)).chain([40.0, 40.0, 40.0]).collect();
    let v_knots: Vec<f64> = [0.0, 0.0, 0.0].into_iter().chain((0..=15).map(|i| 2.0 * i as f64)).chain([30.0, 30.0, 30.0]).collect();
    let greville = |ks: &[f64]| -> Vec<f64> { (0..ks.len() - 4).map(|i| (ks[i + 1] + ks[i + 2] + ks[i + 3]) / 3.0).collect() };
    let gx = greville(&u_knots);
    let gy = greville(&v_knots);
    let ctrl_z: Vec<Vec<f64>> = gx
        .iter()
        .map(|&x| {
            gy.iter()
                .map(|&y| {
                    let (dx, dy) = (x - 30.0, y - 20.0);
                    -(x - 20.0) * (x - 20.0) / 160.0 + 3.0 * (-(dx * dx + dy * dy) / 12.5).det_exp()
                })
                .collect()
        })
        .collect();

    // Cubic B-spline basis values and first derivatives on a clamped knot vector.
    let basis = |ks: &[f64], n: usize, t: f64| -> (usize, [f64; 4], [f64; 4]) {
        let mut span = 3usize;
        while span + 1 < n && t >= ks[span + 1] {
            span += 1;
        }
        let mut b = [[0.0_f64; 4]; 4];
        b[0][0] = 1.0;
        for p in 1..=3 {
            for r in 0..=p {
                let mut val = 0.0;
                if r < p {
                    let denom = ks[span + 1 + r] - ks[span + 1 + r - p];
                    if denom > 0.0 {
                        val += ((ks[span + 1 + r] - t) / denom) * b[p - 1][r];
                    }
                }
                if r > 0 {
                    let denom = ks[span + r] - ks[span + r - p];
                    if denom > 0.0 {
                        val += ((t - ks[span + r - p]) / denom) * b[p - 1][r - 1];
                    }
                }
                b[p][r] = val;
            }
        }
        let mut d = [0.0_f64; 4];
        for r in 0..=3 {
            if r < 3 {
                let denom = ks[span + 1 + r] - ks[span + r - 2];
                if denom > 0.0 {
                    d[r] -= 3.0 * b[2][r] / denom;
                }
            }
            if r > 0 {
                let denom = ks[span + r] - ks[span + r - 3];
                if denom > 0.0 {
                    d[r] += 3.0 * b[2][r - 1] / denom;
                }
            }
        }
        (span, b[3], d)
    };

    let d_off = -3.0_f64;
    let z_bot = -6.0_f64;

    let offset_pt = |u: f64, v: f64| -> [f64; 3] {
        let (su, bu, du) = basis(&u_knots, gx.len(), u);
        let (sv, bv, dv) = basis(&v_knots, gy.len(), v);
        let (mut z, mut zu, mut zv) = (0.0, 0.0, 0.0);
        for a in 0..4 {
            for b in 0..4 {
                let cz = ctrl_z[su - 3 + a][sv - 3 + b];
                z += bu[a] * bv[b] * cz;
                zu += du[a] * bv[b] * cz;
                zv += bu[a] * dv[b] * cz;
            }
        }
        let nlen = (zu * zu + zv * zv + 1.0).sqrt();
        [u + d_off * (-zu / nlen), v + d_off * (-zv / nlen), z + d_off * (1.0 / nlen)]
    };

    // High-order numerical volume integral of `(z_off - z_bot) * det(d(x_off, y_off)/d(u, v))`.
    let integrate_volume = |inside: &dyn Fn(f64, f64) -> bool| -> f64 {
        let (nu, nv) = (180usize, 130usize);
        let (u0, u1, v0, v1) = (2.0, 38.0, 2.0, 28.0);
        let (du, dv) = ((u1 - u0) / nu as f64, (v1 - v0) / nv as f64);
        let h = 1e-4;
        let mut vol = 0.0;
        for i in 0..nu {
            let u = u0 + (i as f64 + 0.5) * du;
            for j in 0..nv {
                let v = v0 + (j as f64 + 0.5) * dv;
                if !inside(u, v) {
                    continue;
                }
                let p = offset_pt(u, v);
                let pu0 = offset_pt(u - h, v);
                let pu1 = offset_pt(u + h, v);
                let pv0 = offset_pt(u, v - h);
                let pv1 = offset_pt(u, v + h);
                let dxdu = (pu1[0] - pu0[0]) / (2.0 * h);
                let dydu = (pu1[1] - pu0[1]) / (2.0 * h);
                let dxdv = (pv1[0] - pv0[0]) / (2.0 * h);
                let dydv = (pv1[1] - pv0[1]) / (2.0 * h);
                let jac = dxdu * dydv - dydu * dxdv;
                vol += (p[2] - z_bot) * jac * du * dv;
            }
        }
        vol
    };

    // Interpolate `pts` (m+1 points) with a clamped cubic B-spline on uniform knots 0..=m,
    // using 3-point quadratic end tangents at t = 0 and t = m.
    let fit_cubic = |pts: &[[f64; 3]]| -> (Vec<[f64; 3]>, Vec<usize>, Vec<f64>) {
        let m = pts.len() - 1;
        let mut cpts = vec![[0.0; 3]; m + 3];
        for axis in 0..3 {
            let mut ks = vec![0.0; 4];
            for k in 1..m {
                ks.push(k as f64);
            }
            ks.extend([m as f64; 4]);
            let n = m + 3;
            let mut mat = vec![vec![0.0_f64; n]; n];
            let mut rhs = vec![0.0_f64; n];
            mat[0][0] = 1.0;
            rhs[0] = pts[0][axis];
            mat[n - 1][n - 1] = 1.0;
            rhs[n - 1] = pts[m][axis];
            // End-tangent rows: C'(0) = 3 * (d[1] - d[0]) = (-3 p[0] + 4 p[1] - p[2]) / 2.
            mat[1][0] = -3.0;
            mat[1][1] = 3.0;
            rhs[1] = 0.5 * (-3.0 * pts[0][axis] + 4.0 * pts[1][axis] - pts[2][axis]);
            mat[n - 2][n - 2] = -3.0;
            mat[n - 2][n - 1] = 3.0;
            rhs[n - 2] = 0.5 * (pts[m - 2][axis] - 4.0 * pts[m - 1][axis] + 3.0 * pts[m][axis]);
            for i in 1..m {
                let (sp, b, _) = basis(&ks, n, i as f64);
                for a in 0..4 {
                    mat[i + 1][sp - 3 + a] = b[a];
                }
                rhs[i + 1] = pts[i][axis];
            }
            // Gaussian elimination with partial pivoting (n <= 40).
            for col in 0..n {
                let mut piv = col;
                for r in (col + 1)..n {
                    if mat[r][col].abs() > mat[piv][col].abs() {
                        piv = r;
                    }
                }
                mat.swap(col, piv);
                rhs.swap(col, piv);
                let diag = mat[col][col];
                let piv_row = mat[col].clone();
                for r in (col + 1)..n {
                    let f = mat[r][col] / diag;
                    if f == 0.0 {
                        continue;
                    }
                    for (dst, &src) in mat[r][col..n].iter_mut().zip(&piv_row[col..n]) {
                        *dst -= f * src;
                    }
                    rhs[r] -= f * rhs[col];
                }
            }
            let mut sol = vec![0.0_f64; n];
            for r in (0..n).rev() {
                let mut s = rhs[r];
                for c in (r + 1)..n {
                    s -= mat[r][c] * sol[c];
                }
                sol[r] = s / mat[r][r];
                cpts[r][axis] = sol[r];
            }
        }
        let mut mults = vec![4usize];
        mults.extend(std::iter::repeat_n(1usize, m - 1));
        mults.push(4);
        let vals: Vec<f64> = (0..=m).map(|k| k as f64).collect();
        (cpts, mults, vals)
    };

    // Build a closed STEP MANIFOLD_SOLID_BREP from an outer UV loop (CCW) and optional hole UV loops (CW).
    // Each loop is a list of edges, each edge given as a list of (u, v) samples (len >= 4).
    let build_step = |outer_edges: &[Vec<(f64, f64)>], hole_edges: &[Vec<(f64, f64)>]| -> String {
        let mut lines = Vec::new();
        let mut next_id = 100usize;
        let mut push = |body: String| -> usize {
            let id = next_id;
            next_id += 1;
            lines.push(format!("#{id}={body};"));
            id
        };

        // Base bicubic B-spline surface + OFFSET_SURFACE(d = -3).
        let mut grid = Vec::new();
        for (ix, &x) in gx.iter().enumerate() {
            let mut row = Vec::new();
            for (iy, &y) in gy.iter().enumerate() {
                let pid = push(format!("CARTESIAN_POINT('',({x:.10},{y:.10},{:.10}))", ctrl_z[ix][iy]));
                row.push(format!("#{pid}"));
            }
            grid.push(format!("({})", row.join(",")));
        }
        let u_mults = std::iter::once("4").chain(std::iter::repeat_n("1", 19)).chain(std::iter::once("4")).collect::<Vec<_>>().join(",");
        let v_mults = std::iter::once("4").chain(std::iter::repeat_n("1", 14)).chain(std::iter::once("4")).collect::<Vec<_>>().join(",");
        let u_vals = (0..=20).map(|i| format!("{:.1}", 2.0 * i as f64)).collect::<Vec<_>>().join(",");
        let v_vals = (0..=15).map(|i| format!("{:.1}", 2.0 * i as f64)).collect::<Vec<_>>().join(",");
        let base_srf = push(format!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,({u_mults}),({v_mults}),({u_vals}),({v_vals}),.UNSPECIFIED.)",
            grid.join(",")
        ));
        let top_srf = push(format!("OFFSET_SURFACE('',#{base_srf},{d_off:.10},.F.)"));

        // Bottom plane at z = z_bot (normal +z; face uses same_sense = .F. so outward is -z).
        let bp = push(format!("CARTESIAN_POINT('',(0.,0.,{z_bot:.10}))"));
        let bz = push("DIRECTION('',(0.,0.,1.))".to_string());
        let bx = push("DIRECTION('',(1.,0.,0.))".to_string());
        let bpl = push(format!("AXIS2_PLACEMENT_3D('',#{bp},#{bz},#{bx})"));
        let bot_srf = push(format!("PLANE('',#{bpl})"));

        let down_dir = push("DIRECTION('',(0.,0.,-1.))".to_string());
        let down_vec = push(format!("VECTOR('',#{down_dir},1.)"));

        let mut faces = Vec::new();
        let add_spline_curve = |push: &mut dyn FnMut(String) -> usize, pts: &[[f64; 3]]| -> usize {
            let (cpts, mults, vals) = fit_cubic(pts);
            let pids: Vec<String> =
                cpts.iter().map(|p| format!("#{}", push(format!("CARTESIAN_POINT('',({:.10},{:.10},{:.10}))", p[0], p[1], p[2])))).collect();
            let ms: Vec<String> = mults.iter().map(ToString::to_string).collect();
            let vs: Vec<String> = vals.iter().map(|v| format!("{v:.1}")).collect();
            push(format!(
                "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)",
                pids.join(","),
                ms.join(","),
                vs.join(",")
            ))
        };

        let mut build_loop = |edges_uv: &[Vec<(f64, f64)>]| -> (Vec<usize>, Vec<usize>) {
            let ne = edges_uv.len();
            let top_pts: Vec<Vec<[f64; 3]>> = edges_uv.iter().map(|e| e.iter().map(|&(u, v)| offset_pt(u, v)).collect()).collect();
            let top_vs: Vec<usize> = top_pts
                .iter()
                .map(|ep| {
                    let p = ep[0];
                    let cp = push(format!("CARTESIAN_POINT('',({:.10},{:.10},{:.10}))", p[0], p[1], p[2]));
                    push(format!("VERTEX_POINT('',#{cp})"))
                })
                .collect();
            let bot_vs: Vec<usize> = top_pts
                .iter()
                .map(|ep| {
                    let p = ep[0];
                    let cp = push(format!("CARTESIAN_POINT('',({:.10},{:.10},{z_bot:.10}))", p[0], p[1]));
                    push(format!("VERTEX_POINT('',#{cp})"))
                })
                .collect();
            let vert_es: Vec<usize> = (0..ne)
                .map(|i| {
                    let p = top_pts[i][0];
                    let cp = push(format!("CARTESIAN_POINT('',({:.10},{:.10},{:.10}))", p[0], p[1], p[2]));
                    let ln = push(format!("LINE('',#{cp},#{down_vec})"));
                    push(format!("EDGE_CURVE('',#{},#{},#{ln},.T.)", top_vs[i], bot_vs[i]))
                })
                .collect();
            let mut top_oes = Vec::new();
            let mut bot_oes = Vec::new();
            for i in 0..ne {
                let next = (i + 1) % ne;
                let tc = add_spline_curve(&mut push, &top_pts[i]);
                let te = push(format!("EDGE_CURVE('',#{},#{},#{tc},.T.)", top_vs[i], top_vs[next]));
                let bpts: Vec<[f64; 3]> = top_pts[i].iter().map(|p| [p[0], p[1], z_bot]).collect();
                let bc = add_spline_curve(&mut push, &bpts);
                let be = push(format!("EDGE_CURVE('',#{},#{},#{bc},.T.)", bot_vs[i], bot_vs[next]));

                // Side wall extruded downward along (0, 0, -1) from `tc`.
                let wsrf = push(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{tc},#{down_vec})"));
                let oe0 = push(format!("ORIENTED_EDGE('',*,*,#{te},.T.)"));
                let oe1 = push(format!("ORIENTED_EDGE('',*,*,#{},.T.)", vert_es[next]));
                let oe2 = push(format!("ORIENTED_EDGE('',*,*,#{be},.F.)"));
                let oe3 = push(format!("ORIENTED_EDGE('',*,*,#{},.F.)", vert_es[i]));
                let el = push(format!("EDGE_LOOP('',(#{oe0},#{oe1},#{oe2},#{oe3}))"));
                let fb = push(format!("FACE_OUTER_BOUND('',#{el},.T.)"));
                let af = push(format!("ADVANCED_FACE('',(#{fb}),#{wsrf},.T.)"));
                faces.push(af);

                top_oes.push(push(format!("ORIENTED_EDGE('',*,*,#{te},.T.)")));
                bot_oes.push(push(format!("ORIENTED_EDGE('',*,*,#{be},.F.)")));
            }
            (top_oes, bot_oes)
        };

        let (top_outer, bot_outer) = build_loop(outer_edges);
        let hole_loops = (!hole_edges.is_empty()).then(|| build_loop(hole_edges));
        drop(build_loop);
        let top_outer_loop = push(format!("EDGE_LOOP('',({}))", top_outer.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",")));
        let top_outer_fb = push(format!("FACE_OUTER_BOUND('',#{top_outer_loop},.T.)"));
        let bot_outer_loop = push(format!("EDGE_LOOP('',({}))", bot_outer.iter().rev().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",")));
        let bot_outer_fb = push(format!("FACE_OUTER_BOUND('',#{bot_outer_loop},.T.)"));

        let mut top_bounds = vec![format!("#{top_outer_fb}")];
        let mut bot_bounds = vec![format!("#{bot_outer_fb}")];
        if let Some((top_hole, bot_hole)) = hole_loops {
            let thl = push(format!("EDGE_LOOP('',({}))", top_hole.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",")));
            let thb = push(format!("FACE_BOUND('',#{thl},.T.)"));
            let bhl = push(format!("EDGE_LOOP('',({}))", bot_hole.iter().rev().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",")));
            let bhb = push(format!("FACE_BOUND('',#{bhl},.T.)"));
            top_bounds.push(format!("#{thb}"));
            bot_bounds.push(format!("#{bhb}"));
        }
        faces.push(push(format!("ADVANCED_FACE('',({}),#{top_srf},.T.)", top_bounds.join(","))));
        faces.push(push(format!("ADVANCED_FACE('',({}),#{bot_srf},.F.)", bot_bounds.join(","))));

        let shell = push(format!("CLOSED_SHELL('',({}))", faces.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",")));
        let brep = push(format!("MANIFOLD_SOLID_BREP('part',#{shell})"));
        let ctx = push(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#10))GLOBAL_UNIT_ASSIGNED_CONTEXT((#11,#12,#13))REPRESENTATION_CONTEXT('',''))"
                .to_string(),
        );
        let _rep = push(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{brep}),#{ctx})"));

        format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t.step','2026-12-25',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n\
#10=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-4),#11,'distance_accuracy_value','');\n\
#11=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
#12=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n\
#13=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n\
{}\nENDSEC;\nEND-ISO-10303-21;\n",
            lines.join("\n")
        )
    };

    let sample_seg = |a: (f64, f64), b: (f64, f64), m: usize| -> Vec<(f64, f64)> {
        (0..=m).map(|k| (a.0 + (b.0 - a.0) * k as f64 / m as f64, a.1 + (b.1 - a.1) * k as f64 / m as f64)).collect()
    };
    let poly_edges = |corners: &[(f64, f64)]| -> Vec<Vec<(f64, f64)>> {
        (0..corners.len()).map(|i| sample_seg(corners[i], corners[(i + 1) % corners.len()], 48)).collect()
    };

    // 1. Round hole of radius 7 at (30, 20) removes the boss: imports closed with true volume.
    let rect_edges = poly_edges(&[(2.0, 2.0), (38.0, 2.0), (38.0, 28.0), (2.0, 28.0)]);
    let hole_arc = |a0: f64, a1: f64| -> Vec<(f64, f64)> {
        (0..=48)
            .map(|k| {
                let th = a0 + (a1 - a0) * k as f64 / 48.0;
                (30.0 + 7.0 * th.det_cos(), 20.0 + 7.0 * th.det_sin())
            })
            .collect()
    };
    // CW in UV so the hole wall normal points into the hole.
    let hole_edges = vec![hole_arc(0.0, -0.5 * TAU), hole_arc(-0.5 * TAU, -TAU)];
    let hole_step = build_step(&rect_edges, &hole_edges);
    let hole_imp = step_import(&hole_step).expect("round hole import");
    assert_eq!(hole_imp.bodies.len(), 1, "{:?}", hole_imp.warnings);
    assert!(hole_imp.bodies[0].closed && hole_imp.warnings.is_empty(), "{:?}", hole_imp.warnings);
    let hole_vol = measure(&hole_imp.bodies[0].body).unwrap().volume;
    let hole_true = integrate_volume(&|u, v| (u - 30.0) * (u - 30.0) + (v - 20.0) * (v - 20.0) >= 49.0);
    assert!((hole_vol - hole_true).abs() < 0.005 * hole_true, "round hole vol {hole_vol} vs true {hole_true}");

    // 2. L-shaped outline leaving the boss out: imports closed with true volume.
    let l_edges = poly_edges(&[(2.0, 2.0), (38.0, 2.0), (38.0, 12.0), (22.0, 12.0), (22.0, 28.0), (2.0, 28.0)]);
    let l_step = build_step(&l_edges, &[]);
    let l_imp = step_import(&l_step).expect("L-shape import");
    assert_eq!(l_imp.bodies.len(), 1, "{:?}", l_imp.warnings);
    assert!(l_imp.bodies[0].closed && l_imp.warnings.is_empty(), "{:?}", l_imp.warnings);
    let l_vol = measure(&l_imp.bodies[0].body).unwrap().volume;
    let l_true = integrate_volume(&|u, v| !(u > 22.0 && v > 12.0));
    assert!((l_vol - l_true).abs() < 0.005 * l_true, "L-shape vol {l_vol} vs true {l_true}");

    // 3. Full untrimmed rectangle covering the boss: offset face folds and must be refused.
    let full_step = build_step(&rect_edges, &[]);
    let full_imp = step_import(&full_step).expect("full rect import returns open shell with warning");
    assert!(!full_imp.bodies.iter().any(|b| b.closed), "folded offset solid must not import closed: {:?}", full_imp.warnings);
    let warns = full_imp.warnings.join(" ");
    assert!(warns.contains("fold") || warns.contains("curvature"), "expected fold refusal warning, got: {warns:?}");
}
