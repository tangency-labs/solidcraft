//! Surface Extend up to a body or a face, on a sheet that narrows: a length past the point where its
//! sides meet is too long, and a shorter one is tried (#42124).
use super::*;

/// A frame the design is drawn in: the x and y directions of its sketches, and the origin of the
/// sketch plane 5 mm below the sheet.
struct Frame {
    x: [f64; 3],
    y: [f64; 3],
    below: [f64; 3],
}

const AS_DRAWN: Frame = Frame { x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], below: [0.0, 0.0, -5.0] };
/// Turned by 37 degrees about (1, 2, 3).
const TURNED: Frame = Frame {
    x: [0.8130186879010576, 0.5112918471750422, -0.2785341274170473],
    y: [-0.45375913575998295, 0.856168221462352, 0.24714089761175967],
    below: [-1.8241659726981807, 0.3727138168329103, -4.64042055365588],
};

fn outline(s: &mut Session, name: &str, frame: &Frame, origin: [f64; 3], points: Value) {
    run(s, "sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": frame.x, "y_dir": frame.y}}));
    run(s, "sketch.line", json!({"points": points, "closed": true}));
    run(s, "sketch.finish", json!({}));
}

/// The sheet `P`, 12 wide at x = 0 and 10 at x = 10, so that its sides meet at x = 60.
fn narrowing_sheet(frame: &Frame) -> Session {
    let mut s = Session::default();
    outline(&mut s, "SP", frame, [0.0; 3], json!([[0, -6], [10, -5], [10, 5], [0, 6]]));
    run(&mut s, "surface.patch", json!({"sketch": "SP", "body_name": "P"}));
    s
}

/// The body `B`: a wall 180 wide from x = `wall` on, with a rib in front of it from `rib.0` on
/// between y = `rib.1` and `rib.2`.
fn add_wall(s: &mut Session, frame: &Frame, wall: f64, rib: Option<(f64, f64, f64)>) {
    let mut block = |sketch: &str, body: &str, x0: f64, x1: f64, y0: f64, y1: f64| {
        outline(s, sketch, frame, frame.below, json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]));
        run(s, "solid.extrude", json!({"sketch": sketch, "distance": 10, "operation": "new", "body_name": body}));
    };
    block("SB", "B", wall, wall + 5.0, -90.0, 90.0);
    if let Some((x, y0, y1)) = rib {
        block("SR", "R", x, wall + 2.0, y0, y1);
        run(s, "solid.combine", json!({"target": "B", "tools": ["R"], "operation": "join"}));
    }
}

/// `P`'s edge at x = 10 extended (Natural) as `more` says.
fn extend(s: &mut Session, frame: &Frame, more: Value) -> Result<Value> {
    let mut p = json!({"body": "P", "edges": [frame.x.map(|c| 10.0 * c)], "mode": "natural"});
    for (key, value) in more.as_object().unwrap() {
        p[key.as_str()] = value.clone();
    }
    s.execute("surface.extend", &p)
}

fn sheet_area(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({"bodies": ["P"]}));
    m["bodies"][0]["area_mm2"].as_f64().unwrap()
}

/// The sheet's area up to `x`: 110 as drawn, and a strip that loses 0.2 of its 10 mm of width per mm.
fn area_up_to(x: f64) -> f64 {
    let d = x - 10.0;
    110.0 + 10.0 * d - 0.1 * d * d
}

