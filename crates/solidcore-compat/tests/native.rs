// Written for solidcorex. Apache-2.0.
//! The `SCBREP05` value reader: round trips to the bit, every cause at its offset, caps before
//! allocation, a real file, and the value-level half of each of the pin's ten `native.rs` tests
//! (research 81's inventory rows; the record-level half is 86 `IS1b`'s, named on each test).

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod common;

use common::{float_offsets, object, same};
use solidcraft_solidcore_compat::{DecodeCause, Limits, MAGIC, Value, decode_value};
use scx_num::error::ErrorKind;

fn decode(bytes: &[u8]) -> Result<Value, solidcraft_solidcore_compat::DecodeError> {
    decode_value(bytes, &Limits::FORMAT)
}

fn cause(bytes: &[u8]) -> (usize, DecodeCause) {
    let e = decode(bytes).unwrap_err();
    (e.at, e.cause)
}

fn floats(xs: &[f64]) -> Value {
    Value::Array(xs.iter().map(|&x| Value::Float(x)).collect())
}

/// A tree in the shape of the pin's smallest saved body (one isolated point, coloured), with a
/// negative integer and a text beside it so every tag appears.
fn point() -> Value {
    object(vec![
        (
            "metadata",
            object(vec![
                ("boundaries", Value::Null),
                ("color", floats(&[0.1, 0.5, 0.9])),
                ("history", Value::Null),
                ("name", Value::Text("point é".to_owned())),
                ("offset", Value::Negative(-3)),
                ("preserve_boundaries", Value::Bool(false)),
                ("version", Value::Unsigned(3)),
            ]),
        ),
        (
            "runtime",
            object(vec![
                ("coarse_missing", Value::Null),
                ("size", Value::Float(2.5)),
            ]),
        ),
        (
            "solid",
            object(vec![
                ("edges", Value::Array(vec![])),
                ("faces", Value::Array(vec![])),
                (
                    "regions",
                    Value::Array(vec![object(vec![
                        ("shells", Value::Array(vec![Value::Unsigned(0)])),
                        ("void", Value::Bool(true)),
                    ])]),
                ),
                (
                    "shells",
                    Value::Array(vec![object(vec![(
                        "Vertex",
                        object(vec![("vertex", Value::Unsigned(0))]),
                    )])]),
                ),
                ("tolerance", Value::Float(1e-7)),
                ("version", Value::Unsigned(4)),
                (
                    "vertices",
                    Value::Array(vec![object(vec![
                        ("point", floats(&[1., -2.5, 3e5])),
                        ("tolerance", Value::Float(1e-7)),
                    ])]),
                ),
            ]),
        ),
    ])
}

/// `xs` nested `depth` arrays deep (the innermost at depth `depth`).
fn nested(depth: usize, inner: Value) -> Value {
    (0..depth).fold(inner, |v, _| Value::Array(vec![v]))
}

/// The pin's real file: #17016's pre-fillet body, saved by SolidCraft 0.44.1 (tests/data/README.md).
const ISSUE_17016: &[u8] = include_bytes!("data/issue_17016_six_section_loft_boss.brep");

// ---- the pin's ten tests, value level ----------------------------------------------------

/// `a_file_is_its_record_number_for_number`: a decoded tree is the encoded one, number for
/// number, and writing it again gives the same bytes.
#[test]
fn a_file_is_its_tree_number_for_number() {
    let tree = point();
    let bytes = common::file(&tree);
    assert!(bytes.starts_with(&MAGIC));
    let back = decode(&bytes).unwrap();
    assert!(same(&back, &tree));
    assert_eq!(common::file(&back), bytes);
}

