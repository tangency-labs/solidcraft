//! A timeline feature that fails fails `run`, and nothing is written: the bodies lack what the
//! feature should have made, and handing them out with exit 0 hides the failure. `eval` still
//! prints its report, and fails on the same rule (#11225). A body the kernel cannot measure fails
//! them the same way, after its files are written: the totals leave it out, so they read as an
//! empty part (#25680).

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("solidcraft-run-strict-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    /// A filleted box whose fillet a later parameter change makes impossible: every command
    /// succeeds, the timeline ends with a failing feature.
    fn broken_script(&self) -> PathBuf {
        let path = self.0.join("broken.json");
        let script = json!({"commands": [
            {"command": "parameters.add", "params": {"name": "r", "expression": "2 mm"}},
            {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 10}},
            {"command": "solid.fillet", "params": {"edges": [[10, 0, 10]], "radius": "r"}},
            {"command": "parameters.change", "params": {"name": "r", "expression": "50 mm"}},
        ]});
        std::fs::write(&path, script.to_string()).unwrap();
        path
    }

    /// #25627's part: every step works, and the last one, a move of 10000 mm, left a body its
    /// kernel could not measure. The two rounded edges are picked by a point on each, as the report
    /// gives them. #25674 measures it now, so the tests below read the report instead of assuming
    /// the kernel still refuses it.
    fn once_unmeasurable_commands() -> Vec<Value> {
        vec![
            json!({"command": "solid.cylinder", "params": {"radius": 20.0, "height": 60.0, "base": [0.0, 0.0, 0.0], "axis": "Z", "operation": "new", "body_name": "Part"}}),
            json!({"command": "solid.fillet", "params": {"edges": [[0.0, -20.0, 60.0]], "radius": 2.0}}),
            json!({"command": "solid.cylinder", "params": {"radius": 2.4, "height": 20.0, "base": [19.856170322823253, 2.394264001949907, 40.0], "axis": "Z", "operation": "cut", "targets": ["Part"]}}),
            json!({"command": "solid.chamfer", "params": {"edges": [[17.473429884084464, 2.1069523217159185, 60.0]], "distance": 4.0, "distance2": 2.0}}),
            json!({"command": "solid.move", "params": {"bodies": ["Part"], "translate": [10000.0, 0.0, 0.0]}}),
        ]
    }

    fn unmeasurable_script(&self) -> PathBuf {
        let path = self.0.join("unmeasurable.json");
        let script = json!({"commands": Self::once_unmeasurable_commands()});
        std::fs::write(&path, script.to_string()).unwrap();
        path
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

/// Paths for a complete and a partial import, and the exact warning for the missing box.
fn step_inputs(dir: &Scratch) -> (PathBuf, PathBuf, String) {
    let script = dir.0.join("boxes.json");
    let valid = dir.0.join("boxes.step");
    let partial = dir.0.join("partial.step");
    std::fs::write(
        &script,
        json!({"commands": [
            {"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4, "body_name": "Rejected"}},
            {"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4, "corner": [10, 0, 0], "body_name": "Kept"}}
        ]})
        .to_string(),
    )
    .unwrap();
    let exported = cli().arg("run").arg(&script).arg("--out").arg(&valid).arg("--quiet").output().unwrap();
    assert!(exported.status.success(), "{}", String::from_utf8_lossy(&exported.stderr));

    // Keep the exporter-created assembly and the second box intact. An empty shell is always
    // invalid, independently of tolerances or which geometry the kernel supports this release.
    let text = std::fs::read_to_string(&valid).unwrap();
    let solid = text.lines().find(|line| line.contains("MANIFOLD_SOLID_BREP('Rejected',")).expect("the named solid");
    let shell_id = solid.split("MANIFOLD_SOLID_BREP('Rejected',#").nth(1).unwrap().split(')').next().unwrap();
    let shell_prefix = format!("#{shell_id}=CLOSED_SHELL(");
    let shell = text.lines().find(|line| line.starts_with(&shell_prefix)).expect("the rejected solid's shell");
    std::fs::write(&partial, text.replacen(shell, &format!("#{shell_id}=CLOSED_SHELL('',());"), 1)).unwrap();

    // The real command already reports the refusal: this test is about the CLI retaining it,
    // not teaching the importer to reject a particular shape or mocking its reply.
    let mut session = solidcraft_engine::Session::default();
    let opened = session.execute("doc.open", &json!({"path": partial})).unwrap();
    // Test change (scx port, docs/scx-behaviour-decisions.md 88): the warning names the part that
    // holds the refused solid, `boxes`, the product the export wrote both boxes under; on
    // solidcore it named the solid alone ("solid 'Rejected': not imported: ...").
    let refusal = format!("solid 'Rejected' of part 'boxes': not imported: shell #{shell_id} has no faces");
    assert!(opened["warnings"].as_array().unwrap().iter().any(|warning| warning.as_str().is_some_and(|text| text.contains(&refusal))), "{opened}");
    assert_eq!(opened["bodies"].as_array().unwrap().len(), 1, "{opened}");
    (valid, partial, refusal)
}

/// A partial STEP import succeeds, but the CLI must not hide the solid it left out (#29636).
#[test]
fn run_and_eval_report_import_refusals_even_when_quiet() {
    let dir = Scratch::new();
    let (valid, partial, refusal) = step_inputs(&dir);
    for mode in ["run", "eval"] {
        let control = cli().arg(mode).arg(&valid).output().unwrap();
        let stderr = String::from_utf8_lossy(&control.stderr);
        assert!(control.status.success(), "{mode}: {stderr}");
        assert!(!stderr.contains("warning:"), "{mode}: clean import: {stderr}");
        let report: Value = serde_json::from_slice(&control.stdout).unwrap();
        assert_eq!(report["bodies"].as_array().unwrap().len(), 2, "{mode}: {report}");

        for use_in in [false, true] {
            for quiet in [false, true] {
                let mut command = cli();
                command.arg(mode);
                if use_in {
                    command.arg("--in");
                }
                command.arg(&partial);
                if quiet {
                    command.arg("--quiet");
                }
                let output = command.output().unwrap();
                let stderr = String::from_utf8_lossy(&output.stderr);
                let case = format!("{mode}, --in={use_in}, --quiet={quiet}");
                // By default a partial import still succeeds.
                assert!(output.status.success(), "{case}: {stderr}");
                assert_eq!(stderr.matches(&refusal).count(), 1, "{case}: {stderr}");
                assert!(stderr.contains("partial.step: warning:"), "{case}: {stderr}");
                if quiet {
                    assert!(output.stdout.is_empty(), "{case}: {:?}", output.stdout);
                } else {
                    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
                    let bodies = report["bodies"].as_array().unwrap();
                    assert_eq!(bodies.len(), 1, "{case}: {report}");
                    assert_eq!(bodies[0]["name"], "Kept", "{case}: {report}");
                }
            }
        }
    }
}

#[test]
fn fail_on_import_warnings_stops_before_scripts_exports_and_reports() {
    let dir = Scratch::new();
    let (valid, partial, refusal) = step_inputs(&dir);
    let save = dir.0.join("saved.sc");
    let export = dir.0.join("export.step");
    let report = dir.0.join("report.json");
    let marker = dir.0.join("from-script.step");
    let script = dir.0.join("export.json");
    std::fs::write(&script, json!([{"command":"file.export","params":{"path":marker}}]).to_string()).unwrap();

    for mode in ["run", "eval", "inspect"] {
        let control = cli().args([mode, "--fail-on-import-warnings"]).arg(&valid).output().unwrap();
        assert!(control.status.success(), "{mode}: {}", String::from_utf8_lossy(&control.stderr));
        let measured: Value = serde_json::from_slice(&control.stdout).unwrap();
        assert_eq!(measured["bodies"].as_array().unwrap().len(), 2);

        for with_script in [false, true] {
            let mut command = cli();
            command.args([mode, "--fail-on-import-warnings"]);
            if with_script {
                command.arg(&script).args(["--allow-errors", "--quiet", "--in"]);
            }
            command.arg(&partial).arg("--json-out").arg(&report);
            if mode == "run" {
                command.arg("--save").arg(&save).arg("--out").arg(&export);
                if with_script {
                    command.arg("--results");
                }
            }
            let output = command.output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let case = format!("{mode}, with_script={with_script}: {stderr}");
            assert_eq!(output.status.code(), Some(1), "{case}");
            assert_eq!(stderr.matches(&refusal).count(), 1, "{case}");
            assert!(stderr.contains("--fail-on-import-warnings"), "{case}");
            assert!(output.stdout.is_empty(), "{case}");
            for path in [&save, &export, &report, &marker] {
                assert!(!path.exists(), "{case} wrote {path:?}");
            }
        }
    }

    let control = cli().args(["run", "--fail-on-import-warnings", "--in"]).arg(valid).arg(script).arg("--results").output().unwrap();
    assert!(control.status.success() && marker.exists(), "{}", String::from_utf8_lossy(&control.stderr));
}

/// A block whose corner is written 0.0005 mm off its edges (tests/step-regressions/README.md):
/// the strict gate stops on its import, in every mode, with or without a script, on a first read
/// and on a reused import alike, before any script, save, export or report. On scx the stop comes
/// from the reader's own warning, in `read_input`, so this test no longer reaches the wait for the
/// import's check and the stop after it; that stop is tested in the CLI's unit test
/// `the_strict_load_stops_on_what_the_import_check_found`. The name is kept from solidcore,
/// where the check failed the block.
///
/// Test change (scx port, docs/scx-behaviour-decisions.md 11): on solidcore the reader was silent
/// and SMLib's check failed the block, so the gate stopped on "needs repair before it can be
/// modelled: SMLib's check fails it". scx proves the corner's gap (7.071e-4 mm, the 0.0005 mm on
/// each axis) and reads the vertex with that as its tolerance: the block passes the check, and the
/// reader's own warning says so. The gate stops on that warning instead, in every mode, on a first
/// read and on a reused import alike; no part is said to need repair. No file in
/// tests/step-regressions reads silent and then fails scx's check (decision 11's scan), so the
/// stop on a check's finding alone is tested through the load's own wait and stop
/// (`finish_load`) in the CLI's unit test `the_strict_load_stops_on_what_the_import_check_found`,
/// with a check ended as Repaired and as NeedsRepair.
#[test]
fn fail_on_import_warnings_stops_on_a_part_the_import_check_fails() {
    let dir = Scratch::new();
    let part = dir.0.join("block.step");
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-regressions/block_vertex_off_its_edges.step"), &part).unwrap();
    let save = dir.0.join("saved.sc");
    let export = dir.0.join("export.step");
    let report = dir.0.join("report.json");
    let marker = dir.0.join("from-script.step");
    let script = dir.0.join("export.json");
    std::fs::write(&script, json!([{"command":"file.export","params":{"path":marker}}]).to_string()).unwrap();
    let raised = "solid 'GapVertex_b01': 1 vertices lie off their edges' ends, by up to 7.071e-4 mm: read with that as their tolerance";
    let warned = format!("block.step: warning: {raised}");
    let kept_imports = |cache: &PathBuf| match std::fs::read_dir(cache) {
        Ok(entries) => entries.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "step-import")).count(),
        Err(_) => 0,
    };

    // The reader's one warning for the block is the tolerance it read the corner with.
    let mut session = solidcraft_engine::Session::default();
    session.set_answers_import_checks(false);
    let opened = session.execute("doc.open", &json!({"path": part, "reuse_import": false})).unwrap();
    assert_eq!(opened["warnings"], json!([raised]), "{opened}");
    assert_eq!(opened["bodies"], json!(["GapVertex_b01"]), "{opened}");

    // By default the command goes on with the part, and keeps the import for the next run.
    let kept = dir.0.join("kept-imports");
    let control = cli().arg("eval").arg(&part).env("SOLIDCRAFT_IMPORT_CACHE_DIR", &kept).output().unwrap();
    assert!(control.status.success(), "{}", String::from_utf8_lossy(&control.stderr));
    assert_eq!(kept_imports(&kept), 1, "the import is kept for the reused case");

    for mode in ["run", "eval", "inspect"] {
        for with_script in [false, true] {
            for reused in [false, true] {
                let cache = if reused { kept.clone() } else { dir.0.join(format!("fresh-imports-{mode}-{with_script}")) };
                assert_eq!(kept_imports(&cache), usize::from(reused), "{mode}, with_script={with_script}: the imports there are to reuse");
                let mut command = cli();
                command.args([mode, "--fail-on-import-warnings"]).env("SOLIDCRAFT_IMPORT_CACHE_DIR", &cache);
                if with_script {
                    command.arg(&script).args(["--allow-errors", "--quiet", "--in"]);
                }
                command.arg(&part).arg("--json-out").arg(&report);
                if mode == "run" {
                    command.arg("--save").arg(&save).arg("--out").arg(&export);
                    if with_script {
                        command.arg("--results");
                    }
                }
                let output = command.output().unwrap();
                let stderr = String::from_utf8_lossy(&output.stderr);
                let case = format!("{mode}, with_script={with_script}, reused={reused}: {stderr}");
                assert_eq!(output.status.code(), Some(1), "{case}");
                assert_eq!(stderr.matches(&warned).count(), 1, "{case}");
                assert!(!stderr.contains("needs repair"), "{case}");
                assert!(stderr.contains("block.step: stopping on import warnings (--fail-on-import-warnings)"), "{case}");
                assert!(output.stdout.is_empty(), "{case}");
                for path in [&save, &export, &report, &marker] {
                    assert!(!path.exists(), "{case} wrote {path:?}");
                }
            }
        }
    }
}

/// Without the font next to the design, changing the text parameter changes the outlines.
#[test]
fn missing_sketch_font_warns_and_can_stop_an_export() {
    let dir = Scratch::new();
    let font = dir.0.join("Label.ttf");
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/look/fonts/ibm-plex-mono/IBMPlexMono-Regular.ttf"), &font).unwrap();
    let script = json!({"commands": [
        {"command":"parameters.add","params":{"name":"rev","expression":"R0","unit":"text"}},
        {"command":"sketch.create","params":{"plane":"XY","name":"Label"}},
        {"command":"sketch.text","params":{"text_expression":"rev","at":[0,0],"height":10,"font":"Label.ttf"}},
        {"command":"sketch.finish","params":{}},
        {"command":"solid.extrude","params":{"sketch":"Label","distance":1}}
    ]});
    std::fs::write(dir.0.join("label.json"), script.to_string()).unwrap();
    let saved = cli().current_dir(&dir.0).args(["run", "label.json", "--save", "label.sc"]).output().unwrap();
    assert!(saved.status.success(), "{}", String::from_utf8_lossy(&saved.stderr));
    let check = |mode: &str, extra: &[&str]| {
        let mut cmd = cli();
        cmd.current_dir(&dir.0).arg(mode).args(extra);
        if mode == "run" {
            cmd.args(["--in", "label.sc", "--param", "rev=R1"]);
        } else {
            cmd.arg("label.sc");
        }
        cmd.output().unwrap()
    };
    for mode in ["eval", "run"] {
        let clean = check(mode, &["--fail-on-missing-fonts"]);
        assert!(clean.status.success(), "{mode}: {}", String::from_utf8_lossy(&clean.stderr));
        assert!(!String::from_utf8_lossy(&clean.stderr).contains("Label.ttf"));
    }
    std::fs::remove_file(font).unwrap();
    for mode in ["eval", "run"] {
        let normal = check(mode, if mode == "run" { &["--out", "normal.stl"] } else { &[] });
        let stderr = String::from_utf8_lossy(&normal.stderr);
        assert!(normal.status.success(), "{mode}: {stderr}");
        assert!(stderr.contains("Label.ttf") && stderr.contains("built-in font"), "{mode}: {stderr}");
        assert_eq!(stderr.matches("warning:").count(), 1, "{mode}: {stderr}");
        if mode == "eval" {
            let report: Value = serde_json::from_slice(&normal.stdout).unwrap();
            let warning = report["timeline"][0]["warning"].as_str().unwrap();
            assert!(stderr.contains(warning), "{stderr} omits {warning}");
        }
        let mut strict = vec!["--fail-on-missing-fonts", "--allow-errors", "--quiet"];
        if mode == "run" {
            strict.extend(["--out", "strict.stl", "--save", "strict.sc"]);
        }
        let stopped = check(mode, &strict);
        let stderr = String::from_utf8_lossy(&stopped.stderr);
        assert_eq!(stopped.status.code(), Some(1), "{mode}: {stderr}");
        assert!(stderr.contains("Label.ttf") && stderr.contains("--fail-on-missing-fonts"), "{mode}: {stderr}");
    }
    assert!(dir.0.join("normal.stl").metadata().unwrap().len() > 0);
    assert!(!dir.0.join("strict.stl").exists() && !dir.0.join("strict.sc").exists());
}

#[test]
fn missing_sketch_font_check_ignores_a_missing_glyph_in_an_available_font() {
    let dir = Scratch::new();
    let script = json!({"commands": [
        {"command":"parameters.add","params":{"name":"label","expression":"AB","unit":"text"}},
        {"command":"sketch.create","params":{"plane":"XY"}},
        {"command":"sketch.text","params":{"text_expression":"label","at":[0,0],"height":10}},
        {"command":"sketch.finish","params":{}},
        {"command":"parameters.change","params":{"name":"label","expression":"A Ⅱ B"}}
    ]});
    let path = dir.0.join("glyph.json");
    std::fs::write(&path, script.to_string()).unwrap();
    let out = cli().args(["eval", "--fail-on-missing-fonts"]).arg(path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(report["timeline"][0]["warning"].as_str().unwrap().contains("no glyph"), "{report}");
}

#[test]
fn a_failing_feature_fails_the_run_and_writes_nothing() {
    let dir = Scratch::new();
    let script = dir.broken_script();
    let (step, saved) = (dir.0.join("part.step"), dir.0.join("part.solidcraft"));
    for extra in [&[][..], &["--results"][..], &["--quiet"][..]] {
        let output = cli().arg("run").arg(&script).args(extra).arg("--out").arg(&step).arg("--save").arg(&saved).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{extra:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("Fillet1") && stderr.contains("nothing was written"), "{stderr}");
        assert!(output.stdout.is_empty(), "{extra:?}");
        assert!(!step.exists() && !saved.exists(), "{extra:?}");
    }
}

#[test]
fn allow_errors_writes_anyway_and_a_saved_design_keeps_failing() {
    let dir = Scratch::new();
    let (step, saved) = (dir.0.join("part.step"), dir.0.join("part.solidcraft"));
    let output = cli().arg("run").arg(dir.broken_script()).arg("--allow-errors").arg("--out").arg(&step).arg("--save").arg(&saved).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stderr = String::from_utf8_lossy(&output.stderr);
    // The failing fillet is saved with its error in the model cache: the cache is whole.
    assert!(!stderr.contains("Model cache saved partially"), "{stderr}");
    let measured: Value = serde_json::from_slice(&output.stdout).unwrap();
    // SMLib integrates the volume (a relative accuracy of 1e-4 asked for; a box comes out within
    // a few units in the last place), so the box's 4000 mm³ is checked to 1e-9, not to the bit.
    let volume = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 4000.0).abs() < 4000.0 * 1e-9, "the box without its fillet: {volume}");
    assert!(std::fs::metadata(&step).unwrap().len() > 0);
    // The saved design still holds the failing feature: running it fails too, `eval` reports it.
    let again = dir.0.join("again.step");
    let output = cli().arg("run").arg(&saved).arg("--out").arg(&again).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(!again.exists());
    let output = cli().arg("eval").arg(&saved).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report["timeline"].as_array().unwrap().iter().any(|f| f["error"].is_string()), "{}", report["timeline"]);
}

