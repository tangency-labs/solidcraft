//! The TypeScript runtime's sandbox, limits and errors, including the code-mode evaluation's probes
//! (runaway loop, deep recursion, one huge allocation) as tests.
// These run scripts, so only where QuickJS is built (see mod.rs).
#![cfg(not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd")))]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{Value as Json, json};

use super::*;
use crate::{CancelReason, HostError, Limit, Run, ScriptError};

#[cfg(feature = "tsx")]
mod models {
    use super::*;

    const PLATE: &str = r#"
        import { defineParams as dimensions, model as design } from "solidcraft";
        export const sourceIds = { box: 1, hole: 2, pattern: 3, seed: 2 } as const;
        export const params = dimensions({
            t: {type:"number",default:8,unit:"mm"},
            spacing:{id:"pitch",type:"number",default:20,unit:"mm"},
            cols:{type:"int",default:3}
        });
        export default design(params, ({t,spacing,cols}) => (
            <part id="base" name="plate">
                <box id="blank" name="Plate" keepCorner size={[spacing.mul(2).add(20),50,t]}/>
                <hole id="drill" name="Bore" at={[10,10,t]} d={5.5} direction={[0,0,-1]}/>
                <linearPattern id="grid" seed="drill" count={cols} dx={spacing} count2={2} step2={[0,spacing,0]}/>
            </part>
        ));"#;

