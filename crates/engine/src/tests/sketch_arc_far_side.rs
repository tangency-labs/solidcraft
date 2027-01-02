//! A dimension from a line to an arc keeps the side of the line it was placed on (#45442).

use super::*;

/// A line (0, 0) to (10, 0) on the X axis from the Y axis, closed by an arc centred (5, `cy`).
/// Returns the session and the ids of the line and the arc.
fn half_disc(cy: f64) -> (Session, String, String) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let l = line["curves"][0].as_str().expect("the line").to_string();
    let ends = (format!("{l}.end"), format!("{l}.start"));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [5, cy], "start": ends.0, "end": ends.1}));
    let a = arc["curves"][0].as_str().expect("the arc").to_string();
    run(&mut s, "sketch.constraint.collinear", json!({"a": l, "b": "x"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": ends.1, "b": "y"}));
    (s, l, a)
}

/// The highest point of the sketch's arc and the degrees of freedom left.
fn top_and_dof(s: &mut Session, a: &str) -> (f64, u64) {
    let st = run(s, "sketch.inspect", json!({}));
    let arc = st["curves"].as_array().unwrap().iter().find(|c| c["id"] == a).expect("the arc");
    let cy = arc["center_at"][1].as_f64().expect("the centre");
    (cy + arc["radius"].as_f64().expect("the radius"), st["dof"].as_u64().expect("dof"))
}

fn dimension(s: &mut Session, axis: &str, arc: &str, value: f64) -> Value {
    run(s, "sketch.dimension", json!({"entities": [axis, arc], "far": [arc], "value": value}))
}

#[test]
fn a_half_disc_takes_its_width_and_its_height_in_either_order() {
    for width_first in [true, false] {
        let (mut s, _, a) = half_disc(0.0);
        let mut dims = [("y", 10.0), ("x", 5.0)];
        if !width_first {
            dims.reverse();
        }
        for (axis, value) in dims {
            dimension(&mut s, axis, &a, value);
        }
        let (top, dof) = top_and_dof(&mut s, &a);
        assert!((top - 5.0).abs() < 1e-6, "width first {width_first}: top at {top}");
        assert_eq!(dof, 0, "width first {width_first}");
    }
}

/// The height stays measured to the top when an edit takes the centre across the line.
#[test]
fn the_dimension_keeps_its_side_when_the_centre_crosses_the_line() {
    for (cy, far) in [(1.0, true), (0.0, true), (-1.125, false)] {
        let (mut s, l, a) = half_disc(cy);
        run(&mut s, "sketch.dimension", json!({"entities": [l], "value": 10}));
        let height = if far { dimension(&mut s, "x", &a, 6.0) } else { run(&mut s, "sketch.dimension", json!({"entities": ["x", a]})) };
        let p = height["param"].as_str().expect("param").to_string();
        for value in [7.0, 5.0, 3.0, 6.0] {
            run(&mut s, "parameters.change", json!({"name": p, "expression": format!("{value} mm")}));
            let (top, dof) = top_and_dof(&mut s, &a);
            assert!((top - value).abs() < 1e-6, "centre from {cy}: top at {top}, not {value}");
            assert_eq!(dof, 0);
        }
    }
}

#[test]
fn a_height_the_sketch_already_has_is_still_refused() {
    let (mut s, l, a) = half_disc(0.0);
    run(&mut s, "sketch.dimension", json!({"entities": [l], "value": 10}));
    dimension(&mut s, "x", &a, 5.0);
    let err = s.execute("sketch.dimension", &json!({"entities": ["x", a], "far": [a]})).expect_err("repeated").to_string();
    assert!(err.contains("already determined"), "{err}");
}