/// #39372: a picture can be useful even with a failed feature. Keep the successful write
/// and tell both the person reading stderr and the script reading stdout what failed.
#[test]
fn snapshot_and_render_warn_about_failed_features_and_keep_the_picture() {
    let dir = Scratch::new();
    let broken = dir.0.join("broken.sc");
    let healthy = dir.0.join("healthy.sc");
    let script = dir.0.join("pictures.json");
    std::fs::write(&script, json!({"commands": [
        {"command": "parameters.add", "params": {"name": "r", "expression": "2 mm"}},
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 10, "operation": "new", "body_name": "First"}},
        {"command": "solid.fillet", "params": {"edges": [[10, 0, 10]], "radius": "r"}},
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "Second"}},
        {"command": "solid.fillet", "params": {"edges": [[50, 0, 10]], "radius": "r"}},
        {"command": "parameters.change", "params": {"name": "r", "expression": "50 mm"}},
    ]}).to_string()).unwrap();
    let saved = cli().arg("run").arg(&script).args(["--allow-errors", "--save"]).arg(&broken).output().unwrap();
    assert!(saved.status.success(), "{}", String::from_utf8_lossy(&saved.stderr));
    let repaired = cli().args(["run", "--in"]).arg(&broken).args(["--param", "r=2mm", "--save"]).arg(&healthy).output().unwrap();
    assert!(repaired.status.success(), "{}", String::from_utf8_lossy(&repaired.stderr));

    // Check the saved timeline independently of either picture command and use its exact error.
    let eval = cli().arg("eval").arg(&broken).output().unwrap();
    assert_eq!(eval.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&eval.stdout).unwrap();
    let failures: Vec<_> = report["timeline"].as_array().unwrap().iter().filter(|f| f["error"].is_string()).collect();
    assert_eq!(failures.iter().map(|f| f["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Fillet1", "Fillet2"], "{report}");
    let expected: Vec<_> = failures.iter().map(|f| json!({"id": f["id"], "name": f["name"], "error": f["error"]})).collect();
    assert!(failures.iter().all(|f| !f["error"].as_str().unwrap().is_empty()));

    for mode in ["snapshot", "render"] {
        for design in [&broken, &healthy] {
            let path = design.with_extension(format!("{mode}.png"));
            let output = cli()
                .env("SOLIDCRAFT_GPU", "cpu")
                .arg(mode)
                .arg(design)
                .args(["--width", "64", "--height", "64", "--out"])
                .arg(&path)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(0), "{mode}: {stderr}");
            assert!(std::fs::read(&path).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
            let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
            if mode == "snapshot" {
                assert_eq!(reply["renderer"], "cpu");
                assert_eq!(reply["warning"], solidcraft_engine::capture::CPU_WARNING);
            } else {
                assert!(reply["preflight"].is_object() && reply["export"]["bytes"].as_u64().unwrap() > 0, "{reply}");
            }
            if design == &broken {
                for feature in &failures {
                    let name = feature["name"].as_str().unwrap();
                    let error = feature["error"].as_str().unwrap();
                    assert!(stderr.contains(&format!("warning: timeline feature failed: {name}: {error}")), "{mode}: {stderr}");
                }
                assert_eq!(reply["failed_features"], json!(expected), "{mode}");
            } else {
                assert!(!stderr.contains("timeline feature failed"), "{mode}: {stderr}");
                assert!(reply.get("failed_features").is_none(), "{mode}: {reply}");
            }
        }
    }
}

