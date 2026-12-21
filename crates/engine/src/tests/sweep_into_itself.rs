use super::*;
use solidcraft_derive::json;

/// The design of `sweep-leaning-into-itself-0.67.1.sc` (#33632): a disc of radius 1 on a plane
/// leaning 60° from square to the path, swept along a path in XY that comes back past its start
/// (up 10, over a half turn of radius 5, down 6.1, a quarter turn of radius 5, back 15 at
/// y = -1.1). The disc's rim at the start passes through the tube coming back: no solid.
fn leaning_disc(s: &mut Session) -> Value {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [0, 10]]}));
    run(s, "sketch.arc.center_point", json!({"center": [5, 10], "start": [0, 10], "end": [10, 10], "clockwise": true}));
    run(s, "sketch.line", json!({"points": [[10, 10], [10, 3.9]]}));
    run(s, "sketch.arc.center_point", json!({"center": [5, 3.9], "start": [10, 3.9], "end": [5, -1.1], "clockwise": true}));
    run(s, "sketch.line", json!({"points": [[5, -1.1], [-10, -1.1]]}));
    run(s, "sketch.finish", json!({}));
    let lean = json!({"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [0.5, -0.866_025_403_784_438_6, 0]});
    run(s, "sketch.create", json!({"plane": lean, "name": "Disc"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
    run(s, "sketch.finish", json!({}));
    json!({"sketch": "Disc", "path_sketch": "Path", "path": ["l1", "a1", "l2", "a2", "l3"], "body_name": "Tube", "name": "Lean"})
}

/// The feature `name`'s error, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// Swept now, the leaning disc's sweep is refused: its walls cross where the path comes back.
#[test]
fn a_disc_swept_leaning_into_its_own_return_is_refused() {
    let mut s = Session::default();
    let sweep = leaning_disc(&mut s);
    let e = s.execute("solid.sweep", &sweep).expect_err("the self-crossing sweep is refused").to_string();
    assert!(e.contains("runs into itself"), "{e}");
}

/// `sweep-leaning-into-itself-0.67.1.sc` was saved by SolidCraft 0.67.1 from the design above,
/// when the sweep built the self-crossing tube: its volume the disc's area square to the path
/// (π · 1² · cos 60°) times the path's length (10 + 5π + 6.1 + 2.5π + 15), as though nothing
/// crossed. Opened now, the saved model is shown as it was, the rebuild beside the window says
/// the tube came out differently and is no longer built, keeps it as saved (`Tube Saved Model`)
/// with the sweep's refusal reported on its feature, and Undo shows the rebuild: the sweep
/// refused, no tube.
#[test]
fn a_sweep_into_itself_saved_by_0_67_1_is_kept_and_its_refusal_said_when_opened() {
    let pi = std::f64::consts::PI;
    let saved_volume = pi * 0.5 * (31.1 + 7.5 * pi);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-leaning-into-itself-0.67.1.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    assert_eq!(error_of(&s, "Lean"), None, "0.67.1 built it");
    assert!(rel(volume(&mut s), saved_volume) < 1e-6, "shown as 0.67.1 saved it: {}", volume(&mut s));
    let refused = |s: &Session| error_of(s, "Lean").is_some_and(|e| e.contains("runs into itself"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Tube came out differently") && said.contains("no longer built"), "{said}");
    assert!(s.doc.find_feature("Tube Saved Model").is_some(), "{said}");
    assert!(refused(&s), "the rebuild's refusal is reported: {:?}", error_of(&s, "Lean"));
    assert!(rel(volume(&mut s), saved_volume) < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(refused(&s), "{:?}", error_of(&s, "Lean"));
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], json!(0), "the rebuild makes no tube");
}

/// A hand-written 0.69.0 document with the reported picked-edge cut. That release refused
/// the touching sweep ("a profile curve runs along the path"), leaving the filleted base. Reconstruct that saved failure
/// from the pre-sweep state, rather than borrowing a reporter's file or inventing an old solid.
/// The cache is synthetic; its body is exactly the unchanged base that the failed feature left.
#[test]
fn a_sweep_touching_a_round_saved_by_0_69_0_says_it_came_out_differently() {
    use std::io::{Read as _, Write as _};

    let doc = solidcraft_doc::Document::from_json(include_str!("fixtures/sweep-touching-round-centre-0.69.0.sc")).unwrap();
    let mut fresh = Session::new(doc);
    let want = 199_136.0 + 18.0 * std::f64::consts::PI;
    assert!((volume(&mut fresh) - want).abs() < 1e-5, "filleted base less the two straight prisms and quarter cylinder");
    assert_eq!(error_of(&fresh, "Sweep1"), None);
    let mut saved = fresh.model.saved(&fresh.doc).unwrap();
    // The failed sweep keeps the preceding sketch's state: no cut was applied in 0.69.0.
    let before = saved.records["features"][2]["state"].clone();
    let sweep = &mut saved.records["features"][3];
    sweep["state"] = before;
    sweep["errored"] = json!(true);
    sweep["error"] = json!("SMLib sweep: SMLib rejected the input: a profile curve runs along the path: the wall it sweeps has no width");
    sweep.as_object_mut().unwrap().remove("results");
    let bytes = solidcraft_io::write_design_container_with_cache(&fresh.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut manifest: Value = serde_json::from_slice(&data).unwrap();
            manifest["app"] = json!("0.69.0");
            manifest["evaluation"] = json!(format!("{}/x86_64-linux", "0".repeat(64)));
            manifest["build"] = json!(format!("{}/x86_64-linux", "0".repeat(40)));
            data = serde_json::to_vec(&manifest).unwrap();
        }
        zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        zip.write_all(&data).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sweep-touching-round-centre-0.69.0.sc");
    std::fs::write(&path, zip.finish().unwrap().into_inner()).unwrap();
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("the saved failure can be adopted"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let old = 199_920.0 + 20.0 * std::f64::consts::PI;
    assert_eq!(opened.model.recomputed, 0, "the saved failure is shown first");
    assert!((volume(&mut opened) - old).abs() < 1e-5, "the uncut filleted base");
    assert!(error_of(&opened, "Sweep1").is_some());
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Base") && said.contains("came out differently"), "{said}");
    assert_eq!(error_of(&opened, "Sweep1"), None, "the rebuilt sweep succeeds");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - want).abs() < 1e-5, "Undo shows the rebuilt cut");
}
