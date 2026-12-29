// Written for solidcorex. Apache-2.0.
//! A writer of the value format, for the tests only: the library reads solidcore's files and
//! writes none (research 86, `IS1a` as built). It writes what solidcore's writer writes (keys
//! in the order the object holds them, ascending in every `Object`), and a few hostile
//! spellings by hand.

#![allow(dead_code)]

use solidcraft_solidcore_compat::{MAGIC, Value};

/// `value` as a whole file.
pub fn file(value: &Value) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    write(value, &mut out);
    out
}

/// `value` appended to `out`.
pub fn write(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Null => out.push(0),
        Value::Bool(b) => out.push(if *b { 2 } else { 1 }),
        Value::Negative(n) => {
            out.push(3);
            out.extend_from_slice(&n.to_le_bytes());
        }
        Value::Unsigned(n) => {
            out.push(4);
            out.extend_from_slice(&n.to_le_bytes());
        }
        Value::Float(x) => {
            out.push(5);
            out.extend_from_slice(&x.to_le_bytes());
        }
        Value::Text(s) => {
            out.push(6);
            text(s, out);
        }
        Value::Array(items) => {
            out.push(7);
            count(items.len(), out);
            for v in items {
                write(v, out);
            }
        }
        Value::Object(o) => {
            out.push(8);
            count(o.len(), out);
            for (k, v) in o.iter() {
                text(k, out);
                write(v, out);
            }
        }
    }
}

/// A count or a length.
pub fn count(n: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(&u32::try_from(n).unwrap().to_le_bytes());
}

/// A text's length and bytes (a key, or a text value's payload).
pub fn text(s: &str, out: &mut Vec<u8>) {
    count(s.len(), out);
    out.extend_from_slice(s.as_bytes());
}

/// Whether two trees are the same, floats by their bits.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|((ka, va), (kb, vb))| ka == kb && same(va, vb))
        }
        _ => a == b,
    }
}

/// The object of `entries` (keys must ascend).
pub fn object(entries: Vec<(&str, Value)>) -> Value {
    Value::Object(
        solidcraft_solidcore_compat::Object::new(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
        )
        .unwrap(),
    )
}

/// The offsets, in `file(value)`, of every float's tag, in byte order.
pub fn float_offsets(value: &Value) -> Vec<usize> {
    fn walk(v: &Value, out: &mut Vec<u8>, at: &mut Vec<usize>) {
        match v {
            Value::Float(_) => {
                at.push(out.len());
                write(v, out);
            }
            Value::Array(items) => {
                out.push(7);
                count(items.len(), out);
                for v in items {
                    walk(v, out, at);
                }
            }
            Value::Object(o) => {
                out.push(8);
                count(o.len(), out);
                for (k, v) in o.iter() {
                    text(k, out);
                    walk(v, out, at);
                }
            }
            _ => write(v, out),
        }
    }
    let mut out = MAGIC.to_vec();
    let mut at = Vec::new();
    walk(value, &mut out, &mut at);
    at
}
pub mod fixtures;
pub mod record_samples;
pub mod record_writer;