/// #11225: a parameter change that breaks a feature made `eval` exit 0 where `run` exits 1, so
/// a script checking the status took the broken rebuild for a good one. `eval` (and its alias
/// `inspect`) now fails too, after printing the whole report; `--allow-errors` exits 0.
#[test]
fn eval_reports_a_failing_feature_and_fails_like_run() {
    let dir = Scratch::new();
    let script = dir.0.join("repro.json");
    let commands = json!({"commands": [
        {"command": "parameters.add", "params": {"name": "Size", "expression": "10 mm"}},
        {"command": "solid.box", "params": {"length": "Size", "width": 10, "height": 10, "body_name": "Block"}},
        {"command": "parameters.change", "params": {"name": "Size", "expression": "0 mm"}},
    ]});
    std::fs::write(&script, commands.to_string()).unwrap();
    let failed = |report: &Value| {
        let timeline = report["timeline"].as_array().unwrap();
        timeline.iter().any(|f| f["name"] == "Box1" && f["error"].as_str().is_some_and(|e| e.contains("positive size")))
    };
    // Both inputs as one, and `--in` alone, are the same design.
    for command in ["eval", "inspect"] {
        for input in [&[][..], &["--in"][..]] {
            let output = cli().arg(command).args(input).arg(&script).output().unwrap();
            assert_eq!(output.status.code(), Some(1), "{command} {input:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("1 timeline feature(s) failed") && stderr.contains("Box1: invalid input"), "{stderr}");
            assert!(!stderr.contains("nothing was written"), "eval writes nothing anyway: {stderr}");
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(report["body_count"], 0, "{command} {input:?}");
            assert!(failed(&report), "{}", report["timeline"]);
        }
    }
    // The report still goes to `--json-out`, then the status says the timeline failed.
    let file = dir.0.join("eval.json");
    let output = cli().arg("eval").arg(&script).arg("--json-out").arg(&file).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(failed(&serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap()));
    // Asked to inspect a broken design on purpose: the report and status 0, as before.
    let output = cli().arg("eval").arg(&script).arg("--allow-errors").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(failed(&serde_json::from_slice(&output.stdout).unwrap()));
    // `run` fails the same input on the same rule.
    let output = cli().arg("run").arg(&script).arg("--quiet").output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Box1: invalid input"));
}

#[test]
fn a_clean_timeline_still_writes() {
    let dir = Scratch::new();
    let script = dir.0.join("box.json");
    std::fs::write(&script, json!({"commands": [{"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4}}]}).to_string()).unwrap();
    let step = dir.0.join("box.step");
    let output = cli().arg("run").arg(&script).arg("--out").arg(&step).arg("--quiet").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(std::fs::metadata(&step).unwrap().len() > 0);
}

/// `run --in B.sc --save B.sc --results` (without `--out` or `--allow-errors`) saves the
/// updated design when `component.update_links` leaves a downstream chamfer with a lost reference,
/// while `--out B.step` without `--allow-errors` still fails and writes nothing.
#[test]
fn run_update_links_saves_design_when_chamfer_loses_reference_but_refuses_step_export() {
    let dir = Scratch::new();
    let part_a = dir.0.join("A.sc");
    let design_b = dir.0.join("B.sc");

    let a_init = dir.0.join("a_init.json");
    std::fs::write(
        &a_init,
        json!({"commands": [
            {"command": "parameters.add", "params": {"name": "step_d", "expression": "12 mm"}},
            {"command": "solid.cylinder", "params": {"diameter": 20, "height": 20, "body_name": "SteppedPin"}},
            {"command": "solid.cylinder", "params": {"diameter": "step_d", "height": 10, "base": [0, 0, 20], "operation": "join", "targets": ["SteppedPin"]}}
        ]})
        .to_string(),
    )
    .unwrap();
    let output = cli().arg("run").arg(&a_init).arg("--save").arg(&part_a).arg("--quiet").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));

    let b_init = dir.0.join("b_init.json");
    std::fs::write(
        &b_init,
        json!({"commands": [
            {"command": "component.insert_design", "params": {"path": &part_a, "name": "Pin"}},
            {"command": "solid.chamfer", "params": {"edges": [[6, 0, 20]], "distance": 1, "body": "SteppedPin", "name": "Chamfer3"}},
            {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Bracket"}},
            {"command": "solid.cylinder", "params": {"diameter": 4, "height": 12, "base": [45, 5, -1], "operation": "cut", "targets": ["Bracket"], "name": "MountHole"}}
        ]})
        .to_string(),
    )
    .unwrap();
    let output = cli().arg("run").arg(&b_init).arg("--save").arg(&design_b).arg("--quiet").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));

    let a_edit = dir.0.join("a_edit.json");
    std::fs::write(
        &a_edit,
        json!({"commands": [
            {"command": "parameters.change", "params": {"name": "step_d", "expression": "20 mm"}}
        ]})
        .to_string(),
    )
    .unwrap();
    let output = cli().arg("run").arg(&a_edit).arg("--in").arg(&part_a).arg("--save").arg(&part_a).arg("--quiet").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));

    let update_script = dir.0.join("update.json");
    std::fs::write(&update_script, json!({"commands": [{"command": "component.update_links", "params": {}}]}).to_string()).unwrap();

    // Exporting `--out B.step` without `--allow-errors` must still fail and write nothing.
    let step_out = dir.0.join("B.step");
    let failed_export =
        cli().arg("run").arg(&update_script).arg("--in").arg(&design_b).arg("--out").arg(&step_out).arg("--results").output().unwrap();
    assert_eq!(failed_export.status.code(), Some(1), "{}", String::from_utf8_lossy(&failed_export.stdout));
    let stderr = String::from_utf8_lossy(&failed_export.stderr);
    assert!(stderr.contains("Chamfer3") && stderr.contains("nothing was written"), "{stderr}");
    assert!(!step_out.exists());

    // Saving `--save B.sc` without `--out` and without `--allow-errors` must succeed.
    let saved = cli().arg("run").arg(&update_script).arg("--in").arg(&design_b).arg("--save").arg(&design_b).arg("--results").output().unwrap();
    assert!(saved.status.success(), "stderr: {}", String::from_utf8_lossy(&saved.stderr));
    let results: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(results[0]["updated"], json!(["Pin"]), "{results}");
    let warnings = results[0]["warnings"].as_array().unwrap();
    assert!(warnings.iter().filter_map(Value::as_str).any(|w| w.contains("Chamfer3")), "{results}");

    // The saved B.sc holds the updated source geometry, Chamfer3 marked failed, and the rest rebuilt.
    let inspect = cli().arg("eval").arg(&design_b).arg("--allow-errors").output().unwrap();
    assert!(inspect.status.success(), "{}", String::from_utf8_lossy(&inspect.stderr));
    let report: Value = serde_json::from_slice(&inspect.stdout).unwrap();
    let timeline = report["timeline"].as_array().unwrap();
    let chamfer = timeline.iter().find(|f| f["name"] == "Chamfer3").unwrap();
    assert!(chamfer["error"].as_str().is_some_and(|e| e.contains("no longer exists") && e.contains("reselect")), "{timeline:?}");
    let mount_hole = timeline.iter().find(|f| f["name"] == "MountHole").unwrap();
    assert!(mount_hole["error"].is_null(), "{timeline:?}");
    let expected_volume = std::f64::consts::PI * 100.0 * 30.0 + (1000.0 - std::f64::consts::PI * 4.0 * 10.0);
    let actual_volume = report["total"]["volume_mm3"].as_f64().unwrap();
    assert!((actual_volume - expected_volume).abs() < 1.0, "expected {expected_volume}, got {actual_volume}");
}

/// `component.update_links` goes on past a linked design it cannot read: the step succeeds, and that
/// component keeps its old bodies. (With no link readable the step fails instead.) `run` and `eval` name it on stderr, `--quiet` included.
#[test]
fn a_link_update_links_could_not_update_is_named_on_stderr() {
    let dir = Scratch::new();
    let part = dir.0.join("part.sc");
    let other = dir.0.join("other.sc");
    let design = dir.0.join("asm.sc");
    let script = |name: &str, commands: Value| {
        let path = dir.0.join(name);
        std::fs::write(&path, json!({ "commands": commands }).to_string()).unwrap();
        path
    };

    let make_part = script("part.json", json!([{"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4}}]));
    for path in [&part, &other] {
        let output = cli().arg("run").arg(&make_part).arg("--save").arg(path).arg("--quiet").output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }
    let insert = script(
        "asm.json",
        json!([
            {"command": "component.insert_design", "params": {"path": &part, "name": "Pin"}},
            {"command": "component.insert_design", "params": {"path": &other, "name": "Cap"}},
        ]),
    );
    let output = cli().arg("run").arg(&insert).arg("--save").arg(&design).arg("--quiet").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));

    let update = script("update.json", json!([{"command": "component.update_links", "params": {}}]));
    let note = "warning: component.update_links: Pin keeps its bodies: ";
    let run = |extra: &[&str]| cli().arg("run").arg(&update).arg("--in").arg(&design).args(extra).output().unwrap();
    let readable = run(&["--quiet"]);
    assert!(readable.status.success(), "{}", String::from_utf8_lossy(&readable.stderr));
    assert!(!String::from_utf8_lossy(&readable.stderr).contains("keeps its bodies"));

    std::fs::remove_file(&part).unwrap();
    for extra in [&["--quiet"][..], &["--results"][..]] {
        let output = run(extra);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{extra:?}: {stderr}");
        assert!(stderr.contains(note), "{extra:?}: {stderr}");
    }
    let output = cli().arg("eval").arg(&update).arg("--in").arg(&design).arg("--quiet").output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains(note), "{stderr}");
}

/// #25680: a body the kernel cannot measure is left out of every total, so the measurement reads as
/// an empty part (`total` holds `-0.0` and no faces) while every step of the script worked. Only
/// `unmeasured_bodies` and that body's own `error` said so, and the run exited 0; `run` and `eval`
/// now name those bodies on stderr and exit 1, as a failed feature does.
///
/// Which design a kernel fails to measure is the kernel's choice, and it moves: this part (#25627)
/// measured wrongly until #25674 fixed it, and no script builds a body that every kernel refuses
/// today. So this checks the rule the CLI owes its caller, which holds whatever the kernel decides:
/// the exit status and stderr follow the report it printed, and the files the geometry does support
/// are written either way. Both branches of that check are covered on every platform by
/// `a_body_left_out_of_the_measurement_fails_the_run`.
#[test]
fn the_run_fails_exactly_when_the_measurement_leaves_a_body_out() {
    let dir = Scratch::new();
    let script = dir.unmeasurable_script();
    let step = dir.0.join("part.step");
    let output = cli().arg("run").arg(&script).arg("--out").arg(&step).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let left_out = report.get("unmeasured_bodies").and_then(Value::as_array).into_iter().flatten().any(|b| b["body"] == "Part");
    // Either way the design is there and the report is the report a caller has always read.
    assert!(std::fs::metadata(&step).unwrap().len() > 0, "nothing was written: {stderr}");
    assert!(report["bodies"].as_array().unwrap().iter().any(|b| b["name"] == "Part"), "{report}");
    if left_out {
        // A body is left out of the totals: the run fails and says which and why, and the totals
        // stay the empty ones a caller would otherwise take for a whole part.
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("1 body(s) could not be measured") && stderr.contains("Part"), "{stderr}");
        assert_eq!(report["total"]["faces"], 0, "{report}");
        assert!(report["bodies"].as_array().unwrap().iter().any(|b| b["name"] == "Part" && b["error"].is_string()), "{report}");
        // `--quiet` silences the report, not the failure; `--results` prints the steps and fails too.
        for extra in [&[][..], &["--quiet"][..], &["--results", "--quiet"][..]] {
            let output = cli().arg("run").arg(&script).args(extra).output().unwrap();
            assert_eq!(output.status.code(), Some(1), "{extra:?}");
            assert!(String::from_utf8_lossy(&output.stderr).contains("could not be measured"), "{extra:?}");
        }
    } else {
        // Every body measured: the run is the run it always was, status 0 and nothing on stderr.
        assert!(output.status.success(), "{stderr}");
        assert!(stderr.is_empty(), "{stderr}");
    }
    // Asked to check a design that isn't whole on purpose: the report and status 0, and no stderr.
    let output = cli().arg("run").arg(&script).arg("--allow-errors").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    // `eval` follows the same rule, after printing its whole report. It gives an unmeasurable body
    // on the body itself, as its report has no `unmeasured_bodies`.
    let output = cli().arg("eval").arg(&script).output().unwrap();
    let eval_report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let eval_left_out = eval_report["bodies"].as_array().unwrap().iter().any(|b| b["name"] == "Part" && b["error"].is_string());
    if eval_left_out {
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("could not be measured") && stderr.contains("Part"), "{stderr}");
    } else {
        assert!(output.status.success(), "{stderr}");
        assert!(stderr.is_empty(), "{stderr}");
    }
    let output = cli().arg("eval").arg(&script).arg("--allow-errors").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
}

