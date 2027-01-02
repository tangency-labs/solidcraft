//! The TypeScript runtime's sandbox, limits and errors, including the code-mode evaluation's probes
//! (runaway loop, deep recursion, one huge allocation) as tests.
// These run scripts, so only where QuickJS is built (see mod.rs).
#![cfg(not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd")))]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{Value as Json, json};

use super::*;
use crate::{CancelReason, HostError, Limit, Run, ScriptError};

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

/// A number JSON cannot hold is refused at the call, also when it is boxed (`new Number(NaN)`, which
/// JSON writes as null after the check has passed it by) and when the profile has a function named
/// `isFinite` (which replaces the global the check once called, and so called itself).
#[test]
fn a_non_finite_number_is_refused_boxed_or_with_a_host_function_named_is_finite() {
    let r = rt(TsProfile::new(limits())
        .function("sink", |_, args| Ok(Json::Array(args.to_vec())))
        .function("isFinite", |_, args| Ok(Json::Array(args.to_vec()))));
    let refused = |src: &str| match error(&r, src) {
        ScriptError::Runtime { message, .. } => message,
        other => panic!("{src}: {other:?}"),
    };
    assert!(refused("sink({ a: new Number(NaN) })").contains("sink: `a` is NaN"));
    assert!(refused("sink({ a: new Number(-Infinity) })").contains("sink: `a` is -Infinity"));
    assert!(refused("sink({ a: NaN })").contains("sink: `a` is NaN"));
    // Finite numbers, boxed or not, still go through as numbers, and the host's own `isFinite` is reached once.
    assert_eq!(value(&r, "sink({ a: new Number(7), b: 1.5 })"), json!([{"a": 7, "b": 1.5}]));
    assert_eq!(value(&r, "isFinite(5)"), json!([5]));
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
fn async_functions_and_then_callbacks_run_and_their_failures_fail_the_run() {
    let (r, calls) = cad();
    value(&r, "async function main() { await 1; solid.box({ length: 2 }); }\nmain();");
    value(&r, "Promise.resolve().then(() => { solid.box({ length: 2 }); }); 1");
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    // A promise as the last expression is what it resolves to.
    assert_eq!(value(&r, "async function main() { await 1; return 7; }\nmain()"), json!(7));
    // A rejection the script handles is its own business.
    assert_eq!(value(&r, "async function f() { throw new Error('no'); }\nf().catch(() => 1)"), json!(1));
    assert_eq!(value(&r, "const p = Promise.reject(new Error('no'));\np.catch(() => {});\n2"), json!(2));
    // One nobody handles fails the run, at its line, whether or not the script's value is that promise.
    for src in
        ["async function f() {\n  throw new Error('boom');\n}\nf();\n'done'", "1;\nPromise.resolve().then(() => { throw new Error('boom'); });"]
    {
        match error(&r, src) {
            ScriptError::Runtime { line, message, .. } => {
                assert_eq!(line, Some(2), "{src}");
                assert!(message.contains("boom"), "{message}");
            }
            other => panic!("{src}: {other:?}"),
        }
    }
    match error(&r, "const main = async () => {\n  await null;\n  solid.box({});\n};\nmain();") {
        ScriptError::Command { line, command, .. } => assert_eq!((line, command.as_str()), (Some(3), "solid.box")),
        other => panic!("{other:?}"),
    }
    match error(&r, "Promise.reject(null); 1") {
        ScriptError::Runtime { message, .. } => assert!(message.contains("null"), "{message}"),
        other => panic!("{other:?}"),
    }
    // `reject` under another name.
    match error(&r, "new Promise((ok, fail) => fail(null)); 1") {
        ScriptError::Runtime { message, .. } => assert!(message.contains("null"), "{message}"),
        other => panic!("{other:?}"),
    }
    // One more than are kept, and the kept ones handled afterwards: the extra one still fails.
    let many = "const all = [];\nfor (let i = 0; i <= 10000; i++) all.push(Promise.reject(new Error('x')));\n\
                all.slice(0, 10000).reverse().forEach((p) => p.catch(() => {}));\n1";
    match error(&r, many) {
        ScriptError::Runtime { message, .. } => assert!(message.contains("10000 rejected"), "{message}"),
        other => panic!("{other:?}"),
    }
    // A rejection still kept when something else ends the run goes with the run.
    match error(&r, "Promise.reject(new Error('first'));\nthrow new Error('second');") {
        ScriptError::Runtime { message, .. } => assert!(message.contains("second"), "{message}"),
        other => panic!("{other:?}"),
    }
    match error(&r, "new Promise(() => {})") {
        ScriptError::Runtime { message, .. } => assert!(message.contains("never settles"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn promise_jobs_stay_within_the_limits() {
    let (r, _) = cad();
    assert_eq!(limit_of(error(&r, "function again() { Promise.resolve().then(again); }\nagain()")), Limit::Operations);
    assert_eq!(limit_of(error(&r, "async function f() { await 1; for (;;) {} }\nf()")), Limit::Operations);
    assert!(matches!(error(&r, "async function f() { await 1; refuse(); }\nf().catch(() => 1)"), ScriptError::Refused { .. }));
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

/// Small objects fill the heap to its last bytes. The engine then has no room for its "out of memory"
/// error and throws null in its place, which is no mistake of the script (#40535).
#[test]
fn a_heap_full_of_small_objects_is_the_memory_limit() {
    let r = plain();
    for src in [
        "let p: any = null; for (;;) p = { p }",
        // What a function held is free again when its error is read.
        "function fill() { let p: any = null; for (;;) p = { p } } fill()",
        "let p: any = null; for (let i = 0; ; i++) { if (i < 0) throw new Error('negative'); p = { p } }",
    ] {
        assert_eq!(limit_of(error(&r, src)), Limit::Memory, "{src}");
    }
    // A null the script throws itself stays one.
    for src in ["throw null", "const nothing: any = null; if (nothing === null) throw nothing"] {
        match error(&r, src) {
            ScriptError::Runtime { message, .. } => assert!(message.contains("uncaught thrown value null"), "{src}: {message}"),
            other => panic!("{src}: {other:?}"),
        }
    }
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

/// What a run printed before it was ended (the wall time, Stop, the output limit, its own throw)
/// is left where the host asked for it, never more than the output limit.
/// JSON writes an error as `{}`, NaN as `null` and a function as nothing, and refuses a BigInt:
/// none of that tells a script's author what they printed.
#[test]
fn printing_says_what_json_would_hide() {
    let (r, _) = cad();
    let out = |src: &str| match r.run(src, &Run::new()) {
        Ok(o) => o.output,
        Err(e) => panic!("{src}\nfailed: {e}"),
    };
    assert_eq!(
        out("console.log(new Error('boom'), [new RangeError('far')], { why: new TypeError('no') })"),
        "Error: boom [\"RangeError: far\"] {\"why\":\"TypeError: no\"}\n"
    );
    let caught = out("try { solid.box({}) } catch (e) { console.log(e) }");
    assert!(caught.starts_with("CommandError: solid.box") && caught.contains("positive length"), "{caught}");
    assert_eq!(out("console.log(NaN, -Infinity, [1 / 0], 10n, { big: 2n })"), "NaN -Infinity [\"Infinity\"] 10 {\"big\":\"2\"}\n");
    assert_eq!(out("console.log(() => 1, Symbol('s'), undefined, null, { a: 1 })"), "[function] Symbol(s) undefined null {\"a\":1}\n");
    // What printed before still prints: a proxy that refuses to say its prototype, and a `toJSON`
    // that gives nothing on an object with no words of its own.
    let odd = "const p = new Proxy({ a: 1 }, { getPrototypeOf() { throw new Error('no'); } });\n\
               const bare = Object.create(null);\nbare.toJSON = () => undefined;\nconsole.log(p, bare)";
    assert_eq!(out(odd), "{\"a\":1} undefined\n");
}

#[test]
fn a_run_that_is_ended_leaves_what_it_printed() {
    let r = rt(TsProfile::new(TsLimits { wall_ms: 50, output_bytes: 64, ..limits() }));
    let kept = |source: &str, run: Run| {
        let kept = Arc::new(std::sync::Mutex::new(String::new()));
        let e = r.run(source, &run.keep_failed_output(kept.clone())).err();
        let text = crate::run::lock(&kept).clone();
        (e, text)
    };
    let still = || Run::new().clock_ms(|| 0);
    let tick = AtomicU64::new(0);
    let (e, text) = kept("console.log('pair 1'); for (;;) {}", Run::new().clock_ms(move || tick.fetch_add(10, Ordering::Relaxed)));
    assert_eq!((e, text.as_str()), (Some(ScriptError::Cancelled { reason: CancelReason::Deadline { ms: 50 } }), "pair 1\n"));
    // Stop pressed a few checks in, once the script has printed: one there from the start ends it before.
    let checks = AtomicU64::new(0);
    let stop = move || checks.fetch_add(1, Ordering::Relaxed) >= 5;
    let (e, text) = kept("console.log('pair 1'); for (;;) {}", still().stop_when(stop));
    assert_eq!((e, text.as_str()), (Some(ScriptError::Cancelled { reason: CancelReason::Stop }), "pair 1\n"));
    let (e, text) = kept("for (;;) console.log('0123456789')", still());
    assert_eq!((e.map(limit_of), text), (Some(Limit::Output), "0123456789\n".repeat(5)));
    let (e, text) = kept("console.log('pair 1'); throw new Error('stop')", still());
    assert!(matches!(e, Some(ScriptError::Runtime { .. })) && text == "pair 1\n", "{e:?} {text}");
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
fn stripping_optional_markers_skips_spaces_and_comments() {
    let r = plain();
    for src in [
        "function f(x ?) { return x } f(7)",
        "function f(x? /*c*/: number) { return x } f(7)",
        "class C { x ?; y ? /*c*/: number = 7 } new C().y",
        "class C { f /* ? */ ? /*c*/() { return 7 } } new C().f()",
        "class C { ['x'] ?; ['f'] ?() { return 7 } } new C().f()",
    ] {
        assert_eq!(value(&r, src), json!(7));
    }
}

#[test]
fn stripping_this_takes_the_comma_after_a_comment() {
    let r = plain();
    assert_eq!(value(&r, "function f(this: void /*,*/, n: number) { return n } f(7)"), json!(7));
    assert_eq!(value(&r, "function f(this: void // ,\n, n: number) { return n } f(7)"), json!(7));
}

#[test]
fn stripping_type_specifiers_keeps_the_value_and_its_offset() {
    // Scripts do not load modules. Check a mixed export in the stripped source.
    let src = "const b = 7; export { type A /*,*/, b };";
    let js = strip(src).unwrap();
    assert_eq!(js.split_whitespace().collect::<String>(), "constb=7;export{b};");
    assert_eq!(js.rfind("b };"), src.rfind("b };"));
    assert_eq!(value(&plain(), "import {type A /*,*/, type B} from 'm'; 7"), json!(7));
    assert!(strip("import {type A /*,*/, b} from 'm'").unwrap_err().message.contains("can't import"));
}

#[test]
fn stripping_a_multiline_return_type_keeps_the_arrow_and_body_in_place() {
    let r = plain();
    for br in ["\n", "\r", "\r\n", "\u{2028}", "\u{2029}"] {
        let src = format!("const f = (x: number):{br} number => x + 1; f(6)");
        let js = strip(&src).unwrap();
        assert_eq!(js.find(br), src.find(br));
        assert_eq!(js.find("=> x + 1"), src.find("=> x + 1"));
        assert_eq!(value(&r, &src), json!(7));
    }
    assert_eq!(value(&r, "const f = () /*\n*/: number => 7; f()"), json!(7));
    // There is room for ')' and one three-byte space in the two UTF-16 units of 'éé'.
    let wide = "const f = ():\néé=>7; f()";
    let js = strip(wide).unwrap();
    assert_eq!(js.find("=>7"), wide.find("=>7"));
    assert_eq!(js.encode_utf16().count(), wide.encode_utf16().count());
    assert_eq!(value(&r, wide), json!(7));
    // A single wide character leaves no room for padding in UTF-16. QuickJS counts bytes.
    let profile = TsProfile::new(limits()).function("where", |call, _| Ok(json!(call.position.map(|(l, c)| [l, c]))));
    let src = "const f = ():\n数=>where(); f()";
    assert_eq!(value(&rt(profile), src), json!([2, 6]));
}

#[test]
fn stripping_implements_ignores_the_word_in_comments() {
    let src = "class C /* implements */ implements /* implements */ I {} new C() instanceof C";
    assert_eq!(value(&plain(), src), json!(true));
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
