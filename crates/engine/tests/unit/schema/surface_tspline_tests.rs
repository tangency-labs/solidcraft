use super::{
    AttachParams, BandParams, ContinueParams, DetachParams, EdgeOrderParams, FillParams, JoinParams, MarkParams, MovePointsParams, NetParams,
    ReplaceParams, SquaresParams, TsplineEdited, TsplineParams, TsplineSheetSide,
};
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<TsplineParams>(),
        &["body_name", "body_names", "centred", "degree", "name", "participants", "plane", "sides", "size", "spans"],
    );
    assert_keys(input_schema_for::<MovePointsParams>(), &["by", "feature", "points", "to"]);
    assert_keys(input_schema_for::<SquaresParams>(), &["feature", "squares"]);
    assert_keys(input_schema_for::<NetParams>(), &["feature"]);
    assert_keys(input_schema_for::<AttachParams>(), &["body", "chart", "curves", "edges", "feature", "order", "side"]);
    assert_keys(input_schema_for::<DetachParams>(), &["chart", "feature", "side"]);
    assert_keys(input_schema_for::<ContinueParams>(), &["chart", "edge", "face", "feature", "side"]);
    assert_keys(input_schema_for::<EdgeOrderParams>(), &["chart", "edge", "feature", "order", "side"]);
    assert_keys(
        input_schema_for::<FillParams>(),
        &["body", "body_name", "body_names", "corners", "degree", "edges", "join", "name", "order", "orders", "participants", "spans"],
    );
    assert_keys(input_schema_for::<JoinParams>(), &["feature", "join"]);
    assert_keys(input_schema_for::<BandParams>(), &["band", "chart", "feature", "side"]);
    assert_keys(input_schema_for::<MarkParams>(), &["as", "at", "feature", "to"]);
    assert_keys(
        input_schema_for::<ReplaceParams>(),
        &["body", "body_name", "body_names", "degree", "face", "name", "order", "orders", "participants", "spans"],
    );
}

/// A fill's `spans` offer 2 to 16, the kernel's own range (the schema's attribute is a literal, so
/// this keeps the two together); its order offers the attachment's words, or null for the default; an edge's order with
/// another key is refused.
#[test]
fn a_fills_spans_and_orders_are_the_kernels() {
    let schema = input_schema_for::<FillParams>();
    let v = schema.as_value();
    let range = solidcraft_kernel::tspline::FILL_SPANS;
    let want = (u64::try_from(*range.start()).ok(), u64::try_from(*range.end()).ok());
    assert_eq!((v["properties"]["spans"]["minimum"].as_u64(), v["properties"]["spans"]["maximum"].as_u64()), want, "{v}");
    assert_eq!(v["properties"]["order"]["enum"], serde_json::json!(["g0", "g1", "g2", null]), "{v}");
    let read = |p: serde_json::Value| serde_json::from_value::<FillParams>(p);
    let q = read(serde_json::json!({"edges": [[0, 0, 0]], "orders": [{"edge": [1, 0, 0], "order": "g0"}]})).unwrap();
    assert_eq!((q.spans, q.join, q.orders.map(|o| o.len())), (None, None, Some(1)));
    assert!(read(serde_json::json!({"edges": [[0, 0, 0]], "orders": [{"edge": [1, 0, 0], "order": "g0", "g": "g1"}]})).is_err());
}

/// A square is `[s, t]` (chart 0) or `{chart, at: [s, t]}`, and both read as the same pick; a
/// square object with another key, a negative chart or a point of three numbers is refused.
#[test]
fn a_square_is_a_point_or_a_point_in_a_chart() {
    let read = |v: serde_json::Value| serde_json::from_value::<SquaresParams>(serde_json::json!({"feature": "S", "squares": [v]}));
    let pick = |v: serde_json::Value| read(v).ok().and_then(|q| q.squares.first().map(|p| p.chart_and_at()));
    assert_eq!(pick(serde_json::json!([1.5, 2.5])), Some((0, [1.5, 2.5])));
    assert_eq!(pick(serde_json::json!({"chart": 2, "at": [1.5, 2.5]})), Some((2, [1.5, 2.5])));
    for bad in [
        serde_json::json!({"chart": 2, "at": [1.5, 2.5], "side": "s0"}),
        serde_json::json!({"chart": -1, "at": [1.5, 2.5]}),
        serde_json::json!({"chart": 0.5, "at": [1.5, 2.5]}),
        serde_json::json!({"at": [1.5, 2.5]}),
        serde_json::json!([1.5, 2.5, 3.5]),
    ] {
        assert!(read(bad.clone()).is_err(), "{bad}");
    }
    let schema = input_schema_for::<SquaresParams>();
    let items = &schema.as_value()["properties"]["squares"]["items"];
    assert!(items.get("anyOf").is_some() || items.get("$ref").is_some(), "{items}");
}

