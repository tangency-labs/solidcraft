//! `plugin check` and `plugin test` on packages made from the repository's original plugin
//! fixtures: a command that adds a 2 x 3 x 4 mm box, and an importer that copies the file it
//! opens into the design.

use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use solidcraft_engine::plugin::API;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("solidcraft-plugin-tools-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> String {
    let (package, version) = API.split_once('@').unwrap();
    let source = match name {
        "command" => include_str!("../../../crates/engine/src/plugin/fixture.wat"),
        "exporter" => include_str!("../../../crates/engine/src/plugin/exporter_fixture.wat"),
        _ => include_str!("../../../crates/engine/src/plugin/importer_fixture.wat"),
    };
    source.replace("\r\n", "\n").replace("__PACKAGE__", package).replace("__VERSION__", version)
}
/// The command fixture with its entry's body replaced: `call $box` adds one box, `unreachable` traps.
fn command_component(code: &str) -> Vec<u8> {
    let source = fixture("command");
    let original = "      call $box\n      call $box\n";
    assert!(source.contains(original));
    wat::parse_str(source.replacen(original, &format!("      {code}\n"), 1)).unwrap()
}
fn command_manifest() -> Value {
    json!({"id":"boxer","name":"Boxer","version":"1.0.0","capabilities":["commands@0.1"],"runtime":{
        "module":"boxer.wasm","entries":[{"name":"make","input_schema":{"type":"object","properties":{}}}],"commands":["solid.box"],
        "limits":{"fuel":100000,"memory_mib":1,"deadline_ms":5000}}})
}
fn importer_manifest() -> Value {
    json!({"id":"copier","name":"Copier","version":"1.0.0","capabilities":["formats@0.1"],"runtime":{
        "module":"copier.wasm","commands":[],"entries":[{"name":"convert","kind":"importer","extensions":["smp"]}],
        "limits":{"fuel":10_000_000,"memory_mib":2,"deadline_ms":5000,"stack_kib":16384}}})
}
/// A package folder `root/<id>` with its manifest, component and test cases.
fn package(root: &Path, manifest: &Value, component: &[u8], tests: &[(&str, Value)]) -> String {
    let id = manifest["id"].as_str().unwrap();
    let dir = root.join(id);
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join(manifest["runtime"]["module"].as_str().unwrap()), component).unwrap();
    for (name, case) in tests {
        std::fs::write(dir.join("tests").join(format!("{name}.json")), case.to_string()).unwrap();
    }
    dir.to_string_lossy().into_owned()
}
fn cli(args: &[&str]) -> Output {
    crate::cli_support::command().args(args).output().unwrap()
}
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// #19237: `plugin --help` says what each operation does, and an operation's own help says what
/// that operation does: `plugin check --help` does not print `plugin test`.
#[test]
fn plugin_help_lists_each_operation_and_each_operation_has_its_own_help() {
    let calls: [&[&str]; 4] =
        [&["plugin", "--help"], &["plugin", "check", "--help"], &["plugin", "test", "--help"], &["plugin", "precompile", "--help"]];
    let outputs = crate::cli_support::run_parallel(calls.len(), |i| cli(calls[i]));
    for output in &outputs {
        assert!(output.status.success(), "{}", text(&output.stderr));
    }
    let (both, check, test, precompile) = (text(&outputs[0].stdout), text(&outputs[1].stdout), text(&outputs[2].stdout), text(&outputs[3].stdout));
    assert!(precompile.contains("solidcraft-cli plugin precompile") && !precompile.contains("solidcraft-cli plugin check"), "{precompile}");
    assert!(both.contains("solidcraft-cli plugin check") && both.contains("solidcraft-cli plugin test"), "{both}");
    assert!(check.contains("solidcraft-cli plugin check") && !check.contains("solidcraft-cli plugin test"), "{check}");
    assert!(test.contains("solidcraft-cli plugin test") && !test.contains("solidcraft-cli plugin check"), "{test}");
    // `plugin --help` is every operation's help, one after the other.
    let body = |usage: &str| usage.strip_prefix("usage:\n").unwrap_or_default().to_string();
    assert_eq!(both, format!("usage:\n{}{}{}", body(&check), body(&test), body(&precompile)));
}

