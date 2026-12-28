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
        let script = self.0.join("block.json");
        let commands = json!({"commands": [
            {"command": "parameters.add", "params": {"name": "w", "expression": "20 mm"}},
            {"command": "parameters.add", "params": {"name": "r", "expression": "2 mm"}},
            {"command": "solid.box", "params": {"length": "w", "width": 20, "height": 10}},
            {"command": "solid.fillet", "params": {"edges": [[10, 0, 10]], "radius": "r"}},
        ]});
        std::fs::write(&script, commands.to_string()).unwrap();
        let saved = self.0.join("block.sc");
        let out = cli().arg("run").arg(&script).arg("--quiet").arg("--save").arg(&saved).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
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
    let (a, b, wide) = (dir.0.join("a.json"), dir.0.join("b.json"), dir.0.join("wide.json"));
    for out in [&a, &b] {
        let o = export(&design, out, &[]);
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

    let o = export(&design, &wide, &["--param", "w=35", "--param", "r=1.5 mm", "--relative-tolerance", "1e-4"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let wide: Value = serde_json::from_slice(&std::fs::read(&wide).unwrap()).unwrap();
    assert!((largest_x(&wide) - 35.0).abs() < 1e-9);
    let names = |s: &Value| s["bodies"][0]["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&snapshot), names(&wide), "face names stay");
    let w = wide["parameters"].as_array().unwrap().iter().find(|p| p["name"] == "w").unwrap();
    assert_eq!(w["value"]["quantity"]["length"].as_f64(), Some(35.0));
    assert!(snapshot["bodies"][0].get("record").is_none_or(Value::is_null), "no record unless asked");

    // `--record`: each body's exact B-rep as scx's kernel-neutral model (scx-cadir-model, its
    // JSON form; decision 69), as many faces as the body lists, read back as the same body.
    // Test change (round 26, coordinator ruling 1 of round 25): the record was scx's text record;
    // it is now the neutral model, and the test proves it by a round trip rather than by its
    // bytes: the model read back (kernel::cadir::json::from_json, then scx's reader through
    // kernel::cadir::read) is one solid region of the body's 7 faces whose volume is the block's
    // closed form, w h d less the fillet's corner strip (r^2 - pi r^2 / 4) w:
    // 20 x 20 x 10 - (4 - pi) x 20 = 3920 + 20 pi, within MASS_ACCURACY of it.
    let exact = dir.0.join("exact.json");
    let o = export(&design, &exact, &["--record"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let exact: Value = serde_json::from_slice(&std::fs::read(&exact).unwrap()).unwrap();
    let record = &exact["bodies"][0]["record"];
    assert_eq!(record["format"].as_str(), Some(solidcraft_kernel::cadir::json::FORMAT));
    assert_eq!(record["faces"].as_array().map(Vec::len), Some(7));
    let model = solidcraft_kernel::cadir::json::from_json(record).unwrap();
    assert_eq!(solidcraft_kernel::cadir::json::to_json(&model).unwrap(), *record, "the model writes back as read");
    let read = solidcraft_kernel::cadir::read(&model).unwrap();
    assert_eq!(read.len(), 1, "one body");
    let (_, regions) = read[0].outcome.as_ref().unwrap();
    assert_eq!(regions.len(), 1, "one region");
    let region = regions[0].as_ref().unwrap();
    assert!(!region.sheet && region.refused.is_empty(), "a whole solid: {:?}", region.refused);
    assert_eq!(region.face_origin.len(), 7);
    let body = solidcraft_kernel::body_of_scx_record_text(&region.record).unwrap();
    let volume = solidcraft_kernel::measure(&body).unwrap().volume;
    let truth = 3920.0 + 20.0 * std::f64::consts::PI;
    assert!((volume - truth).abs() <= solidcraft_kernel::MASS_ACCURACY * truth, "volume {volume}, closed form {truth}");
    // A switch before the design path is still a switch.
    let first = dir.0.join("first.json");
    let o = cli().arg("export-snapshot").arg("--record").arg(&design).arg("--out").arg(&first).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::read(&first).unwrap(), std::fs::read(dir.0.join("exact.json")).unwrap());
}

#[test]
fn export_snapshot_refuses_what_it_cannot_write() {
    let dir = Scratch::new();
    let design = dir.design();
    let out = dir.0.join("out.json");
    for extra in [
        &["--param", "r=50 mm"][..],
        &["--param", "nope=1"][..],
        &["--param", "w"][..],
        &["--param", "w=NaN"][..],
        &["--tolerance", "0"][..],
        &["--tolerance", "0.1", "--relative-tolerance", "1e-4"][..],
        &["--body", "Body7"][..],
        &["--color", "red"][..],
    ] {
        let o = export(&design, &out, extra);
        assert_eq!(o.status.code(), Some(1), "{extra:?}");
        assert!(!out.exists(), "{extra:?}");
    }
    // The failing fillet is named.
    let o = export(&design, &out, &["--param", "r=50 mm"]);
    assert!(String::from_utf8_lossy(&o.stderr).contains("Fillet1"), "{}", String::from_utf8_lossy(&o.stderr));
    // A second file is named, not left out without a word.
    let o = export(&design, &out, &["second.sc"]);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("export-snapshot takes one design, and `second.sc` is a second one"), "{stderr}");
    assert!(!out.exists());
    let o = cli().arg("export-snapshot").arg(&design).output().unwrap();
    assert_eq!(o.status.code(), Some(1), "--out is required");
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
    let out = dir.0.join("sharp.json");
    let r = export(&design, &out, &["--suppress", &format!("F{fillet}")]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let sharp: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(sharp["bodies"][0]["faces"].as_array().unwrap().len(), 6);
    assert_eq!(sharp["edits"][0]["edit"]["suppress"], fillet);
    let edits = dir.0.join("edits.json");
    std::fs::write(&edits, r#"[{"partition": {"name": "Mid", "plane": {"point": [5, 0, 0], "normal": [1, 0, 0]}}}]"#).unwrap();
    let out = dir.0.join("cut.json");
    let r = export(&design, &out, &["--edits", edits.to_str().unwrap()]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let cut: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(cut["bodies"].as_array().unwrap().len(), 2);
    std::fs::write(&edits, r#"[{"explode": 1}]"#).unwrap();
    let out = dir.0.join("bad.json");
    assert!(!export(&design, &out, &["--edits", edits.to_str().unwrap()]).status.success());
    assert!(!export(&design, &out, &["--suppress", "Fx"]).status.success());
    assert!(!out.exists());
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
