//! New commands come with schemas: every command has a contract (its input schema) and an
//! output schema, apart from `planned!` placeholders and the commands listed in
//! `unconverted.txt`. That list holds the commands that predate the rule; it only shrinks.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_derive::json;

use crate::cmd::command_specs;
use crate::schema::ParamCheck;
use crate::schema::check::MAX_KEYS;

/// Whether a command without schemas fails the test. Off for now: the test warns instead. The
/// owner will flip this to `true` when the PR backlog is down. `SOLIDCRAFT_SCHEMA_RULE_STRICT=1`
/// turns it on for one run.
const SCHEMA_RULE_STRICT: bool = false;

const UNCONVERTED: &str = include_str!("../../../src/schema/unconverted.txt");

/// The ids in `unconverted.txt`, in file order (`#` lines are comments).
fn unconverted() -> Vec<&'static str> {
    UNCONVERTED.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

/// `form.prototype.make_circular` takes 2 to 64 sectors (its notes say so) and refuses every other
/// value, so its input schema says so too: it had `minimum` 0 and no `maximum`. The probes send
/// one step beyond either end and values that are not a count at all.
#[test]
fn make_circular_publishes_the_sector_count_its_handler_takes() {
    let contract = command_specs()
        .iter()
        .find(|c| c.id == "form.prototype.make_circular")
        .and_then(|c| c.contract)
        .unwrap_or_else(|| panic!("`form.prototype.make_circular` has no contract"));
    let schema = contract.input_schema().to_value();
    let sectors = &schema["properties"]["sectors"];
    assert_eq!((sectors["minimum"].as_f64(), sectors["maximum"].as_f64()), (Some(2.0), Some(64.0)), "{sectors}");

    let mut s = crate::schema::tests::session_at(ParamCheck::Off);
    s.execute("form.prototype.create", &json!({"primitive": "box", "dimensions": [40, 40, 40], "segments": [2, 2, 2], "levels": 0})).unwrap();
    let before = s.execute("form.prototype.inspect", &json!({})).unwrap();
    for sectors in [json!(0), json!(1), json!(65), json!(1_000_000_000), json!(-2), json!(4.5), json!(1e9), json!("4"), json!(null)] {
        let e = s.execute("form.prototype.make_circular", &json!({"axis": 2, "sectors": sectors})).unwrap_err().to_string();
        // None of these gets as far as the layout check that 64 (inside the range) does.
        assert!(!e.contains("does not repeat"), "sectors {sectors}: {e}");
    }
    let e = s.execute("form.prototype.make_circular", &json!({"axis": 2, "sectors": 64})).unwrap_err().to_string();
    assert!(e.contains("does not repeat 64 times"), "{e}");
    assert_eq!(s.execute("form.prototype.inspect", &json!({})).unwrap(), before);
}

#[test]
fn every_command_has_input_and_output_schemas() {
    let listed: BTreeSet<&str> = unconverted().into_iter().collect();
    let mut problems = Vec::new();
    let mut missing = Vec::new();
    for c in command_specs() {
        let has = (c.contract.is_some(), c.output.is_some());
        let listed = listed.contains(c.id);
        if c.planned.is_some() {
            if listed {
                problems.push(format!("`{}` is a planned! placeholder, which needs no line in unconverted.txt", c.id));
            }
            continue;
        }
        match (has, listed) {
            ((true, true), true) => problems.push(format!("`{}` has its schemas now: remove its line from unconverted.txt", c.id)),
            ((true, true), false) | (_, true) => {}
            ((input, output), false) => missing.push(format!(
                "`{}` has no {} schema. Every new command needs a contract (`.contract(…)`, run through `checked!`) \
                 and an output type (`.output(…)`): see docs/book/src/dev/schemas.md",
                c.id,
                match (input, output) {
                    (true, _) => "output",
                    (false, true) => "input",
                    (false, false) => "input or output",
                }
            )),
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    if !missing.is_empty() {
        let strict = SCHEMA_RULE_STRICT || std::env::var_os("SOLIDCRAFT_SCHEMA_RULE_STRICT").is_some_and(|v| v != "0");
        let report = format!(
            "{} command(s) lack an input or output schema. This is a warning for now; it will become required:\n{}",
            missing.len(),
            missing.join("\n")
        );
        assert!(!strict, "{report}");
        eprintln!("warning: {report}");
        // A GitHub Actions annotation, so the warning shows on the CI run page too.
        println!("::warning title=Commands without schemas::{}", missing.len());
    }
}

/// A contract that is published but not checked would describe calls nobody refuses: every
/// command with a contract runs through `checked!` with its own id, which checks the contract
/// that id publishes. Calls `run` itself (not `Session::execute`, which first asks `enabled`)
/// in strict with an unknown key, which must be refused under the command's own id before the
/// handler sees it.
#[test]
fn every_contract_is_checked_in_front_of_its_handler() {
    const PROBE: &str = "not_a_key_of_any_command";
    for c in command_specs() {
        let Some(contract) = c.contract else { continue };
        // The check reads at most `MAX_KEYS` keys of a call, so a contract can't take more.
        let keys = contract.allowed_keys().len();
        assert!(keys <= MAX_KEYS, "`{}` takes {keys} keys; a call may have at most {MAX_KEYS}, so no call could use them all", c.id);
        let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
        let run = c.run;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut s, &json!({PROBE: 1}))));
        let fix = format!("give its CommandSpec `crate::checked!(\"{}\", <its handler>)`", c.id);
        let error = match result {
            Ok(Err(e)) => e.to_string(),
            Ok(Ok(v)) => panic!("`{}` ran with an unknown key in strict ({v}): {fix}", c.id),
            Err(_) => panic!("`{}` panicked on an unknown key in strict: {fix}", c.id),
        };
        let expected = format!("invalid parameters for `{}`: unknown key `{PROBE}`", c.id);
        assert!(error.starts_with(&expected), "`{}` should refuse with \"{expected}\", not \"{error}\": {fix}", c.id);
    }
}

