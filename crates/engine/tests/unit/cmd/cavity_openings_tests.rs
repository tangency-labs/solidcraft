//! Tests for `inspect.cavity_openings` (#45016): parts built with real commands, the expected
//! widths worked out by hand. A straight hole is as wide as its diameter; a part with a wide mouth
//! over a narrow hole as wide as the narrow one.

use serde_json::{Value, json};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::Stop;

use crate::{EngineError, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn check(s: &mut Session, p: Value) -> Value {
    run(s, "inspect.cavity_openings", p)
}

fn near(x: &Value, want: f64, within: f64) {
    assert!(x.as_f64().is_some_and(|x| (x - want).abs() <= within), "{x}, not {want}");
}

/// The issue's part: the 30 mm cube with a 20 mm void in its middle.
fn cube() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 30, "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [5, 5, 5], "operation": "cut", "targets": ["Part"]}));
    s
}

fn hole(s: &mut Session, base: [f64; 3], radius: f64, height: f64) {
    run(s, "solid.cylinder", json!({"base": base, "radius": radius, "height": height, "operation": "cut", "targets": ["Part"]}));
}

/// The one cavity of `r`, whose narrowest place is `width` wide on the axis x = y = 15 and lies
/// between `low` and `high`.
#[track_caller]
fn opens<'a>(r: &'a Value, status: &str, width: f64, [low, high]: [f64; 2]) -> &'a Value {
    assert_eq!((r["complete"].clone(), r["cavities"].as_array().map(Vec::len)), (json!(true), Some(1)), "{r}");
    let c = &r["cavities"][0];
    assert_eq!((c["status"].clone(), r["passes"].clone()), (json!(status), json!(status == "wide_enough")), "{r}");
    let o = &c["opening"];
    near(&o["clear_width_mm"], width, 4e-3);
    assert!(o["at_least_mm"].as_f64().unwrap() <= width + 4e-5 && c["at_most_mm"].as_f64().unwrap() >= width - 1e-9, "{c}");
    near(&o["center_mm"][0], 15.0, 0.05);
    near(&o["center_mm"][1], 15.0, 0.05);
    let z = o["center_mm"][2].as_f64().unwrap();
    assert!((low..=high).contains(&z), "{o}");
    near(&o["direction"][2], -1.0, 1e-3);
    // the cavity it serves: a ball of 20 mm touches all six of its sides
    near(&c["ball_diameter_mm"], 20.0, 0.01);
    near(&c["center_mm"][0], 15.0, 0.01);
    c
}

/// The issue's steps, one part edited on: no hole, a hole of Ø2, a mouth of Ø6 outside, a hole of
/// Ø6 all through.
#[test]
fn the_throat_decides_and_an_edit_is_checked_anew() {
    let mut s = cube();
    let r = check(&mut s, json!({}));
    assert_eq!((r["complete"].clone(), r["passes"].clone(), r["min_opening_mm"].clone()), (json!(true), json!(false), json!(4.0)), "{r}");
    let c = &r["cavities"][0];
    assert_eq!((r["cavities"].as_array().map(Vec::len), c["status"].clone(), c["opening"].clone()), (Some(1), json!("sealed"), Value::Null), "{r}");
    assert_eq!((c["body"].clone(), c["faces"].as_array().map(Vec::len)), (json!("Part"), Some(6)), "{r}");

    let undo = s.undo.len();
    hole(&mut s, [15.0, 15.0, -1.0], 1.0, 7.0);
    // the floor is 5 thick
    opens(&check(&mut s, json!({"min_opening": "0.4 cm"})), "too_small", 2.0, [0.0, 6.0]);
    // only the outside is wide: 2 deep
    hole(&mut s, [15.0, 15.0, -1.0], 3.0, 3.0);
    opens(&check(&mut s, json!({})), "too_small", 2.0, [2.0, 6.0]);
    hole(&mut s, [15.0, 15.0, -1.0], 3.0, 7.0);
    opens(&check(&mut s, json!({"body": "Part"})), "wide_enough", 6.0, [-1.0, 8.0]);
    // it only reads
    assert_eq!(s.undo.len(), undo + 3);
}

/// Two chambers, a hole of Ø6 into the first: the second is still sealed. The same on a STEP file,
/// which has no features to tell from.
#[test]
fn a_hole_in_one_chamber_leaves_the_other_sealed_on_an_import_too() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 15, "height": 15, "body_name": "Part"}));
    for x in [2.5, 17.5] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 2.5, 2.5], "operation": "cut", "targets": ["Part"]}));
    }
    hole(&mut s, [7.5, 7.5, -1.0], 3.0, 5.0);
    let dir = std::env::temp_dir().join(format!("solidcraft-cavity-openings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.step");
    run(&mut s, "file.export_step", json!({"path": path.to_str().unwrap()}));
    let mut import = crate::session();
    run(&mut import, "file.insert_step", json!({"path": path.to_str().unwrap()}));
    std::fs::remove_dir_all(&dir).unwrap();
    for s in [&mut s, &mut import] {
        let r = check(s, json!({}));
        assert_eq!((r["complete"].clone(), r["passes"].clone(), r["cavities"].as_array().map(Vec::len)), (json!(true), json!(false), Some(2)), "{r}");
        let at = |x: f64| r["cavities"].as_array().unwrap().iter().find(|c| (c["center_mm"][0].as_f64().unwrap() - x).abs() < 1.0).unwrap();
        assert_eq!(at(22.5)["status"], json!("sealed"), "{r}");
        assert_eq!(at(7.5)["status"], json!("wide_enough"), "{r}");
        near(&at(7.5)["opening"]["clear_width_mm"], 6.0, 4e-3);
    }
}

