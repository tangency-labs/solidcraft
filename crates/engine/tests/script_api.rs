//! The command binding agent scripts get (`solidcraft_engine::script_api`): every built command
//! is bound from the registry under one unique name, and a script drives a real session with its
//! own maths and loops.
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use craft_script::{Run, Runtime, ScriptError};
use serde_json::Value;
use solidcraft_engine::Session;
use solidcraft_engine::script_api::{agent_profile, bound_commands, commands_reference, script_path};

fn runtime(session: Arc<Mutex<Session>>) -> Runtime {
    let run = Arc::new(move |id: &str, params: Value| -> Result<Value, String> {
        let mut s = session.lock().map_err(|_| "session lock".to_string())?;
        s.execute(id, &params).map_err(|e| e.to_string())
    });
    Runtime::new(agent_profile(run)).unwrap_or_else(|e| panic!("profile: {e}"))
}

#[test]
fn every_built_command_is_bound_once_under_its_own_name() {
    let bound = bound_commands();
    let names: BTreeSet<&str> = bound.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(names.len(), bound.len(), "two commands share a script name");
    let built: BTreeSet<&str> = solidcraft_engine::command_specs()
        .into_iter()
        .filter(|s| s.planned.is_none() && !matches!(s.id, "plugin.run" | "plugin.install"))
        .map(|s| s.id)
        .collect();
    let ids: BTreeSet<&str> = bound.iter().map(|(s, _)| s.id).collect();
    let unbound: Vec<&&str> = built.difference(&ids).collect();
    assert!(unbound.is_empty(), "built commands a script can't call by name: {unbound:?}");
    assert!(!ids.contains("plugin.run") && !ids.contains("plugin.install"));
    // Keywords get a trailing `_`, and no renamed name is another command's real name.
    assert_eq!(script_path("file.export"), "file::export_");
    assert_eq!(script_path("sketch.rectangle.two_point"), "sketch::rectangle::two_point");
    for (spec, name) in &bound {
        let plain = spec.id.replace('.', "::");
        if *name != plain {
            assert!(solidcraft_engine::find_command(&name.replace("::", ".")).is_none(), "{} renamed to {name}, another command's name", spec.id);
        }
    }
    let reference = commands_reference();
    assert!(reference.contains("`solid::box`") && reference.contains("`file.export` is `file::export_`"), "{reference}");
}

/// A bolt circle the script computes itself: 8 holes on a 50 mm circle in an 80 × 80 × 10 plate,
/// checked against the hand formula `l·w·t − n·π·(d/2)²·t`.
#[test]
fn a_script_builds_a_bolt_circle_and_measures_it() {
    let session = Arc::new(Mutex::new(Session::default()));
    let rt = runtime(session.clone());
    let code = r#"
        let l = 80.0; let w = 80.0; let t = 10.0;
        let pcd = 50.0; let n = 8; let d = 6.6;
        solid::box(#{ length: l, width: w, height: t, corner: [-l / 2, -w / 2, 0] });
        for i in 0..n {
            let a = 2.0 * PI * i / n;
            solid::hole(#{ position: [pcd / 2 * cos(a), pcd / 2 * sin(a), t], diameter: d, depth: t });
        }
        inspect::measure(#{}).total.volume_mm3
    "#;
    let out = rt.run(code, &Run::new()).unwrap_or_else(|e| panic!("{e}"));
    let v = out.value.as_f64().unwrap_or(f64::NAN);
    let expected = 80.0 * 80.0 * 10.0 - 8.0 * std::f64::consts::PI * 3.3f64.powi(2) * 10.0;
    assert!((v - expected).abs() / expected < 1e-3, "volume {v}, expected {expected}");
}

#[test]
fn a_failing_command_names_itself_and_cmd_reaches_commands_by_id() {
    let session = Arc::new(Mutex::new(Session::default()));
    let rt = runtime(session.clone());
    match rt.run("let a = 1;\nsolid::fillet(#{ edges: [[0, 0, 0]], radius: 1 })", &Run::new()) {
        Err(ScriptError::Command { line, command, .. }) => assert_eq!((line, command.as_str()), (Some(2), "solid.fillet")),
        other => panic!("{other:?}"),
    }
    let v = rt.run(r#"cmd("solid.box", #{ length: 10, width: 10, height: 10 }); cmd("inspect.measure").total.volume_mm3"#, &Run::new());
    let v = v.unwrap_or_else(|e| panic!("{e}")).value.as_f64().unwrap_or(f64::NAN);
    assert!((v - 1000.0).abs() < 1e-6, "{v}");
    match rt.run(r#"cmd("plugin.run", #{})"#, &Run::new()) {
        Err(ScriptError::Command { error, .. }) => assert!(error.to_string().contains("can't run from a script"), "{error}"),
        other => panic!("{other:?}"),
    }
    match rt.run("solid::extrud(#{})", &Run::new()) {
        Err(ScriptError::Runtime { message, .. }) => assert!(message.contains("`solid::extrude`"), "{message}"),
        other => panic!("{other:?}"),
    }
}