/// `existing_errors_precede_nonfinite_metadata`: one pass in byte order, so the first fault
/// in the file is the one reported; the size before the magic, the magic before the value. The
/// record's own order (version, counts, colour, paint, runtime) is `IS1b`'s.
#[test]
fn the_first_fault_in_byte_order_is_reported() {
    let mut bytes = common::file(&Value::Array(vec![Value::Float(1.0), Value::Float(2.0)]));
    let [a, b] = float_offsets(&Value::Array(vec![Value::Float(1.0), Value::Float(2.0)]))[..]
    else {
        panic!()
    };
    bytes[b + 1..b + 9].copy_from_slice(&f64::NAN.to_le_bytes());
    bytes[a] = 9;
    assert_eq!(cause(&bytes), (a, DecodeCause::UnknownTag { found: 9 }));
    bytes[a] = 5;
    assert_eq!(cause(&bytes), (b, DecodeCause::NonFinite));
    let mut small = Limits::FORMAT;
    small.bytes = 8;
    let e = decode_value(b"NOTABODYFILE", &small).unwrap_err();
    assert!(matches!(
        e.cause,
        DecodeCause::TooLarge {
            bytes: 12,
            limit: 8
        }
    ));
    assert_eq!(cause(b"NOTABODYFILE"), (0, DecodeCause::NotNative));
}

/// `finite_writer_limits_and_empty_metadata`: empty collections round trip; a float of size
/// 1e12 reads and the next one up is refused, as the pin's writer refuses it; nesting to
/// depth 40 reads and to 60 is refused (the cap is 48).
#[test]
fn writer_limits_and_empty_collections() {
    for empty in [
        Value::Array(vec![]),
        object(vec![]),
        object(vec![("", Value::Array(vec![]))]),
    ] {
        let bytes = common::file(&empty);
        assert!(same(&decode(&bytes).unwrap(), &empty));
    }
    for x in [1e12, -1e12] {
        assert!(same(
            &decode(&common::file(&Value::Float(x))).unwrap(),
            &Value::Float(x)
        ));
        let past = f64::from_bits(x.to_bits() + 1);
        assert_eq!(
            cause(&common::file(&Value::Float(past))),
            (8, DecodeCause::FloatTooLarge)
        );
    }
    assert_eq!(
        cause(&common::file(&Value::Float(1e13))).1,
        DecodeCause::FloatTooLarge
    );
    assert!(decode(&common::file(&nested(40, Value::Null))).is_ok());
    assert!(decode(&common::file(&nested(48, Value::Null))).is_ok());
    for depth in [49, 60] {
        let (at, c) = cause(&common::file(&nested(depth, Value::Null)));
        assert_eq!(c, DecodeCause::TooDeep { limit: 48 });
        assert_eq!(at, 8 + 49 * 5, "the value at depth 49 is the one refused");
    }
}

/// `malformed_files_are_refused_and_never_panic`: every truncation, every byte flipped,
/// a huge count and trailing data are refused, never a panic.
#[test]
fn malformed_files_are_refused_and_never_panic() {
    let bytes = common::file(&point());
    for n in 0..bytes.len() {
        let e = decode(&bytes[..n]).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Refused, "{n}: {:?}", e.cause);
    }
    for i in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[i] ^= 0xff;
        if let Ok(v) = decode(&bad) {
            assert_eq!(
                common::file(&v),
                bad,
                "a file that reads is the tree's one spelling"
            );
        }
    }
    for i in (0..ISSUE_17016.len()).step_by(211) {
        let mut bad = ISSUE_17016.to_vec();
        bad[i] ^= 0xff;
        if let Ok(v) = decode(&bad) {
            assert_eq!(common::file(&v), bad);
        }
    }
    let mut huge = MAGIC.to_vec();
    huge.push(7);
    huge.extend(u32::MAX.to_le_bytes());
    assert_eq!(
        cause(&huge),
        (
            9,
            DecodeCause::TooManyItems {
                count: u32::MAX,
                limit: 1_000_000
            }
        )
    );
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(cause(&trailing), (bytes.len(), DecodeCause::Trailing));
}

