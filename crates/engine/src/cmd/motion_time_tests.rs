//! Motion studies in physical time (#24217): points at `time_s`, a study's `duration_s` and
//! `sample_rate_hz`, and a study made from a recorded trajectory file (`motion.study`'s `file`).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use solidcraft_io::vfs::{self, PathScope};

use crate::Session;

/// Two boxes on a hinge (`Hinge`, degrees) and a slide (`Rail`, mm).
fn door() -> Session {
    let mut s = Session::default();
    for (name, corner, size) in [("Door", [0, 0, 0], [100, 4, 50]), ("Slide", [0, -40, 0], [10, 10, 10])] {
        for (id, p) in [
            ("component.activate", json!({"component": "root"})),
            ("component.create", json!({"name": name, "grounded": false})),
            ("solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
    }
    for p in [
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": "Door", "point": [0, 0, 0]}, "flip": true, "name": "Hinge"}),
        json!({"type": "slider", "a": {"occurrence": 0, "point": [0, -40, 0], "z": [1, 0, 0]}, "b": {"occurrence": "Slide", "point": [0, -40, 0], "z": [1, 0, 0]}, "flip": true, "name": "Rail"}),
    ] {
        s.execute("joint.create", &p).unwrap_or_else(|e| panic!("{e}"));
    }
    s
}

fn run(s: &mut Session, p: Value) -> Value {
    s.execute("motion.study", &p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("motion.study", &p) {
        Ok(r) => panic!("{p} should be refused, got {r}"),
        Err(e) => e.to_string(),
    }
}

/// A study's key `key`, as `motion.list` shows it: [step, value] pairs, degrees and mm.
fn points(s: &mut Session, study: &str, key: usize) -> Vec<[f64; 2]> {
    let list = s.execute("motion.list", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    let study = list["studies"].as_array().unwrap().iter().find(|m| m["name"] == study).unwrap_or_else(|| panic!("{study}: {list}"));
    study["keys"][key]["points"].as_array().unwrap().iter().map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn assert_points(got: &[[f64; 2]], want: &[[f64; 2]]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(close(g[0], w[0]) && close(g[1], w[1]), "{got:?} vs {want:?}");
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-motion-time-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn file(dir: &Path, name: &str, text: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().into_owned()
}

fn played(s: &mut Session, study: &str, step: f64) -> f64 {
    let r = s.execute("motion.play", &json!({"study": study, "step": step})).unwrap_or_else(|e| panic!("{e}"));
    r["values"][0]["values"][0]["value"].as_f64().unwrap_or_else(|| panic!("{r}"))
}

/// Points at `time_s` are the points at `time_s * sample_rate_hz` steps: the study plays the same.
#[test]
fn time_points_interpolate_like_step_points_at_the_matching_steps() {
    let mut s = door();
    run(&mut s, json!({"name": "ByStep", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [4, 40], [10, 100]]}]}));
    let r = run(
        &mut s,
        json!({"name": "ByTime", "sample_rate_hz": 10, "duration_s": 1, "keys": [{"joint": "Hinge", "points": [
            {"time_s": 0, "value": 0}, {"time_s": 0.4, "value": 40}, {"time_s": 1, "value": 100}]}]}),
    );
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64(), r["sample_rate_hz"].as_f64()), (Some(10), Some(1.0), Some(10.0)), "{r}");
    assert_points(&points(&mut s, "ByTime", 0), &points(&mut s, "ByStep", 0));
    for step in [0.0, 1.0, 3.0, 4.0, 7.0, 10.0] {
        let (a, b) = (played(&mut s, "ByStep", step), played(&mut s, "ByTime", step));
        assert!(close(a, b), "step {step}: {a} vs {b}");
    }
    // A rate kept by the study is reused by keys given in time later.
    let id = r["study"].clone();
    run(&mut s, json!({"study": id, "keys": [{"joint": "Rail", "points": [{"time_s": 0.5, "value": 8}]}]}));
    assert_points(&points(&mut s, "ByTime", 0), &[[5.0, 8.0]]);
}

#[test]
fn duration_and_rate_give_the_steps_and_are_kept_by_the_study() {
    let mut s = door();
    let key = json!([{"joint": "Hinge", "points": [{"time_s": 0.4, "value": 10}]}]);
    let r = run(&mut s, json!({"name": "Timed", "duration_s": 2.5, "sample_rate_hz": 4, "keys": key}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64(), r["sample_rate_hz"].as_f64()), (Some(10), Some(2.5), Some(4.0)), "{r}");
    assert_points(&points(&mut s, "Timed", 0), &[[1.6, 10.0]]);
    // What `motion.list` says goes back in: `steps` agrees with the duration and the rate.
    run(&mut s, json!({"study": "Timed", "steps": 10, "duration_s": 2.5, "sample_rate_hz": 4}));
    // A fraction of a step rounds, as `steps` does.
    let r = run(&mut s, json!({"name": "Rounded", "duration_s": 0.26, "sample_rate_hz": 10}));
    assert_eq!(r["steps"].as_u64(), Some(3), "{r}");
    // A new rate for the study keeps its duration, and its keys at the same seconds (0.4 s).
    let r = run(&mut s, json!({"study": "Timed", "sample_rate_hz": 8}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64()), (Some(20), Some(2.5)), "{r}");
    assert_points(&points(&mut s, "Timed", 0), &[[3.2, 10.0]]);
    // Steps given by hand end the study's duration, but not its rate.
    let r = run(&mut s, json!({"study": "Timed", "steps": 5}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64(), r["sample_rate_hz"].as_f64()), (Some(5), None, Some(8.0)), "{r}");
    let list = s.execute("motion.list", &json!({})).unwrap();
    assert_eq!(list["studies"][0]["sample_rate_hz"], 8.0, "{list}");
    assert!(list["studies"][0].get("duration_s").is_none(), "{list}");
}

#[test]
fn mixed_or_unreadable_times_are_refused() {
    let mut s = door();
    let mixed = json!({"sample_rate_hz": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], {"time_s": 1, "value": 5}]}]});
    assert!(refused(&mut s, mixed).contains("all by `step` or all by `time_s`"));
    let across = json!({"sample_rate_hz": 10, "keys": [
        {"joint": "Hinge", "points": [{"step": 0, "value": 0}]}, {"joint": "Rail", "points": [{"time_s": 1, "value": 5}]}]});
    assert!(refused(&mut s, across).contains("all by `step` or all by `time_s`"));
    let at = |time: Value| json!({"sample_rate_hz": 10, "keys": [{"joint": "Hinge", "points": [{"time_s": time, "value": 5}]}]});
    for time in [json!(-0.5), json!(null), json!("1"), json!(f64::NAN), json!(1e12)] {
        assert!(refused(&mut s, at(time.clone())).contains("time_s"), "{time}");
    }
    for rate in [json!(0), json!(-4), json!(null)] {
        assert!(refused(&mut s, json!({"sample_rate_hz": rate, "steps": 10})).contains("`sample_rate_hz` must be a number above 0"), "{rate}");
    }
    assert!(s.execute("motion.study", &json!({"sample_rate_hz": "fast", "steps": 10})).is_err());
    assert!(refused(&mut s, json!({"duration_s": 0, "sample_rate_hz": 10})).contains("`duration_s` must be a number above 0"));
    assert!(refused(&mut s, json!({"duration_s": 1})).contains("needs `sample_rate_hz`"));
    assert!(refused(&mut s, json!({"duration_s": 1, "sample_rate_hz": 10, "steps": 11})).contains("not both"));
    assert!(refused(&mut s, json!({"duration_s": 1e6, "sample_rate_hz": 10})).contains("1…100000"));
    assert!(refused(&mut s, json!({"duration_s": 0.01, "sample_rate_hz": 10})).contains("1…100000"));
    let no_rate = json!({"keys": [{"joint": "Hinge", "points": [{"time_s": 1, "value": 5}]}]});
    assert!(refused(&mut s, no_rate).contains("need `sample_rate_hz`"));
    // Nothing was made.
    assert!(s.doc.assembly.studies.is_empty());
}