#[test]
fn the_unconverted_list_is_sorted_and_names_real_commands() {
    let ids = unconverted();
    for pair in ids.windows(2) {
        assert!(pair[0] < pair[1], "unconverted.txt must be sorted, each id once: `{}` comes before `{}`", pair[0], pair[1]);
    }
    let registered: BTreeSet<&str> = command_specs().iter().map(|c| c.id).collect();
    let stale: Vec<&str> = ids.into_iter().filter(|id| !registered.contains(id)).collect();
    assert!(stale.is_empty(), "unconverted.txt names commands that don't exist (remove their lines): {stale:?}");
}

/// Tool clients check calls against the published schemas with JavaScript's regular
/// expressions (ECMA-262), which have no inline flags such as `(?i)`: a pattern with one fails to
/// compile there, and a client can reject the whole schema. Case is spelled with classes
/// (`[Xx]`) instead.
#[test]
fn no_published_pattern_uses_an_inline_flag() {
    fn patterns(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m {
                    match (k.as_str(), x) {
                        ("pattern", serde_json::Value::String(p)) => out.push(p.clone()),
                        _ => patterns(x, out),
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| patterns(x, out)),
            _ => {}
        }
    }
    let mut bad = Vec::new();
    for c in command_specs() {
        let Some(contract) = c.contract else { continue };
        let mut found = Vec::new();
        patterns(&contract.input_schema().to_value(), &mut found);
        // `(?:`, `(?=`, `(?!` and `(?<` are JavaScript groups too; a letter after `(?` is a flag.
        let flagged = |p: &str| p.match_indices("(?").any(|(i, _)| p[i + 2..].starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '-'));
        bad.extend(found.into_iter().filter(|p| flagged(p)).map(|p| format!("`{}`: {p}", c.id)));
    }
    assert!(bad.is_empty(), "patterns JavaScript can't compile:\n{}", bad.join("\n"));
}

/// The opening of the note `created_doc!()` (crates/engine/src/cmd/mod.rs) adds to a command's
/// parameter text.
const CREATED_PROMISE: &str = "Returns created: {points, curves, constraints, dimensions}";

/// A command that documents `created` must describe it in its output schema: `Session::with_created`
/// puts the key in every sketch command's reply, so a caller that plans its next command from the
/// published schema would not find the ids the parameter text promises it (#15372). The reply and
/// its schema come from one type, so the field to add is the one the drawing commands' result types
/// already have: `created: Option<Created>`, `#[serde(default, skip_serializing_if = "Option::is_none")]`.
/// A command with no output schema is left to `every_command_has_input_and_output_schemas`.
#[test]
fn a_command_that_promises_created_describes_it() {
    let mut missing = Vec::new();
    for c in command_specs() {
        if !c.params.contains(CREATED_PROMISE) {
            continue;
        }
        let Some(output) = c.output else { continue };
        if !describes_property(&output().to_value(), "created", 0) {
            missing.push(c.id);
        }
    }
    assert!(
        missing.is_empty(),
        "{} command(s) document `created` in their parameter text but publish an output schema without it: {}",
        missing.len(),
        missing.join(", ")
    );
}

