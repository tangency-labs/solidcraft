//! Values between the host (JSON) and a script (Rhai). Both ways are bounded: nesting by
//! `value_depth`, and sizes by the same totals Rhai keeps (all strings, array items and map
//! entries inside one value), so a value coming in can't be larger than one the script could build.
//!
//! JSON to Rhai and back is adapted from #23175's `generator/script.rs` (`to_dynamic`,
//! `from_dynamic`), by Ray Kholodovsky.

use rhai::{Array, Dynamic, FnPtr, Map};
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

/// The limit a script's value goes over, if any: arrays, maps and closures nested more than
/// `value_depth` deep, or more items, entries or string bytes inside it than the limits allow.
/// A closure holds the values it captured as an array holds its items, so they count as items
/// and their contents count too: Rhai measures neither, and a closure capturing a closure builds
/// a chain that is dropped recursively. Recurses at most `value_depth + 1` deep and stops at the
/// first limit, so it is safe on a value of any depth or size. A shared value another borrow
/// holds is not looked into.
pub(crate) fn over_limit(d: &Dynamic, limits: &Limits) -> Option<(Limit, u64)> {
    measure(d, limits.value_depth, limits, &mut Totals::default()).err()
}

fn measure(d: &Dynamic, cap: usize, limits: &Limits, totals: &mut Totals) -> Result<(), (Limit, u64)> {
    if d.is_shared() {
        return match d.read_lock::<Dynamic>() {
            Some(inner) => measure(&inner, cap, limits, totals),
            None => Ok(()),
        };
    }
    let deeper = || (Limit::ValueDepth, limits.value_depth as u64);
    // Plain values are told apart on their type tag alone: this runs on every variable read.
    if let Ok(a) = d.as_array_ref() {
        if cap == 0 {
            return Err(deeper());
        }
        totals.arrays = totals.arrays.saturating_add(a.len());
        if totals.arrays > limits.array_items {
            return Err((Limit::ArraySize, limits.array_items as u64));
        }
        return a.iter().try_for_each(|x| measure(x, cap - 1, limits, totals));
    }
    if let Ok(m) = d.as_map_ref() {
        if cap == 0 {
            return Err(deeper());
        }
        totals.maps = totals.maps.saturating_add(m.len());
        if totals.maps > limits.map_entries {
            return Err((Limit::MapSize, limits.map_entries as u64));
        }
        totals.strings = m.keys().fold(totals.strings, |total, key| total.saturating_add(key.len()));
        if totals.strings > limits.string_bytes {
            return Err((Limit::StringSize, limits.string_bytes as u64));
        }
        return m.values().try_for_each(|x| measure(x, cap - 1, limits, totals));
    }
    if let Some(f) = d.read_lock::<FnPtr>() {
        if cap == 0 {
            return Err(deeper());
        }
        totals.arrays = totals.arrays.saturating_add(f.curry().len());
        if totals.arrays > limits.array_items {
            return Err((Limit::ArraySize, limits.array_items as u64));
        }
        return f.iter_curry().try_for_each(|x| measure(x, cap - 1, limits, totals));
    }
    if let Ok(s) = d.as_immutable_string_ref() {
        totals.strings = totals.strings.saturating_add(s.len());
        if totals.strings > limits.string_bytes {
            return Err((Limit::StringSize, limits.string_bytes as u64));
        }
    }
    Ok(())
}
