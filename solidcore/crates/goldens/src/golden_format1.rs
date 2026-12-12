//! Format 1 of the goldens, the format before [`crate::golden`]'s format 2: every float array
//! of up to [`FULL`] entries in full, a longer one as `{"n", "blocks"}` with `[sum, abs_sum,
//! weighted_sum]` per [`BLOCK`] entries, integers likewise with `[sum, weighted_sum]`, the
//! topology in full, and every float compared at `1e-9` relative.
//!
//! The gate never uses it. Only the certificate tests that replay rows recorded in format 1
//! (main's lines of their time, kept in their own data files) encode and compare with it.

use serde_json::{json, Map, Value};

use crate::compare::{floor_of, values_agree, AbsFloor, REL_TOL};
use crate::golden::{Change, BLOCK, FULL};
use crate::json::{num, num_of};
use crate::output::Output;

/// Differences described per case (all are counted).
const MAX_DETAILS: usize = 8;

/// A stored array: in full up to [`FULL`] entries, else `{"n", "blocks"}` with one
/// `block(chunk)` per [`BLOCK`] entries.
fn array<T>(xs: &[T], full: impl Fn(&[T]) -> Value, block: impl Fn(&[T]) -> Value) -> Value {
    if xs.len() <= FULL {
        return full(xs);
    }
    let blocks: Vec<Value> = xs.chunks(BLOCK).map(block).collect();
    json!({"n": xs.len(), "blocks": blocks})
}

fn floats(xs: &[f64]) -> Value {
    array(
        xs,
        |xs| Value::Array(xs.iter().map(|&x| num(x)).collect()),
        |b| {
            let (mut sum, mut abs, mut weighted) = (0.0f64, 0.0f64, 0.0f64);
            for (j, &x) in b.iter().enumerate() {
                sum += x;
                abs += x.abs();
                weighted += (j as f64 + 1.0) * x;
            }
            json!([num(sum), num(abs), num(weighted)])
        },
    )
}

fn ints(xs: &[i64]) -> Value {
    array(
        xs,
        |xs| json!(xs),
        |b| {
            let (mut sum, mut weighted) = (0i64, 0i64);
            for (j, &x) in b.iter().enumerate() {
                sum = sum.wrapping_add(x);
                weighted = weighted.wrapping_add((j as i64 + 1).wrapping_mul(x));
            }
            json!([sum, weighted])
        },
    )
}

/// One case's format-1 line.
pub fn encode(case: &str, out: &Output) -> Value {
    let values: Map<String, Value> = out
        .values
        .iter()
        .map(|(k, v)| (k.clone(), floats(v)))
        .collect();
    let int_map: Map<String, Value> = out.ints.iter().map(|(k, v)| (k.clone(), ints(v))).collect();
    let topology = out.topology.as_ref().map(|t| {
        json!({
            "entities": t.entities,
            "adjacency": t.adjacency,
        })
    });
    let deferred = out
        .deferred
        .as_ref()
        .map(|d| json!({"unit": d.unit, "symbol": d.symbol}));
    let mut line = Map::from_iter([
        ("case".into(), json!(case)),
        ("error".into(), json!(out.error)),
        ("deferred".into(), json!(deferred)),
        ("values".into(), Value::Object(values)),
        ("ints".into(), Value::Object(int_map)),
        ("topology".into(), json!(topology)),
    ]);
    if let Some(reason) = &out.rejected {
        line.insert("rejected".into(), Value::String(reason.clone()));
    }
    Value::Object(line)
}

struct Differ<'a> {
    floors: &'a [AbsFloor],
    change: Change,
}

