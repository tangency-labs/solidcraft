//! Tool definitions (MCP `Tool`: name, title, description, input schema, annotations) and the
//! check of a call's arguments against the definition it was listed with.

use serde_json::{Value, json};

/// What a tool may do, for the client's approval prompts (MCP tool annotations). Clients that
/// auto-approve on these hints must not be told less than the truth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Only looks.
    ReadOnly,
    /// Changes the app's document in memory, undoably.
    Edits,
    /// Replaces the app's document in memory (unsaved changes are lost).
    Replaces,
    /// May read, write, overwrite or delete files on disk.
    Files,
}

/// A tool's definition, its annotations from `effect`.
pub fn tool(name: &str, title: &str, desc: &str, schema: Value, effect: Effect) -> Value {
    let (read_only, destructive, open_world) = match effect {
        Effect::ReadOnly => (true, false, false),
        Effect::Edits => (false, false, false),
        Effect::Replaces => (false, true, false),
        Effect::Files => (false, true, true),
    };
    json!({
        "name": name,
        "title": title,
        "description": desc,
        "inputSchema": schema,
        "annotations": {"title": title, "readOnlyHint": read_only, "destructiveHint": destructive, "idempotentHint": read_only, "openWorldHint": open_world},
    })
}

/// An object schema with these `props`, the `required` ones, and no other keys.
pub fn object(props: Value, required: &[&str]) -> Value {
    let mut o = json!({"type": "object", "properties": props, "additionalProperties": false});
    if !required.is_empty() {
        o["required"] = json!(required);
    }
    o
}

