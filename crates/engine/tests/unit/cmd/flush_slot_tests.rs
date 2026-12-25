//! A slot cut right across a turned block, past a box joined flush to it, keeps both pieces
//! (#39657). The corners are typed with 3 or 4 decimals, so the box's wall crosses the block's
//! side, or the slot's wall, at a hair's angle.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

use crate::Session;

/// `drawn` run in a new design: the volume, and the number of closed boundaries of its bodies.
fn cut(drawn: &[(&str, Value)]) -> (f64, usize) {
    let mut s = Session::default();
    for (command, params) in drawn {
        s.execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.iter().all(|b| b["closed"] == true), "{m}");
    let shells = |b: &Value| b["kernel"]["shells"].as_u64().unwrap() as usize;
    let volume = m["total"]["volume_mm3"].as_f64().unwrap();
    (volume, bodies.iter().map(shells).sum())
}

/// Block 48 x 32 x 24 turned 8.5 degrees. Joined box 44 x 4 x 4 along its near side, 4 past its
/// end. Pocket 36 x 4 x 16 from the left. Slot 8 wide, 20 from the left, flush with the far side.
/// Left of the slot 20 x 32 x 24 - 20 x 4 x 16 = 14,080; right of it 20 x 32 x 24 + 4 x 4 x 4 -
/// 8 x 4 x 16 = 14,912 (the pocket ends 8 past the slot).
#[test]
fn a_flush_slot_keeps_both_pieces_of_a_turned_block_with_a_box_along_its_side() {
    let drawn = [
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S1"})),
        ("sketch.line", json!({"points": [[0.0, 0.0], [47.4728, 7.0949], [42.7429, 38.7434], [-4.7299, 31.6485]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S1", "distance": 24, "operation": "new", "body_name": "A"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 16], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S2"})),
        ("sketch.line", json!({"points": [[7.9121, 1.1825], [51.4288, 7.6861], [50.8376, 11.6422], [7.3209, 5.1385]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S2", "distance": 4, "operation": "join", "targets": ["A"]})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S3"})),
        ("sketch.line", json!({"points": [[-7.5035, 23.1451], [32.0571, 29.0575], [31.4659, 33.0136], [-8.0947, 27.1012]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S3", "distance": 20, "operation": "cut", "targets": ["A"]})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, -4], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S4"})),
        ("sketch.line", json!({"points": [[20.3716, -0.9999], [28.2837, 0.1826], [22.9625, 35.7872], [15.0504, 34.6047]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S4", "distance": 32.0001, "operation": "new", "body_name": "T0"})),
        ("solid.combine", json!({"target": "A", "tools": ["T0"], "operation": "cut"})),
    ];
    let (volume, pieces) = cut(&drawn);
    assert!((volume - 28_992.0).abs() < 0.5, "{volume}");
    assert_eq!(pieces, 2);
}

/// Block 12 x 8 x 6 turned 69.1 degrees. Joined box 2 x 2 x 2 at its end, 3 to 5 across, 1 above
/// the top. Slot 1 wide, 3 to 4 across: its wall flush with the box's, its top with the box's top.
/// Before the slot 12 x 3 x 6 = 216; past it 12 x 4 x 6 + 2 x 1 x 1 = 290.
#[test]
fn a_flush_slot_keeps_both_pieces_of_a_turned_block_with_a_box_at_its_end() {
    let drawn = [
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S1"})),
        ("sketch.line", json!({"points": [[0.0, 0.0], [4.281, 11.21], [-3.193, 14.064], [-7.474, 2.854]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S1", "distance": 6, "operation": "new", "body_name": "A"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S2"})),
        ("sketch.line", json!({"points": [[-2.803, 1.07], [-2.089, 2.939], [-3.958, 3.652], [-4.671, 1.784]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S2", "distance": 2, "operation": "join", "targets": ["A"]})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, -1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S3"})),
        ("sketch.line", json!({"points": [[-3.159, 0.136], [1.835, 13.215], [0.901, 13.572], [-4.094, 0.493]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S3", "distance": 8, "operation": "new", "body_name": "T0"})),
        ("solid.combine", json!({"target": "A", "tools": ["T0"], "operation": "cut"})),
    ];
    let (volume, pieces) = cut(&drawn);
    assert!((volume - 506.0).abs() < 0.05, "{volume}");
    assert_eq!(pieces, 2);
}