/// `Session::with_created` puts `created` in the reply of every `sketch.*` command that works in a
/// sketch, whether or not its parameter text says so: `sketch.constraint.horizontal` gives the new
/// constraint's id there, and `sketch.create` the sketch's first ids. So the output schema every
/// `sketch.*` command publishes (`engine.describe`) describes `created`, and the replies match it.
#[test]
fn every_sketch_command_publishes_the_created_its_reply_carries() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Off);
    let describe = |s: &mut crate::Session, id: &str| {
        s.execute("engine.describe", &json!({"command": id})).unwrap_or_else(|e| panic!("{id}: {e}"))["output"].clone()
    };
    let mut missing = Vec::new();
    for c in command_specs() {
        if c.id.starts_with("sketch.") && c.output.is_some() && !describes_property(&describe(&mut s, c.id), "created", 0) {
            missing.push(c.id);
        }
    }
    assert!(missing.is_empty(), "{} sketch command(s) publish an output schema without `created`: {}", missing.len(), missing.join(", "));

    let created = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap_or_else(|e| panic!("{e}"));
    let line = s.execute("sketch.line", &json!({"points": [[0, 0], [10, 1]]})).unwrap_or_else(|e| panic!("{e}"));
    let id = line["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    let level = s.execute("sketch.constraint.horizontal", &json!({"line": id})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(level["created"]["constraints"].as_array().map(Vec::len), Some(1), "{level}");
    for (cmd, reply) in [("sketch.create", &created), ("sketch.constraint.horizontal", &level)] {
        let schema = describe(&mut s, cmd);
        assert!(reply["created"].is_object(), "{cmd}: {reply}");
        assert!(crate::schema::tests::conforms(&schema, &schema["properties"]["created"], &reply["created"]), "{cmd}: {reply}");
    }
}

/// A sketch tool whose contract takes `sketch` works on the sketch it names with no sketch open
/// (`CommandSpec::allowed_for`), while `engine.commands` lists it as not enabled. Its parameter
/// text is all a program over the control channel reads, so it names `sketch` as a parameter
/// (`sketch_target_doc!()` in crates/engine/src/cmd/mod.rs).
#[test]
fn a_sketch_tool_that_takes_sketch_documents_it() {
    // `sketch` as a parameter: `sketch?:` or `sketch:`, not part of a longer word or an id.
    let names_param = |doc: &str| {
        doc.match_indices("sketch").any(|(i, _)| {
            let before = doc[..i].chars().next_back();
            let after = doc[i + "sketch".len()..].chars().next();
            !before.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '`')) && matches!(after, Some('?' | ':'))
        })
    };
    let in_sketch = crate::cmd::in_sketch as crate::cmd::Enabled;
    let mut missing = Vec::new();
    for c in command_specs() {
        let takes_sketch = c.contract.is_some_and(|k| k.allowed_keys().contains("sketch"));
        if takes_sketch && std::ptr::fn_addr_eq(c.enabled, in_sketch) && !names_param(c.params) {
            missing.push(c.id);
        }
    }
    assert!(
        missing.is_empty(),
        "{} sketch tool(s) take `sketch` but their parameter text does not name it (add `sketch_target_doc!()`): {}",
        missing.len(),
        missing.join(", ")
    );
}

/// `engine.commands`, `engine.describe` and the MCP command search give each command's
/// description (`.params(…)`), and an agent or a script reads it to learn what the command does,
/// what it takes and what it replies. `CommandSpec::new` starts it empty, so every built command
/// sets one; a `planned!` placeholder is not built and needs none.
#[test]
fn every_built_command_has_a_description() {
    let empty: Vec<&str> = command_specs().into_iter().filter(|c| c.planned.is_none() && c.params.trim().is_empty()).map(|c| c.id).collect();
    assert!(
        empty.is_empty(),
        "{} built command(s) have no description: give each `.params(\"…\")` saying what it does, what it takes (or \"no parameters\") \
         and, after `→`, what it replies: {}",
        empty.len(),
        empty.join(", ")
    );
}

