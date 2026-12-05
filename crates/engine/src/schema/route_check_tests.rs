use super::RouteCheckParams;
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn route_check_params_list_their_keys() {
    assert_keys(
        input_schema_for::<RouteCheckParams>(),
        &["against", "anchors", "budget_s", "cut_length", "from", "index", "joint", "od", "radius", "samples", "study", "to"],
    );
}