/// A string property described by `desc`.
pub fn string(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn type_matches(t: &str, v: &Value) -> bool {
    match t {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.is_i64() || v.is_u64(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

/// `v` read as a quoted boolean: the text `true` or `false`, in any case, with spaces around it.
/// Nothing else is one: not `"1"`, `"yes"` or a number.
pub fn quoted_boolean(v: &Value) -> Option<bool> {
    let text = v.as_str()?.trim();
    if text.eq_ignore_ascii_case("true") {
        Some(true)
    } else if text.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// Whether `args` holds a quoted boolean at its top level ([`quoted_boolean`]).
pub fn has_quoted_boolean(args: &Value) -> bool {
    args.as_object().is_some_and(|a| a.values().any(|v| quoted_boolean(v).is_some()))
}

/// Whether an argument's schema takes a boolean: its `type`, or one of its `anyOf` alternatives.
fn takes_boolean(p: &Value) -> bool {
    let is = |t: &Value| match t {
        Value::String(t) => t == "boolean",
        Value::Array(ts) => ts.iter().any(|t| t == "boolean"),
        _ => false,
    };
    match p["anyOf"].as_array() {
        Some(alts) => alts.iter().any(|alt| is(&alt["type"])),
        None => is(&p["type"]),
    }
}

/// Some models write a boolean as text. Every argument of tool `name` whose schema takes a
/// boolean reads `"true"` and `"false"` ([`quoted_boolean`]) as `true` and `false`: `args` is
/// changed in place, before [`check_arguments`] and the tool see it, so one rule covers every
/// tool and every such argument, also one that takes a keyword too (`timeline: "summary"`).
pub fn read_quoted_booleans(defs: &[Value], name: &str, args: &mut Value) {
    if !has_quoted_boolean(args) {
        return;
    }
    let Some(props) = defs.iter().find(|d| d["name"] == name).and_then(|d| d["inputSchema"]["properties"].as_object()) else { return };
    let Some(a) = args.as_object_mut() else { return };
    for (k, v) in a.iter_mut() {
        if let Some(flag) = quoted_boolean(v)
            && props.get(k).is_some_and(takes_boolean)
        {
            *v = Value::Bool(flag);
        }
    }
}

/// What a value is, for a refusal: its JSON type and the value itself, cut to 64 characters.
fn got(v: &Value) -> String {
    let kind = match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    let shown: String = v.to_string().chars().take(64).collect();
    format!("{kind} {shown}")
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0; b.len() + 1];
    for (i, ac) in a.chars().enumerate() {
        curr[0] = i + 1;
        for (j, &bc) in b.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

fn closest_tool<'a>(defs: &'a [Value], name: &str) -> Option<&'a str> {
    if name.len() > 64 {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    defs.iter()
        .filter_map(|d| d["name"].as_str())
        .filter_map(|t| {
            let max_d = (t.chars().count() / 3).clamp(1, 2);
            let d = edit_distance(&lower, &t.to_ascii_lowercase());
            (d <= max_d).then_some((d, t))
        })
        .min_by_key(|&(d, _)| d)
        .map(|(_, t)| t)
}

/// Check `args` against tool `name`'s input schema as `defs` list it (top level): unknown tool,
/// missing required arguments, unknown arguments, type and enum mismatches.
pub fn check_arguments(defs: &[Value], name: &str, args: &Value) -> Result<(), String> {
    let def = defs.iter().find(|d| d["name"] == name).ok_or_else(|| {
        if !name.contains('.') && !name.contains(':')
            && let Some(closest) = closest_tool(defs, name)
        {
            return format!("unknown tool `{name}` (did you mean `{closest}`?)");
        }
        // A plugin's tool is listed as `<plugin>__<entry>`; no built-in tool or command has `__`.
        if name.split_once("__").is_some_and(|(plugin, entry)| !plugin.is_empty() && !entry.is_empty()) {
            return format!(
                "unknown tool `{name}`: no installed, enabled plugin has this entry (it may have been turned off or removed); tools/list shows the plugin tools there are"
            );
        }
        let has_execute = defs.iter().any(|d| d["name"] == "execute");
        let has_call_command = defs.iter().any(|d| d["name"] == "call_command");
        if name.contains('.') || name.contains(':') || name.contains('_') {
            let dotted = if name.contains('.') {
                name.to_string()
            } else if name.contains(':') {
                name.replace(':', ".")
            } else {
                name.replacen('_', ".", 1)
            };
            let via = match (has_execute, has_call_command) {
                (true, true) => Some(format!(
                    "call `execute` with {{\"command\": \"{dotted}\", \"params\": {{...}}}} (or `call_command` with {{\"id\": \"{dotted}\", \"params\": {{...}}}})"
                )),
                (true, false) => Some(format!("call `execute` with {{\"command\": \"{dotted}\", \"params\": {{...}}}}")),
                (false, true) => Some(format!("call `call_command` with {{\"id\": \"{dotted}\", \"params\": {{...}}}}")),
                (false, false) => None,
            };
            if let Some(via) = via {
                return format!("unknown tool `{name}`: engine commands are not MCP tools — {via}");
            }
        }
        format!("unknown tool `{name}`")
    })?;
    let schema = &def["inputSchema"];
    let Some(a) = args.as_object() else { return Err(format!("{name}: arguments must be an object")) };
    for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if a.get(r).is_none_or(Value::is_null) {
            if r == "id" && a.get("command").is_some_and(|v| !v.is_null()) {
                return Err(format!("{name}: missing required argument `id` (pass `id`, not `command`)"));
            }
            if r == "command" && a.get("id").is_some_and(|v| !v.is_null()) {
                return Err(format!("{name}: missing required argument `command` (pass `command`, not `id`)"));
            }
            return Err(format!("{name}: missing required argument `{r}`"));
        }
    }
    let props = schema["properties"].as_object();
    let additional = schema.get("additionalProperties").and_then(Value::as_bool).unwrap_or(false);
    for (k, v) in a {
        let Some(p) = props.and_then(|p| p.get(k)) else {
            // Open schemas delegate unknown keys to the tool, such as desktop preferences.
            if additional {
                continue;
            }
            let valid: Vec<&str> = props.map(|p| p.keys().map(String::as_str).collect()).unwrap_or_default();
            let hint = nearest(k, &valid).map(|s| format!(" (did you mean `{s}`?)")).unwrap_or_default();
            let valid = if valid.is_empty() { "none".to_string() } else { valid.join(", ") };
            let k_shown: String = k.chars().take(64).collect();
            if name == "measure" && k == "bodies" {
                return Err(format!(
                    "measure: unknown argument `bodies`; omit it to measure all bodies (`measure {{}}`) or pass `body: \"<name>\"` for one body; its arguments are: {valid}"
                ));
            }
            if name == "inspect_design" && k == "include" {
                return Err(format!(
                    "inspect_design: unknown argument `include`; toggle sections with booleans (`bodies`, `timeline`, `sketches`, `joints`, `measure`); its arguments are: {valid}"
                ));
            }
            return Err(format!("{name}: unknown argument `{k_shown}`{hint}; its arguments are: {valid}"));
        };
        if v.is_null() {
            continue;
        }
        // An argument of several types lists them as `anyOf` (Gemini refuses a list of types).
        let types: Vec<&Value> = match p["anyOf"].as_array() {
            Some(alts) => alts.iter().map(|alt| &alt["type"]).collect(),
            None => vec![&p["type"]],
        };
        let ok = types.iter().any(|t| match t {
            Value::String(t) => type_matches(t, v),
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).any(|t| type_matches(t, v)),
            _ => true,
        });
        if !ok {
            // A flag says what it takes and shows a call that works: "must be of type boolean"
            // did not tell a model that its "yes" or 1 was the trouble.
            if types.len() == 1 && types[0] == "boolean" {
                return Err(format!("{name}: `{k}` must be true or false (got {}); example: {{\"{k}\": false}}", got(v)));
            }
            let expected = if types.len() == 1 { types[0].clone() } else { Value::Array(types.into_iter().cloned().collect()) };
            return Err(format!("{name}: argument `{k}` must be of type {expected}"));
        }
        if let Some(allowed) = p["enum"].as_array()
            && !allowed.contains(v)
        {
            return Err(format!("{name}: `{k}` must be one of {}", Value::Array(allowed.clone())));
        }
    }
    Ok(())
}

/// The argument `key` was probably meant to be: the one of `names` a few letters away (`bodys`
/// for `bodies`, `View` for `view`), when exactly one is nearest. A long key is not compared.
fn nearest<'a>(key: &str, names: &[&'a str]) -> Option<&'a str> {
    let key = key.to_ascii_lowercase();
    if key.is_empty() || key.len() > 64 {
        return None;
    }
    let near = (key.chars().count() / 4).max(2).min(key.chars().count() - 1);
    let mut found: Vec<(usize, &str)> =
        names.iter().map(|n| (edit_distance(&key, &n.to_ascii_lowercase()), *n)).filter(|(d, _)| *d <= near).collect();
    found.sort_unstable();
    match found.as_slice() {
        [(d, n), rest @ ..] if rest.first().is_none_or(|(next, _)| next > d) => Some(n),
        _ => None,
    }
}

