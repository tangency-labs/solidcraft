//! Offset Face on a surface body (#38616).

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A sheet `Hat` of flat strips 50 wide along Y: a foot 30 wide at z = 3, an upright at x = 30 up
/// to z = 30, and a top 30 wide there. The foot faces up.
fn hat(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "H"}));
    run(s, "sketch.line", json!({"points": [[0, -3], [30, -3], [30, -30], [60, -30]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "H", "curves": ["l1", "l2", "l3"], "distance": 50, "body_name": "Hat"}));
}

/// The refusal names the body and what it is: it was "invalid argument for SMLib".
#[test]
fn offset_face_on_a_surface_body_says_it_needs_a_solid() {
    let mut s = crate::session();
    hat(&mut s);
    let e = s.execute("solid.offset_face", &json!({"body": "Hat", "faces": [[15, 25, 3]], "distance": -3})).unwrap_err().to_string();
    assert!(e.contains("Hat is a surface body, and Offset Face needs a solid"), "{e}");
}
