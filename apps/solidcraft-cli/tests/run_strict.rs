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
    let refusal = format!("solid 'Rejected': not imported: shell #{shell_id} has no faces");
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
fn eval_checks_the_ap242_protocol_year_without_losing_the_plate() {
    let dir = Scratch::new();
    let path = dir.0.join("plate.step");
    let mut model = crate::cli_support::session();
    model.execute("solid.box", &json!({"length":24,"width":16,"height":5,"body_name":"Plate","corner":[0,0,0]})).unwrap();
    model.execute("solid.cylinder", &json!({"radius":3,"height":7,"base":[8,8,-1],"operation":"cut","targets":["Plate"]})).unwrap();
    let plane = model.execute("annotation.plane.add", &json!({"on":{"view":"front"}})).unwrap()["plane"].clone();
    model.execute("annotation.datum.add", &json!({"plane":plane,"controls":{"face":[16,8,0]},"at":[16,-4],"letters":"A"})).unwrap();
    model
        .execute(
            "annotation.frame.add",
            &json!({
                "plane": plane, "controls": {"face": [11,8,2]}, "at": [28,9],
                "characteristic": "surface_profile", "tolerance_mm": 0.12, "datums": [{"letters": "A"}]
            }),
        )
        .unwrap();
    model.execute("file.export_step", &json!({"path":path,"pmi":true,"ap242_edition":4})).unwrap();
    let original = std::fs::read_to_string(&path).unwrap();
    let e4 = "{ 1 0 10303 442 7 1 4 }";
    assert!(original.contains(e4) && original.contains(",2025,"));
    let with_year = original.replace(",2025,", ",2020,");
    let e1 = original.replace(e4, "{ 1 0 10303 442 1 1 4 }");
    // The second product has its own AP242 context and no shape in this import.
    let other = "DATA;
        #9001=APPLICATION_CONTEXT('managed model based 3d engineering');
        #9002=APPLICATION_PROTOCOL_DEFINITION('international standard','ap242_managed_model_based_3d_engineering',2020,#9001);
        #9003=PRODUCT_CONTEXT('',#9001,'mechanical');
        #9004=PRODUCT_DEFINITION_CONTEXT('part definition',#9001,'design');
        #9005=PRODUCT('Other','Other','',(#9003));
        #9006=PRODUCT_DEFINITION_FORMATION('','',#9005);
        #9007=PRODUCT_DEFINITION('design','',#9006,#9004);";
    let mismatch = Some("AP242 edition 4 (2025), but APPLICATION_PROTOCOL_DEFINITION gives the year 2020");
    for (case, text, expected) in [
        ("original", original.clone(), None),
        ("year", with_year.clone(), mismatch),
        // Some CAD programs write 2014 beside a newer edition.
        ("E4 2014", original.replace(",2025,", ",2014,"), None),
        ("E1 2011", e1.replace(",2025,", ",2011,"), None),
        ("E1 2013", e1.replace(",2025,", ",2013,"), None),
        ("unset year", original.replace(",2025,", ",0,"), None),
        ("other product", original.replace("DATA;", other), None),
        ("plate year", with_year.replace("DATA;", &other.replace(",2020,", ",2025,")), mismatch),
    ] {
        std::fs::write(&path, text).unwrap();
        let opened = crate::cli_support::session().execute("doc.open", &json!({"path":path,"reuse_import":false})).unwrap();
        assert_eq!(opened["bodies"].as_array().unwrap().len(), 1, "{case}: {opened}");
        let warnings = opened["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), usize::from(expected.is_some()), "{case}: {opened}");
        if let Some(message) = expected {
            assert!(warnings[0].as_str().unwrap().contains(message), "{case}: {opened}");
        }
        for strict in [false, true] {
            let mut command = cli();
            command.arg("eval").arg(&path);
            if strict {
                command.arg("--fail-on-import-warnings");
            }
            let output = command.output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stop = strict && expected.is_some();
            assert_eq!(output.status.code(), Some(i32::from(stop)), "{case}: {stderr}");
            assert_eq!(stderr.contains("warning:"), expected.is_some(), "{case}: {stderr}");
            if let Some(message) = expected {
                assert!(stderr.contains(message), "{case}: {stderr}");
            }
            if stop {
                assert!(stderr.contains("--fail-on-import-warnings") && output.stdout.is_empty(), "{case}: {stderr}");
            } else {
                let report: Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(report["bodies"].as_array().unwrap().len(), 1, "{case}: {report}");
                let volume = report["total"]["volume_mm3"].as_f64().unwrap();
                let plate = (24.0 * 16.0 - std::f64::consts::PI * 3.0 * 3.0) * 5.0;
                assert!((volume - plate).abs() < 1e-9, "{case}: {volume}");
            }
        }
    }
}

#[test]
fn eval_checks_the_year_across_both_parts_of_an_assembly() {
    let dir = Scratch::new();
    let path = dir.0.join("assembly.step");
    let mut model = crate::cli_support::session();
    for (name, x) in [("Left", 0), ("Right", 10)] {
        model.execute("solid.box", &json!({"length":2,"width":3,"height":4,"body_name":name,"corner":[x,0,0]})).unwrap();
    }
    model.execute("component.from_bodies", &json!({"bodies":["Left","Right"]})).unwrap();
    model.execute("file.export_step", &json!({"path":path,"ap242_edition":4})).unwrap();
    let original = std::fs::read_to_string(&path).unwrap();
    // Give one child its own application context. The other keeps the shared one.
    let usage = original.lines().find(|line| line.contains("=NEXT_ASSEMBLY_USAGE_OCCURRENCE(")).unwrap();
    let child = usage.rsplit(',').nth(1).unwrap();
    let definition = original.lines().find(|line| line.starts_with(&format!("{child}=PRODUCT_DEFINITION("))).unwrap();
    let (prefix, _) = definition.rsplit_once(',').unwrap();
    let assembly = original.replace(definition, &format!("{prefix},#9003);")).replace(",2025,", ",2020,");
    for (year, warns) in [(2020, true), (2025, false)] {
        let contexts = format!(
            "DATA;
             #9001=APPLICATION_CONTEXT('managed model based 3d engineering');
             #9002=APPLICATION_PROTOCOL_DEFINITION('international standard','ap242_managed_model_based_3d_engineering',{year},#9001);
             #9003=PRODUCT_DEFINITION_CONTEXT('part definition',#9001,'design');"
        );
        std::fs::write(&path, assembly.replace("DATA;", &contexts)).unwrap();
        let opened = crate::cli_support::session().execute("doc.open", &json!({"path":path,"reuse_import":false})).unwrap();
        assert_eq!(opened["bodies"].as_array().unwrap().len(), 2, "{opened}");
        assert_eq!(opened["warnings"].as_array().unwrap().len(), usize::from(warns), "{opened}");
        let output = cli().arg("eval").arg(&path).arg("--fail-on-import-warnings").output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(i32::from(warns)), "{year}: {stderr}");
        assert_eq!(stderr.contains("APPLICATION_PROTOCOL_DEFINITION gives the year 2020"), warns, "{year}: {stderr}");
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

/// SMLib's check of the imported parts ends after the read, so the reader itself has no warning
/// for a part that check fails. The command waits for it and says so, and the strict gate stops,
/// on a first read and on a reused import alike. The reader takes this block as it is, and the
/// check fails the corner written 0.0005 mm off its edges (tests/step-regressions/README.md).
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
    let needs_repair = "block.step: warning: solid 'GapVertex_b01': needs repair before it can be modelled: SMLib's check fails it: ";
    let kept_imports = |cache: &PathBuf| match std::fs::read_dir(cache) {
        Ok(entries) => entries.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "step-import")).count(),
        Err(_) => 0,
    };

    // The reader has no warning for the block: its reply alone, given without waiting for the
    // check, lets the import through.
    let mut session = solidcraft_engine::Session::default();
    session.set_answers_import_checks(false);
    let opened = session.execute("doc.open", &json!({"path": part, "reuse_import": false})).unwrap();
    assert_eq!(opened["warnings"], json!([]), "{opened}");
    assert_eq!(opened["bodies"], json!(["GapVertex_b01"]), "{opened}");

    // By default the command says so once, goes on with the part, and keeps the import for the
    // next run, which says the same.
    let kept = dir.0.join("kept-imports");
    for mode in ["eval", "run", "inspect"] {
        let control = cli().arg(mode).arg(&part).env("SOLIDCRAFT_IMPORT_CACHE_DIR", &kept).output().unwrap();
        let stderr = String::from_utf8_lossy(&control.stderr);
        assert!(control.status.success(), "{mode}: {stderr}");
        assert_eq!(stderr.matches(needs_repair).count(), 1, "{mode}: {stderr}");
        assert_eq!(kept_imports(&kept), 1, "{mode}: the import is kept for the reused case");
    }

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
                assert_eq!(stderr.matches(needs_repair).count(), 1, "{case}");
                assert!(stderr.contains("block.step: stopping on import warnings (--fail-on-import-warnings)"), "{case}");
                assert!(output.stdout.is_empty(), "{case}");
                for path in [&save, &export, &report, &marker] {
                    assert!(!path.exists(), "{case} wrote {path:?}");
                }
            }
        }
    }
}

