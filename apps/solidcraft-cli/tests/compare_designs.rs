//! `solidcraft-cli compare` says what changed in the shape between two saved designs.

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};
use solidcraft_engine::Session;

/// A folder of its own for one test, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("solidcraft-compare-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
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

fn compare(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).arg("compare").args(args).output().unwrap()
}

fn says(output: &Output) -> String {
    format!("status {}, stdout {}, stderr {}", output.status, String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

/// The sample plate saved to `path`, `thickness` thick.
fn save_sample(path: &str, thickness: &str) {
    let mut s = Session::default();
    s.run_script(&solidcraft_engine::sample::script()).unwrap();
    s.execute("parameters.change", &json!({"name": "thickness", "expression": thickness})).unwrap();
    s.execute("file.save_as", &json!({"path": path})).unwrap();
}

/// Two saves of the sample design: the same one says nothing changed, and a thicker plate says
/// the plate changed, in text and in JSON.
#[test]
fn compare_two_saves_of_the_sample_design() {
    let dir = Scratch::new("sample");
    let (a, same, thick) = (dir.path("a.sc"), dir.path("same.sc"), dir.path("thick.sc"));
    save_sample(&a, "8 mm");
    save_sample(&same, "8 mm");
    save_sample(&thick, "10 mm");

    let output = compare(&[&a, &same]);
    assert!(output.status.success(), "{}", says(&output));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("no change: 1 body is the same"), "{text}");

    let output = compare(&[&a, &thick]);
    assert!(output.status.success(), "{}", says(&output));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("changed  Plate ("), "{text}");
    assert!(text.contains("0 bodies unchanged"), "{text}");

    let output = compare(&["--json", &a, &thick, "--tolerance", "0.01"]);
    assert!(output.status.success(), "{}", says(&output));
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["bodies"][0]["body"], "Plate", "{v}");
    assert_eq!(v["bodies"][0]["change"], "changed", "{v}");
    assert_eq!(v["tolerance_mm"], 0.01, "{v}");
    assert!(v["bodies"][0]["volume_b"].as_f64().unwrap() > v["bodies"][0]["volume_a"].as_f64().unwrap(), "{v}");
}

/// An assembly saved in `dir` with its linked part `thickness` thick: `full.sc` with the part's
/// bodies, `bare.sc` without them.
fn save_assembly(dir: &std::path::Path, thickness: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    save_sample(&path("part.sc"), thickness);
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"})).unwrap();
    s.execute("component.insert_design", &json!({"path": path("part.sc"), "name": "Linked"})).unwrap();
    s.execute("file.save_as", &json!({"path": path("full.sc")})).unwrap();
    s.execute("file.save_as", &json!({"path": path("bare.sc"), "linked_bodies": false})).unwrap();
}

/// Linked bodies a save left out come from the linked file, found from the assembly's own folder,
/// and a part that changed since the save is said.
#[test]
fn compare_reads_the_linked_bodies_a_save_left_out() {
    let dir = Scratch::new("linked");
    save_assembly(&dir.0.join("saved"), "8 mm");
    save_assembly(&dir.0.join("new"), "10 mm");
    // Moved, so only the relative link still finds the part, and compared from another folder.
    std::fs::rename(dir.0.join("saved"), dir.0.join("old")).unwrap();
    std::fs::create_dir(dir.0.join("elsewhere")).unwrap();
    let run = |a: &str, b: &str| {
        let output =
            Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).current_dir(dir.0.join("elsewhere")).args(["compare", a, b]).output().unwrap();
        assert!(output.status.success(), "{}", says(&output));
        (String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    for (a, b) in [("../old/full.sc", "../old/bare.sc"), ("../old/bare.sc", "../old/full.sc")] {
        let (text, warned) = run(a, b);
        assert!(text.starts_with("no change: 2 bodies are the same") && !text.contains("incomplete"), "{a} {b}: {text}{warned}");
    }
    let (text, warned) = run("../old/bare.sc", "../new/bare.sc");
    assert!(text.starts_with("changed  Plate (") && text.contains("1 body unchanged") && !text.contains("incomplete"), "{text}{warned}");

    // The part changes after the save: both sides read it as it is now.
    save_sample(&dir.0.join("old/part.sc").to_string_lossy(), "10 mm");
    let (text, warned) = run("../old/bare.sc", "../old/bare.sc");
    assert!(text.starts_with("no change in what was compared: 2 bodies are the same") && text.contains("may be incomplete"), "{text}{warned}");
    assert!(warned.contains("changed since this design was saved"), "{warned}");
}

/// A body that can't be compared is not called unchanged: the summary says the comparison may be incomplete.
#[test]
fn compare_says_when_bodies_were_left_out() {
    let dir = Scratch::new("left-out");
    let (part, assembly) = (dir.path("part.sc"), dir.path("assembly.sc"));
    save_sample(&part, "8 mm");
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"})).unwrap();
    s.execute("component.insert_design", &json!({"path": part, "name": "Linked"})).unwrap();
    s.execute("file.save_as", &json!({"path": assembly, "linked_bodies": false})).unwrap();
    // The linked bodies are only in the part's file, and that is gone.
    std::fs::remove_file(&part).unwrap();

    let output = compare(&[&assembly, &assembly]);
    assert!(output.status.success(), "{}", says(&output));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("no change in what was compared: 1 body is the same"), "{}", says(&output));
    assert!(text.trim_end().ends_with("the comparison may be incomplete, see the warnings"), "{text}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("Linked"), "{}", says(&output));
}

/// Wrong arguments are refused with a reason and nothing is compared.
#[test]
fn compare_refuses_wrong_arguments() {
    let dir = Scratch::new("refuse");
    let a = dir.path("a.sc");
    save_sample(&a, "8 mm");
    for (args, says_what) in [
        (vec![a.as_str()], "solidcraft-cli compare"),
        (vec![a.as_str(), a.as_str(), a.as_str()], "solidcraft-cli compare"),
        (vec![a.as_str(), a.as_str(), "--tolerance", "-1"], "--tolerance"),
        (vec![a.as_str(), a.as_str(), "--time-limit", "0"], "--time-limit"),
        (vec![a.as_str(), a.as_str(), "--time-limit", "NaN"], "--time-limit"),
        (vec![a.as_str(), a.as_str(), "--colour"], "--colour"),
    ] {
        let output = compare(&args);
        assert!(!output.status.success(), "{args:?}: {}", says(&output));
        assert!(String::from_utf8_lossy(&output.stderr).contains(says_what), "{args:?}: {}", says(&output));
    }
    let missing = dir.path("missing.sc");
    let output = compare(&[&a, &missing]);
    assert!(!output.status.success() && String::from_utf8_lossy(&output.stderr).contains("missing.sc"), "{}", says(&output));
}