/// `metadata_that_disagrees_with_its_record_is_refused`: the value level's part is the pin's
/// `check_value` (a float of 1e13 refused anywhere). Face-source counts and colour ranges are
/// `IS1b`'s.
#[test]
fn a_float_past_the_cap_is_refused_anywhere() {
    let tree = object(vec![("x", Value::Float(1e13))]);
    let at = float_offsets(&tree)[0];
    assert_eq!(
        cause(&common::file(&tree)),
        (at, DecodeCause::FloatTooLarge)
    );
}

/// `nonfinite_boundary_is_refused`: a NaN deep in the metadata is refused where it stands.
#[test]
fn nonfinite_boundary_is_refused() {
    let tree = object(vec![(
        "boundaries",
        Value::Array(vec![Value::Array(vec![floats(&[0.0, 0.0, 0.0])])]),
    )]);
    let mut bytes = common::file(&tree);
    let at = float_offsets(&tree)[0];
    bytes[at + 1..at + 9].copy_from_slice(&f64::NAN.to_le_bytes());
    assert_eq!(cause(&bytes), (at, DecodeCause::NonFinite));
}

/// `nonfinite_metadata_fields_are_refused`: a NaN or an infinity in any float field.
#[test]
fn nonfinite_floats_are_refused_in_every_field() {
    let tree = point();
    let bytes = common::file(&tree);
    let at = float_offsets(&tree);
    assert_eq!(at.len(), 9);
    for bad in [f64::NAN, -f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for &a in &at {
            let mut b = bytes.clone();
            b[a + 1..a + 9].copy_from_slice(&bad.to_le_bytes());
            assert_eq!(cause(&b), (a, DecodeCause::NonFinite));
        }
    }
}

/// `runtime_size_negative_file_refused`: a negative size is a value like any other here; the
/// record's rule (a size is not negative) is `IS1b`'s, so this reads.
#[test]
fn a_negative_float_reads_at_the_value_level() {
    let tree = object(vec![("size", Value::Float(-1.0))]);
    assert!(same(&decode(&common::file(&tree)).unwrap(), &tree));
}

/// `runtime_size_valid_bits_and_bytes_roundtrip`: 0, -0, 2.5 and 1e12 keep their bits.
#[test]
fn float_bits_round_trip() {
    for x in [0.0_f64, -0.0, 2.5, 1e12] {
        let bytes = common::file(&Value::Float(x));
        let back = decode(&bytes).unwrap();
        assert_eq!(back.as_f64().unwrap().to_bits(), x.to_bits());
        assert_eq!(common::file(&back), bytes);
    }
}

/// `source_variants_and_finite_bytes`: -0, 1e-300 and the smallest subnormal keep their bits
/// in nested positions; a chain nested to depth 40 reads and one of 60 is refused. The face
/// source variants are `IS1b`'s.
#[test]
fn tiny_floats_keep_their_bits_nested() {
    let tree = object(vec![(
        "boundaries",
        Value::Array(vec![Value::Array(vec![floats(&[
            -0.,
            1e-300,
            f64::from_bits(1),
        ])])]),
    )]);
    let bytes = common::file(&tree);
    let back = decode(&bytes).unwrap();
    assert!(same(&back, &tree));
    assert_eq!(common::file(&back), bytes);
    let chain = |depth| (0..depth).fold(Value::Null, |v, _| object(vec![("source", v)]));
    assert!(decode(&common::file(&chain(40))).is_ok());
    assert_eq!(
        cause(&common::file(&chain(60))).1,
        DecodeCause::TooDeep { limit: 48 }
    );
}

// ---- every cause --------------------------------------------------------------------------

