//! STEP export regressions found by round-tripping the robustness designs: faces the writer
//! merges must keep their whole surface, so the body reads back as the same solid.

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_kernel::{measure, step_export, step_import};
use solidcraft_math::det::DetMath;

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

/// The volume of each body of `s`, by its name.
fn volumes(s: &Session) -> std::collections::BTreeMap<String, f64> {
    s.model.state().bodies.iter().map(|b| (b.name.clone(), measure(&b.body).unwrap().volume)).collect()
}

fn are(got: &std::collections::BTreeMap<String, f64>, want: &[(&str, f64)]) -> bool {
    got.len() == want.len() && want.iter().all(|(name, v)| got.get(*name).is_some_and(|g| (g - v).abs() < 1e-6))
}

/// Behaviour decision 177 (APP-91, APP-92): cubes of 2, 3, 4 and 5 mm. In `laminate_cubes.step` they are a
/// plate (2), a ply P1 with a shape of its own that no product places (3), a rib (4) and a ply P2 (5)
/// drawn as an aspect and related to the plate's shape, by which it is placed with the plate; in `alternative_shape_cubes.step` a block (2 mm), an alternative shape of it
/// (3 mm), which the file has before the main one, and a rib (4 mm). A design saved before keeps
/// every one of them under its name, whole, read as one body and with bodies skipped, and the chamfer on
/// the 3 mm cube (1 mm on a 3 mm edge: 1.5 mm³) stays on it. It is built from its STEP text here, again
/// after a save. A new import of the same file has the parts alone and says what it left out.
#[test]
fn a_saved_import_keeps_its_plies_and_alternative_shapes_and_a_new_one_has_none() {
    use solidcraft_engine::doc::{Document, FeatureKind};
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    let laminate: &[(&str, f64)] = &[("Plate", 8.0), ("P2", 125.0), ("Rib", 64.0), ("P1", 27.0)];
    let alternative: &[(&str, f64)] = &[("Other", 27.0), ("Block", 8.0), ("Rib", 64.0)];
    for (file, saved, cut, new, said) in [
        ("laminate_cubes.step", laminate, "P1", vec![("Plate", 8.0), ("Rib", 64.0)], "laminate"),
        ("alternative_shape_cubes.step", alternative, "Other", vec![("Block", 8.0), ("Rib", 64.0)], "alternative shapes"),
    ] {
        let text = std::fs::read_to_string(fixtures.join(file)).unwrap();
        // As a version before the mark saved it: the bodies' names in the order it read them.
        let design = |skip: Vec<u64>, body_index: Option<usize>, chamfer: bool| {
            let mut doc = Document::new("Saved");
            let kind = FeatureKind::Import { file: file.into(), step: text.as_str().into(), components: Vec::new(), skip, records: None, body_index };
            let id = doc.add_feature(kind, None).unwrap();
            let f = doc.feature_mut(id).unwrap();
            f.main_shapes_only = false;
            f.construction_left_out = false;
            f.body_names = match body_index {
                Some(i) => vec![saved[i].0.to_string()],
                None => saved.iter().map(|(n, _)| n.to_string()).collect(),
            };
            let mut s = Session::new(doc);
            s.refresh();
            if chamfer {
                s.execute("solid.chamfer", &json!({"edges": [[11.5, 0, 3]], "distance": 1, "body": cut})).unwrap();
            }
            let json = s.doc.to_json();
            assert!(!json.contains("main_shapes_only") && !json.contains("construction_left_out"));
            solidcraft_kernel::forget_recent_step_imports();
            let mut s = Session::new(Document::from_json(&json).unwrap());
            s.refresh();
            for r in &s.model.results {
                assert!(r.error.is_none(), "{file}: {:?}", r.error);
            }
            volumes(&s)
        };
        let whole = design(Vec::new(), None, true);
        let want: Vec<(&str, f64)> = saved.iter().map(|&(n, v)| (n, if n == cut { v - 1.5 } else { v })).collect();
        assert!(are(&whole, &want), "{file}: {whole:?}");
        let skipped = design(vec![0, 1], None, false);
        assert!(are(&skipped, &saved[2..]), "{file}, two skipped: {skipped:?}");
        for (i, one) in saved.iter().enumerate() {
            let got = design(Vec::new(), Some(i), false);
            assert!(are(&got, &[*one]), "{file}, body {i}: {got:?}");
        }
        let mut s = crate::session();
        let reply = s.execute("file.insert_step", &json!({"path": fixtures.join(file)})).unwrap();
        assert!(are(&volumes(&s), &new), "{file}: {:?}", volumes(&s));
        assert!(reply.to_string().contains(said), "{file}: {reply}");
        assert!(s.doc.features.iter().any(|f| f.main_shapes_only), "{file}: marked as read so");
        // Copied within a design, or saved and opened, it is still a new import.
        solidcraft_kernel::forget_recent_step_imports();
        let mut again = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        again.refresh();
        assert!(are(&volumes(&again), &new), "{file}, opened again: {:?}", volumes(&again));
    }
}

