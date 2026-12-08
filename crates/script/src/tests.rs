//! The sandbox: each limit, Stop, the deadline, the det maths, host functions, and hostile scripts.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{Value as Json, json};

use crate::{CancelReason, HostError, Limit, Limits, Maths, Profile, Run, Runtime, ScriptError};

fn std_maths() -> Maths {
    Maths {
        sin: f64::sin,
        cos: f64::cos,
        tan: f64::tan,
        asin: f64::asin,
        acos: f64::acos,
        atan: f64::atan,
        atan2: f64::atan2,
        sinh: f64::sinh,
        cosh: f64::cosh,
        tanh: f64::tanh,
        asinh: f64::asinh,
        acosh: f64::acosh,
        atanh: f64::atanh,
        exp: f64::exp,
        ln: f64::ln,
        log10: f64::log10,
        log: f64::log,
        powf: f64::powf,
        powi: f64::powi,
        cbrt: f64::cbrt,
        hypot: f64::hypot,
    }
}

/// A run on a clock that never moves: only the deadline tests let time pass, so a busy machine
/// can't turn another limit into a deadline.
fn quiet() -> Run {
    Run::new().clock_ms(|| 0)
}

fn runtime() -> Runtime {
    Runtime::new(Profile::new(Limits::generator()).maths(std_maths())).unwrap()
}

fn run(src: &str) -> Result<Json, ScriptError> {
    runtime().run(src, &quiet()).map(|o| o.value)
}

fn limit_of(r: Result<Json, ScriptError>) -> Limit {
    match r {
        Err(ScriptError::Limit { limit, .. }) => limit,
        other => panic!("expected a limit, got {other:?}"),
    }
}

/// Run `f` on a thread with a `kib` KiB stack, as the wasm stack and a worker thread have.
fn on_stack<T: Send + 'static>(kib: usize, f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(kib * 1024).spawn(f).unwrap().join().unwrap()
}

#[test]
fn a_script_returns_its_value_and_its_output() {
    let o = runtime().run("let x = 6 * 7; print(`x is ${x}`); debug(\"d\"); #{ x: x, list: [1, 2.5, \"a\", true, ()] }", &quiet()).unwrap();
    assert_eq!(o.value, json!({"x": 42, "list": [1, 2.5, "a", true, null]}));
    assert_eq!(o.output, "x is 42\n[line 1] \"d\"\n");
}

#[test]
fn python_like_helpers_and_closures_work() {
    assert_eq!(run("[1, 2, 3, 4].filter(|x| x > 2)").unwrap(), json!([3, 4]));
    assert_eq!(run("sum([1, 2, 3])").unwrap(), json!(6));
    assert_eq!(run("sum([1, 2.5])").unwrap(), json!(3.5));
    assert_eq!(run("max(3, 4.5)").unwrap(), json!(4.5));
    assert_eq!(run("min([4, 2, 9])").unwrap(), json!(2));
    assert_eq!(run("round(2.345, 2)").unwrap(), json!(2.35));
    assert_eq!(run("abs(-3)").unwrap(), json!(3));
    assert_eq!(run("len([1, 2, 3])").unwrap(), json!(3));
    assert_eq!(run("let s = 0; for i in range(0, 5) { s += i; } s").unwrap(), json!(10));
    assert_eq!(run("1 + 2.5").unwrap(), json!(3.5));
    assert_eq!(run("7 / 2").unwrap(), json!(3));
    assert_eq!(run("2 ** 10").unwrap(), json!(1024));
    assert_eq!(run("sqrt(16)").unwrap(), json!(4.0));
    assert_eq!(run("let i = 3; -i").unwrap(), json!(-3));
    assert_eq!(run("let x = 1.5; -x + +x").unwrap(), json!(0.0));
    assert_eq!(run("let b = true; !b").unwrap(), json!(false));
    assert_eq!(run("let i = -9223372036854775807 - 1; let r = (); try { r = -i; } catch { r = \"overflow\"; } r").unwrap(), json!("overflow"));
}

#[test]
fn an_endless_loop_stops_at_the_operation_limit_and_try_cannot_catch_it() {
    assert_eq!(limit_of(run("loop { }")), Limit::Operations);
    assert_eq!(limit_of(run("try { loop { } } catch { 1 }")), Limit::Operations);
}

#[test]
fn deep_recursion_stops_at_the_call_depth() {
    assert_eq!(limit_of(run("fn f(n) { f(n + 1) } f(0)")), Limit::CallDepth);
    assert_eq!(limit_of(run("fn f(n) { try { f(n + 1) } catch { 0 } } f(0)")), Limit::CallDepth);
}