impl Differ<'_> {
    fn note(&mut self, field: &str, golden: &Value, now: &Value) {
        self.change.count += 1;
        if self.change.details.len() < MAX_DETAILS {
            self.change
                .details
                .push(format!("{field}: {golden} -> {now}"));
        }
    }

    fn exact(&mut self, field: &str, golden: &Value, now: &Value) {
        if golden != now {
            self.note(field, golden, now);
        }
    }

    fn float_array(&mut self, field: &str, key: &str, golden: &Value, now: &Value) {
        let floor = floor_of(self.floors, key);
        match (golden, now) {
            (Value::Array(g), Value::Array(n)) if g.len() == n.len() => {
                for (i, (a, b)) in g.iter().zip(n).enumerate() {
                    let agree = match (num_of(a), num_of(b)) {
                        (Some(a), Some(b)) => values_agree(a, b, floor),
                        _ => false,
                    };
                    if !agree {
                        self.note(&format!("{field}[{i}]"), a, b);
                    }
                }
            }
            (Value::Object(g), Value::Object(n)) if g.get("n") == n.get("n") => {
                let empty = Vec::new();
                let gb = g.get("blocks").and_then(Value::as_array).unwrap_or(&empty);
                let nb = n.get("blocks").and_then(Value::as_array).unwrap_or(&empty);
                if gb.len() != nb.len() {
                    self.note(&format!("{field}.blocks"), golden, now);
                    return;
                }
                for (i, (a, b)) in gb.iter().zip(nb).enumerate() {
                    if !block_agrees(a, b, floor) {
                        self.note(&format!("{field}.block[{i}]"), a, b);
                    }
                }
            }
            _ => self.note(field, golden, now),
        }
    }

    fn floats(&mut self, golden: &Value, now: &Value) {
        let empty = Map::new();
        let g = golden.as_object().unwrap_or(&empty);
        let n = now.as_object().unwrap_or(&empty);
        for key in g.keys().chain(n.keys().filter(|k| !g.contains_key(*k))) {
            let field = format!("values.{key}");
            match (g.get(key), n.get(key)) {
                (Some(a), Some(b)) => self.float_array(&field, key, a, b),
                (a, b) => self.note(&field, a.unwrap_or(&Value::Null), b.unwrap_or(&Value::Null)),
            }
        }
    }
}

/// A block triple `[sum, abs_sum, weighted_sum]` agrees with another when each sum is within
/// `REL_TOL` of the larger absolute sum (`BLOCK` times that for the weighted sum), plus the
/// floor times `BLOCK` (times `BLOCK` again for the weighted sum).
fn block_agrees(golden: &Value, now: &Value, floor: Option<f64>) -> bool {
    let parse = |v: &Value| -> Option<[f64; 3]> {
        let a = v.as_array()?;
        Some([num_of(a.first()?)?, num_of(a.get(1)?)?, num_of(a.get(2)?)?])
    };
    if golden == now {
        return true;
    }
    let (Some([s0, a0, w0]), Some([s1, a1, w1])) = (parse(golden), parse(now)) else {
        return false;
    };
    if [s0, a0, w0, s1, a1, w1].iter().any(|x| !x.is_finite()) {
        return [s0, a0, w0]
            .iter()
            .zip([s1, a1, w1].iter())
            .all(|(x, y)| x == y || (x.is_nan() && y.is_nan()));
    }
    let scale = a0.max(a1);
    let pad = floor.unwrap_or(0.0) * BLOCK as f64;
    let n = BLOCK as f64;
    (s0 - s1).abs() <= REL_TOL * scale + pad
        && (a0 - a1).abs() <= REL_TOL * scale + pad
        && (w0 - w1).abs() <= REL_TOL * n * scale + pad * n
}

/// How `now` differs from the format-1 line `golden`; `None` when they agree.
pub fn diff(golden: &Value, now: &Value, floors: &[AbsFloor]) -> Option<Change> {
    // A changed input is not an output regression on the same case. Do not compare
    // the outputs of two different operands as though they were interchangeable.
    if let Some(hash) = golden.get("input_hash").filter(|hash| {
        now.get("input_hash")
            .is_some_and(|current| current != *hash)
    }) {
        return Some(Change {
            count: 1,
            details: vec![format!(
                "inputs changed (output not comparable): {hash} -> {}",
                now["input_hash"]
            )],
        });
    }
    let mut d = Differ {
        floors,
        change: Change::default(),
    };
    for field in ["error", "deferred", "rejected", "topology", "ints"] {
        d.exact(field, &golden[field], &now[field]);
    }
    d.floats(&golden["values"], &now["values"]);
    (d.change.count > 0).then_some(d.change)
}