/// #19237: an argument that is not a plugin says what was expected (the plugin's package folder,
/// or its .zip), not the CLI's generic usage.
#[test]
fn an_argument_that_is_not_a_plugin_says_what_it_expected() {
    let scratch = Scratch::new();
    let nowhere = scratch.path("nowhere");
    let actions = ["check", "test"];
    crate::cli_support::run_parallel(actions.len(), |i| {
        let action = actions[i];
        let output = cli(&["plugin", action, &nowhere]);
        assert!(!output.status.success(), "`plugin {action}` succeeded");
        let (stdout, stderr) = (text(&output.stdout), text(&output.stderr));
        assert!(stdout.contains("fix: Give the plugin's package folder"), "plugin {action}: {stdout}");
        assert!(!stderr.contains("usage:"), "plugin {action}: {stderr}");
    });
}

#[test]
fn check_passes_good_packages_and_names_each_broken_one_with_its_fix() {
    let scratch = Scratch::new();
    // `unreachable`: checking would fail if it ran any of the plugin's code.
    let good = package(&scratch.0, &command_manifest(), &command_component("unreachable"), &[]);
    let importer = package(&scratch.0, &importer_manifest(), &wat::parse_str(fixture("importer")).unwrap(), &[]);

    let broken = Scratch::new();
    let mut net = command_manifest();
    net["runtime"]["permissions"] = json!({"net": true});
    let mut wasi = fixture("command");
    let end = wasi.rfind(')').unwrap();
    wasi.replace_range(end.., "(import \"wasi:cli/environment@0.2.0\" (instance (export \"get\" (func)))))");
    let broken_cases: Vec<(String, &str, &str)> = [
        (net, command_component("call $box"), "runtime.permissions.net", "no network access"),
        (command_manifest(), wat::parse_str("(module)").unwrap(), "component", "wasm-tools component new"),
        (command_manifest(), wat::parse_str(&wasi).unwrap(), "component", "wasm32-unknown-unknown"),
        (importer_manifest(), command_component("call $box"), "component", "importer-plugin"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (manifest, component, field, fix))| {
        let root = broken.0.join(format!("case-{i}"));
        std::fs::create_dir_all(&root).unwrap();
        (package(&root, &manifest, &component, &[]), field, fix)
    })
    .collect();
    let nowhere = scratch.path("nowhere");

    crate::cli_support::run_parallel(7, |i| match i {
        0 => {
            let output = cli(&["plugin", "check", &good]);
            assert!(output.status.success(), "{}", text(&output.stderr));
            let stdout = text(&output.stdout);
            assert!(stdout.starts_with("boxer 1.0.0 (command plugin): no problems"), "{stdout}");
            assert!(stdout.contains("entry   boxer.make (command)"), "{stdout}");
        }
        1 => {
            let output = cli(&["plugin", "check", &importer, "--json"]);
            assert!(output.status.success(), "{}", text(&output.stderr));
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!((report["ok"].as_bool(), report["kind"].as_str()), (Some(true), Some("importer")), "{report}");
        }
        2..=5 => {
            let (path, field, fix) = &broken_cases[i - 2];
            let output = cli(&["plugin", "check", path]);
            let (stdout, stderr) = (text(&output.stdout), text(&output.stderr));
            assert!(!output.status.success(), "{stdout}");
            assert!(stdout.contains(&format!("error   {field}: ")) && stdout.contains(fix), "{field}: {stdout}");
            assert!(stderr.contains("plugin check: 1 error(s)"), "{stderr}");
        }
        _ => {
            let output = cli(&["plugin", "check", &nowhere]);
            assert!(!output.status.success() && text(&output.stdout).contains("error   package: could not read"), "{}", text(&output.stdout));
        }
    });
}

#[test]
fn check_reports_invalid_conditional_fields_without_running_wasm() {
    let scratch = Scratch::new();
    let conditions = [json!({"field":"missing","eq":true}), json!({"field":"size","eq":1})];
    let unreachable_wasm = command_component("unreachable");
    let paths: Vec<String> = conditions
        .iter()
        .enumerate()
        .map(|(i, condition)| {
            let mut manifest = command_manifest();
            manifest["runtime"]["entries"][0]["input_schema"] = json!({"type":"object","properties":{
                "size":{"type":"number","x-solidcraft-visible-when":condition}}});
            let root = scratch.0.join(format!("cond-{i}"));
            std::fs::create_dir_all(&root).unwrap();
            package(&root, &manifest, &unreachable_wasm, &[])
        })
        .collect();
    crate::cli_support::run_parallel(paths.len(), |i| {
        let output = cli(&["plugin", "check", &paths[i], "--json"]);
        assert!(!output.status.success(), "{}", text(&output.stdout));
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["ok"], false);
        assert!(text(&output.stdout).contains("input_schema"));
    });
}

