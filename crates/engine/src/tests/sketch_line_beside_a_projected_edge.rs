use super::*;

/// #42192: a 2 mm upright line dimensioned 100 mm from a box's projected left edge. The box's length
/// from 1300 back to 700 mm in one step brought it to the edge's other side, end for end, and the
/// sketch reported solved.
#[test]
fn a_short_line_keeps_its_side_of_a_projected_edge_when_the_box_gets_shorter() {
    for (length, from, half, y, size, far) in [(700.0, 100.0, 70.0, 40.0, 2.0, 1300.0), (520.0, 75.0, 55.0, 30.0, 1.5, 980.0)] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "L", "expression": format!("{length} mm")}));
        run(&mut s, "solid.box", json!({"length": "L", "width": 2.0 * half, "height": 10, "corner": [0, -half, -10]}));
        let plane = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        run(&mut s, "sketch.create", json!({"name": "S", "plane": plane, "project_edges": false}));
        let (low, high, middle) = (y - size / 2.0, y + size / 2.0, length / 2.0);
        for (id, points) in [
            ("mid", [[0.0, 0.0], [length, 0.0]]),
            ("axis", [[middle, 0.0], [middle, half]]),
            ("left", [[from, low], [from, high]]),
            ("right", [[length - from, low], [length - from, high]]),
            ("down", [[from, y], [from, -y]]),
            ("row", [[from, y], [length - from, y]]),
        ] {
            run(&mut s, "sketch.line", json!({"ids": [id], "points": points, "construction": true}));
        }
        for edge in [[0.0, 0.0, 0.0], [length, 0.0, 0.0], [middle, half, 0.0]] {
            run(&mut s, "sketch.project", json!({"refs": [{"edge": edge}], "construction": true}));
        }
        run(&mut s, "sketch.point", json!({"id": "p", "point": [from, y], "connect": false}));
        run(&mut s, "sketch.point", json!({"id": "m", "point": [middle, y], "connect": false}));
        for (kind, params) in [
            ("midpoint", json!({"a": "p", "b": "left"})),
            ("vertical", json!({"line": "left"})),
            ("midpoint", json!({"a": "mid.end", "b": "l2"})),
            ("midpoint", json!({"a": "axis.start", "b": "mid"})),
            ("midpoint", json!({"a": "axis.end", "b": "l3"})),
            ("coincident", json!({"a": "p", "b": "down.start"})),
            ("midpoint", json!({"a": "row.end", "b": "right"})),
            ("midpoint", json!({"a": "m", "b": "row"})),
            ("coincident", json!({"a": "axis", "b": "m"})),
        ] {
            run(&mut s, &format!("sketch.constraint.{kind}"), params);
        }
        for (entities, kind, value) in
            [(json!(["left"]), "length", size), (json!(["l1", "left"]), "distance", from), (json!(["p", "mid"]), "distance", y)]
        {
            run(&mut s, "sketch.dimension", json!({"entities": entities, "type": kind, "value": format!("{value} mm")}));
        }
        run(&mut s, "sketch.finish", json!({}));
        for to in [length, far, length, far, length] {
            run(&mut s, "parameters.change", json!({"name": "L", "expression": format!("{to} mm")}));
            let sketch = run(&mut s, "sketch.inspect", json!({"sketch": "S"}));
            assert_eq!(sketch["status"], "solved", "{to}");
            assert_eq!(sketch["failing"], json!([]), "{to}");
            let left = sketch["curves"].as_array().unwrap().iter().find(|c| c["id"] == "left").unwrap();
            for (end, at) in [("start_at", [from, low]), ("end_at", [from, high])] {
                let off = at.iter().enumerate().map(|(i, x)| (left[end][i].as_f64().unwrap() - x).abs()).fold(0.0, f64::max);
                assert!(off < 1e-6, "{length} at {to}: {left}");
            }
        }
    }
}