/// The sheet runs on beside a rib 2 wide and stops at the wall, wherever the rib starts and however
/// the design is turned: 320 mm2 up to x = 40, less the rib's part. The lengths tried come from the
/// distance to the rib, 1.25 times it and doubled: at x = 15 and 20 they were 25 and then 50, where
/// the sides meet, and the sheet stopped on the rib.
#[test]
fn a_narrowing_sheet_goes_on_past_a_rib_to_the_wall() {
    for (frame, turned) in [(&AS_DRAWN, "as drawn"), (&TURNED, "turned")] {
        for x in [15.0, 19.0, 20.0, 21.0, 24.0, 30.0] {
            let mut s = narrowing_sheet(frame);
            add_wall(&mut s, frame, 40.0, Some((x, -1.0, 1.0)));
            extend(&mut s, frame, json!({"up_to": {"body": "B"}})).unwrap_or_else(|e| panic!("{turned}, rib from {x}: {e}"));
            let (got, want) = (sheet_area(&mut s), area_up_to(40.0) - 2.0 * (40.0 - x));
            assert!((got - want).abs() < 1e-6, "{turned}, rib from {x}: {got}, wanted {want}");
        }
        // A rib that the narrowing sheet passes by: it was refused as drawn.
        let mut s = narrowing_sheet(frame);
        add_wall(&mut s, frame, 40.0, Some((20.0, 4.0, 7.0)));
        extend(&mut s, frame, json!({"up_to": {"body": "B"}})).unwrap_or_else(|e| panic!("{turned}, rib beside the sheet: {e}"));
        let got = sheet_area(&mut s);
        assert!((got - area_up_to(40.0)).abs() < 1e-6, "{turned}, rib beside the sheet: {got}");
    }
}

/// Up to a wall alone, as a body or by one face of it, the sheet reaches every distance short of the
/// point where its sides meet. From x = 50 on it was refused, as the first length tried is 1.25 times
/// the distance. A wall past the point is refused, and the message says why.
#[test]
fn a_narrowing_sheet_reaches_a_wall_short_of_where_its_sides_meet() {
    let frame = &AS_DRAWN;
    for wall in [45.0, 50.0, 52.0, 58.0] {
        for up_to in [json!({"body": "B"}), json!({"body": "B", "point": [wall, 0.0, 0.0]})] {
            let mut s = narrowing_sheet(frame);
            add_wall(&mut s, frame, wall, None);
            extend(&mut s, frame, json!({"up_to": up_to})).unwrap_or_else(|e| panic!("{up_to}, wall at {wall}: {e}"));
            let (got, want) = (sheet_area(&mut s), area_up_to(wall));
            assert!((got - want).abs() < 1e-6, "{up_to}, wall at {wall}: {got}, wanted {want}");
        }
    }
    let mut s = narrowing_sheet(frame);
    add_wall(&mut s, frame, 65.0, None);
    let e = extend(&mut s, frame, json!({"up_to": {"body": "B"}})).expect_err("the wall is past the point").to_string();
    assert!(e.contains("can't reach the body it extends up to: the sheet's sides beside the edge meet before it"), "{e}");
    assert!((sheet_area(&mut s) - 110.0).abs() < 1e-9, "the sheet as it was");
}

/// By a distance nothing changes: short of the point it builds, and Tangent past it is refused in the
/// words it had.
#[test]
fn a_distance_past_where_the_sides_meet_is_refused_in_the_same_words() {
    let mut s = narrowing_sheet(&AS_DRAWN);
    extend(&mut s, &AS_DRAWN, json!({"distance": 40})).unwrap();
    let got = sheet_area(&mut s);
    assert!((got - area_up_to(50.0)).abs() < 1e-6, "{got}");
    let mut s = narrowing_sheet(&AS_DRAWN);
    let e = extend(&mut s, &AS_DRAWN, json!({"distance": 60, "mode": "tangent"})).expect_err("past the point").to_string();
    assert!(e.contains("not supported yet: extending this edge: the neighbours cross before the distance"), "{e}");
}

/// `surface-extend-rib-where-sides-meet-0.74.0.sc`, saved by the released SolidCraft 0.74.0: the sheet
/// up to the wall at x = 40 with the rib from x = 20 on, stopped on the rib's end at 200 mm2. It opens
/// as saved and says that it came out differently; Undo shows it at the wall, 280 mm2.
#[test]
fn a_sheet_0_74_0_stopped_on_a_rib_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-rib-where-sides-meet-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = sheet_area(&mut s);
    assert!((got - 200.0).abs() < 1e-6, "shown as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    let got = sheet_area(&mut s);
    assert!((got - 200.0).abs() < 1e-6, "kept as saved: {got}");
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let got = sheet_area(&mut s);
    assert!((got - 280.0).abs() < 1e-6, "rebuilt: {got}");
}