/// A program reads a command's description as it is, so a description is one run of plain text: a
/// line break, a tab or two spaces in a row there is a joined source line's indentation, not text.
#[test]
fn every_built_command_description_holds_no_line_break_tab_or_double_space() {
    let spaced: Vec<String> = command_specs()
        .into_iter()
        .filter(|c| c.planned.is_none())
        .filter_map(|c| {
            let breaks = c.params.matches(['\n', '\r']).count();
            let tabs = c.params.matches('\t').count();
            let runs = c.params.split(|ch: char| ch != ' ').filter(|run| run.len() > 1).count();
            (breaks + tabs + runs > 0).then(|| format!("{} ({breaks} line breaks, {tabs} tabs, {runs} runs of spaces)", c.id))
        })
        .collect();
    assert!(
        spaced.is_empty(),
        "{} built command description(s) hold a line break, a tab or two spaces in a row: write each `.params(\"…\")` \
         as one line of text, ending a source line with `\\` and no `\\n`: {}",
        spaced.len(),
        spaced.join(", ")
    );
}

/// Whether a schema describes the property `key` at any depth: a reply type that flattens or nests
/// another result type describes it there.
fn describes_property(schema: &Value, key: &str, depth: usize) -> bool {
    if depth > 6 {
        return false;
    }
    let Some(object) = schema.as_object() else { return false };
    object.get("properties").and_then(Value::as_object).is_some_and(|p| p.contains_key(key))
        || object.values().any(|v| describes_property(v, key, depth + 1))
}