#[test]
fn big_strings_arrays_and_maps_stop_at_their_limits() {
    assert_eq!(limit_of(run("let s = \"x\"; loop { s += s; }")), Limit::StringSize);
    assert_eq!(limit_of(run("let a = []; loop { a.push(1); }")), Limit::ArraySize);
    assert_eq!(limit_of(run("let m = #{}; for i in range(0, 300) { m[`k${i}`] = i; }")), Limit::MapSize);
    // The totals count every level: small arrays inside each other still add up.
    assert_eq!(limit_of(run("let a = []; loop { a.push([1, 2, 3]); }")), Limit::ArraySize);
}

#[test]
fn too_many_variables_stop_at_the_limit() {
    let src = (0..300).map(|i| format!("let v{i} = {i};")).collect::<String>();
    assert_eq!(limit_of(run(&src)), Limit::Variables);
}

#[test]
fn a_script_over_the_source_size_is_refused_before_it_parses() {
    let src = format!("// {}\n1", "x".repeat(40 * 1024));
    assert_eq!(limit_of(run(&src)), Limit::SourceSize);
}

#[test]
fn print_output_stops_at_the_output_limit() {
    assert_eq!(limit_of(run("loop { print(\"0123456789\"); }")), Limit::Output);
    // Over on the very last statement still counts.
    let src = "let s = \"\"; for i in range(0, 4000) { s += \"y\"; } print(s); print(s); print(s); print(s); print(s);";
    assert_eq!(limit_of(run(src)), Limit::Output);
}

#[test]
fn deep_expressions_are_a_compile_error_not_a_stack_overflow() {
    let src = format!("{}1{}", "(".repeat(5000), ")".repeat(5000));
    let r = on_stack(1024, move || run(&src));
    assert!(matches!(r, Err(ScriptError::Compile { .. })), "{r:?}");
    let src = format!("{}1{}", "[".repeat(5000), "]".repeat(5000));
    let r = on_stack(1024, move || run(&src));
    assert!(matches!(r, Err(ScriptError::Compile { .. })), "{r:?}");
    let src = format!("{}1", "-".repeat(5000));
    let r = on_stack(1024, move || run(&src));
    assert!(matches!(r, Err(ScriptError::Compile { .. }) | Ok(_)), "{r:?}");
    if let Ok(v) = r {
        assert!(v == json!(1) || v == json!(-1), "{v}");
    }
}

/// The deepest script and value the ceilings allow must run on a 1 MiB stack (the wasm stack;
/// desktop workers have more). A variable holds at most `value_depth` levels; one expression can
/// wrap that in up to `expression_depth` more, and that value is printed, compared, copied and dropped.
#[test]
fn deepest_script_and_value_fit_on_a_small_stack() {
    let c = crate::CEILING;
    let mut limits = Limits::generator();
    limits.call_depth = c.call_depth;
    limits.expression_depth = c.expression_depth;
    limits.function_expression_depth = c.function_expression_depth;
    limits.value_depth = c.value_depth;
    limits.operations = 10_000_000;
    limits.output_bytes = 1024 * 1024;
    let rt = Arc::new(Runtime::new(Profile::new(limits)).unwrap());
    // The deepest one expression may wrap a value (each bracket costs about three levels of
    // expression depth): one bracket more does not parse, checked below.
    let wrap = 20;
    let (open, close) = ("[".repeat(wrap), "]".repeat(wrap));
    let value = format!(
        "let a = []; for i in range(1, {d}) {{ a = [a]; }} let m = #{{}}; for i in range(1, {d}) {{ m = #{{ m: m }}; }} \
         print({open}a{close}); debug({open}m{close}); let t = `${{{inner}a{inner_close}}}`; let same = {open}a{close} == {open}a{close}; \
         let copy = [{inner}a{inner_close}, {inner}m{inner_close}]; same",
        d = c.value_depth,
        inner = "[".repeat(wrap - 6),
        inner_close = "]".repeat(wrap - 6),
    );
    let over = "let a = []; for i in range(0, 1000) { a = [a]; } 1".to_owned();
    let call_depth = c.call_depth - 1;
    let parens = 11;
    let expr = format!("{}n{}", "(".repeat(parens), ")".repeat(parens));
    let calls = format!("fn f(n) {{ if n <= 0 {{ 0 }} else {{ 1 + f({expr} - 1) }} }} f({call_depth})");
    let wider = format!("let a = []; print({}a{});", "[".repeat(wrap + 1), "]".repeat(wrap + 1));
    let p = parens + 1;
    let deeper = format!("fn f(n) {{ if n <= 0 {{ 0 }} else {{ 1 + f({}n{} - 1) }} }} f(1)", "(".repeat(p), ")".repeat(p));
    let (value, over, calls, wider, deeper) = on_stack(1024, move || {
        let r = |src: &str| rt.run(src, &quiet()).map(|o| o.value);
        (r(&value), r(&over), r(&calls), r(&wider), r(&deeper))
    });
    assert!(matches!(wider, Err(ScriptError::Compile { .. })), "{wider:?}");
    assert!(matches!(deeper, Err(ScriptError::Compile { .. })), "{deeper:?}");
    assert_eq!(value, Ok(json!(true)));
    assert_eq!(limit_of(over), Limit::ValueDepth);
    assert_eq!(calls, Ok(json!(call_depth)));
}

