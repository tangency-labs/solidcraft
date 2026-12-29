// Written for solidcorex. Apache-2.0.
//! Property tests of the body record mapping: malformed trees are refused and never panic; a
//! refusal's path leads to a field that is in the tree; a tree that maps is the one tree of its
//! record (writing the record back and mapping again gives the same record); and the file's
//! bytes and the tree it holds are refused alike.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod common;

use common::file;
use common::record_samples::{point, saved};
use common::record_writer as w;
use proptest::prelude::*;
use solidcraft_solidcore_compat::record::Step;
use solidcraft_solidcore_compat::{Limits, Object, ReadError, RecordError, Saved, Value, decode_value, read};

const ISSUE_17016: &[u8] = include_bytes!("data/issue_17016_six_section_loft_boss.brep");

#[derive(Clone, Debug)]
enum Seg {
    Key(String),
    Idx(usize),
}

fn paths(v: &Value, here: &mut Vec<Seg>, out: &mut Vec<Vec<Seg>>) {
    out.push(here.clone());
    match v {
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                here.push(Seg::Idx(i));
                paths(x, here, out);
                here.pop();
            }
        }
        Value::Object(o) => {
            for (k, x) in o.iter() {
                here.push(Seg::Key(k.to_owned()));
                paths(x, here, out);
                here.pop();
            }
        }
        _ => {}
    }
}

#[derive(Clone, Debug)]
enum Op {
    Remove,
    Replace(Value),
    Unknown,
    Truncate(usize),
    Duplicate,
}

fn leaf() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        (i64::MIN..0).prop_map(Value::Negative),
        any::<u64>().prop_map(Value::Unsigned),
        (0u64..8).prop_map(Value::Unsigned),
        any::<u64>()
            .prop_map(f64::from_bits)
            .prop_filter("finite", |x| x.is_finite() && x.abs() <= 1e12)
            .prop_map(Value::Float),
        Just(Value::Float(0.5)),
        "[a-z_]{0,8}".prop_map(Value::Text),
        Just(Value::Array(vec![])),
        Just(Value::Text("kind".to_owned())),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        Just(Op::Remove),
        leaf().prop_map(Op::Replace),
        Just(Op::Unknown),
        (0usize..4).prop_map(Op::Truncate),
        Just(Op::Duplicate),
    ]
}

fn object_of(mut entries: Vec<(String, Value)>) -> Value {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.dedup_by(|a, b| a.0 == b.0);
    Value::Object(Object::new(entries).unwrap())
}

/// `v` with `op` applied at `path`; `None` when the op does not apply there.
fn apply(v: &Value, path: &[Seg], op: &Op) -> Option<Value> {
    match (path.split_first(), v) {
        (None, _) => match op {
            Op::Replace(x) => Some(x.clone()),
            Op::Truncate(n) => match v {
                Value::Array(a) => Some(Value::Array(a.iter().take(*n).cloned().collect())),
                _ => None,
            },
            Op::Unknown => match v {
                Value::Object(o) => {
                    let mut e = o.clone().into_entries();
                    e.push(("zzz".to_owned(), Value::Null));
                    Some(object_of(e))
                }
                _ => None,
            },
            Op::Remove | Op::Duplicate => None,
        },
        (Some((Seg::Key(k), rest)), Value::Object(o)) => {
            let mut e = o.clone().into_entries();
            let i = e.iter().position(|(n, _)| n == k)?;
            if rest.is_empty() && matches!(op, Op::Remove) {
                e.remove(i);
            } else {
                e[i].1 = apply(&e[i].1, rest, op)?;
            }
            Some(object_of(e))
        }
        (Some((Seg::Idx(i), rest)), Value::Array(a)) => {
            let mut a = a.clone();
            if rest.is_empty() && matches!(op, Op::Remove) {
                a.remove(*i);
            } else if rest.is_empty() && matches!(op, Op::Duplicate) {
                let x = a.get(*i)?.clone();
                a.insert(*i, x);
            } else {
                a[*i] = apply(a.get(*i)?, rest, op)?;
            }
            Some(Value::Array(a))
        }
        _ => None,
    }
}

fn trees() -> Vec<Value> {
    vec![
        w::saved(&point()),
        w::saved(&saved()),
        decode_value(ISSUE_17016, &Limits::FORMAT).unwrap(),
    ]
}

/// Whether every step of `path` exists in `v`.
fn resolves(v: &Value, path: &[Step]) -> bool {
    path.iter()
        .try_fold(v, |v, s| match (s, v) {
            (Step::Field(k), Value::Object(o)) => o.get(k),
            (Step::Item(i), Value::Array(a)) => a.get(*i),
            _ => None,
        })
        .is_some()
}