/// What can't be checked is said, never passed over: a mesh and a surface beside a plain box.
#[test]
fn a_mesh_and_a_surface_are_unchecked() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plain"}));
    let r = check(&mut s, json!({}));
    assert_eq!((r["complete"].clone(), r["passes"].clone(), r["cavities"].clone()), (json!(true), json!(true), json!([])), "{r}");
    let dir = std::env::temp_dir().join(format!("solidcraft-cavity-mesh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("block.stl");
    run(&mut s, "file.export", json!({"path": stl.to_string_lossy()}));
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    std::fs::remove_dir_all(&dir).unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "D"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, -5], [10, 10]], "ids": ["d"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "D", "curves": ["d"], "distance": 10, "direction": "symmetric", "body_name": "Sheet"}));
    let r = check(&mut s, json!({}));
    assert_eq!((r["complete"].clone(), r["passes"].clone(), r["cavities"].clone()), (json!(false), json!(false), json!([])), "{r}");
    let why: Vec<&str> = r["unchecked"].as_array().unwrap().iter().map(|u| u["reason"].as_str().unwrap()).collect();
    assert!(why.len() == 2 && why.iter().any(|w| w.contains("mesh")) && why.iter().any(|w| w.contains("surface")), "{r}");
    // a hidden body is not checked, unless it is named
    run(&mut s, "browser.visibility", json!({"items": ["Sheet"], "visible": false}));
    assert_eq!(check(&mut s, json!({}))["unchecked"].as_array().map(Vec::len), Some(1));
    assert_eq!(check(&mut s, json!({"body": "Sheet"}))["unchecked"][0]["body"], json!("Sheet"));
}

#[test]
fn a_width_or_a_body_that_is_none_is_refused_and_a_stop_ends_it() {
    let mut s = cube();
    for (p, says) in [
        (json!({"min_opening": 0}), "min_opening"),
        (json!({"min_opening": -2}), "min_opening"),
        (json!({"min_opening": 1e6}), "min_opening"),
        (json!({"min_opening": "wide"}), "min_opening"),
        (json!({"min_opening": "30 deg"}), "min_opening"),
        (json!({"body": "None"}), "None"),
    ] {
        let e = s.execute("inspect.cavity_openings", &p).map_or_else(|e| e.to_string(), |v| panic!("{p}: {v}"));
        assert!(e.contains(says), "{p}: {e}");
    }
    // a misspelt key is named where parameters are checked
    let mut strict = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
    let e = strict.execute("inspect.cavity_openings", &json!({"opening": 4})).unwrap_err().to_string();
    assert!(e.contains("opening"), "{e}");

    let stop = Stop::new();
    stop.stop();
    let stopped = stop.within(|| s.execute("inspect.cavity_openings", &json!({})));
    assert!(matches!(stopped, Err(EngineError::Cancelled(_))), "{stopped:?}");
}

/// The app's check on a thread of its own finds what the command finds, with lines to show it, and
/// is out of date once the part changes.
#[test]
fn a_job_finds_what_the_command_finds() {
    let mut s = cube();
    hole(&mut s, [15.0, 15.0, -1.0], 1.0, 7.0);
    let wait = |job: &crate::CavityJob| {
        while !job.finished() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    assert!(s.start_cavity_job(0.0).is_none() && s.start_cavity_job(f64::NAN).is_none());
    let job = s.start_cavity_job(4.0).unwrap();
    assert_eq!(job.steps().1, 1);
    wait(&job);
    let found = job.found().unwrap();
    assert_eq!(serde_json::to_value(&found.report).unwrap(), check(&mut s, json!({})));
    let [mark] = found.marks.as_slice() else { panic!("{found:?}") };
    assert!(mark.ball.len() == 3 && mark.opening.len() > 8, "{mark:?}");
    // the circle of the throat: 1 from its middle
    let [_, at] = mark.link.unwrap();
    assert!(mark.opening.iter().all(|p| ((*p - at).len() - 1.0).abs() < 2e-3), "{mark:?}");
    assert!(s.cavity_job_current(&job));
    hole(&mut s, [15.0, 15.0, -1.0], 3.0, 3.0);
    assert!(!s.cavity_job_current(&job));

    let job = s.start_cavity_job(4.0).unwrap();
    job.cancel();
    wait(&job);
    assert!(job.found().is_none());
    assert!(crate::session().start_cavity_job(4.0).is_none(), "nothing to check");
}
