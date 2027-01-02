//! Result reporting must not skip requested files or execute a script twice.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("solidcraft-run-results-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn script(&self) -> PathBuf {
        let path = self.0.join("box.json");
        std::fs::write(&path, json!({"commands": [{"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4}}]}).to_string()).unwrap();
        path
    }

    fn saving_script(&self) -> (PathBuf, PathBuf) {
        let path = self.0.join("saving.json");
        let saved = self.0.join("script-ran.solidcraft");
        std::fs::write(
            &path,
            json!({"commands": [{"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4}},
                {"command": "file.save_as", "params": {"path": saved}}]})
            .to_string(),
        )
        .unwrap();
        (path, saved)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cli() -> Command {
    crate::cli_support::command()
}

use crate::cli_support::run_parallel;

fn json_output(output: Output) -> Value {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn body_count(path: &Path) -> Value {
    json_output(cli().arg("eval").arg(path).output().unwrap())["body_count"].clone()
}

/// Write to `path` the design of `s` with the model of `built` in it, as another version of
/// SolidCraft that built the same features so would have saved it.
fn save_as_another_version(path: &Path, s: &solidcraft_engine::Session, built: &solidcraft_engine::Session) {
    use std::io::{Cursor, Read as _, Write as _};
    let saved = built.model.saved(&built.doc).unwrap();
    let bytes =
        solidcraft_engine::io::write_design_container_with_cache(&s.doc, solidcraft_engine::io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut out = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut manifest: Value = serde_json::from_slice(&data).unwrap();
            manifest["evaluation"] = json!(format!("{}/x86_64-windows", "0".repeat(64)));
            manifest["build"] = json!(format!("{}/x86_64-windows", "1".repeat(40)));
            manifest["app"] = json!("0.1.0-nightly.20200101");
            data = serde_json::to_vec(&manifest).unwrap();
        }
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

/// `--in` with a design another version saved: a body that comes out differently is said on
/// stderr and in the JSON report, and the run goes on with the rebuilt body and exits with 0, as
/// before. One that comes out the same is not mentioned (#36738).
#[test]
fn a_design_whose_rebuild_differs_from_its_saved_model_says_so() {
    let dir = Scratch::new();
    let block = |height: f64| {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": height})).unwrap();
        s
    };
    let (same, differs) = (dir.0.join("same.sc"), dir.0.join("differs.sc"));
    save_as_another_version(&same, &block(30.0), &block(30.0));
    save_as_another_version(&differs, &block(30.0), &block(40.0));
    let script = dir.0.join("measure.json");
    std::fs::write(&script, json!({"commands": [{"command": "inspect.measure", "params": {}}]}).to_string()).unwrap();
    let volume = |report: &Value| report["total"]["volume_mm3"].as_f64().unwrap();
    // 10 x 20 x 40 as it was saved, 10 x 20 x 30 rebuilt.
    let what = "volume 8000.000 mm³ saved, 6000.000 mm³ rebuilt";

    let combos: [(&[&str], Option<&str>); 4] =
        [(&["run", "--in"], None), (&["run", "--quiet", "--json-out"], Some("report")), (&["eval", "--in"], None), (&["eval"], None)];
    let again = dir.0.join("again.sc");
    let outputs = run_parallel(11, |idx| {
        if idx < 8 {
            let (args, json_prefix) = combos[idx / 2];
            let file = if idx % 2 == 0 { &same } else { &differs };
            let mut cmd = cli();
            cmd.current_dir(&dir.0).args(args);
            if let Some(prefix) = json_prefix {
                cmd.arg(format!("{prefix}-{idx}.json")).arg("--in");
            }
            cmd.arg(file).output().unwrap()
        } else if idx == 8 {
            cli().arg("run").arg(&script).arg("--in").arg(&differs).args(["--results", "--timings"]).output().unwrap()
        } else if idx == 9 {
            cli().arg("run").arg(&script).arg("--in").arg(&differs).arg("--results").output().unwrap()
        } else {
            cli().env("SOLIDCRAFT_GPU", "cpu").args(["run", "--quiet", "--in"]).arg(&differs).arg("--save").arg(&again).output().unwrap()
        }
    });
    for idx in 0..8 {
        let (args, json_prefix) = combos[idx / 2];
        let said = idx % 2 == 1;
        let output = &outputs[idx];
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{args:?}: {stderr}");
        let printed =
            if let Some(prefix) = json_prefix { std::fs::read(dir.0.join(format!("{prefix}-{idx}.json"))).unwrap() } else { output.stdout.clone() };
        let report: Value = serde_json::from_slice(&printed).unwrap();
        assert!((volume(&report) - 6000.0).abs() < 1e-6, "{args:?}: the rebuilt body is used: {report}");
        let lines = report["rebuilt_differently"].as_array().cloned().unwrap_or_default();
        assert_eq!(lines.len(), usize::from(said), "{args:?}: {report}");
        assert_eq!(stderr.matches("came out differently").count(), usize::from(said), "{args:?}: {stderr}");
        for line in lines {
            let line = line.as_str().unwrap();
            assert!(line.starts_with("Block ") && line.contains(what) && line.ends_with("the rebuilt body is used"), "{line}");
            assert!(stderr.contains(line), "{args:?}: {stderr}");
        }
    }

    // With a script: the timings report has the field; a bare list of results stays a list.
    let timed = json_output(outputs[8].clone());
    assert_eq!(timed["rebuilt_differently"].as_array().map(Vec::len), Some(1), "{timed}");
    let listed = outputs[9].clone();
    assert!(String::from_utf8_lossy(&listed.stderr).contains(what), "{}", String::from_utf8_lossy(&listed.stderr));
    assert_eq!(json_output(listed).as_array().map(Vec::len), Some(1));

    // Saved by this version, the design has the rebuilt body: nothing is left to say.
    assert!(outputs[10].status.success());
    let reopened = cli().args(["eval", "--in"]).arg(&again).output().unwrap();
    assert!(!String::from_utf8_lossy(&reopened.stderr).contains("came out differently"), "{}", String::from_utf8_lossy(&reopened.stderr));
    assert!((volume(&json_output(reopened)) - 6000.0).abs() < 1e-6);
}

#[test]
fn run_results_prints_the_copy_link_check_warning() {
    let dir = Scratch::new();
    let source = dir.0.join("assembly.sc");
    let destination = dir.0.join("copy.sc");
    let script = dir.0.join("copy.json");
    let mut assembly = solidcraft_engine::doc::Document::new("Assembly");
    assembly.links =
        (1..=65_537).map(|id| (id, solidcraft_engine::doc::DesignLink { path: "Missing.sc".into(), feature: 1, ..Default::default() })).collect();
    std::fs::write(&source, solidcraft_engine::io::write_design(&assembly).unwrap()).unwrap();
    std::fs::write(&script, json!({"commands": [{"command": "file.copy", "params": {"path": source, "destination": destination}}]}).to_string())
        .unwrap();

    let results = json_output(cli().arg("run").arg(&script).arg("--results").output().unwrap());
    assert!(destination.is_file());
    assert_eq!(
        results[0]["warnings"],
        json!(["The link check for copy.sc reached its limit. No cycle was found in the links checked. You can continue using the design."])
    );
}

#[test]
fn script_relative_keeps_script_files_beside_the_script_and_cli_files_in_the_callers_folder() {
    let cases: [(bool, &[&str]); 4] = [(false, &[]), (true, &["--results"]), (false, &["--timings"]), (true, &["--results", "--timings"])];
    run_parallel(cases.len(), |idx| {
        let (relative_input, reporting) = cases[idx];
        let dir = Scratch::new();
        let scripts = dir.0.join("scripts");
        std::fs::create_dir(&scripts).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/cylinder.step");
        std::fs::copy(&fixture, scripts.join("cap.step")).unwrap();
        std::fs::copy(&fixture, dir.0.join("base.step")).unwrap();
        let script = scripts.join("part.json");
        std::fs::write(
            &script,
            json!({"commands": [
                {"command": "file.insert_step", "params": {"path": "cap.step", "name": "cap"}},
                {"command": "file.export", "params": {"path": "script-out.stl"}}
            ]})
            .to_string(),
        )
        .unwrap();
        let input = if relative_input { Path::new("scripts/part.json") } else { script.as_path() };
        let output = cli()
            .env("SOLIDCRAFT_GPU", "cpu")
            .current_dir(&dir.0)
            .args(["run", "--script-relative"])
            .arg(input)
            .args(["--in", "base.step", "--out", "cli-out.stl", "--out", "cli-out.step", "--save", "cli-save.sc", "--json-out", "report.json"])
            .args(reporting)
            .output()
            .unwrap();
        assert!(output.status.success(), "{reporting:?}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(output.stdout.is_empty());
        assert!(scripts.join("script-out.stl").is_file());
        assert!(!dir.0.join("script-out.stl").exists());
        for name in ["cli-out.stl", "cli-out.step", "cli-save.sc", "report.json"] {
            assert!(dir.0.join(name).is_file(), "{name}");
            assert!(!scripts.join(name).exists(), "{name}");
        }
        assert_eq!(body_count(&dir.0.join("cli-save.sc")), 2);
        let report: Value = serde_json::from_slice(&std::fs::read(dir.0.join("report.json")).unwrap()).unwrap();
        if reporting.contains(&"--timings") {
            assert_eq!(report["timings"].as_array().unwrap().len(), 2);
        } else if reporting.contains(&"--results") {
            assert_eq!(report.as_array().unwrap().len(), 2);
        } else {
            assert_eq!(report["body_count"], 2);
        }
    });
}

#[test]
fn script_relative_preserves_the_default_and_accepts_absolute_command_paths() {
    let dir = Scratch::new();
    let scripts = dir.0.join("scripts");
    std::fs::create_dir(&scripts).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/cylinder.step");
    let source = scripts.join("cap.step");
    std::fs::copy(fixture, &source).unwrap();
    let script = scripts.join("part.json");
    let write_script = |path: &Path| {
        std::fs::write(&script, json!({"commands": [{"command": "file.insert_step", "params": {"path": path}}]}).to_string()).unwrap();
    };
    write_script(Path::new("cap.step"));
    let output = cli().current_dir(&dir.0).arg("run").arg(&script).output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cap.step"));
    assert_eq!(json_output(cli().current_dir(&scripts).args(["run", "part.json"]).output().unwrap())["body_count"], 1);
    write_script(&source);
    assert_eq!(json_output(cli().current_dir(&dir.0).arg("run").arg(&script).arg("--script-relative").output().unwrap())["body_count"], 1);
}

#[test]
fn script_relative_requires_a_positional_script_before_writing_outputs() {
    let dir = Scratch::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/cylinder.step");
    std::fs::copy(fixture, dir.0.join("base.step")).unwrap();
    for args in [vec![], vec!["--in", "base.step"], vec!["base.step"], vec!["missing.json"]] {
        let output = cli()
            .current_dir(&dir.0)
            .args(["run", "--script-relative"])
            .args(&args)
            .args(["--out", "out.stl", "--save", "out.sc", "--json-out", "report.json"])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("--script-relative needs a positional command script"));
        for name in ["out.stl", "out.sc", "report.json"] {
            assert!(!dir.0.join(name).exists());
        }
    }
}

#[cfg(feature = "profile")]
#[test]
fn script_relative_restores_the_callers_folder_for_profiling_even_after_an_error() {
    for fails in [false, true] {
        let dir = Scratch::new();
        let scripts = dir.0.join("scripts");
        std::fs::create_dir(&scripts).unwrap();
        let script = scripts.join("part.json");
        let command = if fails { "not.a.command" } else { "solid.box" };
        std::fs::write(&script, json!({"commands": [{"command": command, "params": {"length": 2, "width": 3, "height": 4}}]}).to_string()).unwrap();
        let output =
            cli().current_dir(&dir.0).args(["run", "--script-relative"]).arg(&script).args(["--profile-out", "trace.json"]).output().unwrap();
        assert_eq!(output.status.success(), !fails, "{}", String::from_utf8_lossy(&output.stderr));
        assert!(dir.0.join("trace.json").is_file());
        assert!(!scripts.join("trace.json").exists());
    }
}

/// #22473: a profile says which feature and which part of a STEP file each span was for. The
/// inserted part's feature span names the feature; the spans run on worker threads for it name
/// the item of the file they read.
#[cfg(feature = "profile")]
#[test]
fn a_profile_names_the_feature_and_step_part_of_each_span() {
    let dir = Scratch::new();
    let part = dir.0.join("part.step");
    let make = dir.0.join("make.json");
    std::fs::write(
        &make,
        json!({"commands": [
            {"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4}},
            {"command": "file.export_step", "params": {"path": part.to_string_lossy()}},
        ]})
        .to_string(),
    )
    .unwrap();
    let output = cli().current_dir(&dir.0).arg("run").arg(&make).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let insert = dir.0.join("insert.json");
    std::fs::write(&insert, json!({"commands": [{"command": "file.insert_step", "params": {"path": part.to_string_lossy()}}]}).to_string()).unwrap();
    // A kept import of the same STEP bytes would be loaded without reading the file, and no
    // reading spans would be traced: keep this run's imports in the scratch folder.
    let output = cli()
        .current_dir(&dir.0)
        .arg("run")
        .arg(&insert)
        .args(["--profile-out", "trace.json"])
        .env("SOLIDCRAFT_IMPORT_CACHE_DIR", dir.0.join("imports"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let trace: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.0.join("trace.json")).unwrap()).unwrap();
    let spans: Vec<&serde_json::Value> = trace["traceEvents"].as_array().unwrap().iter().filter(|e| e["ph"] == "X").collect();
    let features: Vec<_> = spans.iter().filter(|e| e["cat"] == "feature").collect();
    assert!(!features.is_empty(), "{trace}");
    assert!(features.iter().all(|e| e["args"]["feature"].is_string() && e["args"]["name"].is_string()), "{features:?}");
    let bodies: Vec<_> = spans.iter().filter(|e| e["name"] == "step.body").collect();
    assert!(!bodies.is_empty(), "{trace}");
    assert!(bodies.iter().all(|e| e["args"]["item"].as_str().is_some_and(|item| item.starts_with('#'))), "{bodies:?}");
    let reads: Vec<_> = spans.iter().filter(|e| e["name"] == "step.read_solid").collect();
    assert!(!reads.is_empty(), "{trace}");
    assert!(reads.iter().all(|e| e["args"]["item"].as_str().is_some_and(|item| item.starts_with('#'))), "{reads:?}");
    let meshes: Vec<_> = spans.iter().filter(|e| e["name"] == "step.mesh_check").collect();
    assert!(!meshes.is_empty(), "{trace}");
    assert!(meshes.iter().all(|e| e["args"]["item"].as_str().is_some_and(|item| item.starts_with('#'))), "{meshes:?}");
    for check in spans.iter().filter(|e| e["name"] == "step.check") {
        assert!(check["args"]["part"].is_string(), "{check}");
    }
    for heal in spans.iter().filter(|e| e["name"] == "step.heal") {
        assert!(heal["args"]["item"].as_str().is_some_and(|item| item.starts_with('#')), "{heal}");
    }
    for refused in spans.iter().filter(|e| e["name"] == "step.refused_surfaces") {
        assert!(refused["args"]["item"].as_str().is_some_and(|item| item.starts_with('#')), "{refused}");
    }
}

/// Both export paths should attribute the work before the format writer in a CLI trace.
#[cfg(feature = "profile")]
#[test]
fn a_profile_shows_the_preparation_and_writer_of_each_export() {
    let dir = Scratch::new();
    let script = dir.script();
    for (ext, writer) in [("step", "step_export_bodies"), ("stl", "export_mesh")] {
        let path = dir.0.join(format!("box.{ext}"));
        let trace_path = dir.0.join(format!("{ext}.json"));
        let output = cli().arg("run").arg(&script).arg("--out").arg(&path).arg("--profile-out").arg(&trace_path).output().unwrap();
        assert!(output.status.success(), "{ext}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(std::fs::metadata(path).unwrap().len() > 0);
        let trace: Value = serde_json::from_slice(&std::fs::read(trace_path).unwrap()).unwrap();
        let events = trace["traceEvents"].as_array().unwrap();
        let span = |category: &str, name: &str| {
            events
                .iter()
                .find(|e| e["ph"] == "X" && e["cat"] == category && e["name"] == name)
                .unwrap_or_else(|| panic!("{ext}: missing {category} {name} in {trace}"))
        };
        let contains = |outer: &Value, inner: &Value| {
            let start = |s: &Value| s["ts"].as_f64().unwrap();
            let end = |s: &Value| start(s) + s["dur"].as_f64().unwrap();
            assert_eq!(outer["tid"], inner["tid"], "{ext}: {outer} and {inner}");
            assert!(start(outer) <= start(inner) && end(inner) <= end(outer), "{ext}: expected {inner} inside {outer}");
        };
        let command = span("command", "file.export");
        let write = span("export", "write");
        for stage in [span("export", "world_state"), span("export", "painted"), write] {
            contains(command, stage);
        }
        contains(write, span("kernel", writer));
    }
}

#[test]
fn run_rejects_invalid_options_before_script_execution_or_output_writes() {
    let dir = Scratch::new();
    let (script, script_saved) = dir.saving_script();
    let cases = [
        (&["--out"][..], "--out needs a value"),
        (&["--save"][..], "--save needs a value"),
        (&["--in"][..], "--in needs a value"),
        (&["--out", "--quiet"][..], "--out needs a value"),
        (&["--ouut", "part.step"][..], "doesn't take --ouut"),
        (&["--unknown"][..], "doesn't take --unknown"),
        (&["--quality"][..], "--quality needs a value"),
        (&["--quality", "best"][..], "--quality must be standard, fine or finest, not `best`"),
        (&["--quality", "standard", "--quality", "best"][..], "--quality is given more than once"),
        (&["second.json"][..], "run takes one script or design, and `second.json` is a second one"),
        // The second file is named before `--params-file` is read, not a read error about it.
        (&["second.json", "--params-file", "missing.json"][..], "run takes one script or design, and `second.json` is a second one"),
    ];
    for existing in [false, true] {
        let saved = dir.0.join(format!("{existing}.solidcraft"));
        let exported = dir.0.join(format!("{existing}.step"));
        let report = dir.0.join(format!("{existing}.json"));
        let outputs = [&saved, &exported, &report];
        if existing {
            for path in outputs {
                std::fs::write(path, b"existing output").unwrap();
            }
        }
        for (extra, message) in cases {
            let output = cli()
                .arg("run")
                .arg(&script)
                .arg("--save")
                .arg(&saved)
                .arg("--out")
                .arg(&exported)
                .arg("--json-out")
                .arg(&report)
                .args(extra)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{extra:?}");
            assert!(String::from_utf8_lossy(&output.stderr).contains(message), "{extra:?}: {}", String::from_utf8_lossy(&output.stderr));
            assert!(output.stdout.is_empty());
            assert!(!script_saved.exists(), "invalid arguments must be rejected before the script runs");
            for path in outputs {
                if existing {
                    assert_eq!(std::fs::read(path).unwrap(), b"existing output");
                } else {
                    assert!(!path.exists());
                }
            }
        }
    }
    // A short option before the script is refused as one, not taken for the script.
    let exported = dir.0.join("short.stl");
    let output = cli().arg("run").arg("-o").arg(&exported).arg(&script).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("run doesn't take -o"), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(!script_saved.exists() && !exported.exists());
}

#[test]
fn eval_and_inspect_reject_invalid_options_before_script_execution_or_reporting() {
    let dir = Scratch::new();
    let (script, script_saved) = dir.saving_script();
    let cases = [
        (&["--in"][..], "--in needs a value"),
        (&["--in", "--quiet"][..], "--in needs a value"),
        (&["--out", "part.step"][..], "doesn't take --out"),
        (&["--unknown"][..], "doesn't take --unknown"),
        // `eval edit.json part.sc` measured the script on an empty design: the design goes after --in.
        (&["part.sc"][..], "takes one script or design, and `part.sc` is a second one; to run a script on a design, give the design with --in"),
        (&["part.sc", "--params-file", "missing.json"][..], "takes one script or design, and `part.sc` is a second one"),
    ];
    for command in ["eval", "inspect"] {
        for existing in [false, true] {
            let report = dir.0.join(format!("{command}-{existing}.json"));
            if existing {
                std::fs::write(&report, b"existing report").unwrap();
            }
            for (extra, message) in cases {
                let output = cli().arg(command).arg(&script).arg("--json-out").arg(&report).args(extra).output().unwrap();
                assert_eq!(output.status.code(), Some(1), "{command} {extra:?}");
                assert!(
                    String::from_utf8_lossy(&output.stderr).contains(message),
                    "{command} {extra:?}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert!(output.stdout.is_empty());
                assert!(!script_saved.exists(), "invalid arguments must be rejected before the script runs");
                if existing {
                    assert_eq!(std::fs::read(&report).unwrap(), b"existing report");
                } else {
                    assert!(!report.exists());
                }
            }
        }
    }
}

#[test]
fn cli_loads_both_design_encodings_by_contents() {
    let dir = Scratch::new();
    let script = dir.script();
    let extensions = ["sc", "solidcraft", "json"];
    run_parallel(extensions.len(), |i| {
        let extension = extensions[i];
        let saved = dir.0.join(format!("box.{extension}"));
        json_output(cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(&script).arg("--save").arg(&saved).output().unwrap());
        let bytes = std::fs::read(&saved).unwrap();
        assert_eq!(solidcraft_engine::io::is_design_container(&bytes), extension != "json");
        let renamed = dir.0.join(format!("{extension}.unusual"));
        std::fs::write(&renamed, bytes).unwrap();
        let measured = json_output(cli().arg("eval").arg(&renamed).output().unwrap());
        assert_eq!(measured["body_count"], 1);
        assert!((measured["bodies"][0]["volume_mm3"].as_f64().unwrap() - 24.0).abs() < 1e-6);
    });
}

/// #1369: a pending concept that did not land in the numbered release must not be silently
/// dropped on open/resave, in either encoding: it opens with a warning, and saving keeps it.
#[test]
fn unknown_pending_concepts_preserve_the_open_design_and_output_files() {
    use solidcraft_engine::{doc, io};

    let dir = Scratch::new();
    let mut jobs = Vec::new();
    for version in [33, doc::format::FORMAT] {
        let mut experimental = doc::Document::new("Experimental");
        experimental.format = doc::format::format_string(version);
        experimental.format_pending.push("experimental-card".into());
        for (extension, bytes) in
            [("json", io::write_design(&experimental).unwrap()), ("solidcraft", io::write_design_container(&experimental).unwrap())]
        {
            let source = dir.0.join(format!("experimental-{version}.{extension}"));
            std::fs::write(&source, &bytes).unwrap();
            let mut session = crate::cli_support::session();
            // It opens, and the reply says what it is.
            let reply = session.execute("doc.open", &json!({"path": source})).unwrap();
            let notice = reply["newer_file"]["notice"].as_str().unwrap().to_string();
            assert!(notice.contains("experimental-card") && notice.starts_with("Saved by a newer SolidCraft"), "{notice}");
            assert_eq!(reply["warnings"][0], notice.as_str());
            assert_eq!(session.doc.name, "Experimental");

            for existing in [false, true] {
                let destination = dir.0.join(format!("output-{version}-{extension}-{existing}.{extension}"));
                let backup = io::backup_path(&destination);
                if existing {
                    std::fs::write(&destination, b"existing design").unwrap();
                }
                jobs.push((source.clone(), destination, backup, existing, bytes.clone()));
            }
        }
    }
    let outputs = run_parallel(jobs.len(), |i| {
        let (ref source, ref destination, _, _, _) = jobs[i];
        cli().env("SOLIDCRAFT_GPU", "cpu").args(["run", "--in"]).arg(source).arg("--save").arg(destination).output().unwrap()
    });
    for ((source, destination, backup, existing, bytes), output) in jobs.into_iter().zip(outputs) {
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{error}");
        assert!(error.contains("warning: Saved by a newer SolidCraft") && error.contains("experimental-card"), "{error}");
        // Saved, it still says it has the change, and opens the same way.
        let saved = io::read_design(&std::fs::read(&destination).unwrap()).unwrap();
        assert!(saved.format_pending.iter().any(|name| name == "experimental-card"));
        assert!(saved.newer_file.is_some());
        if existing {
            assert_eq!(std::fs::read(&backup).unwrap(), b"existing design");
        }
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
    }
}

/// `eval` and `run` on a design one format newer, with a feature kind this version doesn't have:
/// the rest builds, the reply names it, and the saved file still holds it, under the file's number.
#[test]
fn the_cli_opens_a_newer_design_and_saving_keeps_what_it_cant_read() {
    use solidcraft_engine::{doc, io};

    let dir = Scratch::new();
    let mut session = crate::cli_support::session();
    session.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
    let mut file: Value = serde_json::from_slice(&io::write_design(&session.doc).unwrap()).unwrap();
    let newer = doc::format::format_string(doc::format::FORMAT + 1);
    file["format"] = json!(newer);
    let future = json!({"id": 900, "name": "Lattice1", "type": "gyroid_lattice", "cell": 2.5});
    file["features"].as_array_mut().unwrap().push(future.clone());
    let source = dir.0.join("newer.json");
    std::fs::write(&source, file.to_string()).unwrap();

    let dest_json = dir.0.join("saved.json");
    let dest_sc = dir.0.join("saved.sc");
    let outputs = run_parallel(3, |idx| match idx {
        0 => cli().args(["eval"]).arg(&source).output().unwrap(),
        1 => cli().env("SOLIDCRAFT_GPU", "cpu").args(["run", "--in"]).arg(&source).arg("--save").arg(&dest_json).output().unwrap(),
        _ => cli().env("SOLIDCRAFT_GPU", "cpu").args(["run", "--in"]).arg(&source).arg("--save").arg(&dest_sc).output().unwrap(),
    });
    let output = &outputs[0];
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{error}");
    assert!(error.contains("warning: Saved by a newer SolidCraft") && error.contains("Lattice1"), "{error}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["body_count"], 1);
    assert!(reply["newer_file"]["not_understood"][0].as_str().unwrap().contains("gyroid_lattice"), "{reply}");
    assert!(reply["warnings"][0].as_str().unwrap().starts_with("Saved by a newer SolidCraft"), "{reply}");

    for (destination, output) in [(&dest_json, &outputs[1]), (&dest_sc, &outputs[2])] {
        assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
        let saved = io::read_design(&std::fs::read(destination).unwrap()).unwrap();
        assert_eq!(saved.format, newer, "never a lower number");
        let again: Value = serde_json::from_slice(&io::write_design(&saved).unwrap()).unwrap();
        assert_eq!(again["features"].as_array().unwrap().last().unwrap(), &future);
    }
}

#[test]
fn known_pending_concepts_and_released_files_round_trip_with_inert_metadata() {
    use solidcraft_engine::{doc, io};

    let dir = Scratch::new();
    let current = doc::Document::new("Supported");
    let mut released = current.clone();
    released.format = doc::format::format_string(33);
    released.format_pending.clear();
    let mut experimental = released.clone();
    experimental.format_pending.push("reserved-body-names".into());
    let mut jobs = Vec::new();
    for (index, mut document) in [current, released, experimental].into_iter().enumerate() {
        document.metadata.0.insert("com.example.tool".into(), json!({"format_pending": ["experimental-card"], "physical_card": {"density": 700}}));
        for (extension, bytes) in [("json", io::write_design(&document).unwrap()), ("solidcraft", io::write_design_container(&document).unwrap())] {
            let source = dir.0.join(format!("supported-{index}.{extension}"));
            let destination = dir.0.join(format!("resaved-{index}.{extension}"));
            std::fs::write(&source, &bytes).unwrap();
            jobs.push((index, document.clone(), source, destination, bytes));
        }
    }
    let outputs = run_parallel(jobs.len(), |i| {
        let (_, _, ref source, ref destination, _) = jobs[i];
        cli().env("SOLIDCRAFT_GPU", "cpu").args(["run", "--in"]).arg(source).arg("--save").arg(destination).output().unwrap()
    });
    for ((index, document, source, destination, bytes), output) in jobs.into_iter().zip(outputs) {
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let reopened = io::read_design(&std::fs::read(&destination).unwrap()).unwrap();
        assert_eq!(reopened.metadata, document.metadata);
        // #4907: `run --save` maps to Save As, and a borrowed design name
        // follows the destination file's stem instead of keeping the old name.
        assert_eq!(reopened.name, format!("resaved-{index}"));
        assert_eq!(reopened.features, document.features);
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
    }
}

#[test]
fn results_still_save_and_export_the_script_once() {
    let dir = Scratch::new();
    // JSON is explicit here because the fixture edits its saved format tag.
    let saved = dir.0.join("box.json");
    let stl = dir.0.join("box.stl");
    let obj = dir.0.join("box.obj");
    let glb = dir.0.join("box.glb");
    let result = json_output(
        cli()
            .arg("run")
            .arg(dir.script())
            .arg("--results")
            .arg("--save")
            .arg(&saved)
            .arg("--out")
            .arg(&stl)
            .arg("--out")
            .arg(&obj)
            .arg("--out")
            .arg(&glb)
            .output()
            .unwrap(),
    );
    assert_eq!(result.as_array().unwrap().len(), 1);
    assert_eq!(body_count(&saved), 1);
    for exported in [&stl, &obj, &glb] {
        assert!(std::fs::metadata(exported).unwrap().len() > 0);
        assert_eq!(body_count(exported), 1);
    }
}

/// #33370: `run --out part.usdz --purpose distribution` writes the package a phone's viewer opens,
/// meshes alone with Y up; without `--purpose` the file is the one for CAD, as before. Beside it, a
/// `--out` in another format is written as before.
#[test]
fn run_writes_a_usdz_for_viewers() {
    let dir = Scratch::new();
    let script = dir.script();
    let export = |name: &str, extra: &[&str]| {
        let (usdz, stl) = (dir.0.join(name), dir.0.join(format!("{name}.stl")));
        let output = cli().arg("run").arg(&script).args(["--quiet", "--out"]).arg(&usdz).arg("--out").arg(&stl).args(extra).output().unwrap();
        assert!(output.status.success(), "{extra:?}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(stl_triangles(&stl) > 0);
        assert_eq!(body_count(&usdz), 1);
        // The package's layer is text, stored uncompressed.
        String::from_utf8_lossy(&std::fs::read(&usdz).unwrap()).to_string()
    };
    let viewer = export("viewer.usdz", &["--purpose", "distribution"]);
    assert!(viewer.contains("upAxis = \"Y\"") && viewer.contains("def Mesh") && !viewer.contains("BrepArray"), "{viewer}");
    let cad = export("cad.usdz", &[]);
    assert!(cad.contains("upAxis = \"Z\"") && cad.contains("BrepArray"), "{cad}");
}

/// The triangles of a binary STL: the count after its 80-byte header.
fn stl_triangles(path: &Path) -> u32 {
    let bytes = std::fs::read(path).unwrap();
    u32::from_le_bytes(bytes[80..84].try_into().unwrap())
}

/// #12270: `run --out part.stl --quality fine` writes the mesh at that quality, as
/// `file.export`'s `quality` does, without a script to say so.
#[test]
fn run_exports_meshes_at_the_quality_asked_for() {
    let dir = Scratch::new();
    let script = dir.0.join("cylinder.json");
    std::fs::write(&script, json!({"commands": [{"command": "solid.cylinder", "params": {"diameter": 40, "height": 10}}]}).to_string()).unwrap();
    let export = |name: &str, quality: Option<&str>| {
        let stl = dir.0.join(name);
        let mut command = cli();
        command.arg("run").arg(&script).arg("--quiet").arg("--out").arg(&stl);
        if let Some(q) = quality {
            command.args(["--quality", q]);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{quality:?}: {}", String::from_utf8_lossy(&output.stderr));
        stl_triangles(&stl)
    };
    let default = export("default.stl", None);
    let standard = export("standard.stl", Some("standard"));
    let fine = export("fine.stl", Some("fine"));
    let finest = export("finest.stl", Some("finest"));
    assert_eq!(default, standard);
    assert!(standard < fine && fine < finest, "standard {standard}, fine {fine}, finest {finest}");
}

#[test]
fn results_with_base_design_and_quiet_still_report_and_save() {
    let dir = Scratch::new();
    let script = dir.script();
    let base = dir.0.join("base.solidcraft");
    let saved = dir.0.join("combined.solidcraft");
    json_output(cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(&script).arg("--save").arg(&base).output().unwrap());
    let result = json_output(
        cli()
            .env("SOLIDCRAFT_GPU", "cpu")
            .args(["run", "--results", "--quiet", "--in"])
            .arg(&base)
            .arg(&script)
            .arg("--save")
            .arg(&saved)
            .output()
            .unwrap(),
    );
    assert_eq!(result.as_array().unwrap().len(), 1);
    assert_eq!(body_count(&saved), 2);
    assert_eq!(body_count(&base), 1);
}

/// `eval` and its alias must measure the script applied to the input design, rather than
/// silently reporting the input alone (#6861).
#[test]
fn eval_runs_its_script_on_the_in_design() {
    let dir = Scratch::new();
    let base = dir.0.join("base.solidcraft");
    let script = dir.0.join("add.json");
    json_output(cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(dir.script()).arg("--save").arg(&base).output().unwrap());
    let original = std::fs::read(&base).unwrap();
    std::fs::write(
        &script,
        json!({"commands": [{"command": "solid.box", "params": {"length": 5, "width": 3, "height": 4, "corner": [10, 0, 0]}}]}).to_string(),
    )
    .unwrap();
    let base_script = dir.script();
    let commands = ["eval", "inspect"];
    let outputs = run_parallel(16, |idx| {
        let command = commands[idx / 8];
        let k = idx % 8;
        if k < 4 {
            let input = if k < 2 { &base } else { &base_script };
            let named_input = k % 2 == 1;
            let mut c = cli();
            c.arg(command);
            if named_input {
                c.arg("--in");
            }
            c.arg(input).output().unwrap()
        } else {
            let sub = k - 4;
            let input_first = sub >= 2;
            let to_file = sub % 2 == 1;
            let mut c = cli();
            c.arg(command);
            if input_first {
                c.arg("--in").arg(&base).arg(&script);
            } else {
                c.arg(&script).arg("--in").arg(&base);
            }
            if to_file {
                c.arg("--json-out").arg(dir.0.join(format!("measurement-{idx}.json")));
            }
            c.output().unwrap()
        }
    });
    for (idx, output) in outputs.into_iter().enumerate() {
        let command = commands[idx / 8];
        let k = idx % 8;
        if k < 4 {
            let measured = json_output(output);
            assert_eq!(measured["body_count"], 1);
            assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - 24.0).abs() < 1e-6);
        } else {
            let sub = k - 4;
            let input_first = sub >= 2;
            let to_file = sub % 2 == 1;
            let measured = if to_file {
                assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
                assert!(output.stdout.is_empty());
                serde_json::from_slice(&std::fs::read(dir.0.join(format!("measurement-{idx}.json"))).unwrap()).unwrap()
            } else {
                json_output(output)
            };
            assert_eq!(measured["body_count"], 2, "{command}, input_first={input_first}, to_file={to_file}");
            assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - 84.0).abs() < 1e-6);
            assert_eq!(measured["timeline"].as_array().unwrap().len(), 2, "the script runs exactly once");
        }
    }
    assert_eq!(std::fs::read(&base).unwrap(), original, "evaluation never saves its changes to the input");
}

#[test]
fn eval_propagates_script_errors_before_writing_a_report() {
    let dir = Scratch::new();
    let base = dir.script();
    let script = dir.0.join("bad.json");
    for command in ["eval", "inspect"] {
        for contents in ["{", r#"{"commands":[{"command":"missing.command","params":{}}]}"#] {
            std::fs::write(&script, contents).unwrap();
            let report = dir.0.join("report.json");
            let output = cli().arg(command).arg(&script).arg("--in").arg(&base).arg("--json-out").arg(&report).output().unwrap();
            assert_eq!(output.status.code(), Some(1));
            assert!(!output.stderr.is_empty());
            assert!(output.stdout.is_empty());
            assert!(!report.exists());
        }
    }
}

/// #20926: `eval` takes `--quiet` as `run` does: nothing on stdout, a `--json-out` report still
/// written, and the exit status unchanged.
#[test]
fn eval_takes_quiet_like_run() {
    let dir = Scratch::new();
    let script = dir.script();
    let report = dir.0.join("report.json");
    for command in ["eval", "inspect"] {
        let output = cli().arg(command).arg(&script).arg("--quiet").output().unwrap();
        assert!(output.status.success(), "{command}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(output.stdout.is_empty(), "{command}: {}", String::from_utf8_lossy(&output.stdout));
        let _ = std::fs::remove_file(&report);
        let output = cli().arg(command).arg("--quiet").arg(&script).arg("--json-out").arg(&report).output().unwrap();
        assert!(output.status.success(), "{command}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(output.stdout.is_empty());
        let written: Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
        assert!(written["body_count"].is_number(), "{written}");
    }
}

#[test]
fn eval_rejects_unknown_options_and_missing_input_values_before_writing_a_report() {
    let dir = Scratch::new();
    let script = dir.script();
    let report = dir.0.join("report.json");
    for command in ["eval", "inspect"] {
        for (options, message) in [(&["--frobnicate", "1"][..], "doesn't take --frobnicate"), (&["--in"][..], "--in needs a value")] {
            for options_first in [false, true] {
                std::fs::write(&report, b"previous report").unwrap();
                let mut c = cli();
                c.arg(command);
                if options_first {
                    c.args(options).arg("--json-out").arg(&report).arg(&script);
                } else {
                    c.arg(&script).args(options).arg("--json-out").arg(&report);
                }
                // A following option also proves that --in cannot consume a flag as its value.
                let output = c.output().unwrap();
                assert_eq!(output.status.code(), Some(1), "{command}, {options:?}");
                let error = String::from_utf8_lossy(&output.stderr);
                assert!(error.contains(message), "{command}: {error}");
                assert!(output.stdout.is_empty());
                assert_eq!(std::fs::read(&report).unwrap(), b"previous report");
            }
        }
    }
}

#[test]
fn results_propagate_output_errors() {
    let dir = Scratch::new();
    let blocked = dir.0.join("blocked");
    std::fs::write(&blocked, b"not a folder").unwrap();
    for flag in ["--save", "--out"] {
        let path = blocked.join(if flag == "--save" { "box.solidcraft" } else { "box.stl" });
        let output = cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(dir.script()).arg("--results").arg(flag).arg(&path).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(!output.stderr.is_empty());
        assert!(output.stdout.is_empty());
        assert!(!path.exists());
    }
}

#[test]
fn results_without_script_still_fail() {
    let dir = Scratch::new();
    let base = dir.0.join("base.solidcraft");
    json_output(cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(dir.script()).arg("--save").arg(&base).output().unwrap());
    let output = cli().args(["run", "--results", "--in"]).arg(&base).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--results needs a script"));
}

/// A design saved before the rename, with the old extension and format tag, still opens by its
/// contents; re-saving writes the current tag.
#[test]
fn legacy_extension_and_format_tag_still_open() {
    let dir = Scratch::new();
    // JSON is explicit here because the fixture edits its saved format tag.
    let saved = dir.0.join("box.json");
    json_output(cli().arg("run").arg(dir.script()).arg("--save").arg(&saved).output().unwrap());
    let text = std::fs::read_to_string(&saved).unwrap();
    assert!(text.contains("\"solidcraft/"), "new designs carry the current tag");
    let legacy = dir.0.join("old.solvecraft");
    std::fs::write(&legacy, text.replace("\"solidcraft/", "\"solvecraft/")).unwrap();
    assert_eq!(body_count(&legacy), 1);
    let resaved = dir.0.join("resaved.solidcraft");
    json_output(
        cli().env("SOLIDCRAFT_GPU", "cpu").args(["run", "--in"]).arg(&legacy).arg(dir.script()).arg("--save").arg(&resaved).output().unwrap(),
    );
    assert_eq!(body_count(&resaved), 2);
    let reopened = solidcraft_engine::io::read_design(&std::fs::read(&resaved).unwrap()).unwrap();
    assert!(reopened.to_json().contains("\"solidcraft/"));
    // `.solidcraft` (before `.sc`) opens as `--in` and as the design to evaluate; `.sc` too.
    let current = dir.0.join("current.sc");
    json_output(
        cli().env("SOLIDCRAFT_GPU", "cpu").args(["run", "--in"]).arg(&resaved).arg(dir.script()).arg("--save").arg(&current).output().unwrap(),
    );
    assert_eq!(body_count(&current), 3);
    assert!(solidcraft_engine::io::is_design_container(&std::fs::read(&current).unwrap()), "a .sc file is a design container");
    // The pre-rename extension is no longer ours, but a container saved under it opens by contents.
    let legacy_container = dir.0.join("container.solvecraft");
    std::fs::copy(&current, &legacy_container).unwrap();
    assert_eq!(body_count(&legacy_container), 3);
}

/// `snapshot` starts from `--in` as `run` does (its script runs on that design), and refuses an
/// option it doesn't take rather than ignoring it.
#[test]
fn snapshot_runs_its_script_on_the_in_design() {
    let dir = Scratch::new();
    let base = dir.0.join("base.solidcraft");
    json_output(cli().arg("run").arg(dir.script()).arg("--save").arg(&base).output().unwrap());
    let shifted = dir.0.join("shifted.json");
    std::fs::write(
        &shifted,
        json!({"commands": [{"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4, "corner": [10, 0, 0]}}]}).to_string(),
    )
    .unwrap();
    let shot = |name: &str, args: &[&std::ffi::OsStr]| {
        let png = dir.0.join(name);
        json_output(cli().arg("snapshot").args(args).arg("--out").arg(&png).args(["--width", "64", "--height", "48"]).output().unwrap());
        std::fs::read(&png).unwrap()
    };
    let has_gpu = match solidcraft_viewport_gpu::capture::shared(solidcraft_gpu::env::policy().unwrap_or_else(|e| panic!("{e}"))) {
        Ok(_) => true,
        Err(e @ solidcraft_viewport_gpu::GpuError::NoAdapter(_)) if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() => {
            eprintln!("pictures left out: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    };
    let bad_cases = [
        (["--frobnicate", "1"], "doesn't take --frobnicate"),
        (["--width", "wide"], "--width must be 16 to 8192"),
        (["second.json", "--no-grid"], "snapshot takes one script or design, and `second.json` is a second one"),
    ];
    let gpu_count = if has_gpu { 3 } else { 0 };
    enum ShotOrBad {
        Png(Vec<u8>),
        Bad(Output),
    }
    let results = run_parallel(gpu_count + bad_cases.len(), |idx| {
        if idx < gpu_count {
            let (name, args): (&str, Vec<&std::ffi::OsStr>) = match idx {
                0 => ("alone.png", vec![shifted.as_os_str()]),
                1 => ("on_base.png", vec![shifted.as_os_str(), "--in".as_ref(), base.as_os_str()]),
                _ => ("base.png", vec!["--in".as_ref(), base.as_os_str()]),
            };
            ShotOrBad::Png(shot(name, &args))
        } else {
            let (bad, _) = bad_cases[idx - gpu_count];
            let out = cli().arg("snapshot").arg(&base).arg("--out").arg(dir.0.join(format!("x-{idx}.png"))).args(bad).output().unwrap();
            ShotOrBad::Bad(out)
        }
    });
    if has_gpu {
        let png = |i: usize| match &results[i] {
            ShotOrBad::Png(p) => p,
            ShotOrBad::Bad(_) => unreachable!(),
        };
        assert_ne!(png(0), png(1), "the script ran on the --in design");
        assert_ne!(png(2), png(1));
    }
    for (i, (_, says)) in bad_cases.iter().enumerate() {
        let ShotOrBad::Bad(output) = &results[gpu_count + i] else { unreachable!() };
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains(says), "{}", String::from_utf8_lossy(&output.stderr));
    }
}

/// An unknown command's error suggests the id that was meant first; other close ids (such as
/// `drawing.open`) may follow it.
#[test]
fn unknown_command_suggests_the_closest_id() {
    let misspelled_window = cli().args(["exec", "tab.window.clsoe"]).output().unwrap();
    assert_eq!(misspelled_window.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&misspelled_window.stderr).contains("did you mean `tab.window.close`"));
    let output = cli().args(["exec", "file.open"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("did you mean `doc.open`, `panel.open` or `drawing.open`?"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    // An MCP tool's name suggests the command it stands for (#20925).
    for (tool, command) in [("set_parameter", "parameters.change"), ("measure", "inspect.measure"), ("inspect-design", "document.inspect")] {
        let output = cli().args(["exec", tool]).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(&format!("(did you mean `{command}`")), "{tool}: {stderr}");
    }
}

/// #1833: `--timings` reports each command's time instead of the measurement, `--profile` adds
/// the kernel's share, `--results` puts the results beside them, and files are still written.
#[test]
fn timings_and_profile_report_each_command() {
    let dir = Scratch::new();
    let script = dir.script();
    let saved = dir.0.join("timed.solidcraft");
    let t = json_output(cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(&script).arg("--timings").arg("--save").arg(&saved).output().unwrap());
    let rows = t["timings"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0]["index"].as_u64(), rows[0]["command"].as_str()), (Some(0), Some("solid.box")));
    assert!(rows[0]["ms"].as_f64().is_some() && t["total_ms"].as_f64().is_some(), "{t}");
    assert!(rows[0].get("profile").is_none() && t.get("results").is_none(), "{t}");
    assert_eq!(body_count(&saved), 1);

    let rest = run_parallel(3, |idx| match idx {
        0 => cli().arg("run").arg("--profile").arg(&script).arg("--results").output().unwrap(),
        1 => cli().arg("run").arg(&script).arg("--results").output().unwrap(),
        _ => cli().arg("run").arg("--in").arg(&saved).arg("--timings").output().unwrap(),
    });
    let mut it = rest.into_iter();
    // --profile alone implies --timings; a flag before the script doesn't eat it.
    let t = json_output(it.next().unwrap());
    let p = &t["timings"][0]["profile"];
    for k in ["boolean_ms", "tessellate_ms", "other_ms"] {
        assert!(p[k].as_f64().is_some_and(|ms| ms >= 0.0), "{k}: {t}");
    }
    assert_eq!(t["results"].as_array().map(Vec::len), Some(1), "{t}");

    // --results alone stays a plain array.
    assert!(json_output(it.next().unwrap()).is_array());

    let output = it.next().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--timings needs a script"));
}

/// #6921: `--param-check` checks a script's steps against their contracts on every path `run`
/// takes (a script alone, on an `--in` design or script, with `--results`, `--timings` or
/// `--profile`), and a warning reaches stderr even when a later step fails.
#[test]
fn param_check_reaches_every_script_run_takes() {
    let dir = Scratch::new();
    let typo = dir.0.join("typo.json");
    let step = json!({"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4, "operaton": "new"}});
    std::fs::write(&typo, json!({"commands": [step.clone()]}).to_string()).unwrap();
    let base = dir.0.join("base.solidcraft");
    json_output(cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(dir.script()).arg("--save").arg(&base).output().unwrap());
    let failing = dir.0.join("failing.json");
    let fail = json!({"command": "solid.extrude", "params": {"sketch": "Nope"}});
    std::fs::write(&failing, json!({"commands": [step, fail]}).to_string()).unwrap();
    let start = dir.script();
    let (typo, base, start) = (typo.to_str().unwrap(), base.to_str().unwrap(), start.to_str().unwrap());
    let paths: [&[&str]; 6] = [&[], &["--in", base], &["--in", start], &["--results"], &["--timings"], &["--timings", "--profile"]];
    let fail_extras: [&[&str]; 2] = [&[], &["--timings"]];
    let bad_levels: [(&[&str], &str); 2] = [
        (&["--param-check", "loud"], "--param-check wants off, warn or strict, not `loud`"),
        (&["--param-check"], "run: --param-check wants off, warn or strict"),
    ];
    // Run all 17 independent CLI invocations concurrently (each using its own save path).
    let total = 1 + paths.len() + paths.len() + fail_extras.len() + bad_levels.len();
    let outputs: Vec<(Output, Option<PathBuf>)> = run_parallel(total, |idx| {
        if idx == 0 {
            let saved = dir.0.join("saved-off.solidcraft");
            let out = cli().env("SOLIDCRAFT_GPU", "cpu").args(["run", typo, "--save"]).arg(&saved).output().unwrap();
            (out, Some(saved))
        } else if idx <= paths.len() {
            let extra = paths[idx - 1];
            let saved = dir.0.join(format!("saved-warn-{idx}.solidcraft"));
            let out = cli()
                .env("SOLIDCRAFT_GPU", "cpu")
                .args(["run", typo, "--save"])
                .arg(&saved)
                .args(["--param-check", "warn"])
                .args(extra)
                .output()
                .unwrap();
            (out, Some(saved))
        } else if idx <= 2 * paths.len() {
            let extra = paths[idx - 1 - paths.len()];
            let saved = dir.0.join(format!("saved-strict-{idx}.solidcraft"));
            let out = cli()
                .env("SOLIDCRAFT_GPU", "cpu")
                .args(["run", typo, "--save"])
                .arg(&saved)
                .args(["--param-check", "strict"])
                .args(extra)
                .output()
                .unwrap();
            (out, Some(saved))
        } else if idx <= 2 * paths.len() + fail_extras.len() {
            let extra = fail_extras[idx - 1 - 2 * paths.len()];
            let out = cli().arg("run").arg(&failing).args(["--param-check", "warn"]).args(extra).output().unwrap();
            (out, None)
        } else {
            let (bad, _) = bad_levels[idx - 1 - 2 * paths.len() - fail_extras.len()];
            let out = cli().args(["run", typo]).args(bad).output().unwrap();
            (out, None)
        }
    });

    // Off, the default: the step runs as it always has, without a word.
    let (off, off_saved) = &outputs[0];
    assert!(off.status.success() && !String::from_utf8_lossy(&off.stderr).contains("operaton"), "{off:?}");
    assert_eq!(body_count(off_saved.as_ref().unwrap()), 1);

    // Warn: each path runs the step, saves, and reports it on stderr; `--results` keeps it too.
    for (i, extra) in paths.iter().enumerate() {
        let (output, saved) = &outputs[1 + i];
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{extra:?}: {stderr}");
        assert!(stderr.contains("step 1: unknown key `operaton`; did you mean `operation`?"), "{extra:?}: {stderr}");
        assert!(saved.as_ref().unwrap().exists(), "{extra:?}");
        if *extra == ["--results"] {
            let results: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert!(results[0]["param_warnings"][0].as_str().is_some_and(|w| w.contains("operaton")), "{results}");
        }
    }

    // Strict: on each path the run stops at the step, and nothing is written.
    for (i, extra) in paths.iter().enumerate() {
        let (output, saved) = &outputs[1 + paths.len() + i];
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{extra:?}: {stderr}");
        assert!(stderr.contains("unknown key `operaton`"), "{extra:?}: {stderr}");
        assert!(!saved.as_ref().unwrap().exists(), "{extra:?}");
    }

    // Warn, with a later step that fails: the run fails, and the first step's warning is still
    // reported, timed or not.
    for (i, extra) in fail_extras.iter().enumerate() {
        let (output, _) = &outputs[1 + 2 * paths.len() + i];
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{extra:?}: {stderr}");
        assert!(stderr.contains("step 1: unknown key `operaton`") && stderr.contains("no sketch `Nope`"), "{extra:?}: {stderr}");
    }

    // A level it doesn't know and a missing value fail.
    for (i, (bad, says)) in bad_levels.iter().enumerate() {
        let (output, _) = &outputs[1 + 2 * paths.len() + fail_extras.len() + i];
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{bad:?}: {stderr}");
        assert!(stderr.contains(says), "{bad:?}: {stderr}");
    }
}

fn render_setup_script(dir: &Scratch, job: Value) -> PathBuf {
    let path = dir.0.join("render.json");
    std::fs::write(
        &path,
        json!({"commands":[
            {"command":"solid.box","params":{"length":10,"width":10,"height":10}},
            {"command":"render.settings.set","params":{"name":"Portable setup","set":{"width":16,"height":16,"job":job}}}
        ]})
        .to_string(),
    )
    .unwrap();
    path
}

#[cfg(feature = "raytrace-cpu")]
#[test]
fn render_uses_typed_cpu_setups_from_scripts_and_saved_designs() {
    let cases = [json!({}), json!({"progressive":{"samples_per_pixel":3,"seed":81},"lights":[]})];
    run_parallel(cases.len(), |idx| {
        let options = &cases[idx];
        let dir = Scratch::new();
        let script = render_setup_script(&dir, json!({"method":"cpu_raytrace","options":options}));
        let image = dir.0.join("script.png");
        let saved = dir.0.join("portable.solidcraft");
        let (result, _) = std::thread::scope(|s| {
            let render_job = s.spawn(|| {
                json_output(
                    cli()
                        .arg("render")
                        .arg(&script)
                        .args(["--setup", "Portable setup", "--out"])
                        .arg(&image)
                        .env("SOLIDCRAFT_GPU", "must-not-be-read-for-cpu")
                        .output()
                        .unwrap(),
                )
            });
            let save_job =
                s.spawn(|| json_output(cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(&script).arg("--save").arg(&saved).output().unwrap()));
            (render_job.join().unwrap(), save_job.join().unwrap())
        });
        assert_eq!(result["preflight"]["resolved"]["executor"], "cpu-raytrace");
        assert_eq!(result["preflight"]["admission"]["host_memory"]["policy"], "available_ram");
        assert_eq!(result["export"]["frame"]["executor"], "cpu-raytrace");
        assert_eq!(result["preflight"]["request"]["integrator"], "raytrace");
        assert_eq!(result["preflight"]["request"]["raytrace"].get("progressive"), options.get("progressive"));
        let png = image::load_from_memory(&std::fs::read(&image).unwrap()).unwrap();
        assert_eq!((png.width(), png.height()), (16, 16));

        let original = std::fs::read(&saved).unwrap();
        let overridden = dir.0.join("overridden.png");
        let result = json_output(
            cli()
                .arg("render")
                .arg(&saved)
                .args(["--setup", "Portable setup", "--out"])
                .arg(&overridden)
                .args(["--width", "12", "--height", "8", "--exposure", "1.25", "--legacy-memory-admission"])
                .env("SOLIDCRAFT_GPU", "must-not-be-read-for-cpu")
                .output()
                .unwrap(),
        );
        assert_eq!(result["preflight"]["admission"]["host_memory"]["policy"], "software_pool_only");
        assert_eq!(result["preflight"]["request"]["width"], 12);
        assert_eq!(result["preflight"]["request"]["height"], 8);
        assert_eq!(result["preflight"]["request"]["raytrace"]["exposure_ev"], 1.25);
        assert_eq!(result["export"]["frame"]["executor"], "cpu-raytrace");
        assert_eq!(result["preflight"]["request"]["raytrace"].get("progressive"), options.get("progressive"));
        let png = image::load_from_memory(&std::fs::read(overridden).unwrap()).unwrap();
        assert_eq!((png.width(), png.height()), (12, 8));
        assert_eq!(std::fs::read(saved).unwrap(), original, "CLI overrides must not rewrite saved intent");
    });
}

#[test]
fn render_preserves_typed_raster_and_legacy_runtime_controls() {
    for job in [Value::Null, json!({"method":"raster","transparent_background":true})] {
        let dir = Scratch::new();
        let script = render_setup_script(&dir, job.clone());
        let out = dir.0.join("raster.png");
        let mut command = cli();
        command
            .arg("render")
            .arg(&script)
            .args(["--setup", "Portable setup", "--out"])
            .arg(&out)
            .env("SOLIDCRAFT_GPU", "must-not-be-read-for-raster");
        if job.is_null() {
            command.arg("--transparent");
        }
        let result = json_output(command.output().unwrap());
        assert_eq!(result["preflight"]["resolved"]["executor"], "cpu-product");
        assert_eq!(result["export"]["frame"]["executor"], "cpu-product");
        assert_eq!(result["preflight"]["request"]["transparent_background"], true);
        assert!(std::fs::read(out).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}

#[test]
fn typed_render_rejects_explicit_runtime_flags_before_gpu_or_option_file_reads() {
    let dir = Scratch::new();
    let script = render_setup_script(&dir, json!({"method":"gpu_path","options":{"samples":64,"seed":0}}));
    let out = dir.0.join("existing.png");
    std::fs::write(&out, b"previous completed image").unwrap();
    for flags in [
        &["--progressive"][..],
        &["--transparent"][..],
        &["--samples", "64"][..],
        &["--max-depth", "8"][..],
        &["--seed", "0"][..],
        &["--lighting", "deliberately-missing-lighting.json"][..],
        &["--tone-map", "reinhard"][..],
        &["--environment", "deliberately-missing-environment.json"][..],
    ] {
        let output = cli()
            .arg("render")
            .arg(&script)
            .args(["--setup", "Portable setup", "--out"])
            .arg(&out)
            .arg("--overwrite")
            .args(flags)
            .env("SOLIDCRAFT_GPU", "must-not-be-read-for-conflicts")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(&format!("{} cannot accompany a typed saved render setup", flags[0])), "{error}");
        assert!(output.stdout.is_empty());
        assert_eq!(std::fs::read(&out).unwrap(), b"previous completed image");
    }
}

#[test]
fn typed_gpu_render_selects_its_host_without_a_progressive_runtime_flag() {
    // A deliberately invalid policy proves that dispatch reached the GPU host
    // without depending on an adapter or accepting a CPU fallback. The legacy
    // --progressive path must still reach that same host-selection boundary.
    for job in [json!({"method":"gpu_path","options":{"samples":2}}), Value::Null] {
        let dir = Scratch::new();
        let script = render_setup_script(&dir, job.clone());
        let out = dir.0.join("gpu.png");
        let mut command = cli();
        command
            .arg("render")
            .arg(&script)
            .args(["--setup", "Portable setup", "--out"])
            .arg(&out)
            .arg("--legacy-memory-admission")
            .env("SOLIDCRAFT_GPU", "not-a-gpu-policy");
        if job.is_null() {
            command.arg("--progressive");
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("SOLIDCRAFT_GPU must be auto, hardware, software or cpu"), "{error}");
        assert!(!out.exists());
    }
}

#[test]
fn render_setup_overrides_obey_shared_validation_before_host_initialization() {
    let dir = Scratch::new();
    let script = render_setup_script(&dir, json!({"method":"cpu_raytrace","options":{"progressive":{"samples_per_pixel":64}}}));
    let out = dir.0.join("invalid.png");
    // 1024 * 1024 * 64 exceeds the unchanged default Compact camera-sample
    // budget. Admission must name that envelope before initializing any host.
    for (flags, message) in [
        (&["--width", "1024", "--height", "1024"][..], "CPU Compact exceeds its 16777216 camera-sample admission"),
        (&["--width", "0"][..], "render output must be at least"),
        (&["--exposure", "NaN"][..], "render exposure must be finite"),
    ] {
        let output = cli()
            .arg("render")
            .arg(&script)
            .args(["--setup", "Portable setup", "--out"])
            .arg(&out)
            .args(flags)
            .env("SOLIDCRAFT_GPU", "must-not-be-read-for-invalid-settings")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "{error}");
        assert!(!out.exists());
    }
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn explicit_plugin_host_settings_allow_reviewed_larger_requests_and_reject_bad_policy() {
    let scratch = Scratch::new();
    let package = scratch.0.join("sample");
    std::fs::create_dir(&package).unwrap();
    let (package_id, version) = solidcraft_engine::plugin::API.split_once('@').unwrap();
    let wat = include_str!("../../../crates/engine/src/plugin/fixture.wat")
        .replace("\r\n", "\n")
        .replace("__PACKAGE__", package_id)
        .replace("__VERSION__", version)
        .replace(
            "      call $box\n      call $box\n",
            "      call $box\n      call $box i32.const 2048 memory.grow i32.const -1 i32.eq if unreachable end\n",
        );
    assert!(wat.contains("memory.grow"), "the fixture must actually request more than 128 MiB");
    std::fs::write(package.join("plugin.wasm"), wat::parse_str(wat).unwrap()).unwrap();
    let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["commands@0.1"],"runtime":{"module":"plugin.wasm","entries":["make"],"commands":["solid.box"],"limits":{"fuel":200_000_000_000_u64,"memory_mib":256,"host_calls":300,"deadline_ms":80000}}});
    std::fs::write(package.join("plugin.json"), manifest.to_string()).unwrap();
    let args = json!({"path":package}).to_string();
    let inspected = json_output(cli().args(["exec", "plugin.inspect", &args]).output().unwrap());
    assert_eq!(inspected["within_host_limits"], false);
    let run = json!({"path":package,"approval":inspected["approval"],"entry":"make"}).to_string();
    let refused = cli().args(["exec", "plugin.run", &run]).output().unwrap();
    assert!(!refused.status.success());
    // The refusal names the plugin, gives both numbers and the CLI setting that raises the ceiling.
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("Sample: it asks for 200000000000 fuel, and plugins may use 100000000000."), "{stderr}");
    assert!(stderr.contains("max_fuel in the --plugin-limits file"), "{stderr}");
    let policy = scratch.0.join("limits.json");
    let allowed = json!({"max_fuel":u64::MAX,"max_memory_mib":512,"max_host_calls":300,"max_deadline_ms":80000});
    std::fs::write(&policy, allowed.to_string()).unwrap();
    let high = json_output(cli().arg("--plugin-limits").arg(&policy).args(["exec", "plugin.inspect", &args]).output().unwrap());
    assert_eq!(high["within_host_limits"], true);
    assert_eq!(high["host_limits"]["max_fuel"].as_u64(), Some(u64::MAX));
    assert_eq!(high["host_limits"]["max_host_calls"], 300);
    assert_eq!(high["host_limits"]["max_deadline_ms"], 80000);
    let output = cli().env_remove("RUST_LOG").arg("--plugin-limits").arg(&policy).args(["exec", "plugin.run", &run]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("fuel_consumed="), "fuel diagnostics are opt-in");
    let debug = cli().env_remove("RUST_LOG").arg("--debug").arg("--plugin-limits").arg(&policy).args(["exec", "plugin.run", &run]).output().unwrap();
    assert!(debug.status.success(), "{}", String::from_utf8_lossy(&debug.stderr));
    let stderr = String::from_utf8_lossy(&debug.stderr);
    let fuel = stderr.lines().find(|line| line.contains("craft_plugin_wasm") && line.contains("fuel_consumed="));
    assert!(fuel.is_some(), "--debug must include shared plugin runtime diagnostics: {stderr}");
    let fuel = fuel.unwrap();
    let counter = |name: &str| fuel.split_once(&format!("{name}=")).unwrap().1.split([',', ' ']).next().unwrap().parse::<u64>().unwrap();
    let (consumed, remaining, limit) = (counter("fuel_consumed"), counter("fuel_remaining"), counter("fuel_limit"));
    assert!(consumed > 0 && remaining < limit);
    assert_eq!(limit, 200_000_000_000);
    assert_eq!(consumed + remaining, limit);
    // The reply carries the same figures without `--debug`, beside the run's limits (#26189).
    let usage = serde_json::from_slice::<Value>(&output.stdout).unwrap()["usage"].clone();
    assert_eq!((&usage["fuel_consumed"], &usage["fuel_limit"]), (&json!(consumed), &json!(limit)), "{usage}");
    assert_eq!((&usage["host_calls"], &usage["host_calls_limit"]), (&json!(2), &json!(300)), "{usage}");
    // The fixture grows its memory by 2048 pages, past the 128 MiB default ceiling, of the 256 MiB it asks for.
    let (peak, memory_limit) = (usage["memory_peak_bytes"].as_u64().unwrap(), usage["memory_limit_bytes"].as_u64().unwrap());
    assert!(peak > 128 << 20 && peak <= memory_limit && memory_limit == 256 << 20, "{usage}");
    assert!(usage["running_ms"].as_u64().unwrap() <= 80000 && usage["deadline_ms"] == 80000, "{usage}");
    let mut bom = vec![0xef, 0xbb, 0xbf];
    bom.extend(json!({"max_memory_mib":512}).to_string().as_bytes());
    std::fs::write(&policy, bom).unwrap();
    let high = json_output(cli().arg("--plugin-limits").arg(&policy).args(["exec", "plugin.inspect", &args]).output().unwrap());
    assert_eq!(high["host_limits"]["max_fuel"].as_u64(), Some(100_000_000_000));
    assert_eq!(high["host_limits"]["max_memory_mib"], 512);
    assert_eq!(high["within_host_limits"], false, "omitted fields keep the original ceiling");
    for extra in [vec!["exec", "plugin.inspect", "{}", "--connect", "127.0.0.1:1"], vec!["mcp"]] {
        let output = cli().arg(format!("--plugin-limits={}", policy.display())).args(extra).output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("controls local sessions"), "refuse before any connection attempt");
    }
    // Change only the ceiling under test from the policy that successfully ran this package.
    // Require the startup diagnostic: failures during plugin.run instead name Sample.
    for field in ["max_host_calls", "max_deadline_ms"] {
        let mut bad = allowed.clone();
        bad[field] = json!(0);
        std::fs::write(&policy, bad.to_string()).unwrap();
        let output = cli().arg("--plugin-limits").arg(&policy).args(["exec", "plugin.run", &run]).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{field}: {stderr}");
        assert!(stderr.contains("error: plugin: invalid manifest field host_limits: requires positive"), "{field}: {stderr}");
    }
    for bad in [json!({"max_fuel":0}), json!({"max_memory_mib":4097}), json!({"max_fuel":1.25}), json!({"unknown":true})] {
        std::fs::write(&policy, bad.to_string()).unwrap();
        let o = cli().arg("--plugin-limits").arg(&policy).args(["exec", "plugin.run", &run]).output().unwrap();
        assert!(!o.status.success());
    }
}

/// `--keep-plugin-approvals`: a plugin installed and approved in one run keeps its approvals in the
/// next, until they are revoked. Without it (the default) approvals last for the run; nothing
/// outside `--plugins-dir` is read or written.
#[test]
fn plugin_approvals_are_kept_between_runs_only_when_asked() {
    let scratch = Scratch::new();
    let plugins = scratch.0.join("plugins");
    let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["commands@0.1"],"runtime":{"module":"plugin.wasm","entries":["make"],"commands":["solid.box"],"limits":{"fuel":10_000_000_000_000_u64,"memory_mib":256,"deadline_ms":30000}}});
    let zip = scratch.0.join("sample.zip");
    let bytes = solidcraft_engine::io::safe_zip::write(&[("plugin.json", manifest.to_string().as_bytes()), ("plugin.wasm", b"inert bytes")]).unwrap();
    std::fs::write(&zip, bytes).unwrap();
    let run = |keep: bool, command: &str, params: Value| {
        let mut cli = cli();
        cli.arg("--plugins-dir").arg(&plugins);
        if keep {
            cli.arg("--keep-plugin-approvals");
        }
        cli.args(["exec", command, &params.to_string()]).output().unwrap()
    };
    let exec = |command: &str, params: Value| run(true, command, params);
    let inspect = json!({"path": plugins.join("sample")});
    // The default: approved for that run only, nothing stored.
    json_output(run(false, "plugin.install", json!({"path": zip, "approve": {"fuel":10_000_000_000_000_u64,"memory_mib": 256}})));
    assert!(plugins.join("sample").is_dir() && !plugins.join(".grants").exists());
    assert_eq!(json_output(run(false, "plugin.inspect", inspect.clone()))["within_host_limits"], false);
    json_output(exec("plugin.install", json!({"path": zip, "replace": true, "approve": {"fuel":10_000_000_000_000_u64,"memory_mib": 256}})));
    assert!(plugins.join(".grants/sample.json").is_file());
    assert_eq!(json_output(run(false, "plugin.inspect", inspect.clone()))["within_host_limits"], false, "not read without the flag");
    assert_eq!(json_output(exec("plugin.inspect", inspect.clone()))["within_host_limits"], true, "the approved fuel and memory, in a later run");
    let listed = json_output(exec("plugin.grants", json!({})));
    assert_eq!((listed["grants"][0]["status"].as_str(), listed["grants"][0]["memory_mib"].as_u64()), (Some("current"), Some(256)));
    assert_eq!(listed["grants"][0]["fuel"], 10_000_000_000_000_u64);
    assert_eq!(json_output(exec("plugin.revoke", json!({"id": "sample"})))["revoked"], true);
    assert_eq!(json_output(exec("plugin.inspect", inspect))["within_host_limits"], false, "revoked: the app's ceiling again");
    assert_eq!(json_output(exec("plugin.grants", json!({})))["grants"], json!([]));
    for bad in [vec!["--plugins-dir"], vec!["--plugins-dir=", "commands"], vec!["--plugins-dir", "a", "--plugins-dir", "b", "commands"]] {
        let output = cli().args(bad).output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("--plugins-dir"));
    }
    for flag in ["--plugins-dir", "--keep-plugin-approvals"] {
        let mut connected = cli();
        connected.arg(flag);
        if flag == "--plugins-dir" {
            connected.arg(&plugins);
        }
        let connected = connected.args(["exec", "plugin.grants", "{}", "--connect", "127.0.0.1:1"]).output().unwrap();
        assert!(String::from_utf8_lossy(&connected.stderr).contains("control local sessions"), "{flag}: refused before any connection attempt");
    }
}

/// `run --save` over a design another SolidCraft has open (#16199): the save still happens, and
/// stderr names who has it open. A stale lock (its app is gone) and no lock say nothing.
#[test]
fn run_save_warns_when_another_solidcraft_has_the_design_open() {
    let scratch = Scratch::new();
    let script = scratch.script();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let subdirs = ["none", "open", "stale"].map(|name| {
        let d = scratch.0.join(name);
        std::fs::create_dir(&d).unwrap();
        d
    });
    let write_lock = |dir: &Path, refreshed: u64| {
        let other = json!({"host": "WORKSHOP-PC", "user": "ada", "app": "0.41.0", "pid": 1, "opened": refreshed, "refreshed": refreshed});
        std::fs::write(dir.join(".~b.sc.lock"), other.to_string()).unwrap();
    };
    write_lock(&subdirs[1], now);
    write_lock(&subdirs[2], now - 3600);
    let outputs = run_parallel(3, |idx| {
        let design = subdirs[idx].join("b.sc");
        let out = cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(&script).arg("--save").arg(&design).arg("--quiet").output().unwrap();
        (design, out)
    });
    let (_, none) = &outputs[0];
    assert!(none.status.success(), "{}", String::from_utf8_lossy(&none.stderr));
    assert!(none.stderr.is_empty(), "no lock: {}", String::from_utf8_lossy(&none.stderr));

    let (open_design, open) = &outputs[1];
    assert!(open.status.success(), "{}", String::from_utf8_lossy(&open.stderr));
    assert!(open_design.exists(), "saved all the same");
    let warning = String::from_utf8_lossy(&open.stderr);
    assert!(warning.contains("warning") && warning.contains("ada") && warning.contains("WORKSHOP-PC") && warning.contains("0.41.0"), "{warning}");

    let (_, stale) = &outputs[2];
    assert!(stale.status.success() && stale.stderr.is_empty(), "a stale lock: {}", String::from_utf8_lossy(&stale.stderr));
}

/// A saved design whose box is `width` by `depth` by 5 mm (20 by 10 mm to start with).
fn parametric_design(scratch: &Scratch) -> PathBuf {
    let mut s = crate::cli_support::session();
    s.run_script(&json!({"commands": [
        {"command": "parameters.add", "params": {"name": "width", "expression": "20 mm"}},
        {"command": "parameters.add", "params": {"name": "depth", "expression": "10 mm"}},
        {"command": "solid.box", "params": {"length": "width", "width": "depth", "height": 5}}
    ]}))
    .unwrap();
    let design = scratch.0.join("parametric.sc");
    s.execute("file.save_as", &json!({"path": design})).unwrap();
    design
}

fn volume(report: &Value) -> f64 {
    report["total"]["volume_mm3"].as_f64().unwrap()
}

#[test]
fn run_param_overrides_a_parameter_without_changing_the_file() {
    let scratch = Scratch::new();
    let design = parametric_design(&scratch);
    let before = std::fs::read(&design).unwrap();
    let outputs = run_parallel(3, |idx| match idx {
        0 => cli().arg("run").arg(&design).output().unwrap(),
        1 => cli().arg("run").arg(&design).args(["--param", "width=30mm"]).output().unwrap(),
        _ => cli().arg("eval").arg(&design).args(["--param", "width=30mm"]).output().unwrap(),
    });
    let mut it = outputs.into_iter();
    assert!((volume(&json_output(it.next().unwrap())) - 1000.0).abs() < 1e-6);
    let changed = json_output(it.next().unwrap());
    assert!((volume(&changed) - 1500.0).abs() < 1e-6, "{changed}");
    let evaluated = json_output(it.next().unwrap());
    assert!((volume(&evaluated) - 1500.0).abs() < 1e-6, "{evaluated}");
    assert_eq!(std::fs::read(&design).unwrap(), before);
}

#[test]
fn run_param_applies_each_override_in_the_order_given() {
    let scratch = Scratch::new();
    let design = parametric_design(&scratch);
    let outputs = run_parallel(2, |idx| match idx {
        0 => cli().arg("run").arg(&design).args(["--param", "width=30mm", "--param", "depth=width / 3"]).output().unwrap(),
        _ => cli().arg("run").arg(&design).args(["--param", "width=30mm", "--param", "width=40mm", "--param", "depth=20mm"]).output().unwrap(),
    });
    let mut it = outputs.into_iter();
    let both = json_output(it.next().unwrap());
    assert!((volume(&both) - 1500.0).abs() < 1e-6, "{both}");
    let again = json_output(it.next().unwrap());
    assert!((volume(&again) - 4000.0).abs() < 1e-6, "{again}");
}

#[test]
fn run_params_file_sets_parameters_and_a_param_after_it_wins() {
    let scratch = Scratch::new();
    let design = parametric_design(&scratch);
    let file = scratch.0.join("params.json");
    std::fs::write(&file, json!({"width": "30 mm", "depth": 20}).to_string()).unwrap();
    let outputs = run_parallel(2, |idx| match idx {
        0 => cli().arg("run").arg(&design).arg("--params-file").arg(&file).output().unwrap(),
        _ => cli().arg("run").arg(&design).arg("--params-file").arg(&file).args(["--param", "depth=10mm"]).output().unwrap(),
    });
    let mut it = outputs.into_iter();
    let set = json_output(it.next().unwrap());
    assert!((volume(&set) - 3000.0).abs() < 1e-6, "{set}");
    let over = json_output(it.next().unwrap());
    assert!((volume(&over) - 1500.0).abs() < 1e-6, "{over}");
}

#[test]
fn run_param_overrides_the_design_given_with_in_before_the_script_runs() {
    let scratch = Scratch::new();
    let design = parametric_design(&scratch);
    let script = scratch.0.join("more.json");
    std::fs::write(
        &script,
        json!({"commands": [{"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1, "corner": [100, 0, 0]}}]}).to_string(),
    )
    .unwrap();
    let out = json_output(cli().arg("run").arg(&script).arg("--in").arg(&design).args(["--param", "width=30mm"]).output().unwrap());
    assert!((volume(&out) - 1501.0).abs() < 1e-6, "{out}");
}

/// #22309: a plain JSON command script is the template. `--param` (and `--params-file`) give a
/// parameter the script adds itself, so the script runs with that value instead of its own, on
/// every path `run` takes and in `eval`, and the script file is left as it was.
#[test]
fn run_param_sets_a_parameter_the_script_adds_itself() {
    let scratch = Scratch::new();
    let template = scratch.0.join("template.json");
    let text = json!({"commands": [
        {"command": "parameters.add", "params": {"name": "width", "expression": "20 mm"}},
        {"command": "parameters.add", "params": {"name": "depth", "value": "10 mm"}},
        {"command": "solid.box", "params": {"length": "width", "width": "depth", "height": 5}}
    ]})
    .to_string();
    std::fs::write(&template, &text).unwrap();
    let file = scratch.0.join("sizes.json");
    std::fs::write(&file, json!({"width": "30 mm", "depth": 20}).to_string()).unwrap();
    let saved = scratch.0.join("cabinet.sc");
    let outputs = run_parallel(7, |idx| match idx {
        0 => cli().arg("run").arg(&template).output().unwrap(),
        1 => cli().arg("run").arg(&template).args(["--param", "width=30mm"]).output().unwrap(),
        2 => cli().arg("run").arg(&template).args(["--param", "depth=20mm", "--param", "width=30mm", "--param", "width=40mm"]).output().unwrap(),
        3 => cli().arg("eval").arg(&template).args(["--param", "width=30mm"]).output().unwrap(),
        4 => cli().arg("run").arg(&template).args(["--results", "--param", "width=30mm"]).output().unwrap(),
        5 => cli().arg("run").arg(&template).arg("--params-file").arg(&file).output().unwrap(),
        _ => cli()
            .env("SOLIDCRAFT_GPU", "cpu")
            .arg("run")
            .arg(&template)
            .args(["--param", "width=30mm", "--quiet", "--save"])
            .arg(&saved)
            .output()
            .unwrap(),
    });
    assert!((volume(&json_output(outputs[0].clone())) - 1000.0).abs() < 1e-6);
    let wider = json_output(outputs[1].clone());
    assert!((volume(&wider) - 1500.0).abs() < 1e-6, "{wider}");
    // A `value` in the script is replaced too, and a later override of one name wins.
    let both = json_output(outputs[2].clone());
    assert!((volume(&both) - 4000.0).abs() < 1e-6, "{both}");
    let evaluated = json_output(outputs[3].clone());
    assert!((volume(&evaluated) - 1500.0).abs() < 1e-6, "{evaluated}");
    // With --results, the script's own step reports the value given.
    let results = json_output(outputs[4].clone());
    assert!((results[0]["value"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{results}");
    let from_file = json_output(outputs[5].clone());
    assert!((volume(&from_file) - 3000.0).abs() < 1e-6, "{from_file}");
    // A design saved from it carries the value given.
    assert!(outputs[6].status.success(), "{}", String::from_utf8_lossy(&outputs[6].stderr));
    assert!((volume(&json_output(cli().arg("run").arg(&saved).output().unwrap())) - 1500.0).abs() < 1e-6);
    assert_eq!(std::fs::read_to_string(&template).unwrap(), text);
}

/// #22309: `--param` replaces the value a script starts a parameter with, at the first step that
/// sets it; a `parameters.change` later in the script still changes it, as without the override.
#[test]
fn run_param_leaves_a_later_change_in_the_script_alone() {
    let scratch = Scratch::new();
    let template = scratch.0.join("template.json");
    let text = json!({"commands": [
        {"command": "parameters.add", "params": {"name": "width", "expression": "20 mm"}},
        {"command": "solid.box", "params": {"length": "width", "width": 10, "height": 5}},
        {"command": "parameters.change", "params": {"name": "width", "expression": "30 mm"}}
    ]})
    .to_string();
    std::fs::write(&template, &text).unwrap();
    let vals = run_parallel(2, |idx| {
        let extra: &[&str] = if idx == 0 { &[] } else { &["--param", "width=100mm"] };
        let results = json_output(cli().arg("run").arg(&template).arg("--results").args(extra).output().unwrap());
        (results[0]["value"].as_f64().unwrap(), results[2]["value"].as_f64().unwrap())
    });
    let (first, last) = vals[0];
    assert!((first - 20.0).abs() < 1e-9 && (last - 30.0).abs() < 1e-9, "{first} {last}");
    let (first, last) = vals[1];
    assert!((first - 100.0).abs() < 1e-9 && (last - 30.0).abs() < 1e-9, "{first} {last}");
}

/// #22309: with `--in DESIGN`, an override the design has is set on it before the script runs,
/// and one only the script adds is given to the script; a name neither has fails, naming it.
#[test]
fn run_param_splits_overrides_between_the_design_and_the_script_on_top() {
    let scratch = Scratch::new();
    let design = parametric_design(&scratch);
    let script = scratch.0.join("lid.json");
    std::fs::write(
        &script,
        json!({"commands": [
            {"command": "parameters.add", "params": {"name": "lid", "expression": "1 mm"}},
            {"command": "solid.box", "params": {"length": "lid", "width": 1, "height": 1, "corner": [100, 0, 0]}}
        ]})
        .to_string(),
    )
    .unwrap();
    let outputs = run_parallel(2, |idx| {
        let extra: &[&str] = if idx == 0 { &["--param", "width=30mm", "--param", "lid=3mm"] } else { &["--param", "lidd=3mm"] };
        cli().arg("run").arg(&script).arg("--in").arg(&design).args(extra).output().unwrap()
    });
    let mut it = outputs.into_iter();
    let out = json_output(it.next().unwrap());
    assert!((volume(&out) - 1503.0).abs() < 1e-6, "{out}");
    let typo = it.next().unwrap();
    assert!(!typo.status.success());
    let words = String::from_utf8_lossy(&typo.stderr);
    assert!(words.contains("lidd") && words.contains("the design has no parameter"), "{words}");
}

#[test]
fn run_param_names_an_unknown_parameter_and_a_script_with_no_design() {
    let scratch = Scratch::new();
    let script = scratch.script();
    let bad_0 = scratch.0.join("never-0.sc");
    let bad_1 = scratch.0.join("never-1.sc");
    let outputs = run_parallel(3, |idx| match idx {
        0 => {
            let design = parametric_design(&scratch);
            cli().arg("run").arg(&design).args(["--param", "height_typo=3mm"]).output().unwrap()
        }
        1 => cli().arg("run").arg(&script).args(["--param", "width=30mm"]).arg("--save").arg(&bad_0).output().unwrap(),
        // A command script given as `--in` would run as it loads, before the override: refused, and
        // nothing it would save is written.
        _ => cli().arg("run").arg("--in").arg(&script).args(["--param", "width=30mm"]).arg("--save").arg(&bad_1).output().unwrap(),
    });
    let unknown = &outputs[0];
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("height_typo"), "{}", String::from_utf8_lossy(&unknown.stderr));
    let none = &outputs[1];
    assert!(!none.status.success() && !bad_0.exists());
    assert!(String::from_utf8_lossy(&none.stderr).contains("--param"), "{}", String::from_utf8_lossy(&none.stderr));
    let as_in = &outputs[2];
    assert!(!as_in.status.success() && !bad_1.exists());
    assert!(String::from_utf8_lossy(&as_in.stderr).contains("--param"), "{}", String::from_utf8_lossy(&as_in.stderr));
}

#[test]
fn run_param_refuses_malformed_arguments_before_anything_is_written() {
    let scratch = Scratch::new();
    let design = parametric_design(&scratch);
    let missing = scratch.0.join("missing.json");
    let list = scratch.0.join("list.json");
    std::fs::write(&list, "[1, 2]").unwrap();
    let cases: Vec<Vec<std::ffi::OsString>> = vec![
        vec!["--param".into(), "width".into()],
        vec!["--param".into(), "=30mm".into()],
        vec!["--param".into(), "width=".into()],
        vec!["--param".into(), "width=30 parsecs".into()],
        vec!["--param".into()],
        vec!["--params-file".into(), missing.into_os_string()],
        vec!["--params-file".into(), list.into_os_string()],
    ];
    let outputs = run_parallel(cases.len(), |i| {
        let out = scratch.0.join(format!("never-{i}.stl"));
        let output = cli().arg("run").arg(&design).args(&cases[i]).arg("--out").arg(&out).output().unwrap();
        (out, output)
    });
    for (extra, (out, output)) in cases.iter().zip(outputs) {
        assert!(!output.status.success(), "{extra:?} should fail");
        assert!(!String::from_utf8_lossy(&output.stderr).trim().is_empty(), "{extra:?}");
        assert!(!out.exists(), "{extra:?} wrote a file");
    }
}

#[test]
fn pulled_form_acceptance_reopens_as_the_same_editable_solid() {
    let dir = Scratch::new();
    let recipe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/acceptance/forms_pulled_box.json");
    let saved = dir.0.join("pulled-box.solidcraft");
    let made = json_output(cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(recipe).arg("--save").arg(&saved).arg("--results").output().unwrap());
    assert!(solidcraft_engine::io::is_design_container(&std::fs::read(&saved).unwrap()));

    // The box starts on its top face, with point 0 at the negative X/Y corner.
    let original = made[0]["points"].as_array().unwrap();
    let pulled = made[1]["points"].as_array().unwrap();
    assert_eq!(original.len(), 8);
    assert_eq!(pulled.len(), 8);
    assert_eq!(original[0], json!([-4.0, -4.0, 4.0]));
    assert_eq!(pulled[0], json!([-4.0, -4.0, 5.0]));
    assert_eq!(&pulled[1..], &original[1..]);
    let faces = made[1]["faces"].as_array().unwrap();
    assert_eq!(faces, made[0]["faces"].as_array().unwrap());
    assert_eq!(faces.len(), 6);
    assert!(faces.iter().all(|face| face.as_array().unwrap().len() == 4));
    let feature = made[2]["feature"].as_u64().unwrap();

    // Start a second CLI process from the saved design. Read its body before
    // opening the Form for editing, since edit mode can roll the timeline back.
    let inspect = dir.0.join("inspect.json");
    std::fs::write(
        &inspect,
        json!({"commands": [
            {"command":"inspect.measure","params":{}},
            {"command":"model.body_features","params":{}},
            {"command":"form.edit","params":{"feature":feature}},
            {"command":"form.prototype.inspect","params":{}}
        ]})
        .to_string(),
    )
    .unwrap();
    let opened = json_output(cli().arg("run").arg(inspect).arg("--in").arg(saved).arg("--results").output().unwrap());
    let saved_bodies = made[3]["bodies"].as_array().unwrap();
    let rebuilt_bodies = opened[0]["bodies"].as_array().unwrap();
    assert_eq!(saved_bodies.len(), 1);
    assert_eq!(rebuilt_bodies.len(), 1);
    let (a, b) = (&saved_bodies[0], &rebuilt_bodies[0]);
    for body in [a, b] {
        assert_eq!(body["closed"], true);
        let volume = body["volume_mm3"].as_f64().unwrap();
        assert!(volume.is_finite() && volume > 0.0);
    }
    for field in ["name", "faces", "edges", "vertices", "face_types"] {
        assert_eq!(a.get(field).unwrap(), b.get(field).unwrap(), "{field} on reopen");
    }
    for field in ["volume_mm3", "area_mm2"] {
        let expected = a[field].as_f64().unwrap();
        let actual = b[field].as_f64().unwrap();
        assert!((actual - expected).abs() <= expected.abs() * 1e-9, "{field} changed from {expected} to {actual}");
    }
    let history = opened[1]["bodies"].as_array().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["body"], a["name"]);
    assert_eq!(history[0]["features"], json!([{"id":feature,"name":"Pulled box"}]));
    let edit = &opened[3];
    assert_eq!(edit["active"], true);
    assert_eq!(edit["editing_feature"], feature);
    assert_eq!(edit["points"].as_array().unwrap(), pulled);
    assert_eq!(edit["faces"].as_array().unwrap(), faces);
}

#[test]
fn eval_reports_line_contact_notice_for_cylinders_overlapping_by_one_tolerance() {
    let dir = Scratch::new();
    let script = dir.0.join("script.json");
    std::fs::write(
        &script,
        json!({"commands": [
            {"command": "solid.cylinder", "params": {"radius": 5, "height": 60, "base": [26, 0, -30], "operation": "new", "body_name": "Cyl"}},
            {"command": "solid.cylinder", "params": {"radius": 5, "height": 60, "base": [35.99999, 0, -30], "operation": "join", "targets": ["Cyl"]}}
        ]})
        .to_string(),
    )
    .unwrap();
    let evaluated = json_output(cli().arg("eval").arg(&script).output().unwrap());
    assert_eq!(evaluated["body_count"], 2, "{evaluated}");
    let row = &evaluated["timeline"][1];
    assert_eq!(row["notice"]["contact"], "along_line", "{row}");
    assert_eq!(row["notice"]["message"], "These bodies only touch along a line, so they were kept as separate bodies.", "{row}");
    assert_eq!(row["notice"]["action"]["params"]["set"], json!({"touching": "one_body"}), "{row}");
    assert!(evaluated["timeline"][0].get("notice").is_none(), "{evaluated}");
}

/// #40867: a face point on two touching parts changes the first one, and the step's warning says
/// so on stderr on every path of `run`, not only in the results. Naming the part leaves no warning.
#[test]
fn run_prints_a_steps_warning_with_and_without_results() {
    let scratch = Scratch::new();
    let script = scratch.0.join("touching.json");
    let write = |body: Option<&str>| {
        let mut offset = json!({"faces": [[15, 0, 7.5]], "distance": 2});
        if let Some(body) = body {
            offset["body"] = json!(body);
        }
        let commands = json!({"commands": [
            {"command": "solid.box", "params": {"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20, "body_name": "Big"}},
            {"command": "solid.box", "params": {"corner": [10, -10, 5], "length": 10, "width": 10, "height": 5, "operation": "new", "body_name": "Small"}},
            {"command": "solid.offset_face", "params": offset}
        ]});
        std::fs::write(&script, commands.to_string()).unwrap();
    };
    for (body, warned) in [(None, true), (Some("Small"), false)] {
        write(body);
        for extra in [&[][..], &["--results"], &["--timings"]] {
            let output = cli().arg("run").arg(&script).args(extra).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{extra:?}: {stderr}");
            let line =
                "touching.json: step 3: warning: the face at [15, 0, 7.5] is on Big and Small, and Big was changed; name one with `body` to choose";
            assert_eq!(stderr.matches(line).count(), usize::from(warned), "{body:?} {extra:?}: {stderr}");
            assert_eq!(stderr.matches("warning:").count(), usize::from(warned), "{body:?} {extra:?}: {stderr}");
            serde_json::from_slice::<Value>(&output.stdout).expect("stdout stays JSON alone");
        }
    }
}

/// A parameter change that gives a feature a warning names the feature and its warning on stderr:
/// here a notch grows past the bottom of its block, so the outline crosses itself.
#[test]
fn run_prints_the_warning_a_parameter_change_gives_a_feature() {
    let scratch = Scratch::new();
    let script = scratch.0.join("notched.json");
    let outline = [[0, 0], [40, 0], [40, 30], [20, 30], [20, 10], [0, 10]];
    let mut commands = vec![
        json!({"command": "parameters.add", "params": {"name": "D", "expression": "20 mm"}}),
        json!({"command": "sketch.create", "params": {"plane": "XY", "name": "Profile"}}),
        json!({"command": "sketch.line", "params": {"points": outline, "closed": true, "infer": true}}),
    ];
    for (line, value) in [("l1", "40 mm"), ("l2", "30 mm"), ("l3", "20 mm"), ("l4", "D")] {
        commands.push(json!({"command": "sketch.dimension", "params": {"entities": [line], "value": value}}));
    }
    commands.push(json!({"command": "sketch.finish"}));
    commands.push(json!({"command": "solid.extrude", "params": {"distance": 10, "name": "Block"}}));
    let step = commands.len() + 1;
    commands.push(json!({"command": "parameters.change", "params": {"name": "D", "expression": "35 mm"}}));
    std::fs::write(&script, json!({"commands": commands}).to_string()).unwrap();
    for extra in [&[][..], &["--results"]] {
        let output = cli().arg("run").arg(&script).args(extra).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{extra:?}: {stderr}");
        assert_eq!(stderr.matches(&format!("notched.json: step {step}: warning: Block: ")).count(), 1, "{extra:?}: {stderr}");
        assert!(stderr.contains("`l1` and `l4` cross"), "{extra:?}: {stderr}");
    }
}

/// #45011: a join that leaves an extra body beside its target is named on stderr, also with
/// `--quiet`: exported by the target's name, the file leaves that body out.
#[test]
fn run_prints_the_warning_of_a_join_that_leaves_an_extra_body() {
    let scratch = Scratch::new();
    let script = scratch.0.join("joined.json");
    let commands = json!({"commands": [
        {"command": "solid.box", "params": {"center": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Cube"}},
        {"command": "solid.cylinder", "params": {"base": [-5, 0, 14], "axis": "X", "height": 10, "radius": 4, "operation": "join", "targets": ["Cube"]}},
    ]});
    std::fs::write(&script, commands.to_string()).unwrap();
    for extra in [&[][..], &["--results"], &["--quiet"]] {
        let output = cli().arg("run").arg(&script).args(extra).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{extra:?}: {stderr}");
        let line = "joined.json: step 2: warning: the join left more than one body. `Cube` was split into 2 bodies: `Cube` (8,000 mm³) and `Cube (1)` (503 mm³).";
        assert_eq!(stderr.matches(line).count(), 1, "{extra:?}: {stderr}");
    }
}