/// A case runs with the commands an install review would approve for the plugin's patterns.
#[test]
fn test_runs_a_plugin_that_asks_for_a_command_namespace() {
    let scratch = Scratch::new();
    let mut manifest = command_manifest();
    manifest["capabilities"] = json!(["commands@0.1", "command-namespaces@0.1"]);
    manifest["runtime"]["commands"] = json!(["solid.*"]);
    let one_box = json!({"entry":"make","expect":{"model":{"body_count":1,"total":{"volume_mm3":24}}}});
    let path = package(&scratch.0, &manifest, &command_component("call $box"), &[("one-box", one_box)]);
    let output = cli(&["plugin", "test", &path]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
}

#[test]
fn test_runs_the_packages_cases_on_the_real_host() {
    let one_box = json!({"entry":"make","expect":{"reply":{"result":{}},"model":{"body_count":1,"total":{"volume_mm3":24}}}});
    let wrong = json!({"entry":"make","expect":{"model":{"total":{"volume_mm3":25}}}});
    let call_box = command_component("call $box");
    let trap_wasm = command_component("unreachable");

    let scratch = Scratch::new();
    let path_ok = package(&scratch.0.join("ok"), &command_manifest(), &call_box, &[("one-box", one_box.clone())]);
    let out_ok = scratch.0.join("out");
    let path_wrong = package(&scratch.0.join("wrong"), &command_manifest(), &call_box, &[("one-box", one_box.clone()), ("wrong", wrong)]);
    let path_traps =
        package(&scratch.0.join("traps"), &command_manifest(), &trap_wasm, &[("traps", json!({"entry":"make","expect":{"error":"trap"}}))]);
    let path_bare = package(&scratch.0.join("bare"), &command_manifest(), &call_box, &[]);
    let manifest_str = command_manifest().to_string();
    let case_str = one_box.to_string();
    let zip = solidcraft_engine::io::safe_zip::write(&[
        ("boxer/plugin.json", manifest_str.as_bytes()),
        ("boxer/boxer.wasm", &call_box),
        ("boxer/tests/one-box.json", case_str.as_bytes()),
    ])
    .unwrap();
    let zip_path = scratch.0.join("boxer.zip");
    std::fs::write(&zip_path, zip).unwrap();
    let zip_str = zip_path.to_string_lossy().into_owned();
    let mut net = command_manifest();
    net["runtime"]["permissions"] = json!({"net": true});
    let path_refused = package(&scratch.0.join("refused"), &net, &call_box, &[("one-box", one_box)]);

    crate::cli_support::run_parallel(7, |i| match i {
        0 => {
            let output = cli(&["plugin", "test", &path_ok, "--json", "--out", &out_ok.to_string_lossy()]);
            assert!(output.status.success(), "{}\n{}{}", output.status, text(&output.stdout), text(&output.stderr));
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!((report["passed"].as_u64(), report["failed"].as_u64(), report["skipped"].as_u64()), (Some(1), Some(0), Some(0)), "{report}");
            assert_eq!(report["cases"][0]["name"], "one-box");
            // The resulting design and its log are kept: the design reopens with the box.
            let saved = report["cases"][0]["design"].as_str().unwrap();
            let measured = cli(&["eval", saved]);
            assert_eq!(serde_json::from_slice::<Value>(&measured.stdout).unwrap()["total"]["volume_mm3"], 24.0);
            assert!(Path::new(report["cases"][0]["journal"].as_str().unwrap()).is_file());
        }
        1 => {
            let output = cli(&["plugin", "test", &path_wrong]);
            let stdout = text(&output.stdout);
            assert!(!output.status.success(), "{stdout}");
            assert!(stdout.contains("FAIL  wrong (make)") && stdout.contains("model.total.volume_mm3 is 24, and the test expects 25"), "{stdout}");
            assert!(stdout.contains("boxer 1.0.0: 1 passed, 1 failed, 0 skipped"), "{stdout}");
        }
        2 => {
            let output = cli(&["plugin", "test", &path_traps]);
            assert!(output.status.success(), "{}", text(&output.stdout));
        }
        3 => {
            let output = cli(&["plugin", "test", &path_traps, "--json"]);
            assert_eq!(serde_json::from_slice::<Value>(&output.stdout).unwrap()["cases"][0]["status"], "passed");
        }
        4 => {
            let output = cli(&["plugin", "test", &path_bare]);
            assert!(output.status.success() && text(&output.stdout).contains("pass  make (defaults)"), "{}", text(&output.stdout));
        }
        5 => {
            let output = cli(&["plugin", "test", &zip_str]);
            assert!(output.status.success() && text(&output.stdout).contains("pass  one-box (make)"), "{}", text(&output.stdout));
        }
        _ => {
            let output = cli(&["plugin", "test", &path_refused]);
            assert!(!output.status.success() && text(&output.stderr).contains("does not pass plugin check"), "{}", text(&output.stderr));
        }
    });
}

/// The plugin guide keeps a case's design in the tests folder. A design saved there as JSON is that
/// case's input, not a case of its own: it is not read as a case, and the case runs on it.
#[test]
fn a_json_design_a_case_runs_on_is_not_read_as_a_case() {
    let scratch = Scratch::new();
    let on_plate = json!({"entry":"make","design":"plate.json","expect":{"model":{"body_count":2,"total":{"volume_mm3":1024}}}});
    let path = package(&scratch.0, &command_manifest(), &command_component("call $box"), &[("on-plate", on_plate)]);
    let mut made = crate::cli_support::session_new(solidcraft_engine::doc::Document::new("Plate"));
    made.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    std::fs::write(Path::new(&path).join("tests/plate.json"), serde_json::to_vec(&*made.doc).unwrap()).unwrap();
    let output = cli(&["plugin", "test", &path, "--json"]);
    // How it exited, code or signal (#26983): it has failed now and then with a passing report.
    assert!(output.status.success(), "{}\n{}{}", output.status, text(&output.stdout), text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!((report["passed"].as_u64(), report["failed"].as_u64(), report["skipped"].as_u64()), (Some(1), Some(0), Some(0)), "{report}");
    assert_eq!(report["cases"][0]["name"], "on-plate", "{report}");
}

#[test]
fn test_user_settings_are_isolated_from_the_user_and_other_cases() {
    let saved = br#"{"hinge":17,"keep":true}"#;
    let write = "i32.const 512 i32.const 5 i32.const 2048 i32.const 2 i32.const 128 call $set";
    let read_empty = "i32.const 512 i32.const 5 i32.const 128 call $get
        i32.const 128 i32.load if unreachable end
        i32.const 132 i32.load if unreachable end";
    let codes = [write.to_string(), format!("{read_empty} {write}")];
    let kinds = [false, true];
    crate::cli_support::run_parallel(kinds.len(), |idx| {
        let importer = kinds[idx];
        let scratch = Scratch::new();
        let settings = scratch.0.join("user-settings");
        let data = settings.join("plugin-user-data");
        std::fs::create_dir_all(&data).unwrap();
        let mut manifest = if importer { importer_manifest() } else { command_manifest() };
        manifest["capabilities"] = if importer { json!(["formats@0.2", "user-storage@0.1"]) } else { json!(["commands@0.2", "user-storage@0.1"]) };
        manifest["runtime"]["commands"] = json!([]);
        let id = manifest["id"].as_str().unwrap();
        let record = data.join(format!("{id}.json"));
        std::fs::write(&record, saved).unwrap();
        let fixture = if importer {
            include_str!("../../../crates/craft-plugin-wasm/src/importer_storage_fixture.wat")
        } else {
            include_str!("../../../crates/craft-plugin-wasm/src/user_storage_fixture.wat")
        };
        let case = if importer { json!({"entry":"convert", "file":"bracket.smp"}) } else { json!({"entry":"make"}) };
        for code in &codes {
            let component = wat::parse_str(fixture.replace("__CODE__", code)).unwrap();
            let path = package(&scratch.0, &manifest, &component, &[("first", case.clone()), ("second", case.clone())]);
            if importer {
                let design = solidcraft_engine::io::write_design(&solidcraft_engine::doc::Document::new("Bracket")).unwrap();
                std::fs::write(Path::new(&path).join("tests/bracket.smp"), design).unwrap();
            }
            // A successful write must not replace the same plugin's saved personal settings.
            // Requiring an empty store also proves that each case and run starts independently.
            let output =
                crate::cli_support::command().args(["plugin", "test", &path, "--json"]).env("SOLIDCRAFT_SETTINGS_DIR", &settings).output().unwrap();
            assert!(output.status.success(), "{}\n{}{}", output.status, text(&output.stdout), text(&output.stderr));
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!((report["passed"].as_u64(), report["failed"].as_u64()), (Some(2), Some(0)), "{report}");
            assert_eq!(std::fs::read(&record).unwrap(), saved);
        }
    });
}

#[test]
fn an_exporter_without_folder_grants_runs_default_and_explicit_cases() {
    let scratch = Scratch::new();
    let manifest = json!({"id":"writer","name":"Writer","version":"1.0.0","capabilities":["formats@0.1"],"runtime":{
        "module":"exporter.wasm","commands":["document.inspect"],
        "entries":[{"name":"copy","kind":"exporter","extensions":["smp"]}],
        "limits":{"fuel":10_000_000,"memory_mib":2,"deadline_ms":5000}}});
    let wasm = wat::parse_str(fixture("exporter")).unwrap();
    let path_def = package(&scratch.0.join("def"), &manifest, &wasm, &[]);
    let case = json!({"entry":"copy","expect":{"reply":{"format":"writer.copy","plugin":"Writer"}}});
    let path_exp = package(&scratch.0.join("exp"), &manifest, &wasm, &[("write", case)]);
    let runs = [("copy (defaults)", path_def), ("write", path_exp)];
    crate::cli_support::run_parallel(runs.len(), |i| {
        let (name, path) = &runs[i];
        let output = cli(&["plugin", "test", path, "--json"]);
        assert!(output.status.success(), "{}\n{}{}", output.status, text(&output.stdout), text(&output.stderr));
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!((report["passed"].as_u64(), report["failed"].as_u64(), report["skipped"].as_u64()), (Some(1), Some(0), Some(0)), "{report}");
        assert_eq!(report["cases"][0]["name"], *name);
        assert_eq!(report["cases"][0]["status"], "passed");
    });
}

#[test]
fn an_importers_cases_open_their_files_and_check_the_loss_report() {
    let scratch = Scratch::new();
    let open = json!({"entry":"convert","file":"bracket.smp",
        "expect":{"reply":{"bodies":1,"loss_report":{"summary":"Copied the file","items":[{"severity":"dropped"}]}},"model":{"body_count":1}}});
    let traps = json!({"entry":"convert","file":"trap.smp","expect":{"error":"trap","message":"Copier could not open trap.smp"}});
    // A valid file the importer does not convert is `unsupported`, named with the plugin and the file.
    let refuses = json!({"entry":"convert","file":"sketch.smp","expect":{"error":"unsupported","message":"Copier does not support sketch.smp: the model has no solids"}});
    let wasm = wat::parse_str(fixture("importer")).unwrap();
    // The fixture copies the file into the design: give it a design's bytes. A file starting with T traps.
    let mut made = crate::cli_support::session_new(solidcraft_engine::doc::Document::new("Bracket"));
    made.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    let bracket_bytes = solidcraft_engine::io::write_design(&made.doc).unwrap();
    let setup = |sub: &str, with_missing: bool| {
        let mut cases = vec![("open", open.clone()), ("traps", traps.clone()), ("refuses", refuses.clone())];
        if with_missing {
            cases.push(("missing", json!({"entry":"convert","file":"missing.smp"})));
        }
        let path = package(&scratch.0.join(sub), &importer_manifest(), &wasm, &cases);
        std::fs::write(Path::new(&path).join("tests/bracket.smp"), &bracket_bytes).unwrap();
        std::fs::write(Path::new(&path).join("tests/trap.smp"), b"T").unwrap();
        std::fs::write(Path::new(&path).join("tests/sketch.smp"), b"U").unwrap();
        path
    };
    let p_ok = setup("ok", false);
    let p_miss = setup("miss", true);
    crate::cli_support::run_parallel(2, |i| {
        if i == 0 {
            let output = cli(&["plugin", "test", &p_ok]);
            let stdout = text(&output.stdout);
            assert!(output.status.success(), "{stdout}{}", text(&output.stderr));
            assert!(stdout.contains("pass  open (convert)") && stdout.contains("pass  traps (convert)"), "{stdout}");
            assert!(stdout.contains("pass  refuses (convert)"), "{stdout}");
        } else {
            let output = cli(&["plugin", "test", &p_miss]);
            assert!(!output.status.success() && text(&output.stdout).contains("FAIL  missing (convert)"), "{}", text(&output.stdout));
        }
    });
}

#[test]
fn require_cases_fails_an_untested_entry_in_a_folder_and_a_zip() {
    let scratch = Scratch::new();
    let component = wat::parse_str(fixture("importer")).unwrap();
    let path = package(&scratch.0, &importer_manifest(), &component, &[]);
    let manifest = importer_manifest().to_string();
    let zip = solidcraft_engine::io::safe_zip::write(&[("copier/plugin.json", manifest.as_bytes()), ("copier/copier.wasm", &component)]).unwrap();
    std::fs::write(scratch.0.join("copier.zip"), zip).unwrap();
    let zip_path = scratch.path("copier.zip");
    crate::cli_support::run_parallel(3, |i| match i {
        0 => {
            let output = cli(&["plugin", "test", &path]);
            let stdout = text(&output.stdout);
            assert!(output.status.success() && stdout.contains("copier 1.0.0: 0 passed, 0 failed, 1 skipped"), "{stdout}");
        }
        1 => {
            let output = cli(&["plugin", "test", &path, "--require-cases"]);
            let stdout = text(&output.stdout);
            assert!(!output.status.success(), "{path}: {stdout}");
            assert!(stdout.contains("FAIL  convert") && stdout.contains("0 passed, 1 failed, 0 skipped"), "{path}: {stdout}");
        }
        _ => {
            let output = cli(&["plugin", "test", &zip_path, "--require-cases"]);
            let stdout = text(&output.stdout);
            assert!(!output.status.success(), "{zip_path}: {stdout}");
            assert!(stdout.contains("FAIL  convert") && stdout.contains("0 passed, 1 failed, 0 skipped"), "{zip_path}: {stdout}");
        }
    });
}

#[test]
fn a_cases_grants_and_fixtures_stay_inside_its_tests_and_scratch_folders() {
    let mut manifest = command_manifest();
    manifest["runtime"]["permissions"] = json!({"files":[{"name":"seed","read":true}]});
    let wasm = command_component("call $box");
    let make_pkg = || {
        let scratch = Scratch::new();
        let path = package(&scratch.0, &manifest, &wasm, &[]);
        let tests = Path::new(&path).join("tests");
        std::fs::create_dir_all(tests.join("seed")).unwrap();
        std::fs::write(tests.join("seed/part.txt"), b"x").unwrap();
        (scratch, path, tests)
    };
    let seeded = json!({"entry":"make","grants":{"folders":[{"name":"seed","read":true,"from":"seed"}]}});
    #[cfg(unix)]
    let count = 7usize;
    #[cfg(not(unix))]
    let count = 2usize;

    crate::cli_support::run_parallel(count, |i| {
        let (scratch, path, tests) = make_pkg();
        match i {
            0 => {
                // A grant the manifest does not ask for is refused before any folder is made or seeded.
                let outside = scratch.0.join("outside");
                let escape = json!({"entry":"make","grants":{"folders":[{"name":outside.to_string_lossy(),"read":true,"from":"seed"}]}});
                std::fs::write(tests.join("escape.json"), escape.to_string()).unwrap();
                let output = cli(&["plugin", "test", &path]);
                let stdout = text(&output.stdout);
                assert!(!output.status.success() && stdout.contains("FAIL  escape (make)") && stdout.contains("asks for no folder"), "{stdout}");
                assert!(!outside.exists(), "nothing was made outside the case's folder");
            }
            1 => {
                std::fs::write(tests.join("seeded.json"), seeded.to_string()).unwrap();
                let output = cli(&["plugin", "test", &path]);
                assert!(output.status.success() && text(&output.stdout).contains("pass  seeded (make)"), "{}", text(&output.stdout));
            }
            #[cfg(unix)]
            2 => {
                // A fixture folder that is a link could reach anywhere: refused, as links inside it are.
                std::os::unix::fs::symlink(tests.join("seed"), tests.join("linked")).unwrap();
                let linked = json!({"entry":"make","grants":{"folders":[{"name":"seed","read":true,"from":"linked"}]}});
                std::fs::write(tests.join("seeded.json"), linked.to_string()).unwrap();
                let output = cli(&["plugin", "test", &path]);
                let stdout = text(&output.stdout);
                assert!(!output.status.success() && stdout.contains("FAIL  seeded (make)") && stdout.contains("is a link"), "{stdout}");
            }
            #[cfg(unix)]
            3 => {
                // The tests root itself must not redirect the fixture copy outside the package.
                std::fs::write(tests.join("seeded.json"), seeded.to_string()).unwrap();
                let external = scratch.0.join("external-tests");
                std::fs::rename(&tests, &external).unwrap();
                std::os::unix::fs::symlink(&external, &tests).unwrap();
                let output = cli(&["plugin", "test", &path]);
                std::fs::remove_file(&tests).unwrap();
                std::fs::rename(&external, &tests).unwrap();
                let stdout = text(&output.stdout);
                assert!(!output.status.success() && stdout.contains("FAIL  seeded (make)") && stdout.contains("is a link"), "{stdout}");
            }
            #[cfg(unix)]
            4 => {
                // Listing a folder without search permission must not silently drop its cases.
                use std::os::unix::fs::PermissionsExt;
                std::fs::write(tests.join("seeded.json"), seeded.to_string()).unwrap();
                std::fs::set_permissions(&tests, std::fs::Permissions::from_mode(0o400)).unwrap();
                let metadata_denied = std::fs::metadata(tests.join("seeded.json")).is_err();
                let output = cli(&["plugin", "test", &path, "--require-cases"]);
                std::fs::set_permissions(&tests, std::fs::Permissions::from_mode(0o755)).unwrap();
                if metadata_denied {
                    assert!(!output.status.success() && text(&output.stderr).contains("could not check the test case"), "{}", text(&output.stderr));
                }
            }
            #[cfg(unix)]
            5 => {
                // A dangling case link also reports its metadata error, even with elevated rights.
                std::os::unix::fs::symlink(tests.join("missing.json"), tests.join("broken.json")).unwrap();
                let output = cli(&["plugin", "test", &path, "--require-cases"]);
                let stderr = text(&output.stderr);
                assert!(!output.status.success() && stderr.contains("could not check the test case") && stderr.contains("broken.json"), "{stderr}");
            }
            #[cfg(unix)]
            _ => {
                // A tests folder that can't be read is an error, not an empty suite (unless this runs
                // with the rights to read it anyway).
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&tests, std::fs::Permissions::from_mode(0o000)).unwrap();
                let unreadable = std::fs::read_dir(&tests).is_err();
                let output = cli(&["plugin", "test", &path]);
                std::fs::set_permissions(&tests, std::fs::Permissions::from_mode(0o755)).unwrap();
                if unreadable {
                    assert!(!output.status.success() && text(&output.stderr).contains("could not read the tests folder"), "{}", text(&output.stderr));
                }
            }
            #[cfg(not(unix))]
            _ => unreachable!(),
        }
    });
}

#[test]
fn plugin_test_approves_requested_fuel_by_default_and_accepts_explicit_fuel_grants() {
    let scratch = Scratch::new();
    let fuel = 10_000_000_000_000_u64;
    let mut manifest = command_manifest();
    manifest["runtime"]["limits"]["fuel"] = json!(fuel);
    let path = package(
        &scratch.0,
        &manifest,
        &command_component("call $box"),
        &[("default", json!({"entry":"make"})), ("explicit", json!({"entry":"make","grants":{"fuel":fuel}}))],
    );
    let output = cli(&["plugin", "test", &path]);
    assert!(output.status.success(), "{}\n{}", text(&output.stdout), text(&output.stderr));
}

#[test]
fn precompile_refuses_unknown_plugin() {
    let output = cli(&["plugin", "precompile", "missing-precompile-plugin"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("plugin"));
}

#[test]
fn plugin_test_delivers_ui_event_in_the_same_shape_as_the_app() {
    let scratch = Scratch::new();
    let (package_name, version) = API.split_once('@').unwrap();
    let box_args = r#"{"length":2,"width":3,"height":4}"#;
    // Echo the entry's `params` JSON back as the ok result so the test verifies the exact
    // `UiValue`-tagged event shape the guest receives when `params` is omitted.
    let source = include_str!("../../../crates/craft-plugin-wasm/src/ui_fixture.wat")
        .replace("\r\n", "\n")
        .replace("__PACKAGE__", package_name)
        .replace("__VERSION__", version)
        .replace("__COMMAND__", "solid.box")
        .replace("__COMMAND_LEN__", "9")
        .replace("__ARGS__", &box_args.replace('"', "\\\""))
        .replace("__ARGS_LEN__", &box_args.len().to_string())
        .replace(
            "      i32.const 0\n    )",
            "      i32.const 0 i32.const 0 i32.store\n      i32.const 4 local.get 2 i32.store\n      i32.const 8 local.get 3 i32.store\n      i32.const 0\n    )",
        );
    let component = wat::parse_str(source).unwrap();
    let manifest = json!({
        "id": "panelbox",
        "name": "Panel Box",
        "version": "1.0.0",
        "capabilities": ["commands@0.1", "ui@0.1"],
        "runtime": {
            "module": "panelbox.wasm",
            "entries": [{
                "name": "make",
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "panel": {"type": "string"},
                        "event": {"type": "string"},
                        "path": {"type": "string"},
                        "row": {"type": ["string", "null"]},
                        "value": {}
                    }
                }
            }],
            "commands": ["solid.box"],
            "limits": {"fuel": 100000, "memory_mib": 1, "deadline_ms": 5000},
            "ui": {
                "ui_version": 1,
                "panels": [{
                    "id": "jobs",
                    "title": "Jobs",
                    "zones": ["bottom"],
                    "layout": {
                        "root": 0,
                        "nodes": [{
                            "widget": {
                                "table": {
                                    "bind": "/jobs",
                                    "row_id": "id",
                                    "columns": [{"key": "state", "label": "state", "unit": null}],
                                    "select": "single",
                                    "on_select": "make",
                                    "on_edit": "make"
                                }
                            }
                        }]
                    }
                }],
                "workspaces": []
            }
        }
    });
    let number_event = json!({"panel": "jobs", "event": "edit", "path": "/jobs", "row": "op1", "value": {"number": 6.0}});
    let geom_event = json!({"panel": "jobs", "event": "select", "path": "/jobs", "row": "op1", "value": {"geometry-ref": "Face1"}});
    let none_event = json!({"panel": "jobs", "event": "edit", "path": "/jobs", "row": "op1", "value": "none"});
    let path = package(
        &scratch.0,
        &manifest,
        &component,
        &[
            (
                "number_value",
                json!({"entry": "make", "ui_event": number_event, "expect": {"reply": {"result": number_event}, "model": {"body_count": 1}}}),
            ),
            (
                "geometry_ref",
                json!({"entry": "make", "ui_event": geom_event, "expect": {"reply": {"result": geom_event}, "model": {"body_count": 1}}}),
            ),
            ("none_value", json!({"entry": "make", "ui_event": none_event, "expect": {"reply": {"result": none_event}, "model": {"body_count": 1}}})),
            // Plain untagged scalars (the old mismatch in #26375 item 4) are refused by the real host.
            (
                "plain_value_refused",
                json!({"entry": "make", "ui_event": {"panel": "jobs", "event": "edit", "path": "/jobs", "row": "op1", "value": 6.0}, "expect": {"error": "invalid_input"}}),
            ),
            (
                "unknown_panel_refused",
                json!({
                    "entry": "make",
                    "ui_event": {"panel": "other", "event": "edit", "path": "/jobs", "row": "op1", "value": null},
                    "expect": {"error": "any", "message": "unknown panel event target"}
                }),
            ),
        ],
    );
    let output = cli(&["plugin", "test", &path, "--json"]);
    assert!(output.status.success(), "{}\n{}", text(&output.stdout), text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["passed"], 5, "{report}");
    assert_eq!(report["failed"], 0, "{report}");

    // Importers reject `ui_event` plainly.
    let imp_dir = package(
        &scratch.0,
        &importer_manifest(),
        &wat::parse_str(fixture("importer")).unwrap(),
        &[(
            "bad_ui_event",
            json!({"entry": "convert", "file": "part.smp", "ui_event": {"panel": "jobs", "event": "edit", "path": "/jobs", "row": null, "value": null}}),
        )],
    );
    std::fs::write(Path::new(&imp_dir).join("tests/part.smp"), b"{}").unwrap();
    let imp_out = cli(&["plugin", "test", &imp_dir, "--json"]);
    assert!(!imp_out.status.success());
    let imp_report: Value = serde_json::from_slice(&imp_out.stdout).unwrap();
    assert!(imp_report["cases"][0]["message"].as_str().unwrap_or_default().contains("no panel UI"), "{imp_report}");
}