/// Without any of the new fields a study is what it was: the reply, the listing and the saved
/// study carry no time base.
#[test]
fn a_study_timed_in_steps_is_unchanged() {
    let mut s = door();
    let r = run(&mut s, json!({"name": "Plain", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 90]]}]}));
    let mut reply: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
    reply.sort_unstable();
    assert_eq!(reply, ["keys", "name", "steps", "study"], "{r}");
    let saved = serde_json::to_value(s.doc.assembly.studies.first().unwrap()).unwrap();
    let mut fields: Vec<&str> = saved.as_object().unwrap().keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(fields, ["id", "keys", "name", "steps"], "{saved}");
    let list = s.execute("motion.list", &json!({})).unwrap();
    assert!(list["studies"][0].get("duration_s").is_none() && list["studies"][0].get("sample_rate_hz").is_none(), "{list}");
    // Changing it by steps leaves it so.
    let r = run(&mut s, json!({"study": "Plain", "steps": 20}));
    assert!(r.get("duration_s").is_none() && r.get("sample_rate_hz").is_none(), "{r}");
}

#[test]
fn a_csv_trajectory_becomes_time_keys_in_the_joints_units() {
    let mut s = door();
    let dir = folder("csv");
    let csv = file(&dir, "run.csv", "time,theta,pos,note\r\n0,10,0.010,a\r\n0.1,20,0.020,\"b, c\"\r\n0.2,30,0.030,d\r\n0.3,40,0.040,e\r\n\r\n");
    let p = |extra: Value| {
        let mut p = json!({"name": "Run", "file": csv, "columns": {"theta": "Hinge", "pos": "Rail"}, "units": {"pos": "m"}});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let r = run(&mut s, p(json!({"zero_offset": true})));
    assert_eq!((r["steps"].as_u64(), r["keys"].as_u64()), (Some(3), Some(2)), "{r}");
    assert!(close(r["duration_s"].as_f64().unwrap(), 0.3) && close(r["sample_rate_hz"].as_f64().unwrap(), 10.0), "{r}");
    // Degrees and metres, less each column's first value, in the units `motion.list` shows.
    assert_points(&points(&mut s, "Run", 0), &[[0.0, 0.0], [1.0, 10.0], [2.0, 20.0], [3.0, 30.0]]);
    assert_points(&points(&mut s, "Run", 1), &[[0.0, 0.0], [1.0, 10.0], [2.0, 20.0], [3.0, 30.0]]);
    // Stored in radians and mm.
    let study = s.doc.assembly.studies.first().unwrap();
    let hinge = study.keys.iter().find(|k| s.doc.assembly.joints.iter().any(|j| j.id == k.joint && j.name == "Hinge")).unwrap();
    assert!(close(hinge.points[3].1, 30.0_f64.to_radians()), "{:?}", hinge.points);
    // Without the offset the values are the file's; the study is replaced, not added to.
    let id = r["study"].clone();
    run(&mut s, p(json!({"study": id})));
    assert_eq!(s.doc.assembly.studies.len(), 1);
    assert_points(&points(&mut s, "Run", 0), &[[0.0, 10.0], [1.0, 20.0], [2.0, 30.0], [3.0, 40.0]]);
    assert_points(&points(&mut s, "Run", 1), &[[0.0, 10.0], [1.0, 20.0], [2.0, 30.0], [3.0, 40.0]]);
    // Radians, and another name for the time column.
    let radians = file(&dir, "radians.csv", "t,x\n0,0\n1,1.5707963267948966\n");
    let r = run(&mut s, json!({"name": "Rad", "file": radians, "time_column": "t", "columns": {"x": "Hinge"}, "units": {"x": "rad"}}));
    assert_eq!((r["steps"].as_u64(), r["sample_rate_hz"].as_f64()), (Some(1), Some(1.0)), "{r}");
    assert_points(&points(&mut s, "Rad", 0), &[[0.0, 0.0], [1.0, 90.0]]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_json_trajectory_in_either_shape_and_resampled() {
    let mut s = door();
    let dir = folder("json");
    let columns = file(&dir, "columns.json", r#"{"time": [0, 0.5, 1], "a": [0, 45, 90], "unit": "deg"}"#);
    let rows = file(&dir, "rows.json", r#"[{"time": 0, "a": 0}, {"time": 0.5, "a": 45}, {"time": 1, "a": 90}]"#);
    for (name, path) in [("Columns", &columns), ("Rows", &rows)] {
        let r = run(&mut s, json!({"name": name, "file": path, "columns": {"a": "Hinge"}}));
        assert_eq!((r["steps"].as_u64(), r["sample_rate_hz"].as_f64()), (Some(2), Some(2.0)), "{name}: {r}");
        assert_points(&points(&mut s, name, 0), &[[0.0, 0.0], [1.0, 45.0], [2.0, 90.0]]);
    }
    // Resampled to another rate, linearly between the samples.
    let r = run(&mut s, json!({"name": "Fine", "file": columns, "columns": {"a": "Hinge"}, "sample_rate_hz": 4}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64(), r["sample_rate_hz"].as_f64()), (Some(4), Some(1.0), Some(4.0)), "{r}");
    assert_points(&points(&mut s, "Fine", 0), &[[0.0, 0.0], [1.0, 22.5], [2.0, 45.0], [3.0, 67.5], [4.0, 90.0]]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_trajectory_the_study_cannot_use_is_refused() {
    let mut s = door();
    let dir = folder("refused");
    let good = file(&dir, "good.csv", "time,a,b\n0,0,1\n1,10,2\n");
    let columns = json!({"a": "Hinge"});
    let with = |path: &str, columns: &Value| json!({"file": path, "columns": columns});
    for (p, why) in [
        (with(&good, &json!({"a": "Nowhere"})), "no joint `Nowhere`"),
        (with(&good, &json!({"zzz": "Hinge"})), "no column `zzz`"),
        (with(&good, &json!({"time": "Hinge"})), "time column"),
        (with(&good, &json!({"a": "Hinge", "b": "Hinge"})), "driven by two columns"),
        (with(&good, &json!({})), "`columns`"),
        (json!({"file": good, "columns": {"a": "Hinge"}, "units": {"a": "m"}}), "not a unit of an angle"),
        (json!({"file": good, "columns": {"a": "Rail"}, "units": {"a": "deg"}}), "not a unit of a distance"),
        (json!({"file": good, "columns": {"a": "Hinge"}, "units": {"b": "deg"}}), "does not map"),
        (json!({"file": good, "columns": {"a": "Hinge"}, "time_column": "t"}), "no column `t`"),
        (json!({"file": good, "columns": {"a": "Hinge"}, "format": "xml"}), "csv or json"),
        (json!({"file": good, "columns": {"a": "Hinge"}, "keys": []}), "not with `keys`"),
        (json!({"file": good, "columns": {"a": "Hinge"}, "steps": 10}), "not with `steps`"),
        (json!({"file": good, "columns": {"a": "Hinge"}, "duration_s": 10}), "not with `duration_s`"),
        (json!({"file": good, "columns": {"a": "Hinge"}, "sample_rate_hz": 0}), "above 0"),
        (json!({"columns": {"a": "Hinge"}}), "goes with `file`"),
        (json!({"zero_offset": true}), "goes with `file`"),
        (with(&dir.join("missing.csv").to_string_lossy(), &columns), "missing.csv"),
    ] {
        let message = refused(&mut s, p.clone());
        assert!(message.contains(why), "{p}: {message}");
    }
    for (name, text, why) in [
        ("backwards.csv", "time,a\n0,0\n2,1\n1,2\n", "time does not increase"),
        ("repeated.csv", "time,a\n0,0\n1,1\n1,2\n", "time does not increase"),
        ("negative.csv", "time,a\n-1,0\n1,1\n", "cannot be negative"),
        ("nan.csv", "time,a\n0,0\n1,nan\n", "not a finite number"),
        ("infinite.csv", "time,a\n0,0\ninf,1\n", "not a finite number"),
        ("text.csv", "time,a\n0,0\n1,high\n", "not a finite number"),
        ("empty_cell.csv", "time,a\n0,0\n1,\n", "not a finite number"),
        ("ragged.csv", "time,a\n0,0\n1\n", "1 fields, the header has 2"),
        ("wide.csv", "time,a\n0,0,5\n1,1\n", "3 fields, the header has 2"),
        ("quote.csv", "time,a\n0,\"0\n1,1\n", "not closed"),
        ("twice.csv", "time,a,a\n0,0,0\n1,1,1\n", "named twice"),
        ("one_row.csv", "time,a\n0,0\n", "at least 2 rows"),
        ("header_only.csv", "time,a\n", "at least 2 rows"),
        ("empty.csv", "", "empty"),
        ("short.json", r#"{"time": [0, 1, 2], "a": [0, 1]}"#, "not all as long"),
        ("row_gap.json", r#"[{"time": 0, "a": 0}, {"time": 1}]"#, "1 fields, the first row has 2"),
        ("scalar.json", "5", "JSON must be"),
        ("broken.json", r#"{"time": [0, 1"#, "not valid JSON"),
        ("backwards.json", r#"{"time": [0, 2, 1], "a": [0, 1, 2]}"#, "time does not increase"),
        ("string_number.json", r#"{"time": [0, 1], "a": [0, "1"]}"#, "not a finite number"),
    ] {
        let path = file(&dir, name, text);
        let message = refused(&mut s, json!({"file": path, "columns": {"a": "Hinge"}}));
        assert!(message.contains(why), "{name}: {message}");
    }
    // Too many samples for a timeline, and for a key.
    let long = file(&dir, "long.csv", "time,a\n0,0\n1000000,1\n");
    assert!(refused(&mut s, json!({"file": long, "columns": {"a": "Hinge"}, "sample_rate_hz": 1})).contains("1…100000"));
    let fine = file(&dir, "fine.csv", "time,a\n0,0\n100,1\n");
    assert!(refused(&mut s, json!({"file": fine, "columns": {"a": "Hinge"}, "sample_rate_hz": 1000})).contains("points a key"));
    // An extension that says nothing needs `format`.
    let plain = file(&dir, "run.dat", "time,a\n0,0\n1,1\n");
    assert!(refused(&mut s, json!({"file": plain, "columns": {"a": "Hinge"}})).contains("csv or json"));
    run(&mut s, json!({"file": plain, "format": "CSV", "columns": {"a": "Hinge"}}));
    assert_eq!(s.doc.assembly.studies.len(), 1, "only the last one was made");
    std::fs::remove_dir_all(dir).unwrap();
}

/// The file is read like any file an agent reads: outside the folders it may use, it is refused.
#[test]
fn a_trajectory_outside_the_allowed_folders_is_refused() {
    let mut s = door();
    let (inside, outside) = (folder("scope-in"), folder("scope-out"));
    let allowed = file(&inside, "run.csv", "time,a\n0,0\n1,10\n");
    let elsewhere = file(&outside, "run.csv", "time,a\n0,0\n1,10\n");
    let ask = |path: &str| json!({"file": path, "columns": {"a": "Hinge"}});
    let (ok, no) = vfs::scoped(Some(PathScope::new([inside.clone()])), || {
        (s.execute("motion.study", &ask(&allowed)), s.execute("motion.study", &ask(&elsewhere)))
    });
    assert!(ok.is_ok(), "{ok:?}");
    let message = no.unwrap_err().to_string();
    assert!(message.contains("outside the folders this agent may use"), "{message}");
    assert_eq!(s.doc.assembly.studies.len(), 1, "the refused file made no study");
    for dir in [inside, outside] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// The file's first sample is time 0, and the timeline reaches its last sample, rounded up.
#[test]
fn an_imported_trajectory_starts_at_zero_and_never_ends_past_its_steps() {
    let mut s = door();
    let dir = folder("start");
    let late = file(&dir, "late.csv", "time,a\n5,0\n6,10\n");
    let r = run(&mut s, json!({"name": "Late", "file": late, "columns": {"a": "Hinge"}}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64()), (Some(1), Some(1.0)), "{r}");
    assert_points(&points(&mut s, "Late", 0), &[[0.0, 0.0], [1.0, 10.0]]);
    // 0.5 s at 3 Hz is 1.5 steps: 2 (the last sample is held at step 2).
    let short = file(&dir, "short.csv", "time,a\n0,0\n0.25,5\n0.5,10\n");
    let r = run(&mut s, json!({"name": "Three", "file": short, "columns": {"a": "Hinge"}, "sample_rate_hz": 3}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64()), (Some(2), Some(0.5)), "{r}");
    assert_points(&points(&mut s, "Three", 0), &[[0.0, 0.0], [1.0, 20.0 / 3.0], [2.0, 10.0]]);
    // A joint is named without quotes in a message, and an id works as a name does.
    let message = refused(&mut s, json!({"file": short, "columns": {"a": "Hinge", "time": "Rail"}}));
    assert!(message.contains("the time column `time`"), "{message}");
    let ids = file(&dir, "ids.csv", "time,a,b\n0,0,0\n1,1,1\n");
    let message = refused(&mut s, json!({"file": ids, "columns": {"a": "Hinge", "b": "Hinge"}}));
    assert!(message.contains("joint `Hinge` is driven by two columns"), "{message}");
    let hinge = s.doc.assembly.joints.iter().find(|j| j.name == "Hinge").unwrap().id;
    run(&mut s, json!({"name": "ById", "file": ids, "columns": {"a": hinge}}));
    // More columns than a table has.
    let wide: String = (0..1001).map(|i| format!("c{i}")).collect::<Vec<_>>().join(",");
    let wide = file(&dir, "wide.csv", &format!("time,{wide}\n"));
    assert!(refused(&mut s, json!({"file": wide, "columns": {"c1": "Hinge"}})).contains("more than 1000 columns"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// An import rounds its steps up (0.4 s at 3 Hz is 1.2 steps: 2); giving the study the rate it
/// already has keeps them, where rounding the product again would cut the timeline to 1. Another
/// rate still takes the steps its duration gives.
#[test]
fn the_same_rate_keeps_the_steps_an_import_rounded_up() {
    let mut s = door();
    let dir = folder("same-rate");
    let path = file(&dir, "short.csv", "time,a\n0,0\n0.2,5\n0.4,10\n");
    let r = run(&mut s, json!({"name": "Imported", "file": path, "columns": {"a": "Hinge"}, "sample_rate_hz": 3}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64(), r["sample_rate_hz"].as_f64()), (Some(2), Some(0.4), Some(3.0)), "{r}");
    let before = points(&mut s, "Imported", 0);
    let r = run(&mut s, json!({"study": r["study"], "sample_rate_hz": 3}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64(), r["sample_rate_hz"].as_f64()), (Some(2), Some(0.4), Some(3.0)), "{r}");
    assert_points(&points(&mut s, "Imported", 0), &before);
    // A genuine change of rate recomputes the steps from the duration, as before.
    let r = run(&mut s, json!({"study": r["study"], "sample_rate_hz": 10}));
    assert_eq!((r["steps"].as_u64(), r["duration_s"].as_f64(), r["sample_rate_hz"].as_f64()), (Some(4), Some(0.4), Some(10.0)), "{r}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A study with a rate plots per second by it, as with a `duration`.
#[test]
fn a_plot_of_a_timed_study_is_per_second() {
    let mut s = door();
    run(&mut s, json!({"name": "Swing", "sample_rate_hz": 10, "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 100]]}]}));
    let r = s.execute("motion.plot", &json!({"study": "Swing", "joints": ["Hinge"]})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r["joints"][0]["velocity_unit"], "deg/s", "{r}");
    assert!(close(r["time"][10].as_f64().unwrap(), 1.0), "{r}");
    // 10 degrees a step, ten steps a second.
    assert!(close(r["joints"][0]["velocity"][5].as_f64().unwrap(), 100.0), "{r}");
    // A duration given to the plot still wins; a study timed in steps still plots per step.
    let r = s.execute("motion.plot", &json!({"study": "Swing", "joints": ["Hinge"], "duration": 5})).unwrap();
    assert!(close(r["joints"][0]["velocity"][5].as_f64().unwrap(), 20.0), "{r}");
    run(&mut s, json!({"name": "Plain", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 100]]}]}));
    let r = s.execute("motion.plot", &json!({"study": "Plain", "joints": ["Hinge"]})).unwrap();
    assert_eq!(r["joints"][0]["velocity_unit"], "deg/step", "{r}");
    assert!(r.get("time").is_none(), "{r}");
}

/// A new rate that would push a key past ±1e9 steps is refused whole; one on a study with no
/// duration scales its steps too.
#[test]
fn a_new_rate_is_refused_when_it_pushes_a_key_out_of_range() {
    let mut s = door();
    let key = json!([{"joint": "Hinge", "points": [{"time_s": 1e8, "value": 10}]}]);
    run(&mut s, json!({"name": "Far", "sample_rate_hz": 1, "steps": 5, "keys": key}));
    let message = refused(&mut s, json!({"study": "Far", "sample_rate_hz": 100}));
    assert!(message.contains("past ±1e9 steps"), "{message}");
    assert_points(&points(&mut s, "Far", 0), &[[1e8, 10.0]]);
    assert_eq!(s.doc.assembly.studies.first().and_then(|m| m.sample_rate_hz), Some(1.0));
    // No duration: the timeline scales with the rate, rounded up.
    let r = run(&mut s, json!({"name": "Hand", "sample_rate_hz": 4, "steps": 8}));
    let r = run(&mut s, json!({"study": r["study"], "sample_rate_hz": 6}));
    assert_eq!(r["steps"].as_u64(), Some(12), "{r}");
}

/// A trajectory whose times are out of range is refused.
#[test]
fn a_trajectory_out_of_range_in_time_is_refused() {
    let mut s = door();
    let dir = folder("range");
    let late = file(&dir, "late.csv", "time,a\n0,0\n2000000000,1\n");
    let message = refused(&mut s, json!({"file": late, "columns": {"a": "Hinge"}}));
    assert!(message.contains("below 1e9 seconds"), "{message}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A quoted field of a CSV file keeps its line breaks (CR, LF or both): they end no row.
#[test]
fn a_quoted_field_keeps_its_line_breaks() {
    let mut s = door();
    let dir = folder("quoted");
    let path = file(&dir, "quoted.csv", "time,note,a\n0,\"line1\nline2\",0\n0.5,\"cr\r\nlf\",30\n");
    let r = run(&mut s, json!({"name": "Quoted", "file": path, "columns": {"a": "Hinge"}}));
    assert_eq!(r["steps"].as_u64(), Some(1), "{r}");
    assert_points(&points(&mut s, "Quoted", 0), &[[0.0, 0.0], [1.0, 30.0]]);
    std::fs::remove_dir_all(dir).unwrap();
}

/// An imported angle is held to ±1e9 in degrees, as `motion.list` shows it and `motion.study` takes it.
#[test]
fn an_imported_angle_is_held_to_the_range_in_degrees() {
    let mut s = door();
    let dir = folder("degrees");
    for (value, unit) in [("2000000000", "deg"), ("100000000", "rad")] {
        let path = file(&dir, &format!("{unit}.csv"), &format!("time,a\n0,0\n1,{value}\n"));
        let message = refused(&mut s, json!({"file": path, "columns": {"a": "Hinge"}, "units": {"a": unit}}));
        assert!(message.contains("within ±1e9"), "{message}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// 0.04 s at 10 Hz is 0.4 of a step, which an import rounds up to 1: the study takes back the three
/// numbers it reports, and still refuses another step count.
#[test]
fn a_study_takes_back_an_import_shorter_than_half_a_step() {
    let mut s = door();
    let dir = folder("half-step");
    let path = file(&dir, "tiny.csv", "time,a\n0,0\n0.04,20\n");
    let r = run(&mut s, json!({"name": "Tiny", "file": path, "columns": {"a": "Hinge"}, "sample_rate_hz": 10}));
    assert_eq!(r["steps"].as_u64(), Some(1), "{r}");
    let timing = |steps: u32| json!({"study": r["study"], "duration_s": 0.04, "sample_rate_hz": 10, "steps": steps});
    assert_eq!(run(&mut s, timing(1))["steps"].as_u64(), Some(1));
    assert!(refused(&mut s, timing(5)).contains("1…100000"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A rate so low that a step takes no finite time (1 / 1e-320 overflows) is refused when it is given,
/// plotted or opened.
#[test]
fn a_rate_whose_step_takes_no_finite_time_is_refused() {
    let mut s = door();
    let key = json!([{"joint": "Hinge", "points": [[0, 0], [4, 40]]}]);
    run(&mut s, json!({"name": "Slow", "sample_rate_hz": 10, "steps": 4, "keys": key}));
    let given = s.execute("motion.study", &json!({"study": "Slow", "sample_rate_hz": 1e-320})).err().map(|e| e.to_string());
    s.doc_mut().assembly.studies.iter_mut().find(|m| m.name == "Slow").unwrap().sample_rate_hz = Some(1e-320);
    let plotted = s.execute("motion.plot", &json!({"study": "Slow", "joints": ["Hinge"]})).err().map(|e| e.to_string());
    let opened = solidcraft_doc::Document::from_json(&s.doc.to_json()).err().map(|e| e.to_string());
    let says = |message: &Option<String>, why: &str| message.as_ref().is_some_and(|m| m.contains(why));
    assert!(
        says(&given, "above 0") && says(&plotted, "finite range") && says(&opened, "invalid duration or sample rate"),
        "given: {given:?}, plotted: {plotted:?}, opened: {opened:?}"
    );
}
