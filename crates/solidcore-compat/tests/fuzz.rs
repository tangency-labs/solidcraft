// Written for solidcorex. Apache-2.0.
//! Property tests of the `SCBREP05` value reader: decoding is total (every input reads or is
//! refused, none panics), canonical (a file that reads is its tree's one spelling), exact
//! (every tree reads back to the bit), and the caps refuse exactly the trees past them.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use std::collections::BTreeMap;

use common::same;
use proptest::prelude::*;
use solidcraft_solidcore_compat::native::MAX_FLOAT;
use solidcraft_solidcore_compat::{Limits, MAGIC, Object, Value, decode_value};
use scx_num::error::ErrorKind;

fn text(most: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(any::<char>(), 0..=most).prop_map(String::from_iter)
}

fn leaf() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        (i64::MIN..0).prop_map(Value::Negative),
        any::<u64>().prop_map(Value::Unsigned),
        any::<u64>()
            .prop_map(f64::from_bits)
            .prop_filter("finite, within the cap", |x| x.is_finite()
                && x.abs() <= MAX_FLOAT)
            .prop_map(Value::Float),
        prop_oneof![
            Just(0.0),
            Just(-0.0),
            Just(1e12),
            Just(-1e12),
            Just(f64::from_bits(1))
        ]
        .prop_map(Value::Float),
        text(6).prop_map(Value::Text),
    ]
}

fn tree() -> impl Strategy<Value = Value> {
    leaf().prop_recursive(6, 64, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::btree_map(text(4), inner, 0..6).prop_map(|m: BTreeMap<_, _>| {
                Value::Object(Object::new(m.into_iter().collect()).unwrap())
            }),
        ]
    })
}

/// What a tree needs of the caps: values, deepest depth, largest collection, longest text.
#[derive(Default)]
struct Needs {
    values: usize,
    depth: usize,
    items: usize,
    text: usize,
}

fn needs(v: &Value, depth: usize, n: &mut Needs) {
    n.values += 1;
    n.depth = n.depth.max(depth);
    match v {
        Value::Text(s) => n.text = n.text.max(s.len()),
        Value::Array(a) => {
            n.items = n.items.max(a.len());
            for x in a {
                needs(x, depth + 1, n);
            }
        }
        Value::Object(o) => {
            n.items = n.items.max(o.len());
            for (k, x) in o.iter() {
                n.text = n.text.max(k.len());
                needs(x, depth + 1, n);
            }
        }
        _ => {}
    }
}

/// Whether `bytes` either is refused or reads to a tree whose one spelling it is.
fn total_and_canonical(bytes: &[u8]) -> Result<(), TestCaseError> {
    match decode_value(bytes, &Limits::FORMAT) {
        Ok(v) => prop_assert_eq!(common::file(&v), bytes),
        Err(e) => prop_assert!(e.at <= bytes.len()),
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1024, ..ProptestConfig::default() })]

    /// Every tree reads back to the bit, and writes back to the same bytes.
    #[test]
    fn every_tree_round_trips(v in tree()) {
        let bytes = common::file(&v);
        let back = decode_value(&bytes, &Limits::FORMAT).unwrap();
        prop_assert!(same(&back, &v));
        prop_assert_eq!(common::file(&back), bytes);
    }

    /// Any bytes after the magic: refused, or the one spelling of what they read as.
    #[test]
    fn any_bytes_are_total_and_canonical(body in prop::collection::vec(any::<u8>(), 0..200)) {
        let bytes = [&MAGIC[..], &body].concat();
        total_and_canonical(&bytes)?;
        total_and_canonical(&body)?;
    }

    /// A real tree with bytes flipped, inserted, removed or cut off: the same.
    #[test]
    fn mutated_trees_are_total_and_canonical(
        v in tree(),
        edits in prop::collection::vec((0..4u8, any::<prop::sample::Index>(), any::<u8>()), 1..4),
    ) {
        let mut bytes = common::file(&v);
        for (op, at, byte) in edits {
            let i = at.index(bytes.len() + 1);
            match op {
                0 if i < bytes.len() => bytes[i] ^= byte | 1,
                1 => bytes.insert(i, byte),
                2 if i < bytes.len() => { bytes.remove(i); }
                _ => bytes.truncate(i),
            }
        }
        total_and_canonical(&bytes)?;
    }

    /// Under any caps, a valid tree reads exactly when it is within every cap, and is
    /// otherwise refused as exhausted, never as malformed: setting aside what open collections
    /// owe never refuses a file that fits.
    #[test]
    fn the_caps_refuse_exactly_the_trees_past_them(
        v in tree(),
        values in 1usize..40,
        items in 0usize..7,
        depth in 0usize..7,
        text in 0usize..7,
        slack in 0usize..3,
    ) {
        let bytes = common::file(&v);
        let mut n = Needs::default();
        needs(&v, 0, &mut n);
        let size = bytes.len() - 1 + slack;
        let mut limits = Limits::FORMAT;
        limits.values = values;
        limits.items = items;
        limits.depth = depth;
        limits.text_bytes = text;
        limits.bytes = size;
        let fits = n.values <= values && n.items <= items && n.depth <= depth && n.text <= text
            && bytes.len() <= size;
        match decode_value(&bytes, &limits) {
            Ok(back) => {
                prop_assert!(fits);
                prop_assert!(same(&back, &v));
            }
            Err(e) => {
                prop_assert!(!fits, "{:?} refused within the caps", e.cause);
                prop_assert_eq!(e.kind(), ErrorKind::Exhausted);
            }
        }
    }
}
