use super::*;
use solidcraft_derive::json;

/// A sheet stitched twice, whose first stitch leaves a vertex at exactly twice the gap it covers.
/// In the second the edge there is made again: the gap is one rounding of a coordinate wider,
/// 1.3619082e-5 both as measured and as allowed, and the full check of the body refused it.
///
/// By hand: the floor is the 90 × 90 square at z = 2, 8100. The wavy wall's middle is y = 30 +
/// 18t² − 12t³ over x = 90t (a Bézier curve with the points' x evenly spaced), so at x = 30, where
/// the flat wall's middle crosses it, y = 30 + 14/9. The flat sheet goes from there to y = 90 and
/// from the plate's top at z = 4 to 24: (60 − 14/9) · 20 = 1168.8889. The wavy sheet goes from
/// x = 0 to 30 and, extended, from the floor to z = 24: its length ∫√(90² + (36t − 36t²)²) dt over
/// 0 to 1/3 is 30.0503044 (Simpson's rule), times 22 is 661.1067. Together 9929.9956.
#[test]
fn a_sheet_stitched_twice_at_a_corner_passes_the_whole_check() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 90, "width": 90, "height": 4, "body_name": "Part"}));
    run(&mut s, "sketch.create", json!({"name": "Wave", "plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 30], [30, 30], [60, 36], [90, 36]]}));
    run(&mut s, "surface.extrude", json!({"sketch": "Wave", "distance": 24, "body_name": "Middle", "curves": ["s1"]}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Middle"], "thickness": 4, "symmetric": true, "operation": "new", "body_name": "Wavy"}));
    run(&mut s, "sketch.create", json!({"name": "Section", "plane": {"origin": [0, 90, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    for ends in [json!([[28, 0], [32, 0]]), json!([[32, 0], [32, 24]]), json!([[32, 24], [28, 24]]), json!([[28, 24], [28, 0]])] {
        run(&mut s, "sketch.line", json!({"points": ends, "closed": false}));
    }
    run(&mut s, "solid.extrude", json!({"sketch": "Section", "distance": 90, "operation": "new", "body_name": "Flat"}));
    run(&mut s, "solid.combine", json!({"target": "Part", "tools": ["Wavy", "Flat"], "operation": "join"}));
    let edges = json!([[28, 33.388208332, 15], [32, 33.744547555, 15], [15, 32.447528486, 4]]);
    run(&mut s, "solid.fillet", json!({"body": "Part", "edges": edges, "radius": 3}));
    let sides = [
        ("Floor", json!([15, 15, 0])),
        ("Wavy1", json!([15, 32.447528486, 15.5])),
        ("Wavy2", json!([45, 35.009975124, 15.5])),
        ("Flat1", json!([32, 15, 15.5])),
        ("Flat2", json!([32, 45, 15.5])),
    ];
    for (name, face) in sides {
        run(&mut s, "surface.offset", json!({"body": "Part", "faces": [face], "distance": -2, "body_name": name}));
    }
    let up_to = json!({"body": "Floor", "point": [15, 15, 2]});
    run(&mut s, "surface.extend", json!({"body": "Wavy1", "edges": [[15, 30.444444444, 7]], "up_to": up_to}));
    let corners = [
        ("Wavy1", "Flat1", json!([15, 30.444444444, 15.5]), json!([30, 15, 15.5])),
        ("Wavy2", "Flat2", json!([45, 33, 15.5]), json!([30, 45, 15.5])),
    ];
    for (body, with, keep, keep_with) in corners {
        let trim = json!({"body": body, "with": with, "keep": keep, "keep_with": keep_with, "extend": true, "stitch": false});
        run(&mut s, "surface.trim", trim);
    }
    for other in ["Flat2", "Wavy1"] {
        run(&mut s, "surface.stitch", json!({"bodies": ["Floor", other], "allow_open": true}));
    }
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Floor"]}));
    let area = m["bodies"][0]["area_mm2"].as_f64().unwrap();
    assert!((area - 9929.9956).abs() < 1e-3, "{area}");
    assert_eq!(m["bodies"][0]["kernel"]["faces"], 3, "{m}");
    let state = s.model.state();
    let floor = &state.body("Floor").unwrap().body;
    assert_eq!(solidcraft_kernel::failing_check(floor).unwrap(), solidcraft_kernel::Checked::Passed);
}
