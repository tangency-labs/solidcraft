//! The registry remains valid JSON and a closed pipeline reader must not cause a panic.

use std::process::Stdio;

#[test]
fn registry_output_is_complete_json() {
    let output = crate::cli_support::command().arg("commands").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let registry: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let commands = registry.as_array().unwrap();
    assert!(commands.iter().any(|command| command["id"] == "solid.box"));
    assert!(commands.iter().any(|command| command["id"] == "engine.commands"));
    assert!(output.stdout.ends_with(b"\n"));
    assert!(output.stderr.is_empty());
}

#[test]
fn closed_registry_pipe_exits_without_panicking() {
    let mut child = crate::cli_support::command().arg("commands").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // Close our read end before waiting. No sleeps or timing threshold are needed:
    // the registry is larger than the pipe buffer, so it cannot all be written first.
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "status: {}; stderr: {}", output.status, String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
}

/// The commands that print a result as JSON (`eval`, `run`, `script`) meet a reader that stopped
/// early (`| head`) as `commands` does: no panic, no failure. The design takes longer to open than
/// the test takes to close its end, so the write meets the closed pipe.
#[test]
fn closed_pipe_after_a_design_command_exits_without_panicking() {
    let design = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bracket.json");
    let cases = [["eval", design], ["run", design], ["script", design]];
    crate::cli_support::run_parallel(cases.len(), |i| {
        let args = cases[i];
        let mut child = crate::cli_support::command().args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        drop(child.stdout.take());
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{args:?}: status {}; stderr: {}", output.status, String::from_utf8_lossy(&output.stderr));
        assert!(output.stderr.is_empty(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    });
}

/// `--version`, `crashes` and the `bench-*` commands meet a closed pipe as the others do. The
/// reading end is closed before the program starts, so the first line already meets it.
#[test]
fn a_closed_pipe_does_not_panic_version_crashes_or_benches() {
    let crashes = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("closed-pipe-crashes");
    let id = "20261101-120000-0000000000000000";
    let report = crashes.join(id);
    std::fs::create_dir_all(&report).unwrap();
    std::fs::write(report.join("report.json"), format!(r#"{{"id": "{id}", "kind": "unclean_exit"}}"#)).unwrap();
    std::fs::write(report.join("replay.json"), r#"{"commands": [{"command": "solid.box"}]}"#).unwrap();
    let design = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bracket.json");
    // `clear` is last: it deletes the report the others read.
    let cases: [&[&str]; 9] = [
        &["--version"],
        &["crashes", "list"],
        &["crashes", "list", "--json"],
        &["crashes", "show", id],
        &["crashes", "replay", id],
        &["crashes", "dir"],
        &["crashes", "clear"],
        &["bench-edit", design, "width", "70 mm"],
        &["bench-agent", "--scale", "0.02"],
    ];
    for args in cases {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let output =
            crate::cli_support::command().args(args).env("SOLIDCRAFT_CRASH_DIR", &crashes).stdout(writer).stderr(Stdio::piped()).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: status {}; stderr: {stderr}", output.status);
        assert!(!stderr.contains("panicked"), "{args:?}: {stderr}");
    }
}

/// A result that cannot be written (a full disk) is an error with exit 1, not a panic (exit 101).
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_on_stdout_is_an_error_not_a_panic() {
    let design = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bracket.json");
    let full = std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
    let output = crate::cli_support::command().args(["script", design]).stdout(full).stderr(Stdio::piped()).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("error: stdout: "), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

fn cli_output(args: &[&str]) -> std::process::Output {
    crate::cli_support::command().args(args).output().unwrap()
}

/// #20923: a word narrows the list to the commands whose id contains it; `--id` describes one.
#[test]
fn commands_filter_and_describe_one_command() {
    let calls: [&[&str]; 9] = [
        &["commands"],
        &["commands", "CONFIG."],
        &["commands", "no-such-command-word"],
        &["commands", "--id", "config.column"],
        &["commands", "--id", "solid.bxo"],
        &["commands", "config", "--id", "config.column"],
        &["commands", "--bogus"],
        &["commands", "config", "solid"],
        &["commands", "--id", "solid.box", "--id", "config.column"],
    ];
    let outputs = crate::cli_support::run_parallel(calls.len(), |i| cli_output(calls[i]));

    let all: serde_json::Value = serde_json::from_slice(&outputs[0].stdout).unwrap();
    assert!(outputs[1].status.success(), "{}", String::from_utf8_lossy(&outputs[1].stderr));
    let some: serde_json::Value = serde_json::from_slice(&outputs[1].stdout).unwrap();
    let some = some.as_array().unwrap();
    assert!(!some.is_empty() && some.len() < all.as_array().unwrap().len());
    assert!(some.iter().all(|c| c["id"].as_str().unwrap().contains("config.")));
    assert!(some.iter().any(|c| c["id"] == "config.column"));
    let none: serde_json::Value = serde_json::from_slice(&outputs[2].stdout).unwrap();
    assert_eq!(none, serde_json::json!([]));

    assert!(outputs[3].status.success(), "{}", String::from_utf8_lossy(&outputs[3].stderr));
    let one: serde_json::Value = serde_json::from_slice(&outputs[3].stdout).unwrap();
    assert_eq!(one["id"], "config.column");
    assert!(one["params"].is_string());

    assert_eq!(outputs[4].status.code(), Some(1));
    assert!(String::from_utf8_lossy(&outputs[4].stderr).contains("did you mean `solid.box`"), "{}", String::from_utf8_lossy(&outputs[4].stderr));
    assert_eq!(outputs[5].status.code(), Some(1));
    assert_eq!(outputs[6].status.code(), Some(1));
    assert_eq!(outputs[7].status.code(), Some(1));
    assert!(String::from_utf8_lossy(&outputs[7].stderr).contains("one filter word"), "{}", String::from_utf8_lossy(&outputs[7].stderr));
    assert_eq!(outputs[8].status.code(), Some(1));
    assert!(String::from_utf8_lossy(&outputs[8].stderr).contains("one --id"), "{}", String::from_utf8_lossy(&outputs[8].stderr));
}

/// `--schemas` adds each command's input and output JSON Schemas to its registry entry, so a
/// binding generator reads every command from one call. The same build prints the same bytes.
#[test]
fn commands_with_schemas_for_bindings() {
    let calls: [&[&str]; 6] = [
        &["commands"],
        &["commands", "--schemas"],
        &["commands", "--schemas"],
        &["commands", "config.", "--schemas"],
        &["commands", "--schemas", "config."],
        &["commands", "--schemas", "--id", "solid.box"],
    ];
    let outputs = crate::cli_support::run_parallel(calls.len(), |i| cli_output(calls[i]));

    let plain: serde_json::Value = serde_json::from_slice(&outputs[0].stdout).unwrap();
    let output = &outputs[1];
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    let full: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let (plain, full) = (plain.as_array().unwrap(), full.as_array().unwrap());

    // The same commands in the same order, each with the plain entry's fields unchanged.
    assert_eq!(plain.len(), full.len());
    for (p, f) in plain.iter().zip(full) {
        for (key, value) in p.as_object().unwrap() {
            assert_eq!(&f[key], value, "{}: {key}", p["id"]);
        }
        assert!(f.get("input").is_some() && f.get("output").is_some(), "{}", f["id"]);
    }

    // A converted command has both schemas; each one still in unconverted.txt has none yet.
    let find = |id: &str| full.iter().find(|c| c["id"] == id).unwrap();
    let solid_box = find("solid.box");
    assert!(solid_box["input"]["properties"].is_object(), "{}", solid_box["input"]);
    assert!(solid_box["output"].is_object(), "{}", solid_box["output"]);
    let unconverted = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/engine/src/schema/unconverted.txt")).unwrap();
    for id in unconverted.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        assert!(find(id)["input"].is_null(), "{id} is listed as unconverted but has an input schema");
    }
    // Most commands are converted, so a missing schema stays the exception.
    let without = full.iter().filter(|c| c["input"].is_null()).count();
    assert!(without * 10 < full.len(), "{without} of {} commands have no input schema", full.len());

    assert_eq!(outputs[2].stdout, output.stdout, "a second run printed different bytes");

    // With a filter word, in either order.
    for out in [&outputs[3], &outputs[4]] {
        let some: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let some = some.as_array().unwrap();
        assert!(!some.is_empty() && some.len() < full.len());
        assert!(some.iter().all(|c| c["id"].as_str().unwrap().contains("config.") && c.get("input").is_some()));
    }

    let both = &outputs[5];
    assert_eq!(both.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&both.stderr).contains("leave out --schemas"), "{}", String::from_utf8_lossy(&both.stderr));
}
