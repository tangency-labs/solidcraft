use super::{RouteCreateParams, RouteDeleteParams, RouteEditParams};
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn route_params_list_their_keys() {
    assert_keys(input_schema_for::<RouteCreateParams>(), &["anchors", "name", "od"]);
    assert_keys(input_schema_for::<RouteEditParams>(), &["anchors", "name", "od", "route"]);
    assert_keys(input_schema_for::<RouteDeleteParams>(), &["route"]);
}