/// A number a command refuses outside a range publishes that range in its input schema, so a
/// client that checks a call against the schema (or an agent that reads it) stops before the
/// command does. Each row is a parameter whose handler refuses everything outside `min..=max`
/// (the probes below send one step beyond each end); the schema had left it open (a type's whole
/// range, or `0` with no top).
#[test]
fn a_parameter_the_command_bounds_publishes_the_bounds() {
    const BOUNDED: &[(&str, &str, f64, f64)] = &[
        ("sketch.spline.control_knots", "degree", 1.0, 9.0),
        ("gear.insert", "teeth", 6.0, 1000.0),
        ("gear.insert", "flank_points", 2.0, 64.0),
        ("gear.insert", "clearance", 0.0, 0.6),
        ("gear.insert", "helix_angle", -45.0, 45.0),
        ("gear.edit", "teeth", 6.0, 1000.0),
        ("gear.edit", "flank_points", 2.0, 64.0),
        ("gear.edit", "clearance", 0.0, 0.6),
        ("gear.edit", "helix_angle", -45.0, 45.0),
        ("sketch.dimension_tolerance", "count", 2.0, 10000.0),
        ("inspect.zebra", "stripes", 1.0, 200.0),
        ("form.prototype.smooth", "iterations", 1.0, 100.0),
    ];
    let mut wrong = Vec::new();
    for &(id, key, min, max) in BOUNDED {
        let Some(contract) = command_specs().iter().find(|c| c.id == id).and_then(|c| c.contract) else {
            wrong.push(format!("`{id}` has no contract"));
            continue;
        };
        let schema = contract.input_schema().to_value();
        let property = &schema["properties"][key];
        let got = (property["minimum"].as_f64(), property["maximum"].as_f64());
        let want = (min.is_finite().then_some(min), Some(max));
        if got != want {
            wrong.push(format!("`{id}` `{key}` publishes {got:?}, its handler takes {want:?}: {property}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // The handlers refuse one step beyond either end, whatever the check level says.
    let mut s = crate::schema::tests::session_at(ParamCheck::Off);
    for (key, value, why) in [
        ("teeth", json!(5), "tooth count"),
        ("teeth", json!(1001), "tooth count"),
        ("flank_points", json!(1), "flank"),
        ("flank_points", json!(65), "flank"),
        ("clearance", json!(-0.01), "clearance"),
        ("clearance", json!(0.61), "clearance"),
        ("helix_angle", json!(-46), "helix_angle"),
        ("helix_angle", json!(46), "helix_angle"),
    ] {
        let mut call = json!({"module": 1, "teeth": 12});
        call[key] = value.clone();
        let e = s.execute("gear.insert", &call).unwrap_err().to_string();
        assert!(e.contains(why), "gear.insert {key} {value}: {e}");
    }
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
    for degree in [0, 10] {
        let call = json!({"points": [[0, 0], [1, 1], [2, 0], [3, 1]], "degree": degree, "knots": [0, 0, 0, 0, 1, 1, 1, 1]});
        let e = s.execute("sketch.spline.control_knots", &call).unwrap_err().to_string();
        assert!(e.contains("`degree` must be a whole number from 1 to 9"), "degree {degree}: {e}");
    }
}

/// The same for the numbers the drawing and inspect commands bound: a parameter whose
/// handler refuses everything outside a range publishes that range. Each row is the command, the
/// path to the parameter in its input schema, and the schema's `minimum`, `maximum`,
/// `exclusiveMinimum` and `exclusiveMaximum`: the handler takes `0` and `6` for `decimals`, and
/// for `max_ld_ratio` anything above 0 up to and including 1e6. Before, each of these said only
/// what its type allows (`0..255` for a `u8`, or no bound at all).
#[test]
fn a_drawing_or_inspect_parameter_the_command_bounds_publishes_the_bounds() {
    type Bounds = (Option<f64>, Option<f64>, Option<f64>, Option<f64>);
    fn from_to(min: f64, max: f64) -> Bounds {
        (Some(min), Some(max), None, None)
    }
    let rows: &[(&str, &[&str], Bounds)] = &[
        ("drawing.dimension.add", &["decimals"], from_to(0.0, 6.0)),
        ("drawing.dimension.add", &["text_height"], from_to(1.0, 50.0)),
        ("drawing.dimension.edit", &["set", "decimals"], from_to(0.0, 6.0)),
        ("drawing.dimension.edit", &["set", "text_height"], from_to(1.0, 50.0)),
        ("drawing.view.snapshot", &["decimals"], from_to(0.0, 6.0)),
        ("drawing.view.snapshot", &["reference_shown_percent"], from_to(0.0, 100.0)),
        ("drawing.view.base", &["reference_shown_percent"], from_to(0.0, 100.0)),
        ("drawing.view.edit", &["set", "reference_shown_percent"], from_to(0.0, 100.0)),
        ("drawing.view.standard", &["gap_mm"], from_to(0.0, 1000.0)),
        ("drawing.note.add", &["cap_mm"], from_to(0.5, 100.0)),
        ("drawing.note.add", &["wrap_mm"], from_to(1.0, 5000.0)),
        ("drawing.note.edit", &["set", "cap_mm"], from_to(0.5, 100.0)),
        ("drawing.note.edit", &["set", "wrap_mm"], from_to(1.0, 5000.0)),
        ("drawing.sheet.add", &["dpi"], from_to(25.0, 2400.0)),
        ("drawing.sheet.set", &["dpi"], from_to(25.0, 2400.0)),
        ("drawing.export", &["dpi"], from_to(25.0, 2400.0)),
        ("inspect.groove_insert", &["insert_width"], (None, Some(1e4), Some(0.0), None)),
        ("inspect.groove_insert", &["offset"], from_to(-1e4, 1e4)),
        ("inspect.machinability", &["min_internal_radius_mm"], from_to(0.0, 1e6)),
        ("inspect.machinability", &["min_wall_mm"], from_to(0.0, 1e6)),
        ("inspect.machinability", &["max_ld_ratio"], (None, Some(1e6), Some(0.0), None)),
    ];
    fn deref<'a>(root: &'a Value, node: &'a Value) -> &'a Value {
        node.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/")).and_then(|name| root["$defs"].get(name)).unwrap_or(node)
    }
    let mut wrong = Vec::new();
    for (id, path, want) in rows {
        let Some(contract) = command_specs().iter().find(|c| c.id == *id).and_then(|c| c.contract) else {
            wrong.push(format!("`{id}` has no contract"));
            continue;
        };
        let root = contract.input_schema().to_value();
        let mut node = Some(&root);
        for key in *path {
            node = node.and_then(|n| deref(&root, n).get("properties")).and_then(|p| p.get(*key));
        }
        let Some(node) = node.map(|n| deref(&root, n)) else {
            wrong.push(format!("`{id}` has no `{}`", path.join(".")));
            continue;
        };
        let got = (node["minimum"].as_f64(), node["maximum"].as_f64(), node["exclusiveMinimum"].as_f64(), node["exclusiveMaximum"].as_f64());
        if got != *want {
            wrong.push(format!("`{id}` `{}` publishes {got:?}, its handler takes {want:?}: {node}", path.join(".")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // The handlers refuse one step beyond either end, with their own messages, whatever the check level says.
    let mut s = crate::schema::tests::session_at(ParamCheck::Off);
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0]})).unwrap();
    for (key, value) in [
        ("min_internal_radius_mm", json!(-1)),
        ("min_internal_radius_mm", json!(1000001)),
        ("min_wall_mm", json!(-1)),
        ("min_wall_mm", json!(1000001)),
    ] {
        let e = s.execute("inspect.machinability", &json!({ key: value })).unwrap_err().to_string();
        assert!(e.contains(&format!("`{key}` must be a number from 0 and at most 1000000")), "{key} {value}: {e}");
    }
    for value in [json!(0), json!(1000001)] {
        let e = s.execute("inspect.machinability", &json!({"max_ld_ratio": value})).unwrap_err().to_string();
        assert!(e.contains("`max_ld_ratio` must be a number above 0 and at most 1000000"), "max_ld_ratio {value}: {e}");
    }
    let above_0 = "above 0 and at most 10000";
    for (key, holder, values, range) in [
        ("insert_width", false, [0, 10001], above_0),
        ("offset", false, [-10001, 10001], "from -10000 to 10000"),
        ("shank_width", true, [0, 10001], above_0),
        ("setback", true, [-1, 10001], "from 0 to 10000"),
    ] {
        for value in values {
            let mut p = json!({"groove": [0, 0, 0], "insert_width": 3, "holder": {"shank_width": 5, "setback": 1}});
            let of = if holder { &mut p["holder"] } else { &mut p };
            of[key] = json!(value);
            let e = s.execute("inspect.groove_insert", &p).unwrap_err().to_string();
            assert!(e.contains(&format!("{key}` must be a length in mm {range}")), "{key} {value}: {e}");
        }
    }
    s.execute("drawing.create", &json!({})).unwrap();
    let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1"})).unwrap()["view"].as_str().unwrap().to_string();
    for (key, value, why) in [
        ("decimals", json!(7), "at most 6 decimals"),
        ("text_height", json!(0.5), "its text height is 1 to 50 mm"),
        ("text_height", json!(51), "its text height is 1 to 50 mm"),
    ] {
        let mut call = json!({"view": view, "kind": {"linear": {"a": [0, 0, 0], "b": [20, 0, 0]}}});
        call[key] = value.clone();
        let e = s.execute("drawing.dimension.add", &call).unwrap_err().to_string();
        assert!(e.contains(why), "drawing.dimension.add {key} {value}: {e}");
    }
    for value in [json!(24), json!(2401)] {
        let e = s.execute("drawing.sheet.set", &json!({"sheet": "Sheet 1", "dpi": value})).unwrap_err().to_string();
        assert!(e.contains("its pictures are 25 to 2400 dpi"), "dpi {value}: {e}");
    }
}

/// A number that a mode of its command never reads has no bound in the schema, so a client that
/// checks a call against the schema does not refuse a call the command takes. A helix wound by
/// `pitch` ignores `turns` (while `input: turns` refuses more than 124), and a continuity call
/// with `clear` clears the analysis before it reads `samples` (and `gap_tolerance_mm`).
#[test]
fn a_number_a_mode_ignores_is_not_bounded_in_the_schema() {
    for (id, key, bounds) in [
        ("sketch.helix", "turns", &["maximum"][..]),
        ("inspect.continuity", "samples", &["minimum", "maximum"]),
        ("inspect.continuity", "gap_tolerance_mm", &["maximum", "exclusiveMaximum"]),
    ] {
        let contract = command_specs().iter().find(|c| c.id == id).and_then(|c| c.contract).unwrap_or_else(|| panic!("`{id}` has no contract"));
        let schema = contract.input_schema().to_value();
        for bound in bounds {
            assert!(schema["properties"][key].get(*bound).is_none(), "`{id}` `{key}` publishes `{bound}`: {}", schema["properties"][key]);
        }
    }
    let mut s = crate::schema::tests::session_at(ParamCheck::Off);
    s.execute("solid.cylinder", &json!({"radius": 5, "height": 20, "base": [0, 0, 0]})).unwrap();
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
    s.execute("sketch.helix", &json!({"face": [5, 0, 10], "input": "pitch", "pitch": 2, "turns": 125})).unwrap();
    for call in [json!({"clear": true, "samples": 2}), json!({"clear": true, "gap_tolerance_mm": 1e9})] {
        s.execute("inspect.continuity", &call).unwrap_or_else(|e| panic!("{call}: {e}"));
    }
}
