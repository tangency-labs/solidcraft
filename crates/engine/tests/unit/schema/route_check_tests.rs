use super::RouteCheckParams;
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn route_check_params_list_their_keys() {
    assert_keys(
        input_schema_for::<RouteCheckParams>(),
        &[
            "against",
            "anchors",
            "budget_s",
            "cut_length",
            "from",
            "index",
            "joint",
            "lengths",
            "od",
            "radius",
            "route",
            "samples",
            "solved_against",
            "study",
            "to",
            "wall",
        ],
    );
}

/// The anchor's own keys: what an entry of `anchors` takes, the `round` flag and a cable's
/// `direction` and `slides`, and a flat cable's `normal`, included.
#[test]
fn route_check_anchor_lists_its_keys() {
    let binding = input_schema_for::<RouteCheckParams>();
    let schema = binding.as_value();
    let item = &schema["properties"]["anchors"]["items"];
    let anchor = match item.get("properties") {
        Some(properties) => properties,
        None => &schema["$defs"]["RouteAnchorParam"]["properties"],
    };
    let mut keys: Vec<&str> = anchor.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["direction", "normal", "occurrence", "point", "radius", "round", "slides"]);
}