/// Check `args` against prompt `name` as `defs` list it (MCP `Prompt`): unknown prompt, missing
/// required arguments, unknown arguments, values that are not strings.
pub(crate) fn check_prompt_arguments(defs: &[Value], name: &str, args: &Value) -> Result<(), String> {
    let def = defs.iter().find(|d| d["name"] == name).ok_or_else(|| format!("unknown prompt `{name}`"))?;
    let declared = def["arguments"].as_array().map(Vec::as_slice).unwrap_or_default();
    let Some(a) = args.as_object() else { return Err(format!("{name}: arguments must be an object")) };
    for r in declared.iter().filter(|d| d["required"] == true).filter_map(|d| d["name"].as_str()) {
        if !a.contains_key(r) {
            return Err(format!("{name}: missing required argument `{r}`"));
        }
    }
    for (k, v) in a {
        if !declared.iter().any(|d| d["name"] == k.as_str()) {
            let valid: Vec<&str> = declared.iter().filter_map(|d| d["name"].as_str()).collect();
            let valid = if valid.is_empty() { "none".to_string() } else { valid.join(", ") };
            let k: String = k.chars().take(64).collect();
            return Err(format!("{name}: unknown argument `{k}`; its arguments are: {valid}"));
        }
        if !v.is_string() {
            return Err(format!("{name}: argument `{k}` must be a string"));
        }
    }
    Ok(())
}
