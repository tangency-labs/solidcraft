//! Values between the host (JSON) and a script (Rhai). Both ways are bounded: nesting by
//! `value_depth`, and sizes by the same totals Rhai keeps (all strings, array items and map
//! entries inside one value), so a value coming in can't be larger than one the script could build.
//!
//! JSON to Rhai and back is adapted from #23175's `generator/script.rs` (`to_dynamic`,
//! `from_dynamic`), by Ray Kholodovsky.

use rhai::{Array, Dynamic, Map};
use serde_json::Value as Json;

use crate::limits::{Limit, Limits};

/// Why a value could not cross.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ValueError {
    Limit(Limit, u64),
    Type(String),
}

#[derive(Default)]
struct Totals {
    strings: usize,
    arrays: usize,
    maps: usize,
}

/// A host value as a script value.
pub(crate) fn to_dynamic(v: &Json, limits: &Limits) -> Result<Dynamic, ValueError> {
    to_dynamic_in(v, limits, 0, &mut Totals::default())
}

fn to_dynamic_in(v: &Json, limits: &Limits, depth: usize, totals: &mut Totals) -> Result<Dynamic, ValueError> {
    Ok(match v {
        Json::Null => Dynamic::UNIT,
        Json::Bool(b) => Dynamic::from(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Dynamic::from(i),
            // A whole number above i64 or a fraction: serde_json keeps it as an f64 either way.
            None => Dynamic::from(n.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(s) => {
            totals.strings = totals.strings.saturating_add(s.len());
            if totals.strings > limits.string_bytes {
                return Err(ValueError::Limit(Limit::StringSize, limits.string_bytes as u64));
            }
            Dynamic::from(s.clone())
        }
        Json::Array(a) => {
            if depth >= limits.value_depth {
                return Err(ValueError::Limit(Limit::ValueDepth, limits.value_depth as u64));
            }
            totals.arrays = totals.arrays.saturating_add(a.len());
            if totals.arrays > limits.array_items {
                return Err(ValueError::Limit(Limit::ArraySize, limits.array_items as u64));
            }
            let mut out = Array::with_capacity(a.len());
            for x in a {
                out.push(to_dynamic_in(x, limits, depth + 1, totals)?);
            }
            Dynamic::from_array(out)
        }
        Json::Object(o) => {
            if depth >= limits.value_depth {
                return Err(ValueError::Limit(Limit::ValueDepth, limits.value_depth as u64));
            }
            totals.maps = totals.maps.saturating_add(o.len());
            if totals.maps > limits.map_entries {
                return Err(ValueError::Limit(Limit::MapSize, limits.map_entries as u64));
            }
            let mut out = Map::new();
            for (k, x) in o {
                totals.strings = totals.strings.saturating_add(k.len());
                if totals.strings > limits.string_bytes {
                    return Err(ValueError::Limit(Limit::StringSize, limits.string_bytes as u64));
                }
                out.insert(k.as_str().into(), to_dynamic_in(x, limits, depth + 1, totals)?);
            }
            Dynamic::from_map(out)
        }
    })
}

/// A script value as a host value. Map keys come back sorted (Rhai keeps maps sorted).
pub(crate) fn from_dynamic(d: &Dynamic, limits: &Limits) -> Result<Json, ValueError> {
    from_dynamic_in(d, limits, 0)
}

fn from_dynamic_in(d: &Dynamic, limits: &Limits, depth: usize) -> Result<Json, ValueError> {
    // A value a closure captured is shared; read through it.
    if d.is_shared() {
        return from_dynamic_in(&d.flatten_clone(), limits, depth);
    }
    if d.is_unit() {
        return Ok(Json::Null);
    }
    if let Ok(b) = d.as_bool() {
        return Ok(Json::Bool(b));
    }
    if let Ok(i) = d.as_int() {
        return Ok(Json::from(i));
    }
    if let Ok(x) = d.as_float() {
        return serde_json::Number::from_f64(x)
            .map(Json::Number)
            .ok_or_else(|| ValueError::Type(format!("the number {x} is not finite, so it can't be passed on")));
    }
    if let Ok(c) = d.as_char() {
        return Ok(Json::String(c.to_string()));
    }
    if d.is_string() {
        return d.clone().into_string().map(Json::String).map_err(|t| ValueError::Type(format!("expected text, found {t}")));
    }
    if d.is_array() || d.is_map() {
        if depth >= limits.value_depth {
            return Err(ValueError::Limit(Limit::ValueDepth, limits.value_depth as u64));
        }
        if let Ok(a) = d.as_array_ref() {
            return a.iter().map(|x| from_dynamic_in(x, limits, depth + 1)).collect::<Result<Vec<_>, _>>().map(Json::Array);
        }
        if let Ok(m) = d.as_map_ref() {
            let mut out = serde_json::Map::new();
            for (k, x) in m.iter() {
                out.insert(k.to_string(), from_dynamic_in(x, limits, depth + 1)?);
            }
            return Ok(Json::Object(out));
        }
    }
    Err(ValueError::Type(format!("a value of type {} can't be passed on; use numbers, text, true/false, (), arrays and maps", d.type_name())))
}

/// Whether arrays and maps nest in `d` more than `cap` deep. Recurses at most `cap + 1` deep, so
/// it is safe on a value of any depth. A shared value another borrow holds is not looked into.
pub(crate) fn nests_deeper_than(d: &Dynamic, cap: usize) -> bool {
    // Plain values are skipped on their type tag alone: this runs on every variable read.
    let nested = |x: &Dynamic| (x.is_array() || x.is_map()) && nests_deeper_than(x, cap.saturating_sub(1));
    if d.is_array() {
        return d.as_array_ref().is_ok_and(|a| cap == 0 || a.iter().any(nested));
    }
    if d.is_map() {
        return d.as_map_ref().is_ok_and(|m| cap == 0 || m.values().any(nested));
    }
    false
}