/// The words the side and order fields offer are the ones the handlers read.
#[test]
fn the_side_and_order_words_are_listed() {
    let attach = input_schema_for::<AttachParams>();
    let v = attach.as_value();
    assert_eq!(v["properties"]["side"]["enum"], serde_json::json!(["s0", "s1", "t0", "t1"]), "{v}");
    assert_eq!(v["properties"]["order"]["enum"], serde_json::json!(["g0", "g1", "g2"]), "{v}");
}

/// `sides` offers 3 to 8, the document's own range (the schema's attribute is a literal, so this
/// keeps the two together), and reads as a whole number: what `surface.tspline` takes.
#[test]
fn the_sides_of_a_start_are_three_to_eight() {
    let schema = input_schema_for::<TsplineParams>();
    let v = schema.as_value();
    let sides = &v["properties"]["sides"];
    let range = solidcraft_doc::tspline_surface::SIDES;
    let want = (u64::try_from(*range.start()).ok(), u64::try_from(*range.end()).ok());
    assert_eq!((sides["minimum"].as_u64(), sides["maximum"].as_u64()), want, "{v}");
    assert_eq!(want, (Some(3), Some(8)));
    let read = |p: serde_json::Value| serde_json::from_value::<TsplineParams>(p).map(|q| q.sides);
    assert_eq!(read(serde_json::json!({"size": [40, 30], "sides": 5})).ok(), Some(Some(5)));
    assert_eq!(read(serde_json::json!({"size": [40, 30]})).ok(), Some(None));
    for bad in [serde_json::json!(-1), serde_json::json!(5.5), serde_json::json!("five"), serde_json::json!([5])] {
        assert!(read(serde_json::json!({"size": [40, 30], "sides": bad})).is_err(), "{bad}");
    }
}

/// An edit's reply names the side attach, detach or continue named as `side: {chart, side}`, and
/// leaves the key out for other edits, so a reply without one reads as before.
#[test]
fn an_edit_reply_names_its_side_of_the_sheet_only_when_it_has_one() {
    let reply = |side: Option<TsplineSheetSide>| {
        serde_json::to_value(TsplineEdited {
            feature: 1,
            edited: "S".into(),
            points: 9,
            lines: [3, 3],
            closed: Vec::new(),
            round_star: Vec::new(),
            side,
            refitted: None,
        })
        .unwrap()
    };
    let named = reply(Some(TsplineSheetSide { chart: 1, side: "t1".into() }));
    assert_eq!(named["side"], serde_json::json!({"chart": 1, "side": "t1"}), "{named}");
    let plain = reply(None);
    assert!(plain.get("side").is_none(), "{plain}");
}

/// A band is a fraction or `"spread"`, and must be given: what `surface.tspline.band` reads.
#[test]
fn a_band_is_a_fraction_or_spread() {
    let read = |p: serde_json::Value| serde_json::from_value::<BandParams>(p).map(|q| q.band);
    for band in [serde_json::json!(0.25), serde_json::json!("spread")] {
        assert_eq!(read(serde_json::json!({"feature": "S", "side": "t0", "band": band.clone()})).ok(), Some(band.clone()), "{band}");
    }
    assert!(read(serde_json::json!({"feature": "S", "side": "t0"})).is_err(), "a band must be given");
    let schema = input_schema_for::<BandParams>();
    assert!(schema.as_value()["properties"]["band"].get("anyOf").is_some(), "{}", schema.as_value());
}