/// A design with a failing timeline feature: `eval` names it on stderr and exits 1. A body the
/// kernel can't measure is named there too, so a caller that reads no JSON sees both and not only
/// the first (#25833 review); whether this kernel measures the part is its own choice, so the test
/// asks for the feature line always and for the body line exactly when the report leaves the body
/// out. The box is made after the part and broken last: a failing feature leaves the bodies as they
/// were before it, so the part is still there to be measured.
#[test]
fn eval_names_a_failing_feature_and_what_the_measurement_left_out() {
    let dir = Scratch::new();
    let script = dir.0.join("both.json");
    let mut commands = Scratch::once_unmeasurable_commands();
    commands.push(json!({"command": "parameters.add", "params": {"name": "Size", "expression": "10 mm"}}));
    commands.push(json!({"command": "solid.box", "params": {"length": "Size", "width": 10, "height": 10, "body_name": "Block"}}));
    commands.push(json!({"command": "parameters.change", "params": {"name": "Size", "expression": "0 mm"}}));
    std::fs::write(&script, json!({"commands": commands}).to_string()).unwrap();
    let output = cli().arg("eval").arg(&script).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", String::from_utf8_lossy(&output.stderr));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("1 timeline feature(s) failed") && stderr.contains("Box1"), "{stderr}");
    // The report gives the feature's `error` in `timeline` and the body's on the body.
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report["timeline"].as_array().unwrap().iter().any(|f| f["name"] == "Box1" && f["error"].is_string()), "{}", report["timeline"]);
    let left_out = report["bodies"].as_array().unwrap().iter().any(|b| b["name"] == "Part" && b["error"].is_string());
    assert_eq!(stderr.contains("could not be measured"), left_out, "{stderr}\n{report}");
    if left_out {
        assert!(stderr.contains("1 body(s) could not be measured") && stderr.contains("Part"), "{stderr}");
    }
}