    fn compile(source: &str) -> Result<Json, String> {
        let src = source.to_owned();
        std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn(move || tsx::compile(&src, &json!({"spacing":24}), &Run::new()))
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn frame_references_preserve_occurrences_and_report_source_ranges() {
        const ROBOT: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/examples/refs-contract.tsx"));
        const DIRECT: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/examples/refs-strings.tsx"));
        const LID: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/examples/refs-lid.tsx"));
        let build = |source: String| {
            std::thread::Builder::new().stack_size(16 << 20).spawn(move || tsx::compile(&source, &json!({}), &Run::new())).unwrap().join().unwrap()
        };
        let robot = build(ROBOT.into()).unwrap();
        let commands = &robot["commands"];
        assert_eq!(commands, &build(DIRECT.into()).unwrap()["commands"]);
        let renamed = ROBOT.replace("const pelvis", "const base").replace("{pelvis", "{base").replace("ref,", "useRef as ref,");
        assert_eq!(commands, &build(renamed).unwrap()["commands"]);
        assert_eq!(robot["references"]["joints"][0]["parent"], "pelvis.leftMount");
        assert_eq!(robot["references"]["occurrences"][0]["ports"], json!({"leftMount":"frame","rightMount":"frame","body":"body","top":"face"}));
        assert_eq!(build(DIRECT.into()).unwrap()["references"]["occurrences"][1]["ports"]["hip"], "frame");
        assert_eq!(commands[6]["params"]["value"], "bend");
        assert_eq!(build(LID.into()).unwrap()["commands"][6]["params"]["a"]["z"], json!([1, 0, 0]));
        for (source, message) in [
            (ROBOT.replace("pelvis.leftMount", "missing.leftMount"), "15:28-"),
            (DIRECT.replace("pelvis.leftMount", "pelvis.hip"), "12:28-"),
            (ROBOT.replace("pelvis.leftMount", "pelvis.top"), "expected a joint frame"),
            (ROBOT.replace("pelvis.leftMount", "pelvis.constructor"), "unknown component member"),
            (ROBOT.replace("ref={leftLeg}", "ref={pelvis}"), "duplicate ref binding"),
            (ROBOT.replace("ref={leftLeg}", ""), "unbound ref"),
            (ROBOT.replace("source={Leg}", "source={Pelvis}"), "ref and source differ"),
            (ROBOT.replace("pelvis.leftMount", "pelvis['leftMount']"), "ref.member"),
            (ROBOT.replace("ref(Leg)", "ref(globalThis)"), "unknown component source"),
            (ROBOT.replace("ref(Leg)", "import('fs')"), "expected const"),
            (ROBOT.replace("unit: \"deg\"", "unit: \"mm\""), "angle, got parameter"),
            (LID.replace("width:40", "width:40,path:'test.sc'"), "invalid component descriptor"),
            (LID.replace("z:[1,0,0]", "z:[0,1,0]"), "orthonormal"),
            (LID.replace("width:40", "width:fetch('test')"), "literal"),
        ] {
            let err = build(source).unwrap_err();
            assert!(err.contains(message), "{message} missing from {err}");
        }
    }

    #[test]
    fn assembly_placements_and_imports_use_only_host_assets() {
        const ASSEMBLY: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/examples/parity-assembly.tsx"));
        const LINKED: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/examples/parity-linked.tsx"));
        let build = |source: String| {
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn(move || {
                    let assets = std::collections::BTreeMap::from([("mounts".into(), "approved.sc".into())]);
                    tsx::compile_with_assets(&source, &json!({}), &assets, &Run::new())
                })
                .unwrap()
                .join()
                .unwrap()
        };
        let a = build(ASSEMBLY.into()).unwrap();
        assert_eq!(a["commands"][9]["params"]["spacing1"], "pitch");
        assert_eq!(a["commands"][11]["command"], "occurrence.copy");
        for ext in ["scprt", "scasm", "step", "exe"] {
            let assets = std::collections::BTreeMap::from([("mounts".into(), format!("approved.{ext}"))]);
            let result = std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn(move || tsx::compile_with_assets(LINKED, &json!({}), &assets, &Run::new()))
                .unwrap()
                .join()
                .unwrap();
            assert_eq!(result.is_ok(), matches!(ext, "scprt" | "scasm"));
        }
        let linked = build(LINKED.into()).unwrap();
        assert_eq!(linked["commands"][1]["params"], json!({"path":"approved.sc","name":"Rails","structure":true,"reuse":true,"translate":[100,0,0]}));
        for source in [
            LINKED.replace("mounts", "unknown"),
            LINKED.replace("mounts", "../snoop.sc"),
            LINKED.replace("name=", "path='bad.sc' name="),
            ASSEMBLY.replace("component.create", "component.insert_design"),
            ASSEMBLY.replace("component.create", "component.relink"),
            ASSEMBLY.replace("secondMount", "leg"),
        ] {
            assert!(build(source).is_err());
        }
    }

    #[test]
    fn native_sequences_are_data_and_reject_commands_outside_the_allowlist() {
        const FLANGE: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/examples/parity-flange.tsx"));
        let build = |source: String| {
            std::thread::Builder::new().stack_size(16 << 20).spawn(move || tsx::compile(&source, &json!({}), &Run::new())).unwrap().join().unwrap()
        };
        let r = build(FLANGE.into()).unwrap();
        assert_eq!(r["commands"][2]["params"]["height"], "thickness");
        assert_eq!(r["commands"][5]["params"]["count"], "qty");
        assert_eq!(r["commands"][5]["params"]["axis"]["dir"], json!([0, 0, 1]));
        for forbidden in [
            "file.save",
            "plugin.install",
            "plugin.run",
            "doc.open",
            "sketch.replace",
            "sketch.draw.dimensioned",
            "sketch.insert_svg",
            "sheet.export_dxf",
            "edit.undo",
            "__proto__",
        ] {
            let err = build(FLANGE.replace("solid.cylinder", forbidden)).unwrap_err();
            assert!(err.contains("allowlist"), "{err}");
        }
        for bad in ["path: 'bad'", "radius: 1, radius: 2", "constructor: 1", "...args", "[expr]: 1", "radius: eval('30')"] {
            assert!(build(FLANGE.replace("radius: 30", bad)).is_err(), "accepted {bad}");
        }
        assert!(build(FLANGE.replace("height: thickness,", "")).unwrap_err().contains("missing height"));
    }

    #[test]
    fn native_sequences_scale_by_resource_usage_and_support_cancellation() {
        let start = r#"import { defineParams, model } from "solidcraft";
export const params = defineParams({});
export default model(params, ({}) => (
  <part id="all">"#;
        let mut source = String::from(start);
        for i in 0..4096 {
            source.push_str(&format!(
                r#"
    <native id="p{i}" command="solid.box" params={{{{length:10,width:10,height:1,body_name:"b{i}"}}}} />"#
            ));
        }
        source.push_str("\n  </part>));");
        let stop = Run::new().stop_when(|| true);
        assert!(tsx::compile(&source, &json!({}), &stop).unwrap_err().contains("cancelled"));
        let result = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn(move || tsx::compile(&source, &json!({}), &Run::new()))
            .unwrap()
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(result["commands"].as_array().unwrap().len(), 4096);
        assert_eq!(result["commands"][4095]["params"]["body_name"], "b4095");
        assert_eq!(result["nodes"][0]["children"][4095]["source"]["lineNumber"], 4100);
        for input in ["<part>".repeat(5000), "typeof ".repeat(5000), "- ".repeat(5000), "(".repeat(5000)] {
            assert!(tsx::compile(&input, &json!({}), &Run::new()).unwrap_err().contains("too deep"));
        }
    }

    #[test]
    fn flat_assemblies_can_bind_many_occurrences() {
        let mut source = String::from(
            r#"import { defineParams, model, ref, Leg } from "solidcraft";
export const params = defineParams({});
"#,
        );
        for i in 0..150 {
            source.push_str(&format!("const r{i}=ref(Leg)\n"));
        }
        source.push_str(r#"export default model(params, ({}) => (<assembly id="legs">"#);
        for i in 0..150 {
            source.push_str(&format!(r#"<component id="leg{i}" ref={{r{i}}} source={{Leg}} />"#));
        }
        source.push_str("</assembly>));");
        let result = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn(move || tsx::compile(&source, &json!({}), &Run::new()))
            .unwrap()
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(result["commands"].as_array().unwrap().len(), 301);
        assert_eq!(result["references"]["occurrences"][149]["ref"]["name"], "r149");
    }

    #[test]
    fn frame_sheet_and_mechanism_commands_use_the_native_schema() {
        let source = r#"import { defineParams, model } from "solidcraft";
export const params = defineParams({});
export default model(params, ({}) => (
  <assembly id="mechanism">
    <native id="rule" command="sheet.manage_rules" params={{name:"Test", thickness:1.8}} />
    <native id="member" command="frame.member" params={{sketch:1, profile:{kind:"rect_tube",height:90,width:60,wall:3}}} />
    <native id="hinge" command="joint.create" params={{type:"revolute",a:"a",b:"b"}} />
    <native id="link" command="joint.motion_link" params={{a:1,b:2,ratio:-1}} />
    <native id="study" command="motion.study" params={{steps:72,keys:[{joint:1,points:[[0,0],[72,1]]}]}} />
  </assembly>));"#;
        let build = |source: String| {
            std::thread::Builder::new().stack_size(16 << 20).spawn(move || tsx::compile(&source, &json!({}), &Run::new())).unwrap().join().unwrap()
        };
        let r = build(source.into()).unwrap();
        assert_eq!(r["commands"][1]["params"]["profile"]["wall"], 3);
        assert_eq!(r["commands"][3]["params"]["ratio"], -1);
        assert_eq!(r["commands"][4]["params"]["keys"][0]["points"][1], json!([72, 1]));
        for command in
            ["frame.export_cope_dxf", "motion.export", "motion.load_case", "weld.import_points", "sheet.export_dxf", "component.insert_design"]
        {
            assert!(build(source.replace("motion.study", command)).unwrap_err().contains("allowlist"));
        }
    }

    #[test]
    fn only_closed_profile_operations_reach_the_native_session() {
        const GRIP: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/examples/parity-grip.tsx"));
        let build = |source: String| {
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn(move || tsx::compile(&source, &json!({"rise":45}), &Run::new()))
                .unwrap()
                .join()
                .unwrap()
        };
        let recipe = build(GRIP.into()).unwrap();
        let commands = &recipe["commands"];
        assert_eq!(commands[1]["command"], "sketch.create");
        assert_eq!(commands[2]["params"]["periodic"], true);
        assert_eq!(commands[4]["params"]["plane"]["origin"][2], "rise");
        assert_eq!(commands[7]["params"]["sections"], json!([{"sketch":"Foot"},{"sketch":"Rim"}]));
        for (from, to) in [
            ("solid.loft", "file.save"),
            ("solid.loft", "plugin.run"),
            ("solid.loft", "__proto__"),
            ("sketch.create", "file.import"),
            ("sketch.create", "sketch.finish"),
            ("z={rise}", "z={rise} path=\"bad\""),
            ("[24,0]", "[rise,0]"),
            ("[\"foot\",\"rim\"]", "[\"foot\",\"missing\"]"),
            ("id=\"footCurve\"", "id=\"foot\""),
        ] {
            assert!(build(GRIP.replace(from, to)).is_err(), "accepted {to}");
        }
    }

    #[test]
    fn aliased_model_keeps_named_dimensions_and_two_directions() {
        let r = compile(PLATE).unwrap();
        assert_eq!(r["sourceIds"]["seed"], 2);
        assert_eq!(r["parameters"][1]["id"], "pitch");
        assert_eq!(r["commands"][1]["params"]["expression"], "24 mm");
        assert_eq!(r["commands"][3]["params"]["length"], "(spacing * 2) + 20 mm");
        assert_eq!(r["commands"][4]["params"]["position"], json!([10, 10, "t"]));
        let grid = &r["commands"][5]["params"];
        assert_eq!(grid["count1"], "cols");
        assert_eq!(grid["features"], json!(["Bore"]));
        assert_eq!(grid["spacing1"], "spacing");
        assert_eq!(grid["spacing2"], "spacing");
        assert_eq!(r["nodes"][0]["children"][2]["props"]["dx"]["expr"]["id"], "pitch");
        let product = compile(&PLATE.replace("spacing.mul(2).add(20)", "spacing * 2")).unwrap();
        assert_eq!(product["commands"][3]["params"]["length"], "spacing * 2");
    }

    #[test]
    fn reject_unrepresentable_edits_and_external_code() {
        for (from, to) in [
            ("solidcraft", "./local.js"),
            ("import {", "import type {"),
            ("model as design", "load as design"),
            ("export const params", "while(true){}; export const params"),
            ("spacing.mul(2)", "import('fs')"),
            ("spacing.mul(2)", "require('fs').readFileSync('x')"),
            ("spacing.mul(2)", "(() => {while(true){} })()"),
            ("spacing.mul(2)", "spacing.v"),
            ("spacing.mul(2)", "spacing * t"),
            ("keepCorner", "unsupported"),
            ("seed=\"drill\"", "seed=\"Bore\""),
            ("id=\"grid\"", "id=\"drill\""),
            ("dx={spacing}", "dx={spacing} dy={1}"),
            ("count2={2}", ""),
            ("<box", "<cylinder"),
            ("<hole", "<hole {...props}"),
            ("dx={spacing}", "dx={other}"),
            ("cols:{", "cols:{id:'pitch',"),
        ] {
            assert!(compile(&PLATE.replace(from, to)).is_err(), "accepted {to}");
        }
        assert!(compile(&"x".repeat(tsx::MAX_BYTES + 1)).is_err());
    }
}

fn limits() -> TsLimits {
    TsLimits { operations: 50_000_000, memory_bytes: 32 << 20, stack_bytes: 256 << 10, wall_ms: 30_000, ..TsLimits::agent() }
}

fn rt(profile: TsProfile) -> TsRuntime {
    match TsRuntime::new(profile) {
        Ok(r) => r,
        Err(e) => panic!("profile refused: {e}"),
    }
}

fn plain() -> TsRuntime {
    rt(TsProfile::new(limits()))
}

fn value(r: &TsRuntime, src: &str) -> Json {
    match r.run(src, &Run::new()) {
        Ok(o) => o.value,
        Err(e) => panic!("{src}\nfailed: {e} ({e:?})"),
    }
}

fn error(r: &TsRuntime, src: &str) -> ScriptError {
    match r.run(src, &Run::new()) {
        Ok(o) => panic!("{src}\nran: {:?}", o.value),
        Err(e) => e,
    }
}

fn limit_of(e: ScriptError) -> Limit {
    match e {
        ScriptError::Limit { limit, .. } => limit,
        other => panic!("not a limit: {other:?}"),
    }
}

/// A host with a `solid.box` that counts calls and a `sketch.rectangle` / `sketch.rectangle.two_point` pair.
fn cad() -> (TsRuntime, Arc<AtomicU64>) {
    let calls = Arc::new(AtomicU64::new(0));
    let c = calls.clone();
    let p = TsProfile::new(limits())
        .function("solid.box", move |_, args| {
            c.fetch_add(1, Ordering::Relaxed);
            let p = args.first().cloned().unwrap_or(Json::Null);
            match p.get("length").and_then(Json::as_f64) {
                // A canned reply: the test is about the binding, not geometry.
                Some(l) if l > 0.0 => Ok(json!({"body": "Box", "volume": 8})),
                _ => Err(HostError::Command { command: "solid.box".into(), error: json!({"message": "length: expected a positive length"}) }),
            }
        })
        .function("sketch.rectangle", |_, _| Ok(json!("rect")))
        .function("sketch.rectangle.two_point", |_, _| Ok(json!("two")))
        .function("refuse", |_, _| Err(HostError::Refused { kind: "policy".into(), message: "not here".into() }))
        .function("oops", |_, _| Err(HostError::failed("bad table")));
    (rt(p), calls)
}

#[test]
fn types_are_blanked_and_the_last_expression_is_the_value() {
    let r = plain();
    let src = "interface P { x: number }\ntype N = number;\nfunction f(a: number, b?: N): P { return { x: a + (b ?? 1) } as P; }\nconst xs: Array<number> = [1, 2, 3];\n({ p: f(2)!, sum: xs.reduce((a: number, b: number) => a + b, 0) })";
    assert_eq!(value(&r, src), json!({"p": {"x": 3}, "sum": 6}));
    assert_eq!(value(&r, "let u = undefined; u"), Json::Null);
    assert_eq!(value(&r, "class A { private readonly k: number = 2; get(): number { return this.k } }\nnew A().get()"), json!(2));
}

#[test]
fn non_erasable_typescript_is_refused_at_its_line() {
    let r = plain();
    match error(&r, "const a = 1;\nenum E { A, B }\n") {
        ScriptError::Compile { line: Some(2), column: Some(1), message } => assert!(message.contains("enum"), "{message}"),
        other => panic!("{other:?}"),
    }
    match error(&r, "const a = ;\n") {
        ScriptError::Compile { line: Some(1), .. } => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_runtime_error_names_the_scripts_own_line_and_column() {
    let r = plain();
    match error(&r, "const a: number = 1;\n\nconst b = (a as any).nope.deeper;\n") {
        ScriptError::Runtime { line: Some(3), column: Some(c), message } => {
            assert!(message.starts_with("TypeError"), "{message}");
            assert!(c > 1, "column {c}");
        }
        other => panic!("{other:?}"),
    }
    match error(&r, "throw 'just text'") {
        ScriptError::Runtime { message, .. } => assert!(message.contains("just text") && message.contains("new Error"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn host_functions_take_dotted_names_and_json() {
    let (r, calls) = cad();
    assert_eq!(value(&r, "solid.box({ length: 2 }).volume"), json!(8));
    assert_eq!(value(&r, "[sketch.rectangle({}), sketch.rectangle.two_point({})]"), json!(["rect", "two"]));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    // The natives behind the binding are hidden.
    assert_eq!(value(&r, "[typeof __sc_host, typeof __sc_print, typeof __sc_math_sin]"), json!(["undefined", "undefined", "undefined"]));
}

#[test]
fn a_command_error_is_catchable_and_uncaught_names_the_line() {
    let (r, _) = cad();
    assert_eq!(
        value(&r, "let m = ''; try { solid.box({ length: -1 }) } catch (e: any) { m = e.name + '|' + e.command + '|' + e.error.message } m"),
        json!("CommandError|solid.box|length: expected a positive length")
    );
    match error(&r, "const ok = 1;\nfunction build() { return solid.box({ length: 0 }); }\nbuild();\n") {
        ScriptError::Command { line: Some(2), column: Some(_), command, error } => {
            assert_eq!(command, "solid.box");
            assert_eq!(error, json!({"message": "length: expected a positive length"}));
        }
        other => panic!("{other:?}"),
    }
    match error(&r, "oops()") {
        ScriptError::Runtime { line: Some(1), message, .. } => assert!(message.contains("HostError: bad table"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_refusal_ends_the_run_whatever_the_script_catches() {
    let (r, _) = cad();
    let e = error(&r, "let n = 0; try { refuse() } catch (e) { n = 1 } finally { n = 2 } n");
    assert_eq!(e, ScriptError::Refused { kind: "policy".into(), message: "not here".into() });
}

#[test]
fn a_runaway_loop_stops_at_the_same_place_every_time() {
    let r = plain();
    for src in [
        "for (;;) {}",
        "let i = 0; while (true) { try { i++ } catch (e) {} }",
        "function f(): number { return f2() } function f2(): number { return 1 } for (;;) f()",
    ] {
        assert_eq!(limit_of(error(&r, src)), Limit::Operations, "{src}");
    }
    // Deterministic: the budget counts interrupt checks, so the same script gets just as far.
    let count = |_: ()| {
        let n = Arc::new(AtomicU64::new(0));
        let m = n.clone();
        let r = rt(TsProfile::new(TsLimits { operations: 2_000_000, ..limits() }).function("tick", move |_, _| {
            m.fetch_add(1, Ordering::Relaxed);
            Ok(Json::Null)
        }));
        let _ = r.run("for (let i = 0; ; i++) { if (i % 1000 === 0) tick() }", &Run::new());
        n.load(Ordering::Relaxed)
    };
    let a = count(());
    assert!(a > 0);
    assert_eq!(a, count(()));
}

#[test]
fn deep_recursion_and_huge_allocations_are_limits_not_crashes() {
    let r = plain();
    let deep = error(&r, "function f(n: number): number { return f(n + 1) + 1 } f(0)");
    assert!(matches!(deep, ScriptError::Limit { limit: Limit::Stack, .. }), "{deep:?}");
    // Running out of stack is the engine's catchable RangeError, as in any JavaScript engine.
    assert_eq!(value(&r, "function g(): number { return g() + 1 } let m = ''; try { g() } catch (e: any) { m = e.name } m"), json!("RangeError"));
    for src in ["const a: number[][] = []; for (;;) a.push(new Array(100000).fill(1))", "let s = 'x'; for (;;) s = s + s", "new Array(1e9).fill(0)"] {
        match error(&r, src) {
            ScriptError::Limit { limit: Limit::Memory | Limit::Operations, .. } => {}
            // QuickJS caps one string at 2^30 characters itself.
            ScriptError::Runtime { message, .. } if message.contains("RangeError") || message.contains("string too long") => {}
            other => panic!("{src}: {other:?}"),
        }
    }
    // The runtime is fine afterwards.
    assert_eq!(value(&r, "1 + 1"), json!(2));
}

#[test]
fn stop_and_the_wall_time_cancel() {
    let r = plain();
    let stop = Arc::new(AtomicBool::new(true));
    let s = stop.clone();
    let e = r.run("for (;;) {}", &Run::new().stop_when(move || s.load(Ordering::Relaxed))).err();
    assert_eq!(e, Some(ScriptError::Cancelled { reason: CancelReason::Stop }));
    let tick = Arc::new(AtomicU64::new(0));
    let t = tick.clone();
    let slow = rt(TsProfile::new(TsLimits { wall_ms: 50, ..limits() }));
    let e = slow.run("for (;;) {}", &Run::new().clock_ms(move || t.fetch_add(10, Ordering::Relaxed))).err();
    assert_eq!(e, Some(ScriptError::Cancelled { reason: CancelReason::Deadline { ms: 50 } }));
}

#[test]
fn no_clock_randomness_modules_or_io() {
    let r = plain();
    assert_eq!(
        value(
            &r,
            "[typeof Date, typeof Math.random, typeof require, typeof process, typeof fetch, typeof std, typeof os, typeof Math.sin, typeof Math.sqrt]"
        ),
        json!(["undefined", "undefined", "undefined", "undefined", "undefined", "undefined", "undefined", "undefined", "function"])
    );
    assert!(r.run("import * as fs from 'fs';\n1", &Run::new()).is_err());
    assert!(r.run("(globalThis as any).import('fs')", &Run::new()).is_err());
}

#[test]
fn maths_come_from_the_host() {
    fn sin(x: f64) -> f64 {
        x + 1000.0
    }
    let m = crate::Maths { sin, ..crate::tests::std_maths() };
    let r = rt(TsProfile::new(limits()).maths(m));
    assert_eq!(
        value(&r, "[Math.sin(1), Math.hypot(3, 4), Math.pow(2, 10), Math.log2(8), typeof Math.expm1]"),
        json!([1001, 5, 1024, 3, "undefined"])
    );
}

#[test]
fn output_and_host_call_limits_hold() {
    let r = plain();
    let o = match r.run("console.log('a', 1, { b: 2 }); print('c'); 5", &Run::new()) {
        Ok(o) => o,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(o.output, "a 1 {\"b\":2}\nc\n");
    let small = rt(TsProfile::new(TsLimits { output_bytes: 64, ..limits() }));
    assert_eq!(limit_of(error(&small, "try { for (;;) console.log('0123456789') } catch (e) {}")), Limit::Output);
    let few = rt(TsProfile::new(TsLimits { host_calls: 5, ..limits() }).function("f", |_, _| Ok(Json::Null)));
    assert_eq!(limit_of(error(&few, "for (;;) { try { f() } catch (e) {} }")), Limit::HostCalls);
    assert_eq!(limit_of(error(&plain(), &"x".repeat(TsLimits::agent().source_bytes + 1))), Limit::SourceSize);
}

#[test]
fn preludes_share_the_global_scope_and_errors_point_at_the_script() {
    let p = TsProfile::new(limits())
        .function("measure", |_, args| Ok(json!({"volume": args.first().and_then(Json::as_f64).unwrap_or(0.0) * 2.0})))
        .prelude("verbs.ts", "function twice(x: number): number { return measure(x).volume }\nfunction must(ok: boolean, what: string): void { if (!ok) throw new Error('check failed: ' + what) }\n");
    let r = rt(p);
    assert_eq!(value(&r, "twice(21)"), json!(42));
    match error(&r, "const v = twice(1);\nmust(v === 3, 'v is 3');\n") {
        ScriptError::Runtime { line: Some(2), message, .. } => assert!(message.contains("check failed: v is 3"), "{message}"),
        other => panic!("{other:?}"),
    }
    let bad = TsRuntime::new(TsProfile::new(limits()).prelude("bad.ts", "enum E { A }"));
    assert!(matches!(bad, Err(crate::ProfileError::Prelude { line: 1, .. })));
}

#[test]
fn runs_do_not_share_globals() {
    let r = plain();
    assert_eq!(value(&r, "(globalThis as any).leak = 7; 1"), json!(1));
    assert_eq!(value(&r, "typeof (globalThis as any).leak"), json!("undefined"));
}

#[test]
fn bad_profiles_are_refused() {
    let f = |_: &crate::Call<'_>, _: &[Json]| Ok(Json::Null);
    assert!(TsRuntime::new(TsProfile::new(limits()).function("Math.sin", f)).is_err());
    assert!(TsRuntime::new(TsProfile::new(limits()).function("a..b", f)).is_err());
    assert!(TsRuntime::new(TsProfile::new(limits()).function("__sc_host", f)).is_err());
    assert!(TsRuntime::new(TsProfile::new(limits()).function("x", f).function("x", f)).is_err());
    assert!(TsRuntime::new(TsProfile::new(TsLimits { operations: 0, ..limits() })).is_err());
}

#[test]
fn a_host_function_knows_the_script_line_that_called_it() {
    let p = TsProfile::new(limits())
        .function("where", |call, _| Ok(json!(call.position.map(|(l, c)| [l, c]))))
        .prelude("verbs.ts", "function viaPrelude(): unknown { return where() }\nconst atLoad = where();\n");
    let r = rt(p);
    assert_eq!(value(&r, "const a: number = 1;\n  where()"), json!([2, 3]));
    // Through a prelude function, the script's own call site.
    assert_eq!(value(&r, "\n\nviaPrelude()"), json!([3, 1]));
    assert_eq!(value(&r, "atLoad"), Json::Null);
}

#[test]
fn review_cases_strip_and_report_as_written() {
    let r = plain();
    // `**` would run the platform's pow: refused, with what to write instead.
    match error(&r, "const a = 2;\nconst b = a ** 0.5;") {
        ScriptError::Compile { line: Some(2), message, .. } => assert!(message.contains("Math.pow"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(error(&r, "let x = 2; x **= 3"), ScriptError::Compile { .. }));
    // Brackets nested past the limit are refused before the parser can recurse on them.
    let deep = format!("{}1{}", "(".repeat(super::strip::MAX_NESTING + 1), ")".repeat(super::strip::MAX_NESTING + 1));
    assert!(matches!(error(&r, &deep), ScriptError::Compile { line: Some(1), .. }));
    assert_eq!(value(&r, &format!("{}1{}", "(".repeat(100), ")".repeat(100))), json!(1));
    // A modifier after a wide separator, and a removed overload whose name is not ASCII.
    assert_eq!(value(&r, "class C { public\u{3000}readonly x: number = 1 }\nnew C().x"), json!(1));
    assert_eq!(value(&r, "class C {\n  \u{e9}(x: number): number;\n  \u{e9}(x: number): number { return x }\n}\nnew C().\u{e9}(3)"), json!(3));
    // Lines end at CR and U+2028 too, in the stripper's errors and the engine's.
    match error(&r, "const a = 1;\rconst b = ;") {
        ScriptError::Compile { line: Some(2), .. } => {}
        other => panic!("{other:?}"),
    }
    match error(&r, "type T =\u{2028} number;\nthrow new Error('x')") {
        ScriptError::Runtime { line: Some(3), .. } => {}
        other => panic!("{other:?}"),
    }
    // A thrown "out of memory" is the script's own error, not the engine's limit.
    assert!(matches!(error(&r, "throw new Error('out of memory')"), ScriptError::Runtime { .. }));
    // A value deeper than JSON crosses is a limit, not an internal error.
    assert!(matches!(error(&r, "let x: unknown = 0; for (let i = 0; i < 130; i++) x = [x]; x"), ScriptError::Limit { limit: Limit::ValueDepth, .. }));
    // A runaway `toJSON` is the operation limit.
    assert_eq!(limit_of(error(&r, "({ toJSON() { for (;;) {} } })")), Limit::Operations);
}

#[test]
fn a_prelude_named_like_the_script_is_not_the_script() {
    let p = TsProfile::new(limits())
        .function("where", |call, _| Ok(json!(call.position.map(|(l, c)| [l, c]))))
        .prelude("prelude-script.ts", "const atLoad = where();\n");
    let r = rt(p);
    assert_eq!(value(&r, "atLoad"), Json::Null);
}

#[test]
fn reserved_words_and_date_cannot_be_function_roots() {
    let f = |_: &crate::Call<'_>, _: &[Json]| Ok(Json::Null);
    assert!(TsRuntime::new(TsProfile::new(limits()).function("if", f)).is_err());
    assert!(TsRuntime::new(TsProfile::new(limits()).function("Date.now", f)).is_err());
    assert!(TsRuntime::new(TsProfile::new(limits()).function("solid.if", f)).is_ok());
}

#[test]
fn no_global_can_tell_time_or_the_collector() {
    let r = plain();
    for name in [
        "Date",
        "performance",
        "WeakRef",
        "FinalizationRegistry",
        "Atomics",
        "SharedArrayBuffer",
        "setTimeout",
        "setInterval",
        "queueMicrotask",
        "require",
        "process",
        "std",
        "os",
        "fetch",
        "gc",
    ] {
        assert_eq!(value(&r, &format!("typeof {name}")), json!("undefined"), "{name}");
        assert_eq!(value(&r, &format!("Object.getOwnPropertyNames(globalThis).includes('{name}')")), json!(false), "{name}");
    }
    assert_eq!(value(&r, "typeof Math.random"), json!("undefined"));
    // Every global that is left, so an engine update that adds one fails here and gets looked at.
    let globals = value(&r, "Object.getOwnPropertyNames(globalThis).sort()");
    let allowed = [
        "AggregateError",
        "Array",
        "ArrayBuffer",
        "BigInt",
        "BigInt64Array",
        "BigUint64Array",
        "Boolean",
        "CallSite",
        "DOMException",
        "DataView",
        "Error",
        "EvalError",
        "Float16Array",
        "Float32Array",
        "Float64Array",
        "Infinity",
        "Int16Array",
        "Int32Array",
        "Int8Array",
        "InternalError",
        "Iterator",
        "JSON",
        "Map",
        "Math",
        "NaN",
        "Number",
        "Object",
        "Promise",
        "Proxy",
        "RangeError",
        "ReferenceError",
        "Reflect",
        "RegExp",
        "Set",
        "String",
        "SuppressedError",
        "Symbol",
        "SyntaxError",
        "TypeError",
        "URIError",
        "Uint16Array",
        "Uint32Array",
        "Uint8Array",
        "Uint8ClampedArray",
        "WeakMap",
        "WeakSet",
        "atob",
        "btoa",
        "console",
        "decodeURI",
        "decodeURIComponent",
        "encodeURI",
        "encodeURIComponent",
        "escape",
        "globalThis",
        "isFinite",
        "isNaN",
        "parseFloat",
        "parseInt",
        "print",
        "undefined",
        "unescape",
        "DisposableStack",
        "AsyncDisposableStack",
        "Iterator",
    ];
    let unknown: Vec<&str> = globals.as_array().into_iter().flatten().filter_map(Json::as_str).filter(|g| !allowed.contains(g)).collect();
    assert!(unknown.is_empty(), "globals nobody looked at: {unknown:?} (of {globals})");
}

#[test]
fn no_code_from_strings() {
    let r = plain();
    assert_eq!(value(&r, "[typeof eval, typeof Function]"), json!(["undefined", "undefined"]));
    for src in [
        "eval('2 ** 3')",
        "(0, globalThis as any).eval('2 ** 3')",
        "new (globalThis as any).Function('return 2 ** 3')()",
        "(function () {}).constructor('return 2 ** 3')()",
        "Object.getPrototypeOf(function () {}).constructor('return 2 ** 3')()",
        "(function* () {}).constructor('yield 2 ** 3')().next().value",
        "(async function () {}).constructor('return 2 ** 3')",
        "(async function* () {}).constructor('yield 2 ** 3')",
        "((() => 0) as any).constructor('return 2 ** 3')()",
        "Reflect.construct((function () {}).constructor, ['return 2 ** 3'])()",
    ] {
        match error(&r, src) {
            ScriptError::Runtime { message, .. } => {
                assert!(
                    message.contains("code from strings") || message.contains("not defined") || message.contains("not a function"),
                    "{src}: {message}"
                )
            }
            other => panic!("{src}: {other:?}"),
        }
    }
    // A refused constructor stays refused: it can't be put back.
    match error(&r, "'use strict'; Object.defineProperty(Object.getPrototypeOf(function () {}), 'constructor', { value: 1 })") {
        ScriptError::Runtime { message, .. } => assert!(message.contains("TypeError"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn imports_are_refused_at_their_line() {
    let r = plain();
    for (src, line) in [
        ("import * as fs from 'fs';\n1", 1),
        ("import { readFileSync } from 'fs';\n1", 1),
        ("import fs from 'fs';\n1", 1),
        ("import 'side-effect';\n1", 1),
        ("const a = 1;\nimport('x')", 2),
        ("const a = 1;\nconst p = (globalThis as any).f ?? import('fs');", 2),
        ("async function f() { return await import('fs') }\nf()", 1),
    ] {
        match error(&r, src) {
            ScriptError::Compile { line: Some(l), message, .. } => {
                assert_eq!(l, line, "{src}");
                assert!(message.contains("can't import modules"), "{src}: {message}");
            }
            other => panic!("{src}: {other:?}"),
        }
    }
    // A type-only import names nothing at run time: it is blanked, not refused.
    assert_eq!(value(&r, "import type { A } from './a';\nimport { type B } from './b';\n1"), json!(1));
}

#[test]
fn re_exports_are_refused_at_their_line_like_imports() {
    let r = plain();
    for (src, line) in [
        ("export * from 'fs';\n1", 1),
        ("const a = 1;\nexport * as fs from 'fs';", 2),
        ("export { readFileSync } from 'fs';\n1", 1),
        ("export { default } from 'x';\n1", 1),
        ("export { type A, b } from './m';\n1", 1),
        ("export {} from 'side-effect';\n1", 1),
        ("const a = 1;\nconst u = import.meta.url;", 2),
        ("function f() { return import.meta }\nf()", 1),
    ] {
        match error(&r, src) {
            ScriptError::Compile { line: Some(l), message, .. } => {
                assert_eq!(l, line, "{src}");
                assert!(message.contains("can't import modules"), "{src}: {message}");
            }
            other => panic!("{src}: {other:?}"),
        }
    }
    // `new.target` is not `import.meta`.
    assert_eq!(value(&r, "function F(this: any) { return new.target === undefined }\nF()"), json!(true));
    // Type-only re-exports name nothing at run time: removed whole, not refused.
    assert_eq!(value(&r, "export type { A } from './a';\nexport type * from './b';\nexport { type C } from './c';\n1"), json!(1));
}
