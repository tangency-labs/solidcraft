//! A flat end moved in beside a notch whose floor is level with the lower edge of the end's bevel
//! (scx PF12230).
use super::*;
use solidcraft_derive::json;

/// A 20 mm block with a 3 mm bevel on its edge x = 20, z = 20 and a notch 6 wide through it, floor at
/// z = 17, where the bevel ends; its end x = 20 moved in by `by`.
fn moved_in(notch: f64, by: f64, command: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Part"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 10, 20]], "distance": 3}));
    run(&mut s, "solid.box", json!({"corner": [-5, notch, 17], "length": 30, "width": 6, "height": 10, "operation": "cut", "targets": ["Part"]}));
    // on the end, beside the notch and below its floor
    let at = json!([20, if notch > 2.0 { 1 } else { 19 }, 5]);
    match command {
        "solid.transform_face" => run(&mut s, command, json!({"body": "Part", "face": at, "translate": [-by, 0, 0]})),
        _ => run(&mut s, command, json!({"body": "Part", "faces": [at], "distance": -by})),
    };
    s
}

/// The end comes in and nothing else moves: the block up to x = 20 - by. Below the floor that is
/// 17 x 20 x (20 - by); above it, over the 14 mm beside the notch, 3 x (20 - by) less what is left of the
/// bevel's triangle, (3 - by)^2 / 2. scx 0.3.0's Move Face lost that triangle: 0.63 and 30.87 mm^3 too much, unsaid.
#[test]
fn an_end_moved_in_beside_a_notch_level_with_its_bevel_keeps_the_bevel() {
    let mut wrong = Vec::new();
    for notch in [0.0, 7.0] {
        for by in [0.3, 2.1] {
            let want = 17.0 * 20.0 * (20.0 - by) + 14.0 * (3.0 * (20.0 - by) - (3.0 - by) * (3.0 - by) / 2.0);
            for command in ["solid.transform_face", "solid.offset_face"] {
                let got = volume(&mut moved_in(notch, by, command));
                if (got - want).abs() > 1e-6 {
                    wrong.push(format!("{command} by {by}, notch from y = {notch}: {got} not {want}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
