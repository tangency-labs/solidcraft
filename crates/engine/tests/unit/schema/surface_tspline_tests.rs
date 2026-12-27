use super::{MovePointsParams, NetParams, SquaresParams, TsplineParams};
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<TsplineParams>(),
        &["body_name", "body_names", "centred", "degree", "name", "participants", "plane", "size", "spans"],
    );
    assert_keys(input_schema_for::<MovePointsParams>(), &["by", "feature", "points", "to"]);
    assert_keys(input_schema_for::<SquaresParams>(), &["feature", "squares"]);
    assert_keys(input_schema_for::<NetParams>(), &["feature"]);
}