#[test]
fn the_magic_and_the_version() {
    assert_eq!(cause(b""), (0, DecodeCause::Truncated));
    assert_eq!(cause(b"SCB"), (0, DecodeCause::Truncated));
    assert_eq!(cause(b"SCBREP0"), (0, DecodeCause::Truncated));
    assert_eq!(cause(b"SCBREP05"), (8, DecodeCause::Truncated));
    assert_eq!(cause(b"SCBX"), (0, DecodeCause::NotNative));
    assert_eq!(cause(b"\0"), (0, DecodeCause::NotNative));
    let e = decode(b"SCBREP04\0").unwrap_err();
    assert_eq!((e.at, e.cause), (6, DecodeCause::Version { found: *b"04" }));
    assert_eq!(e.kind(), ErrorKind::Unsupported);
    assert_eq!(
        cause(b"SCBREP06\0").1,
        DecodeCause::Version { found: *b"06" }
    );
}

#[test]
fn every_refusal_at_its_offset() {
    let file = |body: &[u8]| [&MAGIC[..], body].concat();
    assert_eq!(
        cause(&file(&[9])),
        (8, DecodeCause::UnknownTag { found: 9 })
    );
    assert_eq!(
        cause(&file(&[255])),
        (8, DecodeCause::UnknownTag { found: 255 })
    );
    assert_eq!(cause(&file(&[5, 0, 0])), (9, DecodeCause::Truncated));
    let mut signed = vec![3];
    signed.extend(0_i64.to_le_bytes());
    assert_eq!(cause(&file(&signed)), (8, DecodeCause::NonCanonical));
    let mut signed = vec![3];
    signed.extend(i64::MIN.to_le_bytes());
    assert_eq!(decode(&file(&signed)).unwrap(), Value::Negative(i64::MIN));
    let mut text = vec![7, 2, 0, 0, 0, 0, 6];
    common::text("\u{fffd}", &mut text);
    let n = text.len();
    text[n - 1] = 0xff;
    assert_eq!(cause(&file(&text)), (15, DecodeCause::NotUtf8));
    // An object's keys: ascending, unique.
    for (keys, want) in [
        (["a", "a"], DecodeCause::DuplicateKey),
        (["b", "a"], DecodeCause::KeyOrder),
        (["ab", "a"], DecodeCause::KeyOrder),
    ] {
        let mut o = vec![8];
        common::count(2, &mut o);
        common::text(keys[0], &mut o);
        o.push(0);
        let second = 8 + o.len();
        common::text(keys[1], &mut o);
        o.push(0);
        assert_eq!(cause(&file(&o)), (second, want));
    }
    let mut o = vec![8];
    common::count(2, &mut o);
    for k in ["a", "ab"] {
        common::text(k, &mut o);
        o.push(0);
    }
    let back = decode(&file(&o)).unwrap();
    assert_eq!(
        back.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["a", "ab"]
    );
    assert_eq!(back.as_object().unwrap().get("ab"), Some(&Value::Null));
    assert_eq!(back.as_object().unwrap().get("b"), None);
}

#[test]
fn the_caps_each_refuse_at_their_field() {
    let mut tight = Limits::FORMAT;
    tight.values = 4;
    tight.items = 3;
    tight.depth = 2;
    tight.text_bytes = 3;
    let at = |v: &Value| decode_value(&common::file(v), &tight).map_err(|e| (e.at, e.cause));
    let three = Value::Array(vec![Value::Null; 3]);
    assert!(at(&three).is_ok());
    assert_eq!(
        at(&Value::Array(vec![Value::Null; 4])),
        Err((9, DecodeCause::TooManyItems { count: 4, limit: 3 }))
    );
    // Four values in all: the inner array's two items would make five, refused at its count.
    assert_eq!(
        at(&Value::Array(vec![
            Value::Null,
            Value::Array(vec![Value::Null, Value::Null])
        ])),
        Err((15, DecodeCause::TooManyValues { limit: 4 }))
    );
    assert_eq!(at(&nested(2, Value::Null)), Ok(nested(2, Value::Null)));
    assert_eq!(
        at(&nested(3, Value::Null)),
        Err((8 + 3 * 5, DecodeCause::TooDeep { limit: 2 }))
    );
    assert_eq!(
        at(&Value::Text("abc".into())),
        Ok(Value::Text("abc".into()))
    );
    assert_eq!(
        at(&Value::Text("abcd".into())),
        Err((9, DecodeCause::TextTooLong { len: 4, limit: 3 }))
    );
    assert_eq!(
        at(&object(vec![("abcd", Value::Null)])),
        Err((13, DecodeCause::TextTooLong { len: 4, limit: 3 }))
    );
}