#[test]
fn nesting_stops_at_the_value_depth_inside_the_script() {
    assert_eq!(limit_of(run("let a = []; loop { a = [a]; }")), Limit::ValueDepth);
    assert_eq!(limit_of(run("let m = #{}; loop { m = #{ m: m }; }")), Limit::ValueDepth);
    assert_eq!(limit_of(run("let a = []; loop { let b = [a]; a = b; }")), Limit::ValueDepth);
    assert_eq!(limit_of(run("fn f(x) { f([x]) } f(1)")), Limit::CallDepth);
    assert_eq!(limit_of(run("let a = []; let grow = || { a = [a]; }; loop { grow.call(); }")), Limit::ValueDepth);
    assert_eq!(limit_of(run("let a = []; for i in range(0, 100) { a = [a]; } 1")), Limit::ValueDepth);
    assert!(matches!(run("fn f() { this }"), Err(ScriptError::Compile { .. })));
}

#[test]
fn a_value_nested_deeper_than_the_limit_cannot_leave_the_script() {
    let r = run("let a = 1; for i in range(0, 20) { a = [a]; } a");
    assert_eq!(limit_of(r), Limit::ValueDepth);
}

#[test]
fn sleep_throws_instead_of_blocking() {
    match run("sleep(10)") {
        Err(ScriptError::Runtime { message, .. }) => assert!(message.contains("sleep is not available"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(run("sleep(1.5)"), Err(ScriptError::Runtime { .. })));
}

#[test]
fn exit_ends_the_run_with_its_value() {
    assert_eq!(run("exit(42); 1").unwrap(), json!(42));
    assert_eq!(run("fn f() { exit(#{ a: 1 }) } f(); 2").unwrap(), json!({"a": 1}));
}

#[test]
fn import_and_eval_do_not_exist() {
    match run("import \"std\" as s; 1") {
        Err(ScriptError::Compile { message, line, .. }) => {
            assert!(message.contains("`import` is not available"), "{message}");
            assert_eq!(line, Some(1));
        }
        other => panic!("{other:?}"),
    }
    match run("eval(\"1 + 1\")") {
        Err(ScriptError::Compile { message, .. }) => assert!(message.contains("`eval` is not available"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn stop_ends_the_run_and_try_cannot_catch_it() {
    let rt = runtime();
    let stop = Arc::new(AtomicBool::new(true));
    let s = stop.clone();
    let r = rt.run("try { loop { } } catch { 1 }", &quiet().stop_when(move || s.load(Ordering::Relaxed)));
    assert_eq!(r, Err(ScriptError::Cancelled { reason: CancelReason::Stop }));
    // The runtime is ready for the next run.
    stop.store(false, Ordering::Relaxed);
    assert_eq!(rt.run("1", &quiet()).unwrap().value, json!(1));
}

#[test]
fn the_deadline_ends_a_run_on_the_hosts_clock() {
    let mut limits = Limits::generator();
    limits.operations = 100_000_000;
    let rt = Runtime::new(Profile::new(limits)).unwrap();
    let now = Arc::new(AtomicU64::new(0));
    let n = now.clone();
    let r = rt.run("loop { }", &quiet().clock_ms(move || n.fetch_add(5, Ordering::Relaxed)));
    assert_eq!(r, Err(ScriptError::Cancelled { reason: CancelReason::Deadline { ms: 100 } }));
}

#[test]
fn time_inside_a_host_call_counts_toward_the_deadline() {
    let now = Arc::new(AtomicU64::new(0));
    let n = now.clone();
    let rt = Runtime::new(Profile::new(Limits::generator()).function("slow", 0, move |_, _| {
        n.fetch_add(1000, Ordering::Relaxed);
        Ok(Json::Null)
    }))
    .unwrap();
    let n = now.clone();
    let r = rt.run("slow(); 1", &quiet().clock_ms(move || n.load(Ordering::Relaxed)));
    assert_eq!(r, Err(ScriptError::Cancelled { reason: CancelReason::Deadline { ms: 100 } }));
}

/// Maths that answer with markers, to prove which implementation a script reaches.
fn marker_maths() -> Maths {
    Maths { sin: |_| 42.0, powf: |_, _| 7.0, powi: |_, _| 8.0, ..std_maths() }
}

#[test]
fn transcendental_maths_and_float_power_come_from_the_host() {
    let rt = Runtime::new(Profile::new(Limits::generator()).maths(marker_maths())).unwrap();
    let v = |src: &str| rt.run(src, &quiet()).unwrap().value;
    assert_eq!(v("sin(1.0)"), json!(42.0));
    assert_eq!(v("sin(1)"), json!(42.0));
    assert_eq!(v("2.0 ** 0.5"), json!(7.0));
    assert_eq!(v("2 ** 0.5"), json!(7.0));
    assert_eq!(v("2.0 ** 3"), json!(8.0));
    assert_eq!(v("let x = 2.0; x **= 0.5; x"), json!(7.0));
    assert_eq!(v("let x = 2.0; x **= 2; x"), json!(8.0));
    assert_eq!(v("let x = 2.0; x.sin()"), json!(42.0));
    // Integer power stays exact.
    assert_eq!(v("3 ** 4"), json!(81));
}

#[test]
fn number_parsing_works_with_and_without_host_maths() {
    for profile in [Profile::new(Limits::generator()), Profile::new(Limits::generator()).maths(marker_maths())] {
        let rt = Runtime::new(profile).unwrap();
        for (src, expected) in [
            (r#"parse_int("42")"#, json!(42)),
            (r#"parse_int(" -7 ")"#, json!(-7)),
            (r#"parse_int(" ff ", 16)"#, json!(255)),
            (r#""12".parse_int()"#, json!(12)),
            (r#"let s = "ff"; s.parse_int(16)"#, json!(255)),
            (r#"parse_int("101", 2)"#, json!(5)),
            (r#"parse_int("z", 36)"#, json!(35)),
            (r#"parse_int("-9223372036854775808")"#, json!(i64::MIN)),
            (r#"parse_int("9223372036854775807")"#, json!(i64::MAX)),
            (r#"parse_float(" 1e3 ")"#, json!(1000.0)),
            (r#""1e3".parse_float()"#, json!(1000.0)),
            (r#"parse_int("+5")"#, json!(5)),
            (r#"let r = 0; try { r = parse_int("x"); } catch (e) { r = -1; } r"#, json!(-1)),
            (r#"let r = 0; try { r = parse_int("1", 37); } catch (e) { r = -2; } r"#, json!(-2)),
        ] {
            assert_eq!(rt.run(src, &quiet()).unwrap().value, expected, "{src}");
        }
        let value = rt.run(r#"parse_float("0.1")"#, &quiet()).unwrap().value;
        assert_eq!(value.as_f64().unwrap().to_bits(), 0x3fb9_9999_9999_999a);
        for src in [
            r#"parse_int("")"#,
            r#"parse_int("abc")"#,
            r#"parse_int("1", 1)"#,
            r#"parse_int("1", 37)"#,
            r#"parse_int("1", -9223372036854775808)"#,
            r#"parse_int("1", 9223372036854775807)"#,
            r#"parse_int("9999999999999999999999")"#,
            r#"parse_int("8000000000000000", 16)"#,
            r#"parse_int("0x10", 16)"#,
            r#"parse_int("1_000")"#,
            r#"parse_float("")"#,
            r#"parse_float("abc")"#,
            r#"parse_float("nan")"#,
            r#"parse_float("inf")"#,
            r#"parse_float("-inf")"#,
            r#"parse_float("1e999")"#,
        ] {
            assert!(matches!(rt.run(src, &quiet()), Err(ScriptError::Runtime { .. })), "{src}");
        }
        // Non-finite intermediates follow the existing float helpers; only crossing
        // the JSON boundary fails.
        assert_eq!(rt.run(r#"parse_float("nan").is_nan()"#, &quiet()).unwrap().value, json!(true));
        assert_eq!(rt.run(r#"parse_float("inf").is_infinite()"#, &quiet()).unwrap().value, json!(true));
    }
}

#[test]
fn without_host_maths_nothing_falls_back_to_libm() {
    let rt = Runtime::new(Profile::new(Limits::generator())).unwrap();
    assert!(matches!(rt.run("sin(1.0)", &quiet()), Err(ScriptError::Runtime { .. })));
    assert!(matches!(rt.run("2.0 ** 0.5", &quiet()), Err(ScriptError::Runtime { .. })));
    assert!(matches!(rt.run("let x = 2.0; x **= 0.5; x", &quiet()), Err(ScriptError::Runtime { .. })));
    assert_eq!(rt.run("2 ** 3", &quiet()).unwrap().value, json!(8));
}

#[test]
fn maths_gives_the_same_bits_every_run() {
    let rt = runtime();
    let src = "let s = 0.0; for i in range(1, 200) { s += sin(i * 0.1) * exp(-i / 50.0) + atan2(i, 3) ** 1.5; } s";
    let a = rt.run(src, &quiet()).unwrap().value;
    let b = rt.run(src, &quiet()).unwrap().value;
    assert_eq!(a.as_f64().map(f64::to_bits), b.as_f64().map(f64::to_bits));
}

fn generator_like() -> Runtime {
    Runtime::new(
        Profile::new(Limits::generator())
            .function("template", 0, |call, _| Ok(call.context.clone()))
            .function("table", 2, |_, args| match args {
                [Json::String(t), key] if t == "sizes" => Ok(json!({"key": key, "width": 15})),
                [Json::String(t), _] => Err(HostError::failed(format!("there is no table `{t}`"))),
                _ => Err(HostError::failed("table(name, key)")),
            })
            .function("refuse", 2, |_, args| match args {
                [Json::String(kind), Json::String(message)] => Err(HostError::Refused { kind: kind.clone(), message: message.clone() }),
                _ => Err(HostError::failed("refuse(kind, message)")),
            })
            .function("extrude", 1, |_, _| Err(HostError::Command { command: "solid.extrude".into(), error: json!({"code": "no_profile"}) }))
            .function("faces", 0, |_, _| Ok(Json::Array((0..5000).map(Json::from).collect()))),
    )
    .unwrap()
}

#[test]
fn compiled_functions_run_with_a_context_and_the_top_level_never_runs() {
    let rt = generator_like();
    let script =
        rt.compile("print(\"top\"); fn resolve(f) { #{ width: table(\"sizes\", f.size).width, t: template() } } fn describe(p) { `w${p}` }").unwrap();
    assert!(script.defines("resolve", 1));
    assert!(!script.defines("resolve", 2));
    let o = rt.call(&script, "resolve", &[json!({"size": 15})], &quiet().context(json!("MGN{size}"))).unwrap();
    assert_eq!(o.value, json!({"width": 15, "t": "MGN{size}"}));
    assert_eq!(o.output, "");
    match rt.call(&script, "nope", &[], &quiet()) {
        Err(ScriptError::Runtime { message, .. }) => {
            assert!(message.contains("defines no function `nope`") && message.contains("resolve(1)"), "{message}")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_refusal_ends_the_run_even_inside_try() {
    let rt = generator_like();
    let r = rt.run("try { refuse(\"not_modelled\", \"MGN15 with 3 blocks is not modelled\") } catch { 1 }", &quiet());
    assert_eq!(r, Err(ScriptError::Refused { kind: "not_modelled".into(), message: "MGN15 with 3 blocks is not modelled".into() }));
}

#[test]
fn a_host_failure_is_catchable_text_with_a_position() {
    let rt = generator_like();
    assert_eq!(rt.run("let r = (); try { table(\"nope\", 1) } catch (e) { r = e; } r", &quiet()).unwrap().value, json!("there is no table `nope`"));
    match rt.run("let x = 1;\n  table(\"nope\", 1)", &quiet()) {
        Err(ScriptError::Runtime { line, column, message }) => {
            assert_eq!((line, column), (Some(2), Some(3)));
            assert_eq!(message, "there is no table `nope`");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_failed_command_passes_its_own_error_on() {
    let rt = generator_like();
    match rt.run("let a = 1;\nextrude(#{ distance: 8 })", &quiet()) {
        Err(ScriptError::Command { line, command, error, .. }) => {
            assert_eq!(line, Some(2));
            assert_eq!(command, "solid.extrude");
            assert_eq!(error, json!({"code": "no_profile"}));
        }
        other => panic!("{other:?}"),
    }
    let caught = rt.run("let r = (); try { extrude(#{}) } catch (e) { r = e.error.code; } r", &quiet()).unwrap();
    assert_eq!(caught.value, json!("no_profile"));
}

#[test]
fn a_host_result_over_the_limits_names_the_call() {
    let rt = generator_like();
    assert_eq!(rt.run("faces()", &quiet()), Err(ScriptError::Limit { limit: Limit::ArraySize, value: 1024, call: Some("faces".into()) }));
}

#[test]
fn host_calls_stop_at_their_limit() {
    let rt = generator_like();
    assert_eq!(limit_of(rt.run("loop { try { template() } catch { } }", &quiet()).map(|o| o.value)), Limit::HostCalls);
}

#[test]
fn a_panic_in_a_host_function_is_an_internal_error() {
    let rt = Runtime::new(Profile::new(Limits::generator()).function("boom", 0, |_, _| panic!("host bug"))).unwrap();
    match rt.run("boom()", &quiet()) {
        Err(ScriptError::Internal { message }) => assert!(message.contains("host bug")),
        other => panic!("{other:?}"),
    }
    assert_eq!(rt.run("1", &quiet()).unwrap().value, json!(1));
}

#[test]
fn an_unknown_function_names_the_closest_ones() {
    match run("sqr(2.0)") {
        Err(ScriptError::Runtime { message, line, .. }) => {
            assert!(message.contains("`sqrt`"), "{message}");
            assert_eq!(line, Some(1));
        }
        other => panic!("{other:?}"),
    }
    match generator_like().run("tabel(\"sizes\", 1)", &quiet()) {
        Err(ScriptError::Runtime { message, .. }) => assert!(message.contains("`table`"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_undefined_variable_is_a_compile_error_with_its_position() {
    match run("let width = 1;\nwidht + 1") {
        Err(ScriptError::Compile { line, message, .. }) => {
            assert_eq!(line, Some(2));
            assert!(message.contains("widht"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_reserved_word_as_a_key_suggests_the_quoted_form() {
    match run("#{ default: 1 }") {
        Err(ScriptError::Compile { message, .. }) => assert!(message.contains("\"default\""), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(run("let m = #{ \"default\": 1 }; m[\"default\"]").unwrap(), json!(1));
}

#[test]
fn values_crossing_in_are_bounded() {
    let rt = generator_like();
    let script = rt.compile("fn resolve(f) { f }").unwrap();
    let mut deep = json!(1);
    for _ in 0..40 {
        deep = json!([deep]);
    }
    assert_eq!(limit_of(rt.call(&script, "resolve", &[deep], &quiet()).map(|o| o.value)), Limit::ValueDepth);
    let big = Json::Array((0..2000).map(Json::from).collect());
    assert_eq!(limit_of(rt.call(&script, "resolve", &[big], &quiet()).map(|o| o.value)), Limit::ArraySize);
    let long = Json::String("x".repeat(5000));
    assert_eq!(limit_of(rt.call(&script, "resolve", &[long], &quiet()).map(|o| o.value)), Limit::StringSize);
}

#[test]
fn a_result_that_is_not_data_is_a_clear_error() {
    assert!(matches!(run("0.0 / 0.0"), Err(ScriptError::Runtime { .. })));
    assert!(matches!(run("fn f() {} Fn(\"f\")"), Err(ScriptError::Runtime { .. })));
    assert!(matches!(run("1 / 0"), Err(ScriptError::Runtime { .. })));
    assert!(matches!(run("9223372036854775807 + 1"), Err(ScriptError::Runtime { .. })));
    assert!(matches!(run("sum([9223372036854775807, 1])"), Err(ScriptError::Runtime { .. })));
}

#[test]
fn profiles_with_bad_limits_or_names_are_refused() {
    let mut zero = Limits::generator();
    zero.operations = 0;
    assert!(Runtime::new(Profile::new(zero)).is_err());
    let mut deep = Limits::generator();
    deep.call_depth = 1000;
    assert!(Runtime::new(Profile::new(deep)).is_err());
    assert!(Runtime::new(Profile::new(Limits::generator()).function("sleep", 1, |_, _| Ok(Json::Null))).is_err());
    for reserved in ["new", "match", "use", "default", "thread"] {
        assert!(matches!(
            Runtime::new(Profile::new(Limits::generator()).function(reserved, 0, |_, _| Ok(Json::Null))),
            Err(crate::ProfileError::ReservedName { .. })
        ));
    }
    assert!(Runtime::new(Profile::new(Limits::generator()).function("a.b", 1, |_, _| Ok(Json::Null))).is_err());
    assert!(Runtime::new(Profile::new(Limits::generator()).function("f", 1, |_, _| Ok(Json::Null)).function("f", 1, |_, _| Ok(Json::Null))).is_err());
}

#[test]
fn a_too_deep_expression_names_the_limit() {
    match run(&format!("{}1{}", "(".repeat(200), ")".repeat(200))) {
        Err(ScriptError::Compile { message, line, .. }) => {
            assert!(message.contains("expression_depth") && message.contains("32"), "{message}");
            assert_eq!(line, Some(1));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn map_keys_count_toward_the_string_size() {
    let rt = generator_like();
    let script = rt.compile("fn resolve(f) { f }").unwrap();
    let keys: serde_json::Map<String, Json> = (0..10).map(|i| (format!("{i}{}", "k".repeat(500)), json!(i))).collect();
    assert_eq!(limit_of(rt.call(&script, "resolve", &[Json::Object(keys)], &quiet()).map(|o| o.value)), Limit::StringSize);
}

#[test]
fn a_long_host_function_can_see_stop() {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let rt = Runtime::new(Profile::new(Limits::generator()).function("work", 0, move |call, _| {
        s.store(true, Ordering::Relaxed);
        Ok(Json::Bool(call.stopped()))
    }))
    .unwrap();
    let s = stop.clone();
    // The host saw Stop during its call; the run then ends as cancelled.
    assert_eq!(rt.run("work()", &quiet().stop_when(move || s.load(Ordering::Relaxed))), Err(ScriptError::Cancelled { reason: CancelReason::Stop }));
}

#[test]
fn errors_serialise_for_agents() {
    let e = ScriptError::Limit { limit: Limit::Operations, value: 100_000, call: None };
    assert_eq!(serde_json::to_value(&e).unwrap(), json!({"type": "limit", "limit": "operations", "value": 100000, "call": null}));
    assert_eq!(e.to_string(), "script stopped: it ran more than 100000 operations (limit operations)");
}

/// Scripts written to break the runtime: each ends in a value or a typed error, never a panic.
#[test]
fn hostile_scripts_never_panic() {
    let cases: Vec<String> = vec![
        "".into(),
        "fn".into(),
        "#{".into(),
        "[[[[[".into(),
        "\"unterminated".into(),
        "`${`${`${".into(),
        "let a = || a; a()".into(),
        "let f = |x| x(x); f(f)".into(),
        "let f = Fn(\"f\"); f.call()".into(),
        "fn f() { f() } f()".into(),
        "fn f(x) { [f(x), f(x)] } f(1)".into(),
        "let a = [1]; a[999999999]".into(),
        "let a = [1]; a[-9223372036854775808]".into(),
        "\"abc\".sub_string(-5, 9999999999)".into(),
        "\"x\".pad(9223372036854775807, \"y\")".into(),
        "[].pad(9223372036854775807, 0)".into(),
        "range(0, 9223372036854775807).len()".into(),
        "let a = []; a.truncate(-1); a.extract(-5, 99)".into(),
        "let s = \"\"; s.split(\"\").len()".into(),
        "\"a\" * 9223372036854775807".into(),
        "-9223372036854775808 / -1".into(),
        "-9223372036854775808 % -1".into(),
        "1 << 64".into(),
        "1 >> -1".into(),
        "(-9223372036854775808).abs()".into(),
        "to_int(1e300)".into(),
        "round(1.0, 99)".into(),
        "let x = 0; x.tag = 99999999999999; x".into(),
        "type_of(this)".into(),
        "let m = #{}; m.a.b.c = 1".into(),
        "let a = [1, 2]; a.sort(|x, y| loop {})".into(),
        "let a = [3, 1, 2]; a.sort(|x, y| \"no\")".into(),
        "let a = [1, 2]; a.map(|x| exit(x))".into(),
        "let c = 0; let f = || { c += 1; f() }; f()".into(),
        "parse_int(\"9999999999999999999999\")".into(),
        "parse_float(\"nan\")".into(),
        "\"\\u{d800}\"".into(),
        "'\\u{110000}'".into(),
        "switch 1 { 1 => switch 2 { 2 => loop {} } }".into(),
        "do { } until false".into(),
        "while true { continue; }".into(),
        "throw throw".into(),
        "let x = #{ a: 1 }; x.a(1)".into(),
        "export const x = 1;".into(),
        "global::x".into(),
        "private fn f() {} f()".into(),
        "fn this() {}".into(),
        "let a = []; for i in range(0, 100) { a = [a, a]; } 1".into(),
        "let a = #{}; for i in range(0, 100) { a = #{ x: a, y: a }; } 1".into(),
        "let a = []; let b = [a]; a.push(b); a".into(),
        "let a = []; let f = |x| a.push(x); f(a); a".into(),
        "fn f(a) { a.push(a); a } f([])".into(),
        "let s = []; loop { let x = [s]; s = x; s.push(s) }".into(),
        format!("let a = {};", "1+".repeat(10000)),
        format!("{}1", "!".repeat(10000)),
        format!("{}x{}", "#{x:".repeat(3000), "}".repeat(3000)),
        "fn f(){".repeat(2000),
        format!("let s = \"{}\"; s.len()", "x".repeat(10000)),
        "\u{0}\u{1}\u{2}".into(),
        "\u{feff}let x = 1; x".into(),
        "let 𝓧 = 1; 𝓧".into(),
    ];
    let rt = Arc::new(generator_like());
    for src in cases {
        let rt = rt.clone();
        let shown = src.chars().take(60).collect::<String>();
        let r = on_stack(1024, move || rt.run(&src, &quiet()));
        assert!(!matches!(r, Err(ScriptError::Internal { .. })), "{shown}: {r:?}");
    }
}

/// Random bytes and random token soup, on a small stack: no panic, no hang.
#[test]
fn random_scripts_never_panic() {
    let tokens = [
        "let", "x", "=", "fn", "(", ")", "{", "}", "[", "]", "#{", ",", ";", "1", "2.5", "\"s\"", "+", "*", "**", "/", "loop", "if", "else", "for",
        "in", "range", "|", "try", "catch", "throw", "return", "exit", "print", "Fn", "call", "this", ".", "::", "?", "!", "while", "switch", "=>",
        "`${", "`",
    ];
    let mut seed: u64 = 0x5eed;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut cases = Vec::new();
    for _ in 0..300 {
        let n = (next() % 60) as usize;
        let src: String = (0..n).map(|_| tokens[(next() % tokens.len() as u64) as usize]).collect::<Vec<_>>().join(" ");
        cases.push(src);
        let bytes: Vec<u8> = (0..(next() % 80)).map(|_| (next() % 128) as u8).collect();
        cases.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    let rt = Arc::new(generator_like());
    on_stack(1024, move || {
        for src in cases {
            let r = rt.run(&src, &quiet());
            assert!(!matches!(r, Err(ScriptError::Internal { .. })), "{src}: {r:?}");
        }
    });
}

/// A runtime with namespaced functions, as an agent profile binds commands: `solid::extrude`,
/// `sketch::rectangle::two_point`, and a namespace that is also a function's name.
fn namespaced(calls: Arc<AtomicU64>) -> Runtime {
    let count = calls.clone();
    Runtime::new(
        Profile::new(Limits::generator())
            .maths(std_maths())
            .namespaced("solid::extrude", move |_, args| {
                count.fetch_add(1, Ordering::Relaxed);
                Ok(json!({"args": args.len(), "distance": args.first().and_then(|a| a.get("distance")).cloned()}))
            })
            .namespaced("solid::fillet", |_, _| Err(HostError::Command { command: "solid.fillet".into(), error: json!("no edges") }))
            .namespaced("solid::fillet::variable", |_, _| Ok(json!("variable")))
            .namespaced("sketch::rectangle::two_point", |_, args| Ok(args.first().cloned().unwrap_or(Json::Null)))
            .namespaced(&format!("file::{}", crate::script_name("export")), |_, _| Ok(json!("exported"))),
    )
    .unwrap()
}

#[test]
fn namespaced_functions_take_no_argument_or_one_and_nest() {
    let calls = Arc::new(AtomicU64::new(0));
    let rt = namespaced(calls.clone());
    let v = rt
        .run(
            "let a = solid::extrude(#{ distance: 8 }); let b = solid::extrude(); \
             [a.distance, a.args, b.args, sketch::rectangle::two_point(#{ p: [1, 2] }).p[1], solid::fillet::variable(), file::export_()]",
            &quiet(),
        )
        .unwrap();
    assert_eq!(v.value, json!([8, 1, 0, 2, "variable", "exported"]));
    // A call whose result is unused still runs: the optimiser never drops or folds a command.
    calls.store(0, Ordering::Relaxed);
    rt.run("solid::extrude(#{ distance: 1 }); solid::extrude(#{ distance: 1 }); 0", &quiet()).unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn a_namespaced_command_failure_has_its_position_and_can_be_caught() {
    let rt = namespaced(Arc::new(AtomicU64::new(0)));
    match rt.run("let a = 1;\n  solid::fillet(#{ radius: 2 })", &quiet()) {
        Err(ScriptError::Command { line, column, command, error }) => {
            // The column is the function name's, after its namespace.
            assert_eq!((line, column, command.as_str()), (Some(2), Some(10), "solid.fillet"));
            assert_eq!(error, json!("no edges"));
        }
        other => panic!("{other:?}"),
    }
    let caught = rt.run("let r = (); try { solid::fillet(#{}) } catch (e) { r = e.error; } r", &quiet()).unwrap();
    assert_eq!(caught.value, json!("no edges"));
}

#[test]
fn an_unknown_namespaced_name_or_namespace_names_the_closest() {
    let rt = namespaced(Arc::new(AtomicU64::new(0)));
    match rt.run("solid::extrud(#{})", &quiet()) {
        Err(ScriptError::Runtime { message, line, .. }) => {
            assert!(message.contains("`solid::extrude`"), "{message}");
            assert_eq!(line, Some(1));
        }
        other => panic!("{other:?}"),
    }
    // An unknown namespace is found before anything runs.
    match rt.run("soild::extrude(#{})", &quiet()) {
        Err(ScriptError::Compile { message, line, .. }) => {
            assert!(message.contains("no namespace `soild`") && message.contains("`solid`"), "{message}");
            assert_eq!(line, Some(1));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn script_names_rename_reserved_words_and_profiles_refuse_bad_paths() {
    assert_eq!(crate::script_name("export"), "export_");
    assert_eq!(crate::script_name("thread"), "thread_");
    assert_eq!(crate::script_name("two_point"), "two_point");
    assert_eq!(crate::script_name("3mf"), "_3mf");
    assert_eq!(crate::script_name("a-b"), "a_b");
    let f = |_: &crate::Call<'_>, _: &[Json]| Ok(Json::Null);
    for bad in ["solid", "file::export", "solid::", "a::b c"] {
        assert!(Runtime::new(Profile::new(Limits::generator()).namespaced(bad, f)).is_err(), "{bad}");
    }
    assert!(Runtime::new(Profile::new(Limits::generator()).namespaced("a::b", f).namespaced("a::b", f)).is_err());
    assert!(Limits::agent().check().is_ok());
}

#[test]
fn pi_and_e_are_constants_and_functions_everywhere() {
    let v = run("fn half_turn() { PI } [PI, PI(), E, half_turn(), 2.0 * PI]").unwrap();
    let pi = std::f64::consts::PI;
    assert_eq!(v, json!([pi, pi, std::f64::consts::E, pi, 2.0 * pi]));
    assert!(matches!(run("PI = 3.0"), Err(ScriptError::Compile { .. }) | Err(ScriptError::Runtime { .. })));
}
