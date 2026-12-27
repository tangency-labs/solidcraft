//! Helpers the schema tests share (`conforms`, `assert_keys`, ...). They use only the engine's
//! public API, so the tests in src/ (as `crate::schema::tests::...`) and the ones in
//! tests/unit/schema/ (the same path there) build this one file. Each build uses only some of them.
#![allow(dead_code)]

use schemars::Schema;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::SliceSort as _;

use crate::Session;
use crate::schema::{ParamCheck, schema_keys};

/// A new session checking parameters at `level` (a struct literal needs the session's private
/// fields, which the tests in tests/unit/ cannot name).
#[allow(clippy::field_reassign_with_default)]
pub(crate) fn session_at(level: ParamCheck) -> Session {
    let mut s = super::new_session();
    s.param_check = level;
    s
}

/// A box design's drawing, open, checking parameters at `level`, and its source's id: where the
/// drawing commands' schemas are tested.
pub(crate) fn drawing_session(level: ParamCheck) -> (Session, Value) {
    let mut s = super::new_session();
    let design = json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"});
    for (id, p) in [("solid.box", design), ("drawing.create", json!({}))] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.param_check = level;
    let id = s.execute("drawing.inspect", &json!({})).unwrap_or_else(|e| panic!("{e}"))["sources"][0]["id"].clone();
    (s, id)
}

pub(crate) fn sketch_rectangle(s: &mut Session) {
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.center", json!({"center": [0, 0], "corner": [10, 10]})),
        ("sketch.finish", json!({})),
    ] {
        if let Err(e) = s.execute(id, &p) {
            panic!("{id}: {e}");
        }
    }
}

/// Whether `v` conforms to `node` of the schema `root`, for the keywords these schemas use
/// apart from `pattern`: `type`, `properties`, `required`, `additionalProperties: false`,
/// `items`, `minItems`, `maxItems`, `uniqueItems`, `enum`, `minLength`, `maxLength`, `minimum`,
/// `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `anyOf`, `not` and `$ref`. (`integer`
/// here is what serde reads as one, so `1.0` is not.)
pub(crate) fn conforms(root: &Value, node: &Value, v: &Value) -> bool {
    if let Some(name) = node.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/")) {
        return root.get("$defs").and_then(|d| d.get(name)).is_some_and(|t| conforms(root, t, v));
    }
    if let Some(branches) = node.get("anyOf").and_then(Value::as_array)
        && !branches.iter().any(|b| conforms(root, b, v))
    {
        return false;
    }
    if let Some(branches) = node.get("allOf").and_then(Value::as_array)
        && !branches.iter().all(|b| conforms(root, b, v))
    {
        return false;
    }
    if node.get("not").is_some_and(|n| conforms(root, n, v)) {
        return false;
    }
    let is = |t: &str| match t {
        "null" => v.is_null(),
        "boolean" => v.is_boolean(),
        "integer" => v.is_u64() || v.is_i64(),
        "number" => v.is_number(),
        "string" => v.is_string(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => false,
    };
    let typed = match node.get("type") {
        Some(Value::String(t)) => is(t),
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).any(is),
        _ => true,
    };
    if !typed {
        return false;
    }
    // `prefixItems` checks the leading elements; `items` then covers the rest.
    let prefix = node.get("prefixItems").and_then(Value::as_array);
    if let (Some(prefix), Some(a)) = (prefix, v.as_array())
        && !prefix.iter().zip(a).all(|(p, x)| conforms(root, p, x))
    {
        return false;
    }
    if let (Some(items), Some(a)) = (node.get("items"), v.as_array())
        && !a.iter().skip(prefix.map_or(0, Vec::len)).all(|x| conforms(root, items, x))
    {
        return false;
    }
    let bound = |k: &str| node.get(k).and_then(Value::as_u64).map(|n| n as usize);
    if let Some(a) = v.as_array() {
        let unique = a.iter().enumerate().all(|(i, x)| !a.iter().skip(i + 1).any(|y| y == x));
        if bound("minItems").is_some_and(|n| a.len() < n)
            || bound("maxItems").is_some_and(|n| a.len() > n)
            || (node.get("uniqueItems") == Some(&json!(true)) && !unique)
        {
            return false;
        }
    }
    if let Some(s) = v.as_str() {
        let n = s.chars().count();
        if bound("minLength").is_some_and(|m| n < m) || bound("maxLength").is_some_and(|m| n > m) {
            return false;
        }
    }
    if let Some(x) = v.as_f64() {
        let limit = |k: &str| node.get(k).and_then(Value::as_f64);
        if limit("minimum").is_some_and(|m| x < m)
            || limit("maximum").is_some_and(|m| x > m)
            || limit("exclusiveMinimum").is_some_and(|m| x <= m)
            || limit("exclusiveMaximum").is_some_and(|m| x >= m)
        {
            return false;
        }
    }
    if let Some(values) = node.get("enum").and_then(Value::as_array)
        && !values.contains(v)
    {
        return false;
    }
    if let Some(o) = v.as_object() {
        let props = node.get("properties").and_then(Value::as_object);
        let mut required = node.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        if !required.all(|k| o.contains_key(k)) {
            return false;
        }
        for (k, x) in o {
            match props.and_then(|p| p.get(k)) {
                Some(p) if !conforms(root, p, x) => return false,
                None if node.get("additionalProperties") == Some(&json!(false)) => return false,
                _ => {}
            }
        }
    }
    true
}