/// The file a script imports is checked too, not only the input file: the step that imports it
/// fails, so the steps after it and the outputs are not written (#45012).
#[test]
fn fail_on_import_warnings_stops_on_a_file_a_script_imports() {
    let dir = Scratch::new();
    let (valid, partial, refusal) = step_inputs(&dir);
    let checked = dir.0.join("block.step");
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-regressions/block_vertex_off_its_edges.step"), &checked).unwrap();
    // One triangle whose material has a base colour picture: the reader keeps the colour alone,
    // and warns.
    let textured = dir.0.join("textured.gltf");
    let gltf = json!({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "TEXCOORD_0": 1}, "material": 0}]}],
        "buffers": [{"byteLength": 60, "uri": "data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAAAAAAAAAAAAAAAIA/AAAAAAAAAAAAAIA/"}],
        "bufferViews": [{"buffer": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 24}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]},
            {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2"}
        ],
        "images": [{"uri": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="}],
        "textures": [{"source": 0}],
        "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}]
    });
    std::fs::write(&textured, gltf.to_string()).unwrap();

    let marker = dir.0.join("from-script.obj");
    let save = dir.0.join("saved.sc");
    let export = dir.0.join("export.step");
    let report = dir.0.join("report.json");
    let script = dir.0.join("import.json");
    let write_script = |command: &str, input: &PathBuf| {
        let steps = json!([{"command": command, "params": {"path": input}}, {"command": "file.export", "params": {"path": marker}}]);
        std::fs::write(&script, steps.to_string()).unwrap();
    };

    let cases = [("file.insert_step", &partial), ("doc.open", &partial), ("file.insert_step", &checked), ("file.insert_mesh", &textured)];
    for (command, input) in cases {
        write_script(command, input);
        for mode in ["run", "eval"] {
            let mut strict = cli();
            strict.args([mode, "--fail-on-import-warnings", "--allow-errors", "--quiet"]).arg(&script).arg("--json-out").arg(&report);
            if mode == "run" {
                strict.arg("--save").arg(&save).arg("--out").arg(&export);
            }
            let output = strict.output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let case = format!("{mode} {command} {input:?}: {stderr}");
            assert_eq!(output.status.code(), Some(1), "{case}");
            assert!(stderr.contains(&format!("step 1 ({command}): stopping on import warnings (--fail-on-import-warnings)")), "{case}");
            assert!(stderr.contains("warning:"), "{case}");
            for path in [&save, &export, &report, &marker] {
                assert!(!path.exists(), "{case} wrote {path:?}");
            }
        }

        // `--results` says which step stopped, and a script given as `--in` stops too.
        let output = cli().args(["run", "--fail-on-import-warnings", "--results"]).arg(&script).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{command}: {}", String::from_utf8_lossy(&output.stderr));
        let results: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(results["error"]["step"], 1, "{results}");
        let output = cli().args(["run", "--fail-on-import-warnings", "--in"]).arg(&script).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{command}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(!marker.exists(), "{command} wrote {marker:?}");

        // Without the option the script goes on, as before.
        let output = cli().args(["run", "--quiet", "--allow-errors"]).arg(&script).output().unwrap();
        assert!(output.status.success() && marker.exists(), "{command}: {}", String::from_utf8_lossy(&output.stderr));
        std::fs::remove_file(&marker).unwrap();
    }

    write_script("file.insert_step", &valid);
    let output = cli().args(["run", "--fail-on-import-warnings", "--quiet"]).arg(&script).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && marker.exists(), "{stderr}");
    assert!(!stderr.contains(&refusal), "{stderr}");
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

