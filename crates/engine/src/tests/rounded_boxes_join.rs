use super::*;
use solidcraft_derive::json;

/// A box with one corner at the origin and every edge rounded by `radius`.
fn rounded_box(s: &mut Session, name: &str, [x, y, z]: [f64; 3], radius: f64) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": x, "width": y, "height": z, "operation": "new", "body_name": name}));
    let rim = |h: f64| [[x / 2.0, 0.0, h], [x / 2.0, y, h], [0.0, y / 2.0, h], [x, y / 2.0, h]];
    let mut edges = [rim(0.0), rim(z)].concat();
    edges.extend([[0.0, 0.0, z / 2.0], [0.0, y, z / 2.0], [x, 0.0, z / 2.0], [x, y, z / 2.0]]);
    run(s, "solid.fillet", json!({"edges": edges, "radius": radius}));
}

/// #38482: two boxes of one size, all their edges rounded by 45.87742 and by 36.5834. The one
/// with the smaller radius holds the other, so their union is that box. Its volume by hand: the
/// inner box grown by r, (x-2r)(y-2r)(z-2r) + 2r(the three face products) + pi r^2 (the three
/// lengths) + 4/3 pi r^3. The union was refused: "the union deleted face N and the solid it
/// bounded merged into the outside".
#[test]
fn large_boxes_of_one_size_rounded_by_two_radii_join() {
    let size = [202.352, 180.708, 200.696];
    let r = 36.5834;
    let [a, b, c] = size.map(|d| d - 2.0 * r);
    let pi = std::f64::consts::PI;
    let want = a * b * c + 2.0 * r * (a * b + b * c + c * a) + pi * r * r * (a + b + c) + 4.0 / 3.0 * pi * r * r * r;
    let mut s = Session::default();
    rounded_box(&mut s, "A", size, 45.87742);
    rounded_box(&mut s, "B", size, r);
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    let bodies = run(&mut s, "inspect.measure", json!({}))["bodies"].clone();
    assert_eq!(bodies.as_array().unwrap().len(), 1);
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-6 * want, "{got}, by hand {want}");
}