/// A contract's input schema lists exactly `fields` (sorted) as its keys, refuses other keys
/// and declares draft 2020-12. Each module's `schemas_and_the_key_check_agree` calls this for
/// its contracts, so their keys change only on purpose. (Whether the keys are the ones the
/// handler reads is what the audit run checks.)
pub(crate) fn assert_keys(schema: Schema, fields: &[&str]) {
    let v = schema.as_value();
    assert_eq!(schema_keys(v).into_iter().collect::<Vec<_>>(), fields);
    assert_eq!(v.get("additionalProperties"), Some(&json!(false)), "the schema refuses unknown keys too");
    assert_eq!(v.get("$schema").and_then(Value::as_str), Some("https://json-schema.org/draft/2020-12/schema"));
}

/// Every string the schema's `$defs` entry `def` allows by `enum` or `const`, however it nests
/// them, sorted: a reply's closed list, which each module's test holds to the list's `ALL`.
pub(crate) fn closed_list(schema: &Schema, def: &str) -> Vec<String> {
    fn walk(node: &Value, out: &mut Vec<String>) {
        match node {
            Value::Object(o) => o.iter().for_each(|(key, v)| match (key.as_str(), v) {
                ("enum", Value::Array(list)) => out.extend(list.iter().filter_map(Value::as_str).map(str::to_string)),
                ("const", Value::String(name)) => out.push(name.clone()),
                _ => walk(v, out),
            }),
            Value::Array(list) => list.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&schema.as_value()["$defs"][def], &mut out);
    out.sort_erased();
    out
}

/// The names `values` serialize to, sorted: a closed list's `ALL`, for [`closed_list`].
pub(crate) fn names_of<T: serde::Serialize>(values: &[T]) -> Vec<String> {
    let mut out: Vec<String> = values.iter().filter_map(|v| serde_json::to_value(v).ok()?.as_str().map(str::to_string)).collect();
    out.sort_erased();
    out
}

/// A call with one problem that already fails gets the same error in strict as with the check
/// off, apart from messages that differ on purpose. Chiefly: a missing key; a value the handler
/// reads as missing where its message for a missing key says something else (a wrong type, a
/// list none of whose items is text, blank text, a number 1e9 or more in size or text over 4 KB
/// for an optional expression, an `extent` other than through_all); a non-object, a profile
/// index, a list over 10,000 items, a message quoting nearly 4 KB of the caller's text or more
/// (strict caps it); and a scale `factors` item that is blank, 1e9 or more in size, over 4 KB,
/// or not a number or an expression (see `ScaleFactors`). A call with more than one problem can
/// get another one named: strict and the handler look at the keys in different orders
/// (strict's comes from `TypedContract::check` and serde), and the handler may stop first at
/// one the contract can't see (against the design: a pick that finds nothing, a missing sketch,
/// an expression that doesn't evaluate; one of two keys, such as `radius` or `diameter`; an
/// empty list). A value a helper reads as another command's (the pick-up's `appearance.chain`
/// target) names that command with the check off and the one that was called in strict.
/// Each module's `strict_keeps_todays_errors` calls this with its commands' cases; each runs
/// after `sketch_rectangle`.
pub(crate) fn assert_strict_keeps_todays_errors(cases: &[(&str, Value)]) {
    for (id, p) in cases {
        let error = |level: ParamCheck| {
            let mut s = session_at(level);
            sketch_rectangle(&mut s);
            s.execute(id, p).err().map(|e| e.to_string())
        };
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{p}");
    }
}
