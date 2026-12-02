use super::RouteCheckParams;
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn route_check_params_list_their_keys() {
    assert_keys(input_schema_for::<RouteCheckParams>(), &["anchors", "from", "index", "joint", "radius", "samples", "study", "to"]);
}
