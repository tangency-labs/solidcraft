//! Large STEP imports (#883): the file's text is held once however many undo states share
//! it, and an import cancelled from another thread stops and keeps nothing.

use std::sync::Arc;

use solidcraft_derive::json;
use solidcraft_doc::{FeatureKind, progress::Progress};

use crate::*;

#[cfg(feature = "solidcore")]
fn step_file(name: &str, count: usize) -> String {
    let bodies: Vec<_> = (0..count)
        .map(|i| {
            let at = solidcraft_kernel::api::record::Vec3::new((i % 32) as f64 * 12.0, (i / 32) as f64 * 12.0, 0.0);
            solidcraft_kernel::box_solid(at, at + solidcraft_kernel::api::record::Vec3::new(10.0, 10.0, 10.0)).unwrap()
        })
        .collect();
    let text = solidcraft_kernel::step_export(&bodies.iter().collect::<Vec<_>>(), name).unwrap();
    let path = std::env::temp_dir().join(format!("solidcraft-883-{}-{name}.step", std::process::id()));
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().to_string()
}

/// Cancel `progress` from another thread as soon as it reports work (a file being read). Joined,
/// it fails the test when no work came within a minute, instead of waiting for ever: an
/// evaluation that reads nothing never reports any.
fn cancel_once_working(progress: &Arc<Progress>) -> std::thread::JoinHandle<()> {
    let progress = progress.clone();
    std::thread::spawn(move || {
        let began = std::time::Instant::now();
        while progress.work().is_none() {
            assert!(began.elapsed() < std::time::Duration::from_secs(60), "nothing was read within a minute: there was nothing to cancel");
            std::thread::yield_now();
        }
        progress.cancel();
    })
}

fn step_text(s: &Session) -> Arc<str> {
    s.doc.features.iter().find_map(|f| if let FeatureKind::Import { step, .. } = &f.kind { Some(step.clone()) } else { None }).unwrap()
}

#[cfg(feature = "solidcore")]
/// Memory budget: 30 edits after a large import keep one copy of the STEP text, not 31.
#[test]
fn edits_after_a_large_import_share_one_copy_of_its_text() {
    let path = step_file("shared", 300);
    let mut s = Session::default();
    s.execute("file.insert_step", &json!({"path": path})).unwrap();
    let text = step_text(&s);
    assert!(text.len() > 500_000, "{} bytes", text.len());
    for i in 0..30 {
        s.execute("parameters.add", &json!({"name": format!("p{i}"), "expression": format!("{i} mm")})).unwrap();
    }
    assert!(s.undo.len() >= 30);
    for snap in &s.undo {
        for f in &snap.doc.features {
            if let FeatureKind::Import { step, .. } = &f.kind {
                assert!(Arc::ptr_eq(step, &text), "an undo state holds its own copy of the STEP text");
            }
        }
    }
    assert!(Arc::ptr_eq(&step_text(&s), &text));
    // Every Document clone (preview, scratch session) shares it too.
    let copy = (*s.doc).clone();
    assert!(copy.features.iter().any(|f| matches!(&f.kind, FeatureKind::Import { step, .. } if Arc::ptr_eq(step, &text))));
    let _ = std::fs::remove_file(path);
}

#[cfg(feature = "solidcore")]
#[test]
fn cancelled_import_stops_and_leaves_the_design_alone() {
    let path = step_file("cancelled", 300);
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let before = s.model.state().bodies.len();
    // Cancel from the window thread while the worker reads the file.
    let progress = Arc::new(Progress::default());
    let canceller = cancel_once_working(&progress);
    let r = solidcraft_doc::progress::watch(progress.clone(), || s.execute("file.insert_step", &json!({"path": path})));
    canceller.join().expect("the read was cancelled");
    let err = r.unwrap_err().to_string();
    assert!(err.contains("cancelled"), "{err}");
    assert_eq!(s.model.state().bodies.len(), before);
    assert!(!s.doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Import { .. })));
    let (_, done, total) = progress.work().unwrap();
    assert!(done < total, "stopped part way ({done} of {total})");
    let _ = std::fs::remove_file(path);
}

