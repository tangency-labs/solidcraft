//! A design's command script (`timeline.export_script`, #886) replays into the same design:
//! every corpus design that the script supports comes back with the same timeline, parameters,
//! settings and bodies.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use solidcraft_engine::Session;

fn corpus() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "solidcraft")).collect();
    v.sort();
    assert!(v.len() >= 7, "corpus files in {}", dir.display());
    v
}

// The corpus's assembly designs (`components-arm`, `joints-hinge`) take the
// same path as the plain ones: components, occurrences and joints are part of
// the script's contract and come back with the rest.

fn bodies(s: &mut Session) -> Vec<(String, f64, f64, Value)> {
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    let mut v: Vec<_> = m["bodies"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| {
            (
                b["name"].as_str().unwrap_or_default().to_string(),
                b["volume_mm3"].as_f64().unwrap(),
                b["area_mm2"].as_f64().unwrap(),
                b["faces"].clone(),
            )
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn errors(s: &Session) -> Vec<(u64, Option<String>)> {
    s.model.results.iter().map(|r| (r.id, r.error.clone())).collect()
}

fn params(s: &Session) -> Vec<solidcraft_engine::doc::Param> {
    let mut v = s.doc.params.clone();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

#[test]
fn corpus_designs_replay_from_their_scripts() {
    let files = corpus();
    let replayed = crate::cli_support::run_parallel(files.len(), |i| {
        let p = &files[i];
        let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let mut s = crate::cli_support::session();
        s.execute("doc.open", &json!({"path": p.to_string_lossy()})).unwrap();
        let r = match s.execute("timeline.export_script", &json!({})) {
            Ok(r) => r,
            Err(e) => panic!("{name}: the script exports every corpus design now: {e}"),
        };
        // Through text, as a script file would carry it.
        let script: Value = serde_json::from_str(&r["script"].to_string()).unwrap();
        let mut t = crate::cli_support::session();
        t.run_script(&script).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(t.doc.features, s.doc.features, "{name}: timeline");
        assert_eq!(params(&t), params(&s), "{name}: parameters");
        assert_eq!(t.doc.marker, s.doc.marker, "{name}: marker");
        assert_eq!(t.doc.units, s.doc.units, "{name}: units");
        assert_eq!(t.doc.sheet, s.doc.sheet, "{name}: sheet metal rules");
        assert_eq!(t.doc.plastic, s.doc.plastic, "{name}: plastic rules");
        assert_eq!(t.doc.materials, s.doc.materials, "{name}: materials");
        assert_eq!(t.doc.user_materials, s.doc.user_materials, "{name}: user materials");
        assert_eq!(t.doc.favorites, s.doc.favorites, "{name}: favourites");
        assert_eq!(t.doc.param_comments, s.doc.param_comments, "{name}: comments");
        // The assembly state: components and occurrences keep their ids (the
        // replay replays every allocation-bearing step at its original id
        // position), and the placements the joints solved to hold — the joints
        // themselves are compared where the app's own tests compare them
        // (their face, end and x references are re-derived at creation).
        assert_eq!(t.doc.components, s.doc.components, "{name}: components");
        assert_eq!(t.doc.occurrences, s.doc.occurrences, "{name}: occurrences");
        assert_eq!(t.doc.parts, s.doc.parts, "{name}: standard parts");
        assert_eq!(t.doc.links, s.doc.links, "{name}: linked designs");
        assert_eq!(errors(&t), errors(&s), "{name}: feature results");
        assert_eq!(bodies(&mut t), bodies(&mut s), "{name}: bodies");
        1usize
    })
    .into_iter()
    .sum::<usize>();
    assert!(replayed >= 7, "replayed {replayed} corpus designs");
}

/// #1990: a sketch and its extrude may share a name, and the design's script still replays,
/// keeping the names: the replayed design's own script has the same steps.
#[test]
fn a_design_naming_a_sketch_and_its_extrude_alike_replays_from_its_script() {
    let dir = std::env::temp_dir().join(format!("solidcraft-shared-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cli = |args: &[&std::ffi::OsStr]| {
        let out = crate::cli_support::command().env("SOLIDCRAFT_GPU", "cpu").args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{}: {}",
            args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let script = dir.join("mini.json");
    let saved = dir.join("mini.solidcraft");
    let exported = dir.join("rt.json");
    let replayed = dir.join("rt.solidcraft");
    let again = dir.join("rt2.json");
    let commands = json!({"commands": [
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Block"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [20, 10]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": "5", "name": "Block"}},
    ]});
    std::fs::write(&script, commands.to_string()).unwrap();
    cli(&["run".as_ref(), script.as_ref(), "--save".as_ref(), saved.as_ref()]);
    cli(&["script".as_ref(), saved.as_ref(), "--out".as_ref(), exported.as_ref()]);
    cli(&["run".as_ref(), exported.as_ref(), "--save".as_ref(), replayed.as_ref()]);
    cli(&["script".as_ref(), replayed.as_ref(), "--out".as_ref(), again.as_ref()]);
    let first: Value = serde_json::from_str(&std::fs::read_to_string(&exported).unwrap()).unwrap();
    let second: Value = serde_json::from_str(&std::fs::read_to_string(&again).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let names: Vec<&str> = first["commands"].as_array().unwrap().iter().filter_map(|c| c["params"]["feature"]["name"].as_str()).collect();
    assert_eq!(names, ["Block", "Block"], "{first:#}");
    assert_eq!(second["commands"], first["commands"], "the replayed design's script has the same steps");
}

/// #10230: script export must disclose the print-face state that replay leaves out.
#[test]
fn script_export_warns_about_omitted_print_faces_on_stderr() {
    let dir = std::env::temp_dir().join(format!("solidcraft-print-face-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let saved = dir.join("block.sc");
    let exported = dir.join("block.json");
    let mut s = crate::cli_support::session();
    s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "body_name": "Block"})).unwrap();
    s.execute("body.print_face", &json!({"body": "Block", "point": [10, 5, 0]})).unwrap();
    s.execute("file.save", &json!({"path": saved})).unwrap();
    let native = std::fs::read(&saved).unwrap();

    for to_file in [false, true] {
        let mut cmd = crate::cli_support::command();
        cmd.arg("script").arg(&saved);
        if to_file {
            cmd.arg("--out").arg(&exported);
        }
        let out = cmd.output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{stderr}");
        assert!(stderr.contains("note: the script leaves out print-face assignments (body.print_face)"), "{stderr}");
        let script = if to_file {
            assert!(out.stdout.is_empty(), "--out must keep stdout empty");
            std::fs::read(&exported).unwrap()
        } else {
            out.stdout
        };
        let script: Value = serde_json::from_slice(&script).unwrap();
        let mut replayed = crate::cli_support::session();
        replayed.run_script(&script).unwrap();
        assert!(replayed.doc.print_faces.is_empty());
        assert_eq!(replayed.doc.features, s.doc.features);
        assert_eq!(std::fs::read(&saved).unwrap(), native, "export must not change the source design");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// `script` refuses what it would otherwise leave out without a word: a second file, an option it
/// doesn't take (`--oot` printed the script instead of writing it) and `--out` with no file.
#[test]
fn script_refuses_a_second_file_and_options_it_does_not_take() {
    let dir = std::env::temp_dir().join(format!("solidcraft-script-arguments-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let saved = dir.join("block.sc");
    let mut s = crate::cli_support::session();
    s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5})).unwrap();
    s.execute("file.save", &json!({"path": saved})).unwrap();
    let written = dir.join("block.json");
    for (extra, says) in [
        (&["second.sc"][..], "script takes one design or script, and `second.sc` is a second one"),
        (&["--oot", "block.json"][..], "script doesn't take --oot"),
        (&["--out"][..], "script: --out needs a value"),
    ] {
        let out = crate::cli_support::command().arg("script").arg(&saved).args(extra).current_dir(&dir).output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{extra:?}: {stderr}");
        assert!(stderr.contains(says), "{extra:?}: {stderr}");
        assert!(out.stdout.is_empty(), "{extra:?}: nothing is printed");
        assert!(!written.exists(), "{extra:?}: nothing is written");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// #6562: a design holding an imported STEP part could not be written as a command script ("not
/// supported yet: a command script of a design with components"). The report's four commands:
/// a 10 x 20 x 5 box run and exported as STEP, the STEP opened into a design (a component with
/// its import inside) and saved, and that design's script exported. Each succeeds, and the script
/// replays into the imported box: 10 * 20 * 5 = 1000 mm³.
#[test]
fn a_design_with_an_imported_step_part_replays_from_its_script() {
    let dir = std::env::temp_dir().join(format!("solidcraft-imported-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cli = |args: &[&std::ffi::OsStr]| {
        let out = crate::cli_support::command().env("SOLIDCRAFT_GPU", "cpu").current_dir(&dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{}: {}",
            args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let script = dir.join("box.json");
    std::fs::write(
        &script,
        json!({"commands": [{"command": "solid.box", "params": {"length": 10, "width": 20, "height": 5, "body_name": "Box"}}]}).to_string(),
    )
    .unwrap();
    let (native, step, imported, exported) =
        (dir.join("native.solidcraft"), dir.join("box.step"), dir.join("imported.solidcraft"), dir.join("imported-replay.json"));
    cli(&["run".as_ref(), script.as_ref(), "--save".as_ref(), native.as_ref(), "--out".as_ref(), step.as_ref()]);
    let native_replay = dir.join("native-replay.json");
    crate::cli_support::run_parallel(2, |idx| {
        if idx == 0 {
            cli(&["script".as_ref(), native.as_ref(), "--out".as_ref(), native_replay.as_ref()]);
        } else {
            cli(&["run".as_ref(), "--in".as_ref(), step.as_ref(), "--save".as_ref(), imported.as_ref()]);
            cli(&["script".as_ref(), imported.as_ref(), "--out".as_ref(), exported.as_ref()]);
        }
    });
    let replay: Value = serde_json::from_str(&std::fs::read_to_string(&exported).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = crate::cli_support::session();
    s.run_script(&replay).unwrap_or_else(|e| panic!("{e}: {replay:#}"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", errors(&s));
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 1, "the imported box");
    let volume = solidcraft_engine::kernel::measure(&world.bodies[0].body).unwrap().volume;
    assert!((volume - 1000.0).abs() < 1e-6, "{volume}");
}
