//! The code-mode binding: every command a script can name is a function that reaches the host with
//! its id, parameters, step options and the script line that called it, and the declarations
//! generated for them are valid TypeScript.

use std::sync::{Arc, Mutex};

use craft_script::ts::{TsLimits, TsRuntime, strip};
use craft_script::{Call, HostError, Run, ScriptError};
use serde_json::{Value, json};

use super::*;

/// A host that records what the script called and answers with the call it got.
#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<Value>>,
}

impl ScriptHost for Recorder {
    fn command(&self, call: &Call<'_>, id: &str, params: Value, options: Option<Value>) -> Result<Value, HostError> {
        let seen = json!({"id": id, "params": params, "options": options, "line": call.position.map(|p| p.0)});
        if let Ok(mut c) = self.calls.lock() {
            c.push(seen.clone());
        }
        if params.get("fail").is_some() {
            return Err(HostError::Command { command: id.into(), error: json!({"message": "it failed"}) });
        }
        Ok(seen)
    }

    fn expect(&self, _call: &Call<'_>, expectation: Value) -> Result<Value, HostError> {
        Ok(json!({"ok": true, "expected": expectation}))
    }
}

fn runtime() -> (TsRuntime, Arc<Recorder>) {
    let host = Arc::new(Recorder::default());
    let rt = TsRuntime::new(profile(TsLimits::agent(), host.clone())).unwrap_or_else(|e| panic!("every command binds: {e}"));
    (rt, host)
}

fn run(rt: &TsRuntime, src: &str) -> Result<Value, ScriptError> {
    rt.run(src, &Run::new()).map(|o| o.value)
}

#[test]
fn every_command_a_script_can_name_binds() {
    let ids = script_commands();
    assert!(ids.len() > 500, "{} commands", ids.len());
    assert!(ids.contains(&"solid.box") && ids.contains(&"sketch.rectangle.two_point") && ids.contains(&"inspect.measure"));
    assert!(!ids.iter().any(|id| NOT_IN_SCRIPTS.contains(id)));
}

#[test]
fn a_command_call_reaches_the_host_with_its_line_and_options() {
    let (rt, host) = runtime();
    let v = run(&rt, "const w: number = 60;\nsolid.box({ length: 100, width: w, height: 8 }, { expect: { bodies: 1 } })");
    assert_eq!(
        v,
        Ok(json!({"id": "solid.box", "params": {"length": 100, "width": 60, "height": 8}, "options": {"expect": {"bodies": 1}}, "line": 2}))
    );
    assert_eq!(run(&rt, "sketch.rectangle.two_point({}).id"), Ok(json!("sketch.rectangle.two_point")));
    assert_eq!(run(&rt, "inspect.measure().params"), Ok(json!({})));
    // `cmd` reaches a command by id, in any case, as the registry finds it.
    assert_eq!(run(&rt, "cmd('SOLID.BOX', { length: 1 }).id"), Ok(json!("solid.box")));
    assert_eq!(run(&rt, "expect({ bodies: 2 }).expected"), Ok(json!({"bodies": 2})));
    assert_eq!(host.calls.lock().map(|c| c.len()).unwrap_or(0), 4);
}

/// A number JSON cannot hold (NaN, Infinity) used to go to the command as `null`, which reads as a
/// parameter left out: a depth that came out as 0 / 0 made a hole of the default depth, and nothing
/// said so. It is refused at the call, naming the command and the parameter.
#[test]
fn a_number_that_is_not_finite_is_refused_not_sent_as_left_out() {
    let (rt, host) = runtime();
    let message = |src: &str| match run(&rt, src) {
        Err(ScriptError::Runtime { message, line, .. }) => (message, line),
        other => panic!("{src}: {other:?}"),
    };
    let (m, line) = message("\nsolid.hole({ position: [1, 2, 3], diameter: 5, depth: 0 / 0 })");
    assert!(m.contains("solid.hole: `depth` is NaN"), "{m}");
    assert_eq!(line, Some(2));
    assert!(message("solid.box({ length: 10, width: 10, height: 1 / 0 })").0.contains("solid.box: `height` is Infinity"));
    assert!(message("cmd('solid.box', { length: -Infinity })").0.contains("solid.box: `length` is -Infinity"));
    assert!(message("solid.hole({ position: [NaN, 0, 0], diameter: 5 })").0.contains("solid.hole: item 0 is NaN"));
    assert!(message("expect({ volume_mm3: NaN })").0.contains("expect: `volume_mm3` is NaN"));
    assert!(message("solid.box({ length: 10 }, { expect: { tol: NaN } })").0.contains("`tol` is NaN"));
    assert_eq!(host.calls.lock().map(|c| c.len()).unwrap_or(1), 0, "a refused call never reaches the host");
    // The script can catch it, and a finite number goes through as it did.
    assert_eq!(run(&rt, "try { solid.box({ length: NaN }) } catch (e) { 'caught ' + (e as Error).name }"), Ok(json!("caught RangeError")));
    assert_eq!(run(&rt, "solid.box({ length: 1e21, width: -0.5 }).params"), Ok(json!({"length": 1e21, "width": -0.5})));
}

