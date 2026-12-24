//! Solids from sketches whose curves cross within a few micrometres of each other.

use serde_json::json;

/// Two plates whose lower sides, drawn as parabolas, cross each other twice in the overlap, up to a
/// few 1e-3 mm apart. The outline of the sliver between the crossings must keep both corners, the
/// one just past the end of a parabola too: else no solid is built (#36009).
#[test]
fn plates_whose_lower_sides_cross_twice_extrude_to_their_union() {
    // The heights of the ends and apexes: the first plate's side (left, apex, right), the second's in
    // two parabolas (left, apex, middle, apex). The volume is 3 mm times both plates less their
    // overlap, integrated from the parabolas' own equations.
    let cases = [
        ([0.0, 0.0026366700000000002, 0.00062592], [-0.00015366, 0.00273975, -0.00088456, -0.00150917], 7.2572449),
        ([0.0, -0.00230841, 0.00032024], [0.00158132, -0.00188902, 0.00015086, 0.00023765999999999997], 7.2642694),
        ([0.0, 0.00064142, 0.00096373], [0.00069093, 0.00016249, 0.00089878, 0.0008247999999999999], 7.2537832),
        // The chords of the two cross twice about one of the crossings.
        ([0.0, 0.00035514, 0.00013322], [-0.00091983, 0.00086882, -0.00012182999999999999, -0.00040229999999999997], 7.2600100),
    ];
    for (a, b, volume) in cases {
        let mut s = crate::session();
        let mut run = |id: &str, params: serde_json::Value| s.execute(id, &params).unwrap_or_else(|e| panic!("{a:?}: {id}: {e}"));
        run("sketch.create", json!({"plane": "XY"}));
        run("sketch.conic", json!({"start": [0, a[0]], "apex": [1.2, a[1]], "end": [2.4, a[2]]}));
        run("sketch.line", json!({"points": [[2.4, a[2]], [2.4, 0.6], [0, 0.6], [0, a[0]]], "infer": false}));
        run("sketch.conic", json!({"start": [2, b[0]], "apex": [2.1, b[1]], "end": [2.2, b[2]]}));
        run("sketch.conic", json!({"start": [2.2, b[2]], "apex": [3.1, b[3]], "end": [4, 0]}));
        run("sketch.line", json!({"points": [[4, 0], [4, 0.61], [2, 0.61], [2, b[0]]], "infer": false}));
        run("sketch.finish", json!({}));
        run("solid.extrude", json!({"distance": 3}));
        let measured = run("inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((measured - volume).abs() < 3e-5, "{a:?}: {measured} mm3, not {volume}");
    }
}