/// The triangle the grazing cut's DXF draws (#27977), its corners as written there: the bottom edge
/// runs from y = -(7.55 - rise) to y = -(7.55 + rise).
fn grazed_section(rise: f64) -> [(f64, f64); 3] {
    [(8.2373, -3.7476), (-2.3934, -(7.55 - rise)), (2.3928, -(7.55 + rise))]
}

/// What is left of the grazed prism: the triangle of [`grazed_section`] extruded 100 (z -50..50) less the cylinder of
/// diameter `diameter` along x from x = -16 to 6.5 about the line y = 0, z = 25. At height z the
/// cylinder is the strip |y| <= h = sqrt(r² - (z - 25)²) over that x span, so it takes the area
/// of the triangle clipped to that strip and span; integrated over z = 25 + r sin φ (φ in
/// [-π/2, π/2], dz = r cos φ dφ) by adaptive Simpson to 1e-12. Independent of either kernel.
fn grazed_prism_volume(diameter: f64, rise: f64) -> f64 {
    type P = (f64, f64);
    // One side of a Sutherland-Hodgman clip: the polygon's part where `inside` holds.
    fn clip(poly: &[P], inside: impl Fn(P) -> bool, cross: impl Fn(P, P) -> P) -> Vec<P> {
        let mut out = Vec::new();
        for i in 0..poly.len() {
            let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
            if inside(q) {
                if !inside(p) {
                    out.push(cross(p, q));
                }
                out.push(q);
            } else if inside(p) {
                out.push(cross(p, q));
            }
        }
        out
    }
    fn clipped_area(section: &[P; 3], h: f64) -> f64 {
        let cut_y = |p: P, q: P, y: f64| (p.0 + (y - p.1) / (q.1 - p.1) * (q.0 - p.0), y);
        let cut_x = |p: P, q: P, x: f64| (x, p.1 + (x - p.0) / (q.0 - p.0) * (q.1 - p.1));
        let poly = clip(section, |p| p.1 <= h, |p, q| cut_y(p, q, h));
        let poly = clip(&poly, |p| p.1 >= -h, |p, q| cut_y(p, q, -h));
        let poly = clip(&poly, |p| p.0 <= 6.5, |p, q| cut_x(p, q, 6.5));
        let poly = clip(&poly, |p| p.0 >= -16.0, |p, q| cut_x(p, q, -16.0));
        let n = poly.len();
        (0..n).map(|i| poly[i].0 * poly[(i + 1) % n].1 - poly[(i + 1) % n].0 * poly[i].1).sum::<f64>().abs() / 2.0
    }
    // Adaptive Simpson over [a, b], given f at its ends and middle and the whole-interval estimate.
    fn simpson(f: &dyn Fn(f64) -> f64, (a, b): (f64, f64), (fa, fm, fb): (f64, f64, f64), whole: f64, tol: f64, depth: u32) -> f64 {
        let m = (a + b) / 2.0;
        let (flm, frm) = (f((a + m) / 2.0), f((m + b) / 2.0));
        let left = (m - a) / 6.0 * (fa + 4.0 * flm + fm);
        let right = (b - m) / 6.0 * (fm + 4.0 * frm + fb);
        if depth > 60 || (left + right - whole).abs() <= 15.0 * tol {
            return left + right + (left + right - whole) / 15.0;
        }
        simpson(f, (a, m), (fa, flm, fm), left, tol / 2.0, depth + 1) + simpson(f, (m, b), (fm, frm, fb), right, tol / 2.0, depth + 1)
    }
    let section = grazed_section(rise);
    let r = diameter / 2.0;
    let f = |phi: f64| clipped_area(&section, r * solidcraft_math::det::cos(phi)) * r * solidcraft_math::det::cos(phi);
    let (a, b) = (-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
    let (fa, fm, fb) = (f(a), f(0.0), f(b));
    let cut = simpson(&f, (a, b), (fa, fm, fb), (b - a) / 6.0 * (fa + 4.0 * fm + fb), 1e-12, 0);
    let [(x0, y0), (x1, y1), (x2, y2)] = section;
    let whole = ((x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0)).abs() / 2.0;
    whole * 100.0 - cut
}

/// Replays the grazing cylinder cut from #27977 through the CLI with strict validation: a
/// cylinder whose bottom grazes the prism's lower side face (at diameter 15.10 it reaches
/// y = -7.55, between that side's ends `rise` above and below it), and the cuts a hundredth either
/// side of it, in both DXF entity orders. The cut leaves a slit on the bottom edge that ends in a
/// tip of radius 7.55 * 2 rise / 4.7862: 3.15e-4 with a rise of 0.0001, 1.58e-4 with 0.00005.
///
/// Test change (round 25, scx sc-911 G15 [85]): the pin refused the grazing case (diameter 15.10)
/// with `Bad CurveCusp` and named the side face in a hint; scx builds it, a closed body that
/// passes each step's and each feature's validation, at the volume its geometry gives. That is
/// best for users (decision: beyond the pin where the result is valid), so every case now
/// expects the build and no near-tangent hint. The volumes are no longer recorded values:
/// [`grazed_prism_volume`] integrates them (it gives the pin's 846.3059867290938 and
/// 845.8286778246106 for 15.09 and 15.11 to 1e-12, and its closed form 846.063239004 for 15.10).
/// Main builds the grazing case since #29630 where the slit's tip is wide enough for its kernel (a
/// rise of 0.0001) and still refuses the narrower one, which here is to build as well.
#[test]
fn grazing_cut_names_the_original_selectable_face() {
    let cases = [
        (15.10, 0.00005, false),
        (15.10, 0.00005, true),
        (15.10, 0.0001, false),
        (15.10, 0.0001, true),
        (15.09, 0.0001, false),
        (15.11, 0.0001, false),
    ];
    let hint_prefix = "Near-tangent cut at face `";
    for mode in ["each_step", "each_feature"] {
        for (diameter, rise, reordered) in cases {
            let dir = Scratch::new();
            // Rotate the DXF entity order without changing the section geometry.
            let [a, b, c] = grazed_section(rise);
            let mut edges = [(a, b), (b, c), (c, a)];
            if reordered {
                edges.rotate_left(1);
            }
            let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
            for ((x0, y0), (x1, y1)) in edges {
                use std::fmt::Write as _;
                writeln!(dxf, "0\nLINE\n8\n0\n10\n{x0}\n20\n{y0:.5}\n30\n0\n11\n{x1}\n21\n{y1:.5}\n31\n0").unwrap();
            }
            dxf.push_str("0\nENDSEC\n0\nEOF\n");
            std::fs::write(dir.0.join("section.dxf"), dxf).unwrap();
            let script = json!({"commands": [
                {"command": "sketch.create", "params": {"plane": "XY"}},
                {"command": "sketch.insert_dxf", "params": {"path": "section.dxf"}},
                {"command": "sketch.finish", "params": {}},
                {"command": "solid.extrude", "params": {"sketch": 1, "profiles": [0], "distance": 100, "direction": "symmetric"}},
                {"command": "solid.cylinder", "params": {"diameter": diameter, "height": 22.5, "base": [-16, 0, 25], "axis": [1, 0, 0], "operation": "cut"}},
            ]});
            std::fs::write(dir.0.join("case.json"), script.to_string()).unwrap();
            let output = cli()
                .current_dir(&dir.0)
                .args(["run", "case.json", "--validation", mode, "--param-check", "strict", "--json-out", "out.json"])
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let label = format!("{mode}, diameter {diameter}, rise {rise}, reordered={reordered}");
            assert!(output.status.success(), "{label}: {stderr}");
            assert!(!stderr.contains(hint_prefix), "{label}: {stderr}");
            let report: Value = serde_json::from_slice(&std::fs::read(dir.0.join("out.json")).unwrap()).unwrap();
            let bodies = report["bodies"].as_array().unwrap();
            let [body] = bodies.as_slice() else {
                panic!("{label}: expected one body, got {report}");
            };
            assert_eq!(body["closed"], true, "{label}: {body}");
            let actual = body["volume_mm3"].as_f64().unwrap();
            let volume = grazed_prism_volume(diameter, rise);
            assert!((actual - volume).abs() < 1e-6, "{label}: expected {volume} mm³, got {actual}");
        }
    }
}