/// The properties of one tree, mapped or refused.
fn check(tree: &Value) {
    match Saved::from_value(tree) {
        Ok(r) => {
            // The one tree of a record: writing it back maps to the same record.
            assert_eq!(Saved::from_value(&w::saved(&r)).as_ref(), Ok(&r));
            assert!(r.check().is_ok());
        }
        Err(e) => {
            assert!(
                resolves(tree, &e.path),
                "{} does not lead anywhere",
                e.path_text()
            );
            assert!(!e.name().is_empty());
            assert!(!e.to_string().is_empty());
        }
    }
    // The bytes and the tree are refused alike (the tree holds finite floats, sorted keys and
    // the writer's integers, so the value reader accepts what it spells).
    match (read(&file(tree), &Limits::FORMAT), Saved::from_value(tree)) {
        (Ok(a), Ok(b)) => assert_eq!(a, b),
        (Err(ReadError::Record(a)), Err(b)) => assert_eq!(a, b),
        (a, b) => panic!(
            "the bytes and the tree disagree: {:?} / {:?}",
            a.err(),
            b.err()
        ),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// A valid tree with one edit: a field removed, a value replaced by another kind, an
    /// unknown field added, an array cut or an item doubled. Whatever it becomes, it maps or
    /// is refused with a path to a field of the tree.
    #[test]
    fn an_edited_tree_maps_or_is_refused_at_a_real_path(
        which in 0usize..3,
        at in any::<usize>(),
        op in op(),
    ) {
        let base = &trees()[which];
        let mut all = Vec::new();
        paths(base, &mut Vec::new(), &mut all);
        let path = &all[at % all.len()];
        if let Some(tree) = apply(base, path, &op) {
            check(&tree);
        }
    }

    /// Two edits, so a refusal can be the second's or the first's.
    #[test]
    fn two_edits_never_panic(
        which in 0usize..3,
        a in any::<usize>(),
        b in any::<usize>(),
        op1 in op(),
        op2 in op(),
    ) {
        let base = &trees()[which];
        let mut all = Vec::new();
        paths(base, &mut Vec::new(), &mut all);
        let Some(once) = apply(base, &all[a % all.len()], &op1) else { return Ok(()) };
        let mut all = Vec::new();
        paths(&once, &mut Vec::new(), &mut all);
        if let Some(twice) = apply(&once, &all[b % all.len()], &op2) {
            check(&twice);
        }
    }
}

fn arb_value() -> impl Strategy<Value = Value> {
    let key = prop::sample::select(vec![
        "solid",
        "metadata",
        "runtime",
        "kind",
        "version",
        "faces",
        "edges",
        "shells",
        "regions",
        "vertices",
        "tolerance",
        "surface",
        "curve",
        "pcurve",
        "loops",
        "uses",
        "points",
        "knots",
        "frame",
        "origin",
        "definition",
        "procedural",
        "exact_round",
        "Nurbs",
        "Blend",
        "history",
        "face_sources",
        "paint",
        "size",
    ]);
    leaf().prop_recursive(5, 80, 6, move |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::vec((key.clone().prop_map(str::to_owned), inner), 0..6)
                .prop_map(object_of),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// An arbitrary tree, in the schema's vocabulary: never a panic.
    #[test]
    fn an_arbitrary_tree_is_total(tree in arb_value()) {
        check(&tree);
    }

    /// An arbitrary tree under a body-shaped root: reaches deeper before it fails.
    #[test]
    fn an_arbitrary_tree_in_a_body_shaped_root_is_total(
        solid in arb_value(),
        metadata in arb_value(),
        runtime in arb_value(),
    ) {
        let root = object_of(vec![
            ("solid".to_owned(), solid),
            ("metadata".to_owned(), metadata),
            ("runtime".to_owned(), runtime),
        ]);
        check(&root);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The real file's bytes with a few flipped: the file opens or is refused, never a panic,
    /// and an open one is the one record of its tree.
    #[test]
    fn a_damaged_file_opens_or_is_refused(
        flips in prop::collection::vec((any::<usize>(), any::<u8>()), 1..4),
        cut in prop::option::of(any::<usize>()),
    ) {
        let mut bytes = ISSUE_17016.to_vec();
        for (i, x) in flips {
            let n = bytes.len();
            bytes[i % n] ^= x | 1;
        }
        if let Some(c) = cut {
            let n = bytes.len();
            bytes.truncate(c % n);
        }
        match read(&bytes, &Limits::FORMAT) {
            Ok(r) => assert_eq!(Saved::from_value(&w::saved(&r)).as_ref(), Ok(&r)),
            Err(ReadError::Decode(e)) => assert!(e.at <= bytes.len()),
            Err(ReadError::Record(e)) => {
                let tree = decode_value(&bytes, &Limits::FORMAT).unwrap();
                assert!(resolves(&tree, &e.path));
            }
        }
    }
}

#[test]
fn the_error_type_is_a_plain_value() {
    fn is_error<E: std::error::Error + Send + Sync + 'static>() {}
    is_error::<RecordError>();
    is_error::<ReadError>();
}

/// Every object field of the sample bodies and the real file, removed one at a time: the map
/// is refused at that object (`missing`), unless the schema marks the field optional. No field
/// is read as a silent default.
#[test]
fn every_field_removed_is_refused_unless_the_schema_marks_it_optional() {
    // The pin's `Option` fields (null or absent) and the two with a documented default.
    const OPTIONAL: &[&str] = &[
        "nurbs",
        "tube_start",
        "revolution",
        "chamfer",
        "weights",
        "leader",
        "color",
        "paint",
        "boundaries",
        "face_sources",
        "history",
        "coarse_missing",
        "plane",
        "law",
        "producer",
        "payload_sha256",
    ];
    let (mut removed, mut refused) = (0usize, 0usize);
    for base in trees() {
        let mut all = Vec::new();
        paths(&base, &mut Vec::new(), &mut all);
        for path in &all {
            let Some(Seg::Key(k)) = path.last() else {
                continue;
            };
            // A chamfer's own `kind` is optional (offsets); a face's, curve's... `kind` tag is not.
            let chamfer_kind = k == "kind"
                && path.len() >= 2
                && matches!(&path[path.len() - 2], Seg::Key(p) if p == "chamfer");
            let Some(tree) = apply(&base, path, &Op::Remove) else {
                continue;
            };
            removed += 1;
            match Saved::from_value(&tree) {
                Ok(_) => assert!(
                    OPTIONAL.contains(&k.as_str()) || chamfer_kind,
                    "removing {k} was accepted"
                ),
                Err(e) => {
                    refused += 1;
                    assert!(resolves(&tree, &e.path));
                }
            }
        }
    }
    assert!(
        removed > 1000 && refused > removed / 2,
        "{removed} removed, {refused} refused"
    );
}
