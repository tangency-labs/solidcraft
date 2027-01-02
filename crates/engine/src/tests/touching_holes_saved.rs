use super::*;

/// SolidCraft 0.69.0 saved `touching-holes-0.69.0.sc`: a 60 x 30 plate `H` = 5 thick, sketched
/// with three holes of radius 5, two of which touch the third, and a 0.5 chamfer on two edges of
/// its top. That build left two walls too many on the touched hole, so the plate stays as it was
/// saved until the rebuilt one is asked for. In that one the chamfers find their edges, and `H`
/// goes to 7. The plate is `H (1800 - 75 pi)`, less two prisms of section
/// 0.5^2 / 2 along 60 and 30, which share a pyramid of 0.5^3 / 3.
#[test]
fn a_plate_with_touching_holes_saved_by_0_69_0_follows_its_parameter() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/touching-holes-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let want = |h: f64| h * (1800.0 - 75.0 * std::f64::consts::PI) - 0.125 * 90.0 + 0.125 / 3.0;
    let opened = volume(&mut s);
    assert!(rel(opened, want(5.0)) < 1e-9, "{opened}");
    run(&mut s, "timeline.use_rebuilt", json!({"bodies": ["P"]}));
    let rebuilt = volume(&mut s);
    assert!(rel(rebuilt, want(5.0)) < 1e-9, "{rebuilt}");
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "7 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let now = volume(&mut s);
    assert!(rel(now, want(7.0)) < 1e-9, "{now}");
}

/// A 100 x 80 x 12 plate with two sketched holes of radius 5 that touch, one right through and one
/// from 4 up, so that the line where they touch starts inside the first one's wall. On each of the
/// four sides, the top is pulled up by 10, and a round post of radius 2.5 is joined that stands in
/// the second hole on that line, from 0 to 20.
#[test]
fn a_plate_with_a_through_hole_touching_a_blind_one_is_pulled_and_joined() {
    let pi = std::f64::consts::PI;
    let plate = 96_000.0 - 25.0 * pi * (12.0 + 8.0);
    for (x, y) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
        let circle = |s: &mut Session, name: &str, at: [f64; 2], z: f64, radius: f64, operation: &str| {
            run(s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
            run(s, "sketch.circle.center", json!({"center": at, "radius": radius}));
            run(s, "solid.extrude", json!({"sketch": name, "distance": 20.0, "operation": operation}));
        };
        let build = || {
            let mut s = Session::default();
            let size = json!({"length": 100, "width": 80, "height": 12, "corner": [0, 0, 0], "body_name": "P"});
            run(&mut s, "solid.box", size);
            circle(&mut s, "Through", [45.0, 40.0], -4.0, 5.0, "cut");
            circle(&mut s, "Blind", [45.0 + 10.0 * x, 40.0 + 10.0 * y], 4.0, 5.0, "cut");
            s
        };
        let mut pulled = build();
        run(&mut pulled, "solid.press_pull", json!({"body": "P", "face": [5, 5, 12], "distance": 10}));
        let (got, want) = (volume(&mut pulled), plate + 10.0 * (8000.0 - 50.0 * pi));
        assert!(rel(got, want) < 1e-9, "pulled, blind hole towards {x}, {y}: {got}, not {want}");
        let mut joined = build();
        circle(&mut joined, "Post", [45.0 + 7.5 * x, 40.0 + 7.5 * y], 0.0, 2.5, "join");
        let (got, want) = (volume(&mut joined), plate + 6.25 * pi * 16.0);
        assert!(rel(got, want) < 1e-9, "joined, blind hole towards {x}, {y}: {got}, not {want}");
    }
}
