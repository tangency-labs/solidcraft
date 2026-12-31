use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::drawing::dimension::{MAX_CHAIN_POINTS, MAX_SET_TARGETS};

use super::{AddParams, DimensionSet, EditParams, InspectParams, NUMBERED_SLOTS, RepairParams, SlotParam, TargetsSet};
use crate::schema::check::Contract;
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<AddParams>(),
        &[
            "alternate_unit",
            "angle_format",
            "decimals",
            "dry_run",
            "first_end",
            "fraction_denominator",
            "kind",
            "length_format",
            "line_through_mm",
            "offset_mm",
            "override_text",
            "role",
            "second_end",
            "text",
            "text_height",
            "text_to_mm",
            "tolerance",
            "view",
        ],
    );
    assert_keys(input_schema_for::<InspectParams>(), &["dimension"]);
    assert_keys(input_schema_for::<EditParams>(), &["dimension", "set"]);
    assert_keys(input_schema_for::<RepairParams>(), &["dimension", "pick", "slot"]);
    assert_keys(
        input_schema_for::<DimensionSet>(),
        &[
            "alternate_unit",
            "angle_format",
            "decimals",
            "diameter",
            "direction",
            "first_end",
            "fraction_denominator",
            "length_format",
            "line_through_mm",
            "linear",
            "offset_mm",
            "other_side",
            "override_text",
            "reading",
            "role",
            "second_end",
            "targets",
            "text",
            "text_direction",
            "text_height",
            "text_to_mm",
            "tolerance",
        ],
    );
    assert_keys(input_schema_for::<TargetsSet>(), &["add", "remove"]);
}

/// A repair's slot is one of six words, or a chain's point or a set's target by its number: the
/// last point a chain or the last target a set may have is taken, one past both, a negative number
/// and another word are refused.
#[test]
fn a_slot_is_a_word_or_a_chain_points_number() {
    let read = |v: Value| serde_json::from_value::<SlotParam>(v).map_err(|e| e.to_string());
    assert_eq!(NUMBERED_SLOTS, MAX_CHAIN_POINTS.max(MAX_SET_TARGETS));
    for last in [MAX_CHAIN_POINTS - 1, MAX_SET_TARGETS - 1] {
        assert_eq!(read(json!(last)), Ok(SlotParam::Point(last)));
    }
    assert_eq!(read(json!("b")), Ok(SlotParam::B));
    assert_eq!(read(json!("origin")), Ok(SlotParam::Origin));
    for v in [json!(NUMBERED_SLOTS), json!(-1), json!("c"), json!("Origin"), json!(1.5)] {
        assert!(read(v.clone()).is_err_and(|e| e.contains("a slot is")), "{v}: {:?}", read(v.clone()));
    }
}

#[test]
fn tolerance_contract_accepts_three_shapes_and_refuses_bad_ones() {
    use crate::schema::TypedContract;
    let add = TypedContract::<AddParams>::new();
    let edit = TypedContract::<EditParams>::new();
    let base = json!({"view": "0000000000001", "kind": {"length": {"edge": [0, 0, 0]}}});
    for tol in [json!({"plus": 0.1, "minus": 0.1}), json!({"upper": 20.1, "lower": 19.9}), json!({"fit": "H7"})] {
        let mut p = base.clone();
        p["tolerance"] = tol.clone();
        assert!(add.check(&p).is_empty(), "{tol}: {:?}", add.check(&p));
        let ep = json!({"dimension": "0000000000002", "set": {"tolerance": tol}});
        assert!(edit.check(&ep).is_empty(), "{ep}: {:?}", edit.check(&ep));
    }
    // `edit` accepts `null` to clear, whereas `add` refuses `null`.
    assert!(edit.check(&json!({"dimension": "0000000000002", "set": {"tolerance": null}})).is_empty());
    for bad_add in [
        json!({"view": "0000000000001", "kind": {"length": {"edge": [0, 0, 0]}}, "tolerance": null}),
        json!({"view": "0000000000001", "kind": {"length": {"edge": [0, 0, 0]}}, "tolerance": {"plus": 0.1}}),
        json!({"view": "0000000000001", "kind": {"length": {"edge": [0, 0, 0]}}, "tolerance": {"plus": 0.1, "minus": 0.1, "fit": "H7"}}),
        json!({"view": "0000000000001", "kind": {"length": {"edge": [0, 0, 0]}}, "tolerance": "H7"}),
    ] {
        assert!(!add.check(&bad_add).is_empty(), "expected contract failure: {bad_add}");
    }
}

/// Attach takes a dimension, a slot, a pick and `dry_run`. Its pick is one of three kinds, each as
/// add takes it with its own path; none, two kinds, another word and a bare point are refused.
#[test]
fn attach_params_have_a_schema() {
    use super::{AttachParams, AttachPickParam};
    assert_keys(input_schema_for::<AttachParams>(), &["dimension", "dry_run", "pick", "slot"]);
    let read = |v: Value| serde_json::from_value::<AttachPickParam>(v).map_err(|e| e.to_string());
    assert!(matches!(read(json!({"corner": {"point": [0, 0, 0], "path": [7]}})), Ok(AttachPickParam::Corner(c)) if c.path == [7]));
    assert!(matches!(read(json!({"edge": [1, 2, 3]})), Ok(AttachPickParam::Edge(e)) if e.path.is_empty()));
    assert!(matches!(read(json!({"face": {"body": "Box", "index": 2, "path": [3]}})), Ok(AttachPickParam::Face(f)) if f.path == [3]));
    for v in [json!({}), json!({"edge": [0, 0, 0], "face": [0, 0, 0]}), json!({"vertex": [0, 0, 0]}), json!([0, 0, 0])] {
        assert!(read(v.clone()).is_err_and(|e| e.contains("a pick is")), "{v}: {:?}", read(v.clone()));
    }
}