/// #44693: a plate grows, and the arms of a later sketch, fixed to its edge's ends, are too short to
/// follow. The hole cut from that sketch stays in the old place and no feature fails, so `run` and
/// `eval` name the sketch on stderr, from the script and from the saved design, and still exit 0.
#[test]
fn a_sketch_left_in_its_old_place_is_named_by_run_and_eval() {
    let dir = Scratch::new();
    let script = |length: &str| {
        json!({"commands": [
            {"command": "parameters.add", "params": {"name": "L", "expression": "15 mm"}},
            {"command": "solid.box", "params": {"length": "L", "width": 20, "height": 5, "body_name": "Plate"}},
            {"command": "sketch.create", "params": {"plane": "XY", "name": "Arms", "project_edges": false}},
            {"command": "sketch.project", "params": {"refs": [{"edge": [7.5, 0, 0]}], "construction": true}},
            {"command": "sketch.line", "params": {"points": [[0, 0], [7.5, 6.6], [15, 0]], "ids": ["m", "n"], "construction": true}},
            {"command": "sketch.dimension", "params": {"entities": ["m"], "value": "10 mm"}},
            {"command": "sketch.dimension", "params": {"entities": ["n"], "value": "10 mm"}},
            {"command": "sketch.circle.center", "params": {"center": [7.5, 6.6], "radius": 1, "id": "h"}},
            {"command": "sketch.constraint.coincident", "params": {"a": "h", "b": "m.end"}},
            {"command": "sketch.finish"},
            {"command": "solid.extrude", "params": {"sketch": "Arms", "distance": 5, "operation": "cut", "name": "Hole"}},
            {"command": "parameters.change", "params": {"name": "L", "expression": length}}
        ]})
    };
    for (length, stays) in [("30 mm", true), ("16 mm", false)] {
        std::fs::write(dir.0.join("arms.json"), script(length).to_string()).unwrap();
        for args in [
            &["run", "arms.json", "--quiet", "--save", "arms.sc"][..],
            &["run", "arms.json", "--results"],
            &["run", "arms.sc", "--quiet", "--out", "arms.stl"],
            &["eval", "arms.sc", "--quiet"],
            &["eval", "arms.json", "--quiet"],
        ] {
            let output = cli().current_dir(&dir.0).args(args).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{length} {args:?}: {stderr}");
            assert_eq!(stderr.matches("Arms: warning: the sketch constraints conflict (").count(), usize::from(stays), "{length} {args:?}: {stderr}");
            assert_eq!(stderr.matches("warning:").count(), usize::from(stays), "{length} {args:?}: {stderr}");
        }
        assert!(dir.0.join("arms.stl").metadata().unwrap().len() > 0, "the file is still written");
    }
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

/// #45529: `file.save` and `file.export` steps write as they run, so a run that then fails names
/// their files, the `--in` design it saved over among them, and says only `--out` and `--save`
/// were left out. A run whose script wrote nothing names none.
#[test]
fn a_failed_run_names_the_files_its_script_already_wrote() {
    const NAMED: &str = "Files the script's own steps had already written, as the steps reported them:";
    let dir = Scratch::new();
    let script = |name: &str, commands: Value| {
        std::fs::write(dir.0.join(name), json!({"commands": commands}).to_string()).unwrap();
    };
    let build = [
        json!({"command": "parameters.add", "params": {"name": "r", "expression": "2 mm"}}),
        json!({"command": "solid.box", "params": {"length": 20, "width": 20, "height": 10}}),
        json!({"command": "solid.fillet", "params": {"edges": [[20, 20, 5]], "radius": "r"}}),
    ];
    let break_it = json!({"command": "parameters.change", "params": {"name": "r", "expression": "500 mm"}});
    let save = |path: &str| json!({"command": "file.save", "params": {"path": path}});
    let no_sketch = json!({"command": "solid.extrude", "params": {"sketch": "Nope"}});
    script("build.json", json!(build));
    script("over.json", json!([break_it, {"command": "file.save"}]));
    script("copy.json", json!([{"command": "file.export", "params": {"path": "good.step"}}, break_it, save("copy.sc")]));
    script("unsaved.json", json!([break_it]));
    script("step.json", json!([save("early.sc"), no_sketch]));
    script("alone.json", json!([build[0], build[1], build[2], save("alone.sc"), break_it]));

    let run = |args: &[&str]| {
        let output = cli().current_dir(&dir.0).arg("run").args(args).output().unwrap();
        (output.status.code(), String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"))
    };
    // Each file is given in full: its name, with the folder checked here.
    let named = |stderr: &str| -> Vec<String> {
        let files = stderr.split_once(NAMED).map(|(_, files)| files).unwrap_or_default();
        let files = files.lines().map(str::trim).filter(|line| !line.is_empty()).map(std::path::Path::new);
        files
            .map(|file| {
                assert!(file.is_absolute() && file.exists(), "{stderr}");
                file.file_name().unwrap().to_string_lossy().into_owned()
            })
            .collect()
    };
    let design = dir.0.join("design.sc");
    for extra in [&[][..], &["--results"][..]] {
        let (code, stderr) = run(&["build.json", "--save", "design.sc", "--quiet"]);
        assert_eq!(code, Some(0), "{stderr}");
        let good = std::fs::read(&design).unwrap();
        let failing = |script: &str| {
            let (code, stderr) = run(&[&[script, "--in", "design.sc", "--out", "part.step"][..], extra].concat());
            assert_eq!(code, Some(1), "{script} {extra:?}: {stderr}");
            assert!(!dir.0.join("part.step").exists(), "{script} {extra:?}");
            stderr
        };

        let stderr = failing("unsaved.json");
        assert!(stderr.contains("nothing was written for --out or --save") && !stderr.contains(NAMED), "{stderr}");
        let stderr = failing("copy.json");
        assert!(stderr.contains("Fillet1") && stderr.contains("nothing was written for --out or --save"), "{stderr}");
        assert_eq!(named(&stderr), ["good.step", "copy.sc"], "{stderr}");
        let stderr = failing("step.json");
        assert!(stderr.contains("no sketch `Nope`"), "{stderr}");
        assert_eq!(named(&stderr), ["early.sc"], "{stderr}");
        assert_eq!(std::fs::read(&design).unwrap(), good, "no step saved over the design yet");

        // With no path the save replaces the design given as `--in`.
        let stderr = failing("over.json");
        assert_eq!(named(&stderr), ["design.sc"], "{stderr}");
        assert_ne!(std::fs::read(&design).unwrap(), good);

        // A script on its own, which without `--results` runs as it loads.
        let (code, stderr) = run(&[&["alone.json"][..], extra].concat());
        assert_eq!(code, Some(1), "{stderr}");
        assert_eq!(named(&stderr), ["alone.sc"], "{stderr}");
    }

    // A script as `--in` wrote its file before the positional one is found unreadable, and a
    // report that can't be written doesn't hide what the steps wrote.
    std::fs::write(dir.0.join("cut-off.json"), "{").unwrap();
    script("first.json", json!([build[1], save("first.sc")]));
    std::fs::create_dir(dir.0.join("report.json")).unwrap();
    for (args, file) in [
        (&["cut-off.json", "--in", "first.json"][..], "first.sc"),
        (&["cut-off.json", "--in", "first.json", "--timings"], "first.sc"),
        (&["step.json", "--in", "design.sc", "--results", "--json-out", "report.json"], "early.sc"),
    ] {
        let (code, stderr) = run(args);
        assert_eq!(code, Some(1), "{args:?}: {stderr}");
        assert_eq!(named(&stderr), [file], "{args:?}: {stderr}");
    }

    // A part file goes beside its design, which is not in the folder the run started in.
    std::fs::create_dir(dir.0.join("models")).unwrap();
    let lid = json!({"command": "component.create", "params": {"name": "Lid"}});
    let save_part = json!({"command": "component.save_part", "params": {"component": "Lid"}});
    script("part.json", json!([lid, build[1], save("models/box.sc"), save_part, no_sketch]));
    let (code, stderr) = run(&["part.json"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(named(&stderr), ["box.sc", "Lid.scprt"], "{stderr}");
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

/// A feature that computes with a warning passes `eval`, unless `--fail-on-warnings` asks for a
/// design without any (#34669): then each one is named on stderr, beside a feature that fails.
#[test]
fn eval_can_list_timeline_warnings_and_fail_on_them() {
    let dir = Scratch::new();
    let plate = json!({"command": "solid.box", "params": {"length": 20, "width": 20, "height": 10, "body_name": "Plate"}});
    let apart = |x: i32| json!({"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5, "corner": [x, 0, 0], "operation": "join", "targets": ["Plate"]}});
    let save = |name: &str, commands: Value| {
        std::fs::write(dir.0.join("script.json"), json!({"commands": commands}).to_string()).unwrap();
        let out = cli().current_dir(&dir.0).args(["run", "script.json", "--quiet", "--allow-errors", "--save", name]).output().unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
    };
    let eval = |mode: &str, file: &str, extra: &[&str]| {
        let out = cli().current_dir(&dir.0).args([mode, file]).args(extra).output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    };

    save("clean.sc", json!([plate]));
    let (status, _, stderr) = eval("eval", "clean.sc", &["--fail-on-warnings"]);
    assert_eq!((status, stderr.as_str()), (Some(0), ""));

    save("warned.sc", json!([plate, apart(40), apart(60)]));
    let (status, plain, stderr) = eval("eval", "warned.sc", &[]);
    assert_eq!((status, stderr.as_str()), (Some(0), ""), "a warning alone passes, as before");
    let report: Value = serde_json::from_str(&plain).unwrap();
    for (mode, extra) in [("eval", &["--fail-on-warnings"][..]), ("inspect", &["--fail-on-warnings", "--allow-errors"])] {
        let (status, stdout, stderr) = eval(mode, "warned.sc", extra);
        assert_eq!(status, Some(1), "{mode}: {stderr}");
        assert_eq!(serde_json::from_str::<Value>(&stdout).unwrap()["body_count"], report["body_count"], "{mode} still reports");
        assert!(stderr.contains("2 timeline feature(s) have a warning"), "{mode}: {stderr}");
        for row in &report["timeline"].as_array().unwrap()[1..] {
            let line = format!("  {}: {}", row["name"].as_str().unwrap(), row["warning"].as_str().unwrap());
            assert_eq!(stderr.matches(&line).count(), 1, "{mode}: {stderr}");
        }
    }

    // Neither a failing feature nor a warning hides the other.
    let rounded = json!([
        plate,
        apart(40),
        {"command": "parameters.add", "params": {"name": "r", "expression": "1 mm"}},
        {"command": "solid.fillet", "params": {"edges": [[10, 0, 10]], "radius": "r"}},
        {"command": "parameters.change", "params": {"name": "r", "expression": "50 mm"}},
    ]);
    save("both.sc", rounded);
    let (status, _, stderr) = eval("eval", "both.sc", &["--fail-on-warnings", "--quiet"]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(stderr.contains("1 timeline feature(s) failed") && stderr.contains("have a warning"), "{stderr}");

    // Nor does a missing font: the warnings of the other features are listed beside it.
    let font = dir.0.join("Label.ttf");
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/look/fonts/ibm-plex-mono/IBMPlexMono-Regular.ttf"), &font).unwrap();
    let label = [
        json!({"command": "parameters.add", "params": {"name": "rev", "expression": "R0", "unit": "text"}}),
        json!({"command": "sketch.create", "params": {"plane": "XY", "name": "Label"}}),
        json!({"command": "sketch.text", "params": {"text_expression": "rev", "at": [0, 0], "height": 10, "font": "Label.ttf"}}),
        json!({"command": "sketch.finish", "params": {}}),
    ];
    save("fonts.sc", json!([&[plate, apart(40)][..], &label].concat()));
    std::fs::remove_file(font).unwrap();
    let (status, _, stderr) = eval("eval", "fonts.sc", &["--fail-on-missing-fonts", "--fail-on-warnings", "--quiet", "--param", "rev=R1"]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(stderr.contains("Box2: the joined piece doesn't touch") && stderr.contains("(--fail-on-missing-fonts)"), "{stderr}");
    let (_, _, stderr) = eval("eval", "fonts.sc", &["--fail-on-missing-fonts", "--quiet", "--param", "rev=R1"]);
    assert!(!stderr.contains("Box2") && stderr.contains("(--fail-on-missing-fonts)"), "{stderr}");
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

/// Replays the grazing cylinder cut from #27977 through the actual CLI diagnostic producer. The
/// section's bottom edge runs from y = -(7.55 - rise) to y = -(7.55 + rise) over 4.7862, so a
/// Ø15.10 cylinder leaves a slit on it that ends in a tip of radius 7.55 * 2 rise / 4.7862, half
/// way along the edge. The kernel holds the radius to a ten-thousandth of the slit's size, 2.394.
/// With a rise of 0.0001 the tip is 3.15e-4, over 2.39e-4: the cut is made (#29630), and what is
/// left is the prism's 910.03472 less the integral of 2 sqrt(r^2 - y^2) over the section, in closed
/// form 846.063239004. With a rise of 0.00005 the tip is 1.58e-4, and the refusal names the face.
#[test]
fn grazing_cut_names_the_original_selectable_face() {
    let cases = [
        (15.10, 0.00005, false, Some("F2:side:l2"), 0.0),
        (15.10, 0.00005, true, Some("F2:side:l1"), 0.0),
        (15.10, 0.0001, false, None, 846.063239004219),
        (15.10, 0.0001, true, None, 846.063239004219),
        (15.09, 0.0001, false, None, 846.3059867290938),
        (15.11, 0.0001, false, None, 845.8286778246106),
    ];
    let hint_prefix = "Near-tangent cut at face `";
    let mut missing_hints = Vec::new();
    for mode in ["each_step", "each_feature"] {
        for (diameter, rise, reordered, face, volume) in cases {
            let dir = Scratch::new();
            // Rotate the DXF entity order without changing the section geometry.
            let (a, b, c) = ((8.2373, -3.7476), (-2.3934, -(7.55 - rise)), (2.3928, -(7.55 + rise)));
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
            if let Some(face) = face {
                assert_eq!(output.status.code(), Some(1), "{label}: {stderr}");
                assert!(stderr.contains("Bad CurveCusp"), "{label}: {stderr}");
                let hint = format!("{hint_prefix}{face}` of body `Body1`:");
                if stderr.matches(hint_prefix).count() != 1 || !stderr.contains(&hint) {
                    missing_hints.push(format!("{label}: expected exactly one hint naming {face} on Body1; got {stderr}"));
                }
            } else {
                assert!(output.status.success(), "{label}: {stderr}");
                assert!(!stderr.contains(hint_prefix), "{label}: {stderr}");
                let report: Value = serde_json::from_slice(&std::fs::read(dir.0.join("out.json")).unwrap()).unwrap();
                let bodies = report["bodies"].as_array().unwrap();
                let [body] = bodies.as_slice() else {
                    panic!("{label}: expected one body, got {report}");
                };
                assert_eq!(body["closed"], true, "{label}: {body}");
                let actual = body["volume_mm3"].as_f64().unwrap();
                assert!((actual - volume).abs() < 1e-6, "{label}: expected {volume} mm³, got {actual}");
            }
        }
    }
    assert!(missing_hints.is_empty(), "missing or incorrect grazing-cut face hints:\n{}", missing_hints.join("\n"));
}