#[test]
fn wrong_calls_say_how_to_write_them() {
    let (rt, _) = runtime();
    let message = |src: &str| match run(&rt, src) {
        Err(ScriptError::Runtime { message, line, .. }) => (message, line),
        other => panic!("{src}: {other:?}"),
    };
    let (m, line) = message("\nsolid.box(10, 20, 30)");
    assert!(m.contains("one object of parameters") || m.contains("by name, in one object"), "{m}");
    assert_eq!(line, Some(2));
    assert!(message("solid.box(10)").0.contains("solid.box({ name: value, ... })"));
    assert!(message("cmd('solid.bxo', {})").0.contains("did you mean"));
    assert!(message("cmd('plugin.run', {})").0.contains("can't run inside a script"));
    assert!(message("check(1 > 2, 'one is more than two')").0.contains("check failed: one is more than two"));
    match run(&rt, "\n\nsolid.box({ fail: true })") {
        Err(ScriptError::Command { line: Some(3), command, error, .. }) => {
            assert_eq!(command, "solid.box");
            assert_eq!(error, json!({"message": "it failed"}));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn maths_are_solidcores() {
    let (rt, _) = runtime();
    let v = run(&rt, "[Math.sin(0.5), Math.atan2(1, 2), Math.pow(1.1, 7.3), Math.hypot(3, 4, 12)]");
    assert_eq!(v, Ok(json!([cad_geom::det::sin(0.5), cad_geom::det::atan2(1.0, 2.0), cad_geom::det::powf(1.1, 7.3), 13])));
}

#[test]
fn the_declarations_are_valid_typescript_and_type_each_command() {
    let all = declarations(&[]);
    if let Err(e) = strip(&all) {
        let line = all.lines().nth(e.line.saturating_sub(1)).unwrap_or_default();
        panic!("the generated .d.ts does not parse at {}:{}: {}\n{line}", e.line, e.column, e.message);
    }
    for id in script_commands() {
        let root = id.split('.').next().unwrap_or_default();
        assert!(all.contains(&format!("declare const {root}: {{")), "{id}");
    }
    let one = declarations(&["solid.box"]);
    assert!(one.contains("declare const solid: {"), "{one}");
    assert!(one.contains("  box(params: {"), "{one}");
    assert!(one.contains("length"), "{one}");
    assert!(one.contains("options?: StepOptions"), "{one}");
    assert!(one.contains("declare function cmd(") && one.contains("declare function expect(") && one.contains("interface Expect"));
    assert!(!one.contains("declare const sketch"), "only what was asked for");
    let family = declarations(&["sketch.rectangle"]);
    assert!(family.contains("rectangle: {") && family.contains("two_point(params"), "{family}");
    assert!(all.len() > one.len() * 50);
}

#[test]
fn script_types_answers_for_named_commands_and_refuses_unknown_ones() {
    let mut s = crate::Session::default();
    let v = s.execute("engine.script_types", &json!({"commands": ["solid.box", "inspect"]})).unwrap_or_else(|e| panic!("{e}"));
    assert!(v["declarations"].as_str().is_some_and(|d| d.contains("declare const solid") && d.contains("declare const inspect")));
    assert!(v["commands"].as_u64().is_some_and(|n| n > 2));
    let e = s.execute("engine.script_types", &json!({"commands": ["solid.bxo"]})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("solid.bxo"), "{e}");
}

#[test]
fn compact_script_types_is_valid_typescript_and_smaller_than_full() {
    let mut s = crate::Session::default();
    let cmds = json!(["solid.box", "solid.loft", "solid.sweep", "solid.combine", "sketch.line", "document.inspect"]);
    let full = s.execute("engine.script_types", &json!({"commands": cmds})).unwrap_or_else(|e| panic!("{e}"));
    let compact = s.execute("engine.script_types", &json!({"commands": cmds, "compact": true})).unwrap_or_else(|e| panic!("{e}"));
    let full_decl = full["declarations"].as_str().unwrap_or_default();
    let compact_decl = compact["declarations"].as_str().unwrap_or_default();
    if let Err(e) = strip(compact_decl) {
        let line = compact_decl.lines().nth(e.line.saturating_sub(1)).unwrap_or_default();
        panic!("compact .d.ts does not parse at {}:{}: {}\n{line}", e.line, e.column, e.message);
    }
    assert_eq!(full["commands"], compact["commands"]);
    assert!(!compact_decl.contains("/**"), "compact declarations omit JSDoc comments");
    assert!(compact_decl.contains("length?: Length") || compact_decl.contains("length: Length"), "{compact_decl}");
    assert!(compact_decl.len() * 3 < full_decl.len(), "compact ({}) should be < 1/3 of full ({})", compact_decl.len(), full_decl.len());
}

#[test]
fn document_inspect_accepts_sketches_false() {
    let mut s = crate::Session::default();
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap_or_else(|e| panic!("{e}"));
    let with_sketches = s.execute("document.inspect", &json!({"measure": false})).unwrap_or_else(|e| panic!("{e}"));
    assert!(with_sketches["sketches"].as_array().is_some_and(|a| a.len() == 1), "{with_sketches}");
    let without_sketches = s.execute("document.inspect", &json!({"measure": false, "sketches": false})).unwrap_or_else(|e| panic!("{e}"));
    assert!(without_sketches.get("sketches").is_none(), "sketches: false omits sketches: {without_sketches}");
}