#[cfg(feature = "solidcore")]
/// A preview cancelled while it imports again (#7167) keeps no "cancelled" result: the scratch
/// session shares the evaluation cache with the design, which then evaluates the same inputs and
/// imports in full.
#[test]
fn a_cancelled_preview_import_leaves_no_failure_in_the_shared_cache() {
    let path = step_file("preview", 300);
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "first"})).unwrap();
    s.execute("file.insert_step", &json!({"path": path})).unwrap();
    let import = s.doc.features.iter().position(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
    // The model holds the import's read until what its check of the parts found is settled, and
    // an evaluation before then takes that read. Here the evaluation must read the file again, so
    // let the check end and settle it first.
    if let Some(checks) = s.model.results[import].import_report.as_ref().map(|r| r.checks.clone()) {
        checks.wait();
    }
    s.settle_import_checks();
    // Changing document units changes the shared evaluation context, forcing the import to
    // evaluate again on new inputs.
    let change_units = json!({"units": "in"});
    let mut scratch = s.scratch();
    let progress = Arc::new(Progress::default());
    let canceller = cancel_once_working(&progress);
    let _ = solidcraft_doc::progress::watch(progress.clone(), || scratch.execute("document.units", &change_units));
    canceller.join().expect("the read was cancelled");
    let (_, done, total) = progress.work().unwrap();
    assert!(done < total, "the preview's import stopped part way ({done} of {total})");
    s.execute("document.units", &change_units).unwrap();
    let result = &s.model.results[import];
    assert!(result.error.is_none() && !result.skipped, "the design imports in full: {:?}", result.error);
    let _ = std::fs::remove_file(path);
}

#[cfg(feature = "solidcore")]
/// A preview cancelled while the model still holds the import's read (its check of the parts not
/// settled yet) reads nothing again and leaves no failure in the shared cache: the design then
/// evaluates the same inputs in full. Once the check is settled, the read is let go.
#[test]
fn a_preview_cancelled_while_the_read_is_held_leaves_no_failure_in_the_shared_cache() {
    let path = step_file("preview-held", 300);
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "first"})).unwrap();
    // The check runs on after the import, as a large file's does in a window, whose insert does
    // not wait for it.
    s.set_answers_import_checks(false);
    let open = solidcraft_kernel::ImportChecks::hold_open_for_tests();
    s.execute("file.insert_step", &json!({"path": path})).unwrap();
    let import = s.doc.features.iter().position(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
    let checks = s.model.results[import].import_report.as_ref().map(|r| r.checks.clone()).expect("the import's check");
    assert!(checks.is_running());
    assert_eq!(s.model.held_import_reads(), 1, "the model holds the read while its check runs");
    let change_units = json!({"units": "in"});
    let mut scratch = s.scratch();
    let progress = Arc::new(Progress::default());
    progress.cancel();
    let _ = solidcraft_doc::progress::watch(progress.clone(), || scratch.execute("document.units", &change_units));
    drop(scratch);
    s.execute("document.units", &change_units).unwrap();
    let result = &s.model.results[import];
    assert!(result.error.is_none() && !result.skipped, "the design imports in full: {:?}", result.error);
    drop(open);
    assert!(checks.wait().is_some());
    s.settle_import_checks();
    assert_eq!(s.model.held_import_reads(), 0, "let go once its check is settled");
    let _ = std::fs::remove_file(path);
}

