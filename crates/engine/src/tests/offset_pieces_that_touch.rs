//! A face moved on a body whose separate pieces already lie on each other (#41357).

use super::*;
use solidcraft_derive::json;

/// The body `part` of the STEP file `file`, two boxes in one body of which the second one's end lies on
/// the first one's side, with a slot cut into the first from that side on.
fn slotted(file: &str, corner: [f64; 3], size: [f64; 3]) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let [length, width, height] = size;
    run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": height, "operation": "cut", "targets": ["part"]}));
    s
}

/// The one body's volume, whether it is closed, and how many closed skins it has.
fn part(s: &mut Session) -> (f64, bool, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    let b = &bodies[0];
    (b["volume_mm3"].as_f64().unwrap_or(f64::NAN), b["closed"] == json!(true), b["kernel"]["shells"].as_u64().unwrap())
}

/// #41357: `two-touching-boxes-one-body.step` holds the boxes (8.427, 0, 0) to (17.508, 3.068, 11.507) and
/// (0, 0, 0) to (8.427, 3.068, 4.927) as one body. The slot is 1.377 deep and goes from z 2.082 to
/// 4.36 through the first one's 9.081. Its floor moved up, or its ceiling down, fills 1.377 x 9.081 a
/// mm; the other way it takes as much. 2.2 deep, the slot passes the middle of the second one's end. Transform Face was refused where it fills: joined with what the
/// face swept, the two boxes became one and had a face that runs along itself. They stay two.
#[test]
fn a_slot_is_filled_beside_a_piece_that_lies_on_the_moved_one() {
    for depth in [1.377, 2.2] {
        let start = 9.081 * 3.068 * 11.507 + 8.427 * 3.068 * 4.927 - 9.081 * depth * 2.278;
        for (face, up) in [([16.8714, 0.6366, 2.082], 1.0), ([16.8714, 0.7404, 4.36], -1.0)] {
            for d in [0.25, 1.0, -0.25] {
                for (command, params) in [
                    ("solid.transform_face", json!({"body": "part", "face": face, "translate": [0, 0, up * d]})),
                    ("solid.offset_face", json!({"body": "part", "faces": [face], "distance": d})),
                ] {
                    let what = format!("{command} {face:?} by {d}, {depth} deep");
                    let mut s = slotted("two-touching-boxes-one-body.step", [8.427, 0.0, 2.082], [9.559, depth, 2.278]);
                    assert!(rel(part(&mut s).0, start) < 1e-9, "{what}, the slot: {}", part(&mut s).0);
                    run(&mut s, command, params);
                    let (got, closed, skins) = part(&mut s);
                    let want = start + depth * 9.081 * d;
                    assert!(rel(got, want) < 1e-9, "{what}: {got} not {want}");
                    assert!(closed && skins == 2, "{what}: closed {closed}, {skins} skins");
                }
            }
        }
    }
}

/// #41357: the same with a second box whose end lies only partly beside the slot, (0, 0.929, 0) to
/// (6.263, 5.739, 5.635) on (6.263, 0, 0) to (13.742, 6.588, 9.459), the slot 2.197 deep from z 3.038 to
/// 4.544. The slot's ceiling moved down 0.25 came out as an open body without a volume in 0.73.0, and
/// nothing said so. It is the solid with 2.197 x 7.479 x 0.25 more.
#[test]
fn a_face_moved_beside_a_piece_that_lies_on_part_of_it_leaves_no_open_body() {
    let start = 7.479 * 6.588 * 9.459 + 6.263 * 4.81 * 5.635 - 7.479 * 2.197 * 1.506;
    let mut s = slotted("two-boxes-touching-in-part-one-body.step", [6.263, 0.0, 3.038], [7.979, 2.197, 1.506]);
    assert!(rel(part(&mut s).0, start) < 1e-9, "the slot: {}", part(&mut s).0);
    run(&mut s, "solid.transform_face", json!({"body": "part", "face": [11.3025, 1.1095, 4.544], "translate": [0, 0, -0.25]}));
    let want = start + 2.197 * 7.479 * 0.25;
    let (got, closed, _) = part(&mut s);
    assert!(closed && rel(got, want) < 1e-9, "{got} not {want}, closed {closed}");
}