/// Behaviour decision 186 (scx PF8881): in `construction_cubes.step` a block (a cube of 2 mm), a datum solid (3 mm)
/// that is construction geometry of it, before it in the file, and a rib (4 mm). A design saved by round 42 or 43
/// says `main_shapes_only` and nothing of construction geometry: the datum is a body in its old place, so the
/// chamfer on it (1 mm on a 3 mm edge: 1.5 mm³), skipped bodies and a `body_index` stay on the bodies they
/// had. A new import has the block and the rib and says what it left out, opened again too.
#[test]
fn a_saved_import_keeps_its_construction_bodies_and_a_new_one_has_none() {
    use solidcraft_engine::doc::{Document, FeatureKind};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/construction_cubes.step");
    let text = std::fs::read_to_string(&path).unwrap();
    let saved: &[(&str, f64)] = &[("Datum", 27.0), ("Block", 8.0), ("Rib", 64.0)];
    let design = |skip: Vec<u64>, body_index: Option<usize>, chamfer: bool| {
        let mut doc = Document::new("Saved");
        let kind = FeatureKind::Import { file: "a.step".into(), step: text.as_str().into(), components: Vec::new(), skip, records: None, body_index };
        let id = doc.add_feature(kind, None).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.construction_left_out = false;
        f.body_names = match body_index {
            Some(i) => vec![saved[i].0.to_string()],
            None => saved.iter().map(|(n, _)| n.to_string()).collect(),
        };
        let mut s = Session::new(doc);
        s.refresh();
        if chamfer {
            s.execute("solid.chamfer", &json!({"edges": [[11.5, 0, 3]], "distance": 1, "body": "Datum"})).unwrap();
        }
        let json = s.doc.to_json();
        assert!(json.contains("main_shapes_only") && !json.contains("construction_left_out"));
        solidcraft_kernel::forget_recent_step_imports();
        let mut s = Session::new(Document::from_json(&json).unwrap());
        s.refresh();
        for r in &s.model.results {
            assert!(r.error.is_none(), "{:?}", r.error);
        }
        volumes(&s)
    };
    let whole = design(Vec::new(), None, true);
    assert!(are(&whole, &[("Datum", 25.5), ("Block", 8.0), ("Rib", 64.0)]), "{whole:?}");
    let skipped = design(vec![0, 1], None, false);
    assert!(are(&skipped, &saved[2..]), "two skipped: {skipped:?}");
    for (i, one) in saved.iter().enumerate() {
        let got = design(Vec::new(), Some(i), false);
        assert!(are(&got, &[*one]), "body {i}: {got:?}");
    }
    let mut s = crate::session();
    let reply = s.execute("file.insert_step", &json!({"path": path})).unwrap();
    let new = [("Block", 8.0), ("Rib", 64.0)];
    assert!(are(&volumes(&s), &new), "{:?}", volumes(&s));
    assert!(reply.to_string().contains("construction geometry"), "{reply}");
    solidcraft_kernel::forget_recent_step_imports();
    let mut again = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    again.refresh();
    assert!(are(&volumes(&again), &new), "opened again: {:?}", volumes(&again));
}

/// `text` (a STEP file) inserted in an empty design, and what the import said.
fn inserted(dir: &std::path::Path, text: &str) -> (Session, String) {
    let file = dir.join("part.step");
    std::fs::write(&file, text).unwrap();
    let mut s = crate::session();
    let said = s.execute("file.insert_step", &json!({"path": file, "link": false})).unwrap()["warnings"].to_string();
    (s, said)
}

/// The one body of `s` packaged without its history comes back in the opened package as the same
/// B-rep: the same faces, edges and vertices, where they were.
fn packages_flat_as_it_is(s: &mut Session, dir: &std::path::Path) {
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
}

/// Save as Package without history, of imported bodies the kernel's check fails (#37071). Each was
/// refused: they were kept as STEP, which does not bring them back as they are.
///
/// The stepped block without one of its faces, one vertex 1 µm above its edges' ends: an open body
/// whose faces the STEP round trip makes otherwise ("does not come back the same"). The torus with
/// one of its two faces turned over: solidcore could not measure it ("nonpositive mass or volume").
///
/// Test change (r45): decision 153. The package's import had to say "needs repair", the mark of a part
/// the kernel cannot model on. Neither is one here. The block's vertex is read at the accuracy it
/// has, 1e-3 mm; the torus, whose turned face and its neighbour lie on one side of the edge they
/// share, bounds no solid and comes in as surfaces instead of as a solid no one can measure. So the
/// import must say each of these where it happens, and both must be surfaces, which the package
/// keeps as they are.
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
    let (mut s, said) = inserted(&dir, &open);
    assert!(s.model.state().bodies[0].body.is_surface(), "the block is open");
    assert!(said.contains("1 vertices lie off their edges' ends, by up to 1.000e-3 mm") && said.contains("imported as surfaces"), "{said}");
    packages_flat_as_it_is(&mut s, &dir);

    let torus = include_str!("../../../tests/step-regressions/torus_patch_and_rest.step");
    let (mut s, said) = inserted(&dir, &edited(torus, &[("ADVANCED_FACE('',(#76),#70,.T.)", "ADVANCED_FACE('',(#76),#70,.F.)")]));
    assert!(s.model.state().bodies[0].body.is_surface(), "the torus bounds no solid");
    assert!(said.contains("imported as surfaces: faces #77 and #66 lie on one side of an edge they share"), "{said}");
    packages_flat_as_it_is(&mut s, &dir);

    let _ = std::fs::remove_dir_all(&dir);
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
    let (mut s, _) = inserted(dir.path(), &open);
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
