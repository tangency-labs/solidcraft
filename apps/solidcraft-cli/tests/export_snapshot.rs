//! `export-snapshot`: a design saved by the CLI, written as the exchange snapshot at the
//! parameter values given, the same bytes every time; a failing feature or a bad parameter
//! fails the command and writes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("solidcraft-export-snapshot-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    /// A `w` × 20 × 10 mm block with a 2 mm fillet radius `r` on one edge, saved as a design.
    fn design(&self) -> PathBuf {
        let mut s = crate::cli_support::session();
        s.run_script(&json!({"commands": [
            {"command": "parameters.add", "params": {"name": "w", "expression": "20 mm"}},
            {"command": "parameters.add", "params": {"name": "r", "expression": "2 mm"}},
            {"command": "solid.box", "params": {"length": "w", "width": 20, "height": 10}},
            {"command": "solid.fillet", "params": {"edges": [[10, 0, 10]], "radius": "r"}},
        ]}))
        .unwrap();
        let saved = self.0.join("block.sc");
        s.execute("file.save_as", &json!({"path": saved})).unwrap();
        saved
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

fn export(design: &Path, out: &Path, extra: &[&str]) -> std::process::Output {
    cli().arg("export-snapshot").arg(design).arg("--out").arg(out).args(extra).output().unwrap()
}

fn largest_x(snapshot: &Value) -> f64 {
    snapshot["bodies"][0]["positions"].as_array().unwrap().iter().map(|p| p[0].as_f64().unwrap()).fold(f64::MIN, f64::max)
}

#[test]
fn export_snapshot_writes_the_design_at_the_values_given() {
    let dir = Scratch::new();
    let design = dir.design();
    let (a, b, wide, exact, first) =
        (dir.0.join("a.json"), dir.0.join("b.json"), dir.0.join("wide.json"), dir.0.join("exact.json"), dir.0.join("first.json"));
    let outputs = crate::cli_support::run_parallel(5, |i| match i {
        0 => export(&design, &a, &[]),
        1 => export(&design, &b, &[]),
        2 => export(&design, &wide, &["--param", "w=35", "--param", "r=1.5 mm", "--relative-tolerance", "1e-4"]),
        3 => export(&design, &exact, &["--record"]),
        _ => cli().arg("export-snapshot").arg("--record").arg(&design).arg("--out").arg(&first).output().unwrap(),
    });
    for o in &outputs {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }

    let text = std::fs::read(&a).unwrap();
    assert_eq!(text, std::fs::read(&b).unwrap(), "the same bytes every time");
    let snapshot: Value = serde_json::from_slice(&text).unwrap();
    assert_eq!((snapshot["schema"].as_u64(), snapshot["unit"].as_str()), (Some(1), Some("mm")));
    let faces = snapshot["bodies"][0]["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 7, "six planes and the fillet");
    assert!(faces.iter().any(|f| f["surface"]["type"] == "cylinder" && (f["surface"]["radius"].as_f64().unwrap() - 2.0).abs() < 1e-9));
    assert!((largest_x(&snapshot) - 20.0).abs() < 1e-9);

    let wide: Value = serde_json::from_slice(&std::fs::read(&wide).unwrap()).unwrap();
    assert!((largest_x(&wide) - 35.0).abs() < 1e-9);
    let names = |s: &Value| s["bodies"][0]["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&snapshot), names(&wide), "face names stay");
    let w = wide["parameters"].as_array().unwrap().iter().find(|p| p["name"] == "w").unwrap();
    assert_eq!(w["value"]["quantity"]["length"].as_f64(), Some(35.0));
    assert!(snapshot["bodies"][0].get("record").is_none_or(Value::is_null), "no record unless asked");

    // `--record`: each body's exact B-rep, as many faces as the body lists.
    let exact_bytes = std::fs::read(&exact).unwrap();
    let exact_val: Value = serde_json::from_slice(&exact_bytes).unwrap();
    assert_eq!(exact_val["bodies"][0]["record"]["faces"].as_array().map(Vec::len), Some(7));
    // A switch before the design path is still a switch.
    assert_eq!(std::fs::read(&first).unwrap(), exact_bytes);
}

#[test]
fn export_snapshot_refuses_what_it_cannot_write() {
    let dir = Scratch::new();
    let design = dir.design();
    let extras: [&[&str]; 9] = [
        &["--param", "r=50 mm"][..],
        &["--param", "nope=1"][..],
        &["--param", "w"][..],
        &["--param", "w=NaN"][..],
        &["--tolerance", "0"][..],
        &["--tolerance", "0.1", "--relative-tolerance", "1e-4"][..],
        &["--body", "Body7"][..],
        &["--color", "red"][..],
        &["second.sc"][..],
    ];
    let outputs = crate::cli_support::run_parallel(extras.len() + 1, |i| {
        if i < extras.len() {
            let out = dir.0.join(format!("out-{i}.json"));
            let o = export(&design, &out, extras[i]);
            assert!(!out.exists(), "{:?}", extras[i]);
            o
        } else {
            cli().arg("export-snapshot").arg(&design).output().unwrap()
        }
    });
    for (extra, o) in extras.iter().zip(&outputs) {
        assert_eq!(o.status.code(), Some(1), "{extra:?}");
    }
    // The failing fillet is named.
    assert!(String::from_utf8_lossy(&outputs[0].stderr).contains("Fillet1"), "{}", String::from_utf8_lossy(&outputs[0].stderr));
    // A second file is named, not left out without a word.
    let stderr = String::from_utf8_lossy(&outputs[8].stderr);
    assert!(stderr.contains("export-snapshot takes one design, and `second.sc` is a second one"), "{stderr}");
    assert_eq!(outputs[9].status.code(), Some(1), "--out is required");
}

/// `--suppress` rebuilds without the fillet (six planar faces); `--edits` cuts the block in two at
/// x = 5; a bad edits file fails and writes nothing.
#[test]
fn export_snapshot_applies_suppressions_and_edits() {
    let dir = Scratch::new();
    let design = dir.design();
    let out = dir.0.join("plain.json");
    assert!(export(&design, &out, &[]).status.success());
    let plain: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let fillet = plain["features"].as_array().unwrap().iter().find(|f| f["kind_name"] == "fillet").unwrap()["id"].as_u64().unwrap();
    let sharp_out = dir.0.join("sharp.json");
    let edits = dir.0.join("edits.json");
    std::fs::write(&edits, r#"[{"partition": {"name": "Mid", "plane": {"point": [5, 0, 0], "normal": [1, 0, 0]}}}]"#).unwrap();
    let cut_out = dir.0.join("cut.json");
    let bad_edits = dir.0.join("bad_edits.json");
    std::fs::write(&bad_edits, r#"[{"explode": 1}]"#).unwrap();
    let bad_out = dir.0.join("bad.json");
    let bad_suppress_out = dir.0.join("bad_suppress.json");
    let suppress_arg = format!("F{fillet}");
    let outputs = crate::cli_support::run_parallel(4, |idx| match idx {
        0 => export(&design, &sharp_out, &["--suppress", &suppress_arg]),
        1 => export(&design, &cut_out, &["--edits", edits.to_str().unwrap()]),
        2 => export(&design, &bad_out, &["--edits", bad_edits.to_str().unwrap()]),
        _ => export(&design, &bad_suppress_out, &["--suppress", "Fx"]),
    });
    assert!(outputs[0].status.success(), "{}", String::from_utf8_lossy(&outputs[0].stderr));
    let sharp: Value = serde_json::from_str(&std::fs::read_to_string(&sharp_out).unwrap()).unwrap();
    assert_eq!(sharp["bodies"][0]["faces"].as_array().unwrap().len(), 6);
    assert_eq!(sharp["edits"][0]["edit"]["suppress"], fillet);
    assert!(outputs[1].status.success(), "{}", String::from_utf8_lossy(&outputs[1].stderr));
    let cut: Value = serde_json::from_str(&std::fs::read_to_string(&cut_out).unwrap()).unwrap();
    assert_eq!(cut["bodies"].as_array().unwrap().len(), 2);
    assert!(!outputs[2].status.success());
    assert!(!bad_out.exists());
    assert!(!outputs[3].status.success());
    assert!(!bad_suppress_out.exists());
}

/// A design a newer SolidCraft saved, with a part this build can't read: the command says so on
/// stderr and the snapshot lists the same warnings (#41485).
#[test]
fn export_snapshot_warns_of_a_design_saved_by_a_newer_version() {
    let dir = Scratch::new();
    let (design, out) = (dir.0.join("newer.json"), dir.0.join("out.json"));
    let newer = json!({"format": "solidcraft/9999", "name": "n", "params": [], "features": [], "future_section": [1]});
    std::fs::write(&design, newer.to_string()).unwrap();
    let o = export(&design, &out, &[]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(err.contains("warning: Saved by a newer SolidCraft") && err.contains("future_section"), "{err}");
    let snapshot: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    let warnings = snapshot["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2, "{warnings:?}");

    let current = dir.design();
    assert!(export(&current, &out, &[]).status.success());
    let snapshot: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert!(snapshot.get("warnings").is_none(), "none for this build's own design");
}