/// A count is checked against the bytes left after those owed to the collections already
/// open, so nested claims cannot each reserve the rest of the file: a chain of arrays each
/// claiming 1,000,000 items, with a few bytes behind them, is refused at the second count,
/// before its slots are allocated.
#[test]
fn nested_claims_cannot_share_the_bytes_left() {
    let mut body = MAGIC.to_vec();
    for _ in 0..48 {
        body.push(7);
        common::count(1_000_000, &mut body);
    }
    body.extend(std::iter::repeat_n(0_u8, 1_000_000));
    assert_eq!(cause(&body), (8 + 5 + 1, DecodeCause::Truncated));
    // An object entry owes five bytes: a count of n needs 5n left.
    let mut o = MAGIC.to_vec();
    o.push(8);
    common::count(3, &mut o);
    o.extend([0; 14]);
    assert_eq!(cause(&o), (9, DecodeCause::Truncated));
    // The values owed count too: an array of 3 whose first item claims 2 more, under a cap
    // of 5 values, is refused at the inner count (1 + 3 + 2 > 5).
    let mut tight = Limits::FORMAT;
    tight.values = 5;
    let v = Value::Array(vec![
        Value::Array(vec![Value::Null; 2]),
        Value::Null,
        Value::Null,
    ]);
    let e = decode_value(&common::file(&v), &tight).unwrap_err();
    assert_eq!(
        (e.at, e.cause),
        (14, DecodeCause::TooManyValues { limit: 5 })
    );
}

#[test]
fn the_size_cap_is_checked_first() {
    let mut small = Limits::FORMAT;
    small.bytes = 9;
    assert!(decode_value(&common::file(&Value::Null), &small).is_ok());
    let e = decode_value(&common::file(&Value::Bool(true))[..], &small);
    assert!(e.is_ok());
    let e = decode_value(&common::file(&Value::Array(vec![])), &small).unwrap_err();
    assert_eq!(
        e.cause,
        DecodeCause::TooLarge {
            bytes: 13,
            limit: 9
        }
    );
    assert_eq!(e.kind(), ErrorKind::Exhausted);
}

#[test]
fn causes_have_names_kinds_and_messages() {
    let e = decode(b"SCBREP05\x09").unwrap_err();
    assert_eq!(e.name(), "unknown_tag");
    assert_eq!(e.to_string(), "body file unreadable at byte 8");
    let source = std::error::Error::source(&e).unwrap().to_string();
    assert_eq!(source, "unknown tag 9");
}

// ---- a real file --------------------------------------------------------------------------

/// The pin's saved body reads, has the record's three parts and its 16 faces, and writing the
/// tree again gives the file byte for byte (so solidcore's writer spells keys ascending and
/// non-negative integers unsigned, as this reader requires).
#[test]
fn the_pins_saved_body_reads_and_writes_back_byte_for_byte() {
    let tree = decode(ISSUE_17016).unwrap();
    let top = tree.as_object().unwrap();
    assert_eq!(
        top.keys().collect::<Vec<_>>(),
        ["metadata", "runtime", "solid"]
    );
    let solid = top.get("solid").unwrap().as_object().unwrap();
    assert_eq!(solid.get("version").unwrap().as_u64(), Some(4));
    assert_eq!(solid.get("faces").unwrap().as_array().unwrap().len(), 16);
    assert_eq!(common::file(&tree), ISSUE_17016);
    for n in (0..ISSUE_17016.len()).step_by(97) {
        assert_eq!(
            decode(&ISSUE_17016[..n]).unwrap_err().kind(),
            ErrorKind::Refused
        );
    }
}