/// The file-size limits are process-wide: tests that read or change them take turns.
#[cfg(any(not(target_arch = "wasm32"), feature = "solidcore"))]
pub(crate) static FILE_LIMITS_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(feature = "solidcore")]
/// The largest files read (#4086). Over the default limits a STEP file, a design file and a glTF
/// file (#17446) are refused before anything is read, saying how to raise the limit; with the
/// limits raised (the preference, or `--max-file-size` for one run, which wins) the same reads go
/// ahead. A mesh file and a point cloud file follow the limit for STEP and import files
/// (#14548).
#[test]
fn raised_file_limits_let_larger_step_and_design_files_be_read() {
    use solidcraft_io::limits::{self, FileLimits, GB, Kind, MB};
    /// Puts the defaults back however the test ends.
    struct Defaults;
    impl Drop for Defaults {
        fn drop(&mut self) {
            let _ = limits::set_override(None);
            let _ = limits::set_preferred(FileLimits::DEFAULT);
        }
    }
    let _turn = FILE_LIMITS_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _defaults = Defaults;
    let dir = std::env::temp_dir().join(format!("solidcraft-4086-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Sparse files: nothing is written, and a refusal reads nothing either.
    let sparse = |name: &str, len: u64| {
        let path = dir.join(name);
        std::fs::File::create(&path).unwrap().set_len(len).unwrap();
        path.to_string_lossy().to_string()
    };
    let step = sparse("big.step", 512 * MB + 1);
    let design = sparse("big.solidcraft", 256 * MB + 1);
    let glb = sparse("big.glb", 512 * MB + 1);
    let igs = sparse("big.igs", 512 * MB + 1);
    // A mesh file and a point cloud file are read up to the same limit (#14548). The mesh file
    // that is read is an OBJ: an STL reader takes a sparse file for the ten million triangles
    // its length promises.
    let stl = sparse("big.stl", 512 * MB + 1);
    let obj = sparse("big.obj", 512 * MB + 1);
    let cloud = sparse("big.ply", 1024 * MB + 1);
    let mut s = Session::default();
    assert_eq!(limits::effective(), FileLimits::DEFAULT);
    for path in [&step, &design, &glb, &igs] {
        let error = s.execute("doc.open", &json!({"path": path})).unwrap_err().to_string();
        assert!(error.contains("too large") && error.contains("File size limits") && error.contains("--max-file-size"), "{error}");
    }
    // The mesh file and the point cloud file are refused the same way: before they are read, and
    // with the message that says how to raise the limit.
    let error = s.execute("file.insert_mesh", &json!({"path": stl})).unwrap_err().to_string();
    assert!(error.contains("too large") && error.contains("File size limits") && error.contains("--max-file-size"), "{error}");
    let error = s.execute("pointcloud.insert", &json!({"path": cloud})).unwrap_err().to_string();
    assert!(error.contains("too large") && error.contains("File size limits") && error.contains("--max-file-size"), "{error}");
    // The preference raises both limits; the design is now read (and refused only for not being one).
    limits::set_preferred(FileLimits { step: GB, design: GB }).unwrap();
    assert_eq!((limits::max_step_bytes(), limits::max_design_bytes()), (1 << 30, 1 << 30));
    // The STEP and IGES parsers' own caps follow, so they don't refuse what the size check let in (#13329, #20304).
    assert_eq!(solidcraft_kernel::step_max_bytes(), 1 << 30);
    assert_eq!(solidcraft_kernel::iges_max_bytes(), 1 << 30);
    assert!(limits::check(Kind::Step, 512 * MB + 1).is_ok());
    let error = s.execute("doc.open", &json!({"path": design})).unwrap_err().to_string();
    assert!(!error.contains("too large"), "{error}");
    let error = s.execute("doc.open", &json!({"path": igs})).unwrap_err().to_string();
    assert!(!error.contains("too large"), "{error}");
    // The glTF file follows the limit for STEP and import files: read, and refused only for not
    // being a glTF file.
    let error = s.execute("doc.open", &json!({"path": glb})).unwrap_err().to_string();
    assert!(!error.contains("too large"), "{error}");
    // A mesh file follows the same limit: read, and refused only for not holding a mesh.
    let error = s.execute("file.insert_mesh", &json!({"path": obj})).unwrap_err().to_string();
    assert!(!error.contains("too large"), "{error}");
    // A point cloud file follows the limit for import files too, and is never read under the
    // 1 GB it has always had (#14548).
    assert_eq!(limits::Kind::PointCloud.limit(), GB);
    // The flag overrides the preference for the run, and the ceiling holds for both.
    limits::set_override(Some(2 * GB)).unwrap();
    assert_eq!(limits::effective(), FileLimits { step: 2 * GB, design: 2 * GB });
    assert_eq!(limits::Kind::PointCloud.limit(), 2 * GB, "the flag raises the point cloud limit too");
    assert_eq!(solidcraft_kernel::step_max_bytes(), 2 << 30);
    assert_eq!(solidcraft_kernel::iges_max_bytes(), 2 << 30);
    assert!(limits::set_override(Some(16 * GB + 1)).is_err());
    assert!(limits::set_preferred(FileLimits { step: 17 * GB, design: GB }).is_err());
    assert_eq!(limits::preferred(), FileLimits { step: GB, design: GB }, "a refused value changes nothing");
    let _ = limits::set_override(None);
    let _ = limits::set_preferred(FileLimits::DEFAULT);
    assert_eq!(solidcraft_kernel::step_max_bytes(), 512 << 20, "the defaults put the parser's cap back");
    assert_eq!(solidcraft_kernel::iges_max_bytes(), 512 << 20, "the defaults put the IGES reader's cap back");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #26631: a DXF or SVG drawing over its fixed 64 MB limit is refused before it is read, inserted
/// or opened. The refusal names the file's size and that limit, and says that Largest file to
/// open and `--max-file-size` don't change it: they raise only the limits above.
#[test]
fn a_drawing_over_its_limit_is_refused_with_its_size_and_the_limit() {
    let dir = std::env::temp_dir().join(format!("solidcraft-26631-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Sparse files, one byte over the limit: nothing is written, and a refusal reads nothing.
    let over = solidcraft_io::MAX_DRAWING_BYTES as u64 + 1;
    let mut s = Session::default();
    for (cmd, name) in [("sketch.insert_dxf", "big.dxf"), ("sketch.insert_svg", "big.svg")] {
        let path = dir.join(name);
        std::fs::File::create(&path).unwrap().set_len(over).unwrap();
        let path = path.to_string_lossy().to_string();
        for (cmd, params) in [(cmd, json!({"path": path})), ("doc.open", json!({"path": path}))] {
            let error = s.execute(cmd, &params).unwrap_err().to_string();
            // 64 MiB and one byte is 65 MB as the limits round a size up; the limit is 64 MB.
            assert!(
                error.contains("file too large (65 MB;") && error.contains("the limit for DXF and SVG drawings is 64 MB"),
                "{cmd} {name}: {error}"
            );
            assert!(error.contains("File size limits and --max-file-size don't change it"), "{cmd} {name}: {error}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "solidcore")]
/// #15588: a STEP file that may need more memory than the machine can spare opens all the same,
/// with a warning naming that memory; a valid file is never refused. Later rebuilds read its text
/// again without asking.
#[test]
fn a_step_file_too_large_for_the_memory_opens_with_a_warning() {
    let path = step_file("memory", 4);
    let size = std::fs::metadata(&path).unwrap().len() as usize;
    solidcraft_kernel::step_with_memory_to_spare(size, || {
        // `doc.open` without the import cache, so the file itself is read.
        for (cmd, params) in [("doc.open", json!({"path": path, "reuse_import": false})), ("file.insert_step", json!({"path": path}))] {
            let mut s = Session::default();
            let reply = s.execute(cmd, &params).unwrap();
            let warning = reply["warnings"][0].as_str().unwrap_or_default();
            assert!(warning.contains("STEP file needs about") && warning.contains("opening it anyway"), "{cmd}: {reply}");
            assert_eq!(s.model.state().bodies.len(), 4, "{cmd}");
            // A rebuild reads the Import feature's text again, and is not refused.
            assert!(solidcraft_kernel::step_import(&step_text(&s)).is_ok(), "{cmd}");
        }
    });
    // With the memory there, no warning.
    let mut s = Session::default();
    let reply = s.execute("file.insert_step", &json!({"path": path})).unwrap();
    assert!(
        !reply["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("STEP file needs about")))),
        "{reply}"
    );
    let _ = std::fs::remove_file(path);
}

/// #37224: `supplemental-plane-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI after
/// `file.insert_step` of a unit cube beside a construction plane, a surface model that only a
/// `CONSTRUCTIVE_GEOMETRY_REPRESENTATION` lists. 0.69.0 made a body of the plane. The design keeps
/// both bodies, as saved and rebuilt; the same file inserted now gives the cube alone.
#[cfg(feature = "solidcore")]
#[test]
fn a_construction_plane_saved_as_a_body_by_0_69_0_stays_and_a_new_insert_leaves_it_out() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/supplemental-plane-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    super::run(&mut s, "doc.open", json!({"path": path}));
    let bodies = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(bodies(&s), ["Block", "Datum"]);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_eq!(bodies(&s), ["Block", "Datum"], "{said}");

    let file = std::env::temp_dir().join(format!("solidcraft-37224-{}.step", std::process::id()));
    std::fs::write(&file, step_text(&s).as_bytes()).unwrap();
    let mut new = Session::default();
    let reply = super::run(&mut new, "file.insert_step", json!({"path": file}));
    let _ = std::fs::remove_file(&file);
    assert_eq!(bodies(&new), ["Block"], "{reply}");
    assert!(reply["warnings"].to_string().contains("1 item of supplemental (construction) geometry"), "{reply}");
}

/// #36728: `long-plain-edge-open-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI after
/// `file.insert_step` of the block of
/// `a_spline_top_split_by_a_plain_edge_that_needs_its_5000_points_imports_closed` (kernel-solidcore's
/// STEP tests): 100 x 50 mm under the top z = 10 + 0.003 x², which one edge of 5,000 control points
/// splits. 0.69.0 left out the two faces on that edge and saved the other five as an open sheet. The
/// part is linked to its file, so the design now shows the solid and says it came out differently:
/// 7 faces in the kernel, 6 as measured (the split top is one smooth face), and
/// 50 x (10 x 100 + 0.003 x 100³ / 3) = 100,000 mm³.
#[cfg(feature = "solidcore")]
#[test]
fn a_part_with_a_long_plain_edge_saved_open_by_0_69_0_opens_as_the_solid() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/long-plain-edge-open-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    super::run(&mut s, "doc.open", json!({"path": path}));
    let saved = super::run(&mut s, "inspect.measure", json!({}));
    assert_eq!((&saved["body_count"], &saved["bodies"][0]["faces"]), (&json!(1), &json!(5)), "shown as 0.69.0 saved it at first: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("split top came out differently") && said.contains("shown as rebuilt"), "{said}");
    let now = super::run(&mut s, "inspect.measure", json!({}));
    let body = &now["bodies"][0];
    assert_eq!((&now["body_count"], &body["closed"], &body["faces"]), (&json!(1), &json!(true), &json!(6)), "{now}");
    assert_eq!(&body["kernel"]["faces"], &json!(7), "{now}");
    let volume = body["volume_mm3"].as_f64().unwrap();
    assert!((volume - 100_000.0).abs() < 1e-9 * 100_000.0, "volume {volume}");
}

/// The Where Used link-cache version key includes the STEP/import size limit as well as the design
/// limit, because opening a container checks every part against it.
#[test]
fn design_link_paths_version_changes_with_step_limit() {
    use solidcraft_io::limits::{self, FileLimits, GB};
    struct Defaults;
    impl Drop for Defaults {
        fn drop(&mut self) {
            let _ = limits::set_override(None);
            let _ = limits::set_preferred(FileLimits::DEFAULT);
        }
    }
    let _turn = FILE_LIMITS_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _defaults = Defaults;
    let dir = std::env::temp_dir().join(format!("solidcraft-whereused-limit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("small.sc");
    let mut s = Session::default();
    s.execute("file.save", &json!({"path": path})).unwrap();
    let path_str = path.to_string_lossy().to_string();

    let v_default = solidcraft_io::design_link_paths_version(&path_str).expect("native file version with default limits");
    limits::set_preferred(FileLimits { step: GB, ..FileLimits::DEFAULT }).unwrap();
    let v_raised = solidcraft_io::design_link_paths_version(&path_str).expect("native file version with raised STEP limit");
    assert_ne!(v_default, v_raised, "raising the STEP/import limit must change the link-cache version key");

    let _ = std::fs::remove_dir_all(&dir);
}
