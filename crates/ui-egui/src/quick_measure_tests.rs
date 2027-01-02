//! Quick measurement in the view's corner (#7000): what the selection measures, computed off the
//! window thread, shown above History, copied on a click.

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::scenario::Harness;

/// A design shown, with quick measurement turned on.
fn harness() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.quick_measure = true;
    h
}

/// A 10 × 20 × 30 box at the origin.
fn block() -> Harness {
    let mut h = harness();
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
    h.frames(2);
    h
}

fn edge(h: &Harness, p: Vec3) -> Sel {
    let st = crate::open_meshing::session_world(&h.app.session);
    let m = st.body("Body1").unwrap().mesh();
    let index = m.edges.iter().position(|e| e.windows(2).any(|w| p.dist_to_segment(w[0], w[1]) < 1e-9)).expect("an edge there");
    Sel::Edge { body: "Body1".into(), index, point: p }
}

/// The face with a triangle wholly at height `z`.
fn face_at_height(h: &Harness, z: f64) -> Sel {
    let st = crate::open_meshing::session_world(&h.app.session);
    let m = st.body("Body1").unwrap().mesh();
    let (t, f) = m.triangles.iter().zip(&m.tri_face).find(|(t, _)| m.tri(t).is_some_and(|ps| ps.iter().all(|p| (p.z - z).abs() < 1e-9))).unwrap();
    let ps = m.tri(t).unwrap();
    Sel::Face { body: "Body1".into(), index: *f as usize, point: (ps[0] + ps[1] + ps[2]) * (1.0 / 3.0) }
}

/// The face of `body` at a point on it.
fn face_at(h: &Harness, body: &str, at: [f64; 3]) -> Sel {
    let (st, point) = (crate::open_meshing::session_world(&h.app.session), Vec3::from(at));
    let index = solidcraft_engine::doc::appearance::face_index_at(st.body(body).unwrap(), point).expect("a face there");
    Sel::Face { body: body.into(), index, point }
}

/// The circular edge of `body` about `centre`.
fn rim(h: &Harness, body: &str, centre: [f64; 3], radius: f64) -> Sel {
    let st = crate::open_meshing::session_world(&h.app.session);
    let m = st.body(body).unwrap().mesh();
    let on = |e: &[Vec3]| e.len() > 2 && e.iter().all(|p| (p.dist(Vec3::from(centre)) - radius).abs() < 1e-6);
    let index = m.edges.iter().position(|e| on(e)).expect("a rim there");
    Sel::Edge { body: body.into(), index, point: m.edges[index][1] }
}

/// The readout once its measurement is in (empty if none comes).
fn readout(h: &mut Harness) -> Vec<(String, String)> {
    for _ in 0..300 {
        // As each frame does before drawing it: a changed selection is measured afresh.
        crate::quick_measure::poll(&mut h.app, &h.ctx);
        let rows = h.app.quick_measure.lines(&h.app);
        if !rows.is_empty() {
            return rows;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Vec::new()
}

fn row(label: &str, value: String) -> (String, String) {
    (label.to_string(), value)
}

#[test]
fn an_edge_shows_its_length() {
    let mut h = block();
    h.app.session.selection = vec![edge(&h, Vec3::new(5.0, 0.0, 0.0))];
    let length = crate::prefs::show_mm(&h.app, 10.0, 1);
    assert_eq!(readout(&mut h), vec![row("Length", length)]);
}

#[test]
fn a_round_edge_shows_its_diameter_radius_and_circumference() {
    let mut h = harness();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10})).unwrap();
    h.frames(2);
    // The top circle, by a point between two of its polyline's points (its first is on the seam).
    let on_rim = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let m = st.body("Body1").unwrap().mesh();
        let rim = m.edges.iter().find(|e| e.len() > 2 && e.iter().all(|p| (p.z - 10.0).abs() < 1e-9)).expect("the top circle");
        (rim[1] + rim[2]) * 0.5
    };
    h.app.session.selection = vec![edge(&h, on_rim)];
    let rows = readout(&mut h);
    assert_eq!(rows.first(), Some(&row("Diameter", crate::prefs::show_mm(&h.app, 10.0, 1))), "{rows:?}");
    assert_eq!(rows.get(1), Some(&row("Radius", crate::prefs::show_mm(&h.app, 5.0, 1))), "{rows:?}");
    assert!(rows.iter().any(|(l, _)| l == "Circumference"), "{rows:?}");
}

#[test]
fn a_face_shows_its_area_and_perimeter() {
    let mut h = block();
    h.app.session.selection = vec![face_at_height(&h, 30.0)];
    assert_eq!(readout(&mut h), vec![row("Area", crate::prefs::show_mm(&h.app, 200.0, 2)), row("Perimeter", crate::prefs::show_mm(&h.app, 60.0, 1))]);
}

/// A pin's flat end says its size before its area and perimeter (#37720).
#[test]
fn a_flat_round_end_shows_its_diameter_and_radius() {
    let mut h = harness();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10})).unwrap();
    h.frames(2);
    h.app.session.selection = vec![face_at_height(&h, 10.0)];
    let mm = |v: f64, power| crate::prefs::show_mm(&h.app, v, power);
    let tau = std::f64::consts::TAU;
    let want = vec![row("Diameter", mm(10.0, 1)), row("Radius", mm(5.0, 1)), row("Area", mm(12.5 * tau, 2)), row("Perimeter", mm(5.0 * tau, 1))];
    assert_eq!(readout(&mut h), want);
}

#[test]
fn a_sketch_line_shows_its_length() {
    let mut h = harness();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [30, 40]]})).unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: "l1".into(), sketch: None }];
    assert_eq!(readout(&mut h), vec![row("Length", crate::prefs::show_mm(&h.app, 50.0, 1))]);
}

/// A sketch that is only shown, not open: a click picks its curves, points and regions, and they
/// measure as they do in the sketch.
#[test]
fn a_shown_sketchs_line_point_and_region_measure_too() {
    let mut h = harness();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    assert_eq!(h.app.session.active_sketch, None);
    let sk = h.app.session.doc.sketch(sketch).unwrap();
    let side = sk.curves.first().unwrap().id.clone();
    let corner = sk.points.first().unwrap().id.clone();
    h.app.session.selection = vec![Sel::ExternalSketchCurve { sketch, id: side }];
    let rows = readout(&mut h);
    assert!(rows.iter().any(|(l, v)| l == "Length" && [30.0, 40.0].iter().any(|n| *v == crate::prefs::show_mm(&h.app, *n, 1))), "{rows:?}");
    h.app.session.selection = vec![Sel::ExternalSketchPoint { sketch, id: corner }];
    assert!(readout(&mut h).iter().any(|(l, _)| l == "Position"), "a point's position");
    h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
    assert_eq!(readout(&mut h), vec![row("Area", crate::prefs::show_mm(&h.app, 1200.0, 2))]);
}

#[test]
fn two_points_show_their_distance() {
    let mut h = block();
    h.app.session.selection = [[0.0, 0.0, 0.0], [10.0, 20.0, 30.0]].map(|p| Sel::Vertex { body: "Body1".into(), point: p.into() }).to_vec();
    let rows = readout(&mut h);
    assert!(rows.contains(&row("Distance", crate::prefs::show_mm(&h.app, 1400f64.sqrt(), 1))), "{rows:?}");
}

/// A vertex and a tilted construction plane show the distance square to the plane, in either pick
/// order; they used to show nothing, as planes were left out of quick measurement. A vertex and a
/// flat face show theirs too.
#[test]
fn a_point_and_a_plane_show_the_distance_to_the_plane() {
    let mut h = block();
    h.app.run("construct.plane.at_angle", json!({"base": "XY", "axis": "Y", "angle": "45 deg", "name": "Tilted"})).unwrap();
    h.frames(2);
    // (0, 20, 30) lies 30 · cos 45° from a plane through the Y axis tilted 45° either way.
    let vertex = Sel::Vertex { body: "Body1".into(), point: Vec3::new(0.0, 20.0, 30.0) };
    let plane = Sel::Plane { name: "Tilted".into(), feature: None };
    let distance = row("Distance", crate::prefs::show_mm(&h.app, 30.0 * std::f64::consts::FRAC_1_SQRT_2, 1));
    for selection in [vec![vertex.clone(), plane.clone()], vec![plane, vertex]] {
        h.app.session.selection = selection;
        let rows = readout(&mut h);
        assert!(rows.contains(&distance), "{rows:?}");
    }
    h.app.session.selection = vec![Sel::Vertex { body: "Body1".into(), point: Vec3::new(0.0, 0.0, 0.0) }, face_at_height(&h, 30.0)];
    let rows = readout(&mut h);
    assert!(rows.contains(&row("Distance", crate::prefs::show_mm(&h.app, 30.0, 1))), "{rows:?}");
}

/// A whole body, as its row in the Browser selects it: its volume alone, and its distance to a
/// face, an edge, a sketch line or another body, in either pick order. It used to show nothing.
#[test]
fn a_body_shows_its_volume_and_its_distance_to_another_item() {
    let mut h = block();
    let body = |name: &str| Sel::Body { name: name.into() };
    h.app.session.selection = vec![body("Body1")];
    assert_eq!(readout(&mut h), vec![row("Volume", crate::prefs::show_mm(&h.app, 6000.0, 3))]);

    // A second block 7 mm above the first, and a line 4 mm in front of the first.
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 5, "corner": [0, 0, 37], "body_name": "Lid"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points": [[0, -4], [10, -4]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(2);
    let top = face_at_height(&h, 30.0);
    let rim = edge(&h, Vec3::new(5.0, 0.0, 30.0));
    let line = Sel::ExternalSketchCurve { sketch, id: "l1".into() };
    for (a, b, want) in [(body("Lid"), top, 7.0), (body("Lid"), rim, 7.0), (body("Body1"), line, 4.0), (body("Body1"), body("Lid"), 7.0)] {
        let distance = row("Distance", crate::prefs::show_mm(&h.app, want, 1));
        for pair in [[a.clone(), b.clone()], [b, a]] {
            h.app.session.selection = pair.to_vec();
            let rows = readout(&mut h);
            assert!(rows.contains(&distance), "{:?}: {rows:?}", h.app.session.selection);
        }
    }
}

/// A circle and a line: the distance from the line to the circle's centre is named so.
#[test]
fn a_circle_and_a_line_show_the_distance_from_the_line_to_the_centre() {
    let mut h = harness();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    h.app.run("sketch.line", json!({"points": [[20, 0], [30, 0]]})).unwrap();
    h.app.session.selection = ["c1", "l1"].into_iter().map(|id| Sel::SketchCurve { id: id.into(), sketch: None }).collect();
    let rows = readout(&mut h);
    assert!(rows.contains(&row("Line to center", crate::prefs::show_mm(&h.app, 20.0, 1))), "{rows:?}");
    // The least distance goes by the name the Measure panel gives it.
    assert!(rows.contains(&row("Min", crate::prefs::show_mm(&h.app, 15.0, 1))), "{rows:?}");
    assert!(!rows.iter().any(|(l, _)| l == solidcraft_ui_text::tr_by_id("Centre to centre")), "{rows:?}");

    h.app.run("sketch.circle.center", json!({"center": [50, 0], "radius": 5})).unwrap();
    h.app.session.selection = ["c1", "c2"].into_iter().map(|id| Sel::SketchCurve { id: id.into(), sketch: None }).collect();
    let rows = readout(&mut h);
    assert!(rows.iter().any(|(l, _)| l == solidcraft_ui_text::tr_by_id("Centre to centre")), "two circles still measure centre to centre: {rows:?}");
}

/// The Measure panel has every row that quick measurement shows for the same picks, by the same name,
/// and never an error in place of them. A whole body is no pick of the panel's.
#[test]
fn the_measure_panel_has_every_row_of_quick_measurement() {
    let mut h = harness();
    h.app.preferences.language = "en".into();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Body1"})).unwrap();
    for x in [10, 20, 30] {
        h.app.run("solid.hole", json!({"position": [x, 10, 10], "diameter": 6})).unwrap();
    }
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [80, 0], "radius": 5})).unwrap();
    h.app.run("sketch.line", json!({"points": [[60, 0], [60, 30]]})).unwrap();
    let spline = |h: &mut Harness, x: f64| {
        let r = h.app.run("sketch.spline.fit_point", json!({"points": [[x, 0], [x + 5.0, 10], [x, 20]]})).unwrap();
        Sel::SketchCurve { id: r["curves"][0].as_str().unwrap().into(), sketch: None }
    };
    let splines = vec![spline(&mut h, 100.0), spline(&mut h, 120.0)];
    h.frames(2);
    let curve = |id: &str| Sel::SketchCurve { id: id.into(), sketch: None };
    let vertex = |x: f64| Sel::Vertex { body: "Body1".into(), point: Vec3::new(x, 0.0, 0.0) };
    let plane = Sel::Plane { name: "XY".into(), feature: None };
    let edges = |at: &[[f64; 3]]| at.iter().map(|&[x, y, z]| edge(&h, Vec3::new(x, y, z))).collect::<Vec<_>>();
    let rims = [10.0, 20.0, 30.0].map(|x| rim(&h, "Body1", [x, 10.0, 10.0], 3.0));
    let (top, bottom) = (face_at_height(&h, 10.0), face_at_height(&h, 0.0));
    let side = face_at(&h, "Body1", [20.0, 0.0, 5.0]);
    for (what, picks, first) in [
        ("a circle and a line", vec![curve("c1"), curve("l1")], "Line to center"),
        ("a circle and a corner", vec![curve("c1"), vertex(0.0)], "Point to center"),
        ("a circle and a plane", vec![curve("c1"), plane], "Plane to center"),
        ("two corners", vec![vertex(0.0), vertex(40.0)], "Distance"),
        ("an edge", edges(&[[20.0, 0.0, 0.0]]), "Length"),
        ("a rim", rims[..1].to_vec(), "Diameter"),
        ("a face", vec![top.clone()], "Area"),
        ("a corner", vec![vertex(0.0)], "Position"),
        ("two edges", edges(&[[20.0, 0.0, 0.0], [0.0, 15.0, 0.0]]), "Distance"),
        ("two rims", rims[..2].to_vec(), "Center to center"),
        ("two faces", vec![top.clone(), bottom.clone()], "Distance"),
        ("two splines", splines, "Distance"),
        ("three edges in a chain", edges(&[[20.0, 0.0, 0.0], [0.0, 15.0, 0.0], [20.0, 30.0, 0.0]]), "Total length (3 edges)"),
        ("a loop", edges(&[[20.0, 0.0, 0.0], [0.0, 15.0, 0.0], [20.0, 30.0, 0.0], [40.0, 15.0, 0.0]]), "Loop area"),
        ("a row of holes", rims.to_vec(), "Span"),
        ("three faces", vec![top, bottom, side], "Total area (3 faces)"),
    ] {
        h.app.session.selection = picks.clone();
        let rows = readout(&mut h);
        assert_eq!(rows.first().map(|(name, _)| name.as_str()), Some(first), "{what}: {rows:?}");
        h.app.session.selection = picks;
        h.app.start("inspect.measure");
        h.frames(4);
        let has = |name: &str| crate::scenario::rect_of(&format!("dialog:row:{name}")).is_some();
        for (name, _) in &rows {
            // A place is on a row for each coordinate there.
            let found = if name == "Position" { ["X", "Y", "Z"].into_iter().all(has) } else { has(name) };
            assert!(found, "{what}: the panel has a row called {name}: {rows:?}");
        }
        h.step(&json!({"key": "Escape"})).unwrap();
        h.app.session.selection.clear();
    }
}

/// What quick measurement leaves to the panel: the greatest distance, the size of each of two items, two
/// faces' area together, a face's outer and inner perimeter, the length of whole circles added up and
/// each gap between holes, of which it shows the spacing.
#[test]
fn quick_measurement_answers_in_a_few_rows() {
    let mut h = block();
    h.app.preferences.language = "en".into();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10, "base": [50, 0, 0], "body_name": "Pin"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 3, "height": 10, "base": [80, 0, 0], "body_name": "Peg"})).unwrap();
    h.app.run("solid.box", json!({"length": 100, "width": 40, "height": 5, "corner": [0, 100, 0], "body_name": "Plate"})).unwrap();
    // A row at 10, 20, 30 and 55, and four round (80, 120) on a circle of 20.
    let row = [[10.0, 110.0], [20.0, 110.0], [30.0, 110.0], [55.0, 110.0]];
    let ring = [[90.0, 120.0], [80.0, 130.0], [70.0, 120.0], [80.0, 110.0]];
    for [x, y] in row.into_iter().chain(ring) {
        h.app.run("solid.cylinder", json!({"radius": 2, "height": 7, "base": [x, y, -1], "operation": "cut"})).unwrap();
    }
    h.frames(2);
    let rims = |at: &[[f64; 2]]| at.iter().map(|&[x, y]| rim(&h, "Plate", [x, y, 5.0], 2.0)).collect::<Vec<_>>();
    let mm = |v: f64| crate::prefs::show_mm(&h.app, v, 1);
    let chord = 10.0 * std::f64::consts::SQRT_2;
    let cases = vec![
        (
            "two pins",
            vec![face_at(&h, "Pin", [55.0, 0.0, 5.0]), face_at(&h, "Peg", [83.0, 0.0, 5.0])],
            vec![("Center to center", mm(30.0)), ("Min", mm(22.0))],
        ),
        ("two faces", vec![face_at_height(&h, 30.0), face_at_height(&h, 0.0)], vec![("Distance", mm(30.0)), ("Angle", "180.0°".into())]),
        ("two holes", rims(&row[..2]), vec![("Center to center", mm(10.0)), ("Min", mm(6.0))]),
        ("an even row", rims(&row[..3]), vec![("Span", mm(20.0)), ("Even spacing", mm(10.0))]),
        ("a row with one further off", rims(&row), vec![("Span", mm(45.0)), ("Uneven spacing, most common", mm(10.0))]),
        (
            "an uneven row",
            rims(&row[1..]).into_iter().skip(1).chain(rims(&row[..1])).collect(),
            vec![("Span", mm(45.0)), ("Uneven spacing", String::new())],
        ),
        ("a bolt circle", rims(&ring), vec![("Bolt circle ⌀", mm(20.0)), ("Even spacing", mm(chord)), ("Angle between holes", "90.0°".into())]),
        ("holes in no order", rims(&[row[0], row[1], ring[0], ring[1]]), vec![("Total length (4 edges)", mm(4.0 * std::f64::consts::TAU * 2.0))]),
    ];
    let plate = face_at(&h, "Plate", [5.0, 105.0, 5.0]);
    for (what, picks, want) in cases {
        h.app.session.selection = picks;
        assert_eq!(readout(&mut h), want.into_iter().map(|(name, value)| self::row(name, value)).collect::<Vec<_>>(), "{what}");
    }
    h.app.session.selection = vec![plate];
    let names: Vec<String> = readout(&mut h).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["Area", "Perimeter"], "a face with holes");
}

#[test]
fn several_edges_show_their_total_length_and_count() {
    let mut h = block();
    h.app.session.selection = [[5.0, 0.0, 0.0], [5.0, 20.0, 0.0], [5.0, 0.0, 30.0]].map(|[x, y, z]| edge(&h, Vec3::new(x, y, z))).to_vec();
    assert_eq!(readout(&mut h), vec![row("Total length (3 edges)", crate::prefs::show_mm(&h.app, 30.0, 1))]);
}

#[test]
fn a_missing_curve_never_gives_a_partial_length_total() {
    let mut h = harness();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[30,0],[30,40]]})).unwrap();
    let curves = ["l1", "l2", "missing"].map(|id| Sel::SketchCurve { id: id.into(), sketch: None });
    let total = crate::measurement_rows::measure(&h.app.session, &curves[..2]);
    assert_eq!(total["count"], 2);
    assert_eq!(total["total_length_mm"], 70.0);
    assert!(crate::measurement_rows::measure(&h.app.session, &curves).get("total_length_mm").is_none());
}

/// Edges that close a flat loop show the area inside as well, in any order (#37717).
#[test]
fn edges_of_a_closed_loop_show_the_area_inside() {
    let mut h = block();
    let top = [[5.0, 0.0, 30.0], [5.0, 20.0, 30.0], [0.0, 10.0, 30.0], [10.0, 10.0, 30.0]];
    h.app.session.selection = top.map(|[x, y, z]| edge(&h, Vec3::new(x, y, z))).to_vec();
    let area = row(solidcraft_ui_text::tr_by_id("measure.enclosed_area"), crate::prefs::show_mm(&h.app, 200.0, 2));
    // The edges' total length is the way round, by the name it has for a face and in the panel.
    assert_eq!(readout(&mut h), vec![area, row("Perimeter", crate::prefs::show_mm(&h.app, 60.0, 1))]);
}

/// Two edges show their total length as several do, with their distance and angle (#6560).
#[test]
fn two_edges_show_their_total_length_with_their_distance() {
    let mut h = block();
    h.app.session.selection = vec![edge(&h, Vec3::new(5.0, 0.0, 0.0)), edge(&h, Vec3::new(0.0, 10.0, 0.0))];
    let rows = readout(&mut h);
    assert_eq!(rows.last(), Some(&row("Total length (2 edges)", crate::prefs::show_mm(&h.app, 30.0, 1))), "{rows:?}");
    assert!(rows.iter().any(|(l, _)| l == "Distance" || l == "Angle"), "the distance or angle comes before it: {rows:?}");
    // A sketch line and an edge are two edges too.
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [30, 40]]})).unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: "l1".into(), sketch: None }, edge(&h, Vec3::new(5.0, 0.0, 0.0))];
    let rows = readout(&mut h);
    assert_eq!(rows.last(), Some(&row("Total length (2 edges)", crate::prefs::show_mm(&h.app, 60.0, 1))), "{rows:?}");
}

/// A whole circle in the selection more than once is one edge: a rim the kernel has in pieces is
/// picked as all of them, and each piece measures as the circle. Alone it measures as the circle,
/// among other edges it counts once (#6560).
#[test]
fn a_circle_picked_as_the_pieces_of_its_rim_is_one_edge() {
    let mut h = harness();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10})).unwrap();
    h.frames(2);
    let (rim, bottom) = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let m = st.body("Body1").unwrap().mesh();
        let circle_at = |z: f64| m.edges.iter().enumerate().find(|(_, e)| e.len() > 2 && e.iter().all(|p| (p.z - z).abs() < 1e-9)).expect("a circle");
        let (index, top) = circle_at(10.0);
        // Two picks on the one circle, as its two halves would be.
        let rim = [top[1], top[top.len() / 2]].map(|point| Sel::Edge { body: "Body1".into(), index, point }).to_vec();
        let (index, circle) = circle_at(0.0);
        (rim, Sel::Edge { body: "Body1".into(), index, point: circle[1] })
    };
    h.app.session.selection = rim.clone();
    let rows = readout(&mut h);
    assert_eq!(rows.first(), Some(&row("Diameter", crate::prefs::show_mm(&h.app, 10.0, 1))), "{rows:?}");
    assert!(rows.iter().any(|(l, _)| l == "Circumference"), "{rows:?}");
    assert!(!rows.iter().any(|(l, _)| l.contains("edges")), "one edge, not a total: {rows:?}");
    // With the bottom circle as well: two circles, so how far apart they are.
    let mut picks = rim;
    picks.push(bottom);
    h.app.session.selection = picks;
    let rows = readout(&mut h);
    assert_eq!(rows.first(), Some(&row(solidcraft_ui_text::tr_by_id("Centre to centre"), crate::prefs::show_mm(&h.app, 10.0, 1))), "{rows:?}");
    assert_eq!(rows.len(), 2, "the centres' distance and the least one: {rows:?}");
}

#[test]
fn quick_measurement_controls_share_one_saved_setting() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
    let design = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.frames(3);
    h.step(&json!({"start":"inspect.measure"})).unwrap();
    h.step(&json!({"click":{"handle":"measure:quick_measure"}})).unwrap();
    assert!(h.app.preferences.quick_measure);
    assert!(h.app.dialog.is_some());
    h.frames(2);
    assert!(crate::scenario::rect_of("measure:quick").is_some(), "it shows as soon as it is ticked");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.app.session.selection = vec![edge(&h, Vec3::new(5.0, 0.0, 0.0))];
    assert_eq!(readout(&mut h), vec![row("Length", crate::prefs::show_mm(&h.app, 10.0, 1))]);
    let mut restored = crate::SolveApp::new(Default::default(), Default::default());
    restored.load_prefs(&h.app.prefs());
    assert!(restored.preferences.quick_measure);

    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    h.step(&json!({"click":{"handle":"view:quick_measure"}})).unwrap();
    assert!(!h.app.preferences.quick_measure);
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("measure:quick").is_none());
    h.call("ui.palette", json!({"text":"quickmeasure"}));
    h.frames(2);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.preferences.quick_measure);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), design);
    assert_eq!(h.app.session.undo.len(), undo);
}

/// The readout stays hidden until the user enables Quick measurement.
#[test]
fn quick_measurement_is_off_until_turned_on() {
    assert!(!crate::prefs::Prefs::default().quick_measure);
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
    h.frames(2);
    assert!(!h.app.preferences.quick_measure);
    h.app.session.selection = vec![edge(&h, Vec3::new(5.0, 0.0, 0.0))];
    assert!(readout(&mut h).is_empty(), "off by default");
    h.frames(2);
    assert!(crate::scenario::rect_of("measure:quick").is_none(), "nothing drawn");
    h.call("ui.prefs", json!({"quick_measure": true}));
    assert_eq!(readout(&mut h), vec![row("Length", crate::prefs::show_mm(&h.app, 10.0, 1))]);
}

/// Nothing shows with the preference off, with nothing selected or for something with nothing to
/// measure (an open surface alone, which has no volume, or three bodies).
#[test]
fn the_readout_stays_away_when_it_has_nothing_to_add() {
    let mut h = block();
    let e = edge(&h, Vec3::new(5.0, 0.0, 0.0));
    h.app.session.selection = vec![e];
    assert!(!readout(&mut h).is_empty());
    h.call("ui.prefs", json!({"quick_measure": false}));
    h.frames(2);
    assert!(h.app.quick_measure.lines(&h.app).is_empty(), "preference off");
    h.call("ui.prefs", json!({"quick_measure": true}));
    h.app.session.selection.clear();
    h.frames(2);
    assert!(h.app.quick_measure.lines(&h.app).is_empty(), "nothing selected");
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Wall"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, -4], [10, -4]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch": "Wall", "curves": ["l1"], "distance": 10})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "body_name": "Third"})).unwrap();
    h.frames(2);
    let names: Vec<String> = crate::open_meshing::session_world(&h.app.session).bodies.iter().map(|b| b.name.clone()).collect();
    let surface = names.iter().find(|n| *n != "Body1" && *n != "Third").expect("the surface body").clone();
    h.app.session.selection = vec![Sel::Body { name: surface }];
    assert!(readout(&mut h).is_empty(), "an open surface alone");
    h.app.session.selection = names.into_iter().map(|name| Sel::Body { name }).collect();
    assert!(readout(&mut h).is_empty(), "three bodies");
    h.app.session.selection.clear();
    h.app.start("inspect.measure");
    h.call("ui.prefs", json!({"quick_measure": false}));
    h.frames(3);
    assert!(crate::scenario::rect_of("measure:quick").is_none(), "preference off, with Measure open");
}

/// With the Measure tool open the readout shows the tool's own picks, a part of the panel's rows, and
/// asks for a pick while there is none. The offsets are the panel's: a click only copies.
#[test]
fn the_readout_shows_what_the_open_measure_tool_measured() {
    let mut h = block();
    h.app.start("inspect.measure");
    h.frames(3);
    let hint = tr!("measure.quick_nothing");
    let painted = |h: &Harness, want: &str| h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == want));
    assert!(painted(&h, hint) && h.app.quick_measure.lines(&h.app).is_empty());
    let at = crate::scenario::rect_of("measure:quick").expect("the readout asks for a pick").center();
    assert!(crate::measurement_ui_tests::tooltip(&mut h, at).is_empty(), "nothing to copy yet");
    let pick = |h: &mut Harness, items: Vec<Sel>| {
        h.app.dialog.as_mut().unwrap().inputs[0].items = items;
        h.frames(3);
    };
    let points = [[0.0, 0.0, 0.0], [10.0, 20.0, 30.0]].map(|p| Sel::Vertex { body: "Body1".into(), point: p.into() });
    pick(&mut h, points.to_vec());
    let distance = vec![row("Distance", crate::prefs::show_mm(&h.app, 1400f64.sqrt(), 1))];
    assert_eq!(h.app.quick_measure.lines(&h.app), distance);
    assert!(!painted(&h, hint));
    let readout = crate::scenario::rect_of("measure:quick").expect("the readout is drawn");
    let covers = crate::shell::covered_rects(&h.app);
    assert!(covers.iter().all(|panel| !panel.intersects(readout)), "{readout:?} is clear of the panels {covers:?}");
    let button = |pressed| egui::Event::PointerButton {
        pos: readout.center(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(readout.center())]);
    h.frame_with(vec![button(true)]);
    h.frame_with(vec![button(false)]);
    let copied = h.output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None });
    assert_eq!(copied.as_deref(), Some("Distance 37.4165738677 mm"));
    h.frames(2);
    assert_eq!(h.app.quick_measure.lines(&h.app), distance, "no offsets: the panel has them");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, points, "the click picked nothing under the readout");
    pick(&mut h, Vec::new());
    assert!(painted(&h, hint), "cleared: it asks again");
}

/// Loop area leaves out how round edges are spaced, in the panel and so in the readout.
#[test]
fn the_readout_follows_the_open_measure_tools_mode() {
    let mut h = harness();
    h.app.run("solid.box", json!({"length": 60, "width": 20, "height": 10, "corner": [0, 0, 0]})).unwrap();
    let holes = [10.0, 25.0, 40.0].map(|x| [x, 10.0, 10.0]);
    for at in holes {
        h.app.run("solid.cylinder", json!({"base": [at[0], at[1], 0.0], "radius": 3, "height": 10, "operation": "cut"})).unwrap();
    }
    h.frames(2);
    h.app.session.selection = holes.iter().map(|at| rim(&h, "Body1", *at, 3.0)).collect();
    h.app.start("inspect.measure");
    h.frames(3);
    let span = row("Span", crate::prefs::show_mm(&h.app, 30.0, 1));
    assert!(h.app.quick_measure.lines(&h.app).contains(&span), "{:?}", h.app.quick_measure.lines(&h.app));
    h.step(&json!({"click": {"handle": "measure:enclosed"}})).unwrap();
    h.frames(3);
    let lines = h.app.quick_measure.lines(&h.app);
    let length = crate::prefs::show_mm(&h.app, 3.0 * std::f64::consts::TAU * 3.0, 1);
    assert_eq!(lines, [row("Total length (3 edges)", length)], "no span or spacing");
    let panel: Vec<String> =
        h.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect();
    for (name, value) in &lines {
        assert!(panel.iter().filter(|text| *text == name).count() >= 2, "{name}, {value}: in the readout and in the panel: {panel:?}");
    }
}

/// The readout sits in the view's bottom right corner above History; a click on it copies it.
#[test]
fn the_readout_sits_above_history_and_a_click_copies_it() {
    let mut h = block();
    h.app.session.selection = vec![edge(&h, Vec3::new(5.0, 0.0, 0.0))];
    assert!(!readout(&mut h).is_empty());
    h.frames(2);
    let r = crate::scenario::rect_of("measure:quick").expect("the readout is drawn");
    let history = h.app.shell.history.expect("History is shown");
    assert!(r.bottom() <= history.top(), "{r:?} above History {history:?}");
    assert!(r.right() > 1600.0 * 0.6, "{r:?} on the right");
    let at = r.center();
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    h.frame_with(vec![button(true)]);
    h.frame_with(vec![button(false)]);
    let copied = h.output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None });
    assert_eq!(copied, Some("Length 10 mm".to_owned()));
}

/// Two items' distance (#24308): a click on the readout opens its X, Y and Z distances, the
/// Measure tool's ΔX, ΔY and ΔZ, copies them with it and draws their path in the view; another
/// click closes them.
#[test]
fn a_click_on_a_distance_opens_its_x_y_and_z_distances() {
    let mut h = block();
    h.app.session.selection = [[0.0, 0.0, 0.0], [10.0, 20.0, 30.0]].map(|p| Sel::Vertex { body: "Body1".into(), point: p.into() }).to_vec();
    let closed = readout(&mut h);
    assert!(!closed.iter().any(|(label, _)| label.starts_with('Δ')), "closed at first: {closed:?}");
    h.frames(2);
    assert!(crate::scenario::rect_of("measure:label").is_none(), "no path in the view yet");
    // What a click copies is in the tooltip, over what the click does.
    let at = crate::scenario::rect_of("measure:quick").expect("the readout is drawn").center();
    let tip = crate::measurement_ui_tests::tooltip(&mut h, at);
    let whole = "Distance 37.4165738677 mm\nΔX 10 mm\nΔY 20 mm\nΔZ 30 mm";
    assert!(tip.join("\n").starts_with(whole), "{tip:?}");
    let click = |h: &mut Harness| {
        let at = crate::scenario::rect_of("measure:quick").expect("the readout is drawn").center();
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        h.frame_with(vec![button(true)]);
        h.frame_with(vec![button(false)]);
        h.output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None })
    };
    let copied = click(&mut h).expect("the readout is copied");
    // Shown to the length decimals, copied in full.
    let rows = [("Distance", "37.42 mm"), ("ΔX", "10.00 mm"), ("ΔY", "20.00 mm"), ("ΔZ", "30.00 mm")];
    assert_eq!(h.app.quick_measure.lines(&h.app), rows.map(|(label, value)| row(label, value.into())));
    assert_eq!(copied, whole);
    h.frames(2);
    assert!(crate::scenario::rect_of("measure:label").is_some(), "the distance and its X, Y and Z path are drawn in the view");
    // A tooltip comes back once the pointer has moved after a click.
    h.step(&json!({"move": [5, 5]})).unwrap();
    let at = crate::scenario::rect_of("measure:quick").expect("the readout is drawn").center();
    let tip = crate::measurement_ui_tests::tooltip(&mut h, at);
    assert!(tip.join("\n").starts_with(whole), "open, every value on show is in the tooltip: {tip:?}");
    assert_eq!(click(&mut h).as_deref(), Some(whole), "and the click copies them");
    assert_eq!(h.app.quick_measure.lines(&h.app), closed, "a second click closes them");
    // One item has no X, Y and Z distances: a click only copies.
    h.app.session.selection = vec![edge(&h, Vec3::new(5.0, 0.0, 0.0))];
    let one = readout(&mut h);
    h.frames(2);
    click(&mut h);
    assert_eq!(h.app.quick_measure.lines(&h.app), one);
}

/// #42541: a round sketch ellipse is as far from a circle about its centre all the way round, so
/// the measurement can't prove its closest distance. Quick measurement marks the distance and the
/// Measure panel says that it is approximate, with the reason. An exact distance has neither.
#[test]
fn an_approximate_closest_distance_says_so() {
    let mut h = harness();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let curve = |r: serde_json::Value| r["curves"][0].as_str().unwrap().to_string();
    let ellipse = curve(h.app.run("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 10})).unwrap());
    let circle = curve(h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 20})).unwrap());
    let other = curve(h.app.run("sketch.circle.center", json!({"center": [50, 0], "radius": 5})).unwrap());
    h.frames(2);
    let distance = |h: &Harness, name: &str, d: f64, about: &str| row(name, format!("{about}{}", crate::prefs::show_mm(&h.app, d, 1)));
    // An ellipse has no centre to measure from, so there is one distance; two circles have a choice.
    for (with, name, d, exact) in [(&ellipse, "Distance", 10.0, false), (&other, "Min", 25.0, true)] {
        h.app.session.selection = [with, &circle].map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).to_vec();
        let rows = readout(&mut h);
        assert!(rows.contains(&distance(&h, name, d, if exact { "" } else { "≈ " })), "{rows:?}");
        let r = h.app.session.measure_items(&h.app.session.selection);
        let note = crate::measurement_rows::approximate_note(&r);
        if exact {
            assert_eq!(note, None, "{r}");
        } else {
            let note = note.unwrap();
            assert!(note.starts_with("The closest distance is approximate: the search") && note.contains("mm less"), "{note}");
        }
        h.app.start("inspect.measure");
        h.frames(4);
        assert!(crate::scenario::rect_of("dialog:report:distance").is_some() || crate::scenario::rect_of("dialog:list:distance_mm").is_some());
        assert_eq!(crate::scenario::rect_of("measure:closest_approximate").is_some(), !exact, "the panel's note, exact: {exact}");
        h.step(&json!({"key": "Escape"})).unwrap();
        assert!(h.app.dialog.is_none());
    }
}

/// The measurement is computed off the window thread and lands a frame or so after the selection
/// changes. The thread may already be done when the first poll looks, so only the arrival is
/// asserted, never that it is still coming.
#[test]
fn the_measurement_computes_off_the_window_thread() {
    let mut h = block();
    h.app.session.selection = vec![edge(&h, Vec3::new(5.0, 0.0, 0.0))];
    crate::quick_measure::poll(&mut h.app, &h.ctx);
    assert!(!readout(&mut h).is_empty(), "then in");
}

/// A measurement is told to stop as soon as the selection changes, and the next one starts only once
/// it has ended, for what is selected by then (#46269).
#[test]
fn a_changed_selection_stops_the_measurement_before_the_next_starts() {
    let mut h = block();
    let (ten, thirty) = (edge(&h, Vec3::new(5.0, 0.0, 0.0)), edge(&h, Vec3::new(0.0, 0.0, 15.0)));
    h.app.session.selection = vec![face_at_height(&h, 30.0)];
    assert!(!readout(&mut h).is_empty());
    let (slow, ends) = crate::quick_measure::hold(&mut h.app);
    h.frames(2);
    assert!(!slow.is_cancelled(), "the same selection: it goes on");

    for selection in [ten, thirty] {
        h.app.session.selection = vec![selection];
        h.frames(2);
        assert!(slow.is_cancelled(), "told to stop");
        assert!(!crate::quick_measure::computes(&h.app), "nothing starts beside it");
        assert!(h.app.quick_measure.lines(&h.app).is_empty(), "nor is anything shown");
    }
    drop(ends);
    assert_eq!(readout(&mut h), vec![row("Length", crate::prefs::show_mm(&h.app, 30.0, 1))]);
}

/// Nothing selected, the preference off, the Measure tool open or the window gone: a measurement
/// that still computes is told to stop (#46269).
#[test]
fn a_measurement_nobody_waits_for_is_told_to_stop() {
    let mut h = block();
    let e = edge(&h, Vec3::new(5.0, 0.0, 0.0));
    let held = |h: &mut Harness| {
        h.app.session.selection = vec![e.clone()];
        assert!(!readout(h).is_empty());
        crate::quick_measure::hold(&mut h.app)
    };
    let (signal, ends) = held(&mut h);
    h.app.session.selection.clear();
    h.frames(2);
    assert!(signal.is_cancelled(), "nothing selected");
    drop(ends);

    let (signal, ends) = held(&mut h);
    h.call("ui.prefs", json!({"quick_measure": false}));
    h.frames(2);
    assert!(signal.is_cancelled(), "preference off");
    drop(ends);
    h.call("ui.prefs", json!({"quick_measure": true}));

    let (signal, ends) = held(&mut h);
    h.app.start("inspect.measure");
    h.frames(2);
    assert!(signal.is_cancelled(), "the Measure tool is open");
    drop(ends);
    h.app.dialog = None;

    let (signal, _ends) = held(&mut h);
    drop(h);
    assert!(signal.is_cancelled(), "the window is gone");
}

/// A measurement that was stopped leaves nothing behind on the body it shares with the window,
/// which has no display mesh yet: the next one gives the exact sizes, and the body is drawn
/// (#46269). A spline's side and edge have to be integrated.
#[test]
fn a_stopped_measurement_leaves_the_next_one_exact() {
    use solidcraft_engine::doc::progress::Progress;
    // No frame draws it, so nothing but the measurement asks for its mesh.
    let wall = || {
        let mut h = harness();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.spline.fit_point", json!({"points": [[0, 0], [10, 6], [20, -4], [30, 5]]})).unwrap();
        h.app.run("sketch.line", json!({"points": [[30, 5], [30, 40], [0, 40], [0, 0]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 10})).unwrap();
        h
    };
    let body = |h: &Harness| h.app.session.model.state().body("Body1").unwrap().clone();
    let running = || std::sync::Arc::new(Progress::default());
    let size = |v: Option<serde_json::Value>, key: &str| v.and_then(|v| v["items"][0][key].as_f64());
    // The picks, from a wall of its own: finding them makes its mesh.
    let fresh = wall();
    let shown = body(&fresh);
    let m = shown.mesh();
    let side = solidcraft_kernel::face_kinds(&shown.body).iter().position(|f| !matches!(f, solidcraft_kernel::FaceKind::Plane)).expect("the side");
    let (t, _) = m.triangles.iter().zip(&m.tri_face).find(|(_, f)| **f as usize == side).unwrap();
    let ps = m.tri(t).unwrap();
    let face = Sel::Face { body: "Body1".into(), index: side, point: (ps[0] + ps[1] + ps[2]) * (1.0 / 3.0) };
    let index = m.edges.iter().position(|e| e.len() > 2).expect("the spline's edge");
    let edge = Sel::Edge { body: "Body1".into(), index, point: m.edges[index][1] };

    for (pick, key) in [(face, "area_mm2"), (edge, "length_mm")] {
        let pick = [pick];
        let want = size(crate::quick_measure::measured(&fresh.app, &pick, running()), key).expect("measured");
        let h = wall();
        assert!(body(&h).cached_mesh().is_none(), "{key}: no mesh yet, or this test shows nothing");
        let stopped = running();
        stopped.cancel();
        let cut_short = size(crate::quick_measure::measured(&h.app, &pick, stopped), key);
        if key == "area_mm2" {
            assert_ne!(cut_short.map(f64::to_bits), Some(want.to_bits()), "the face was integrated to its end: it doesn't read the signal");
        }
        assert!(!body(&h).mesh().triangles.is_empty(), "{key}: the body is drawn");
        let after = size(crate::quick_measure::measured(&h.app, &pick, running()), key).expect("measured");
        assert_eq!(after.to_bits(), want.to_bits(), "{key}: {after} after a stop, {want} without");
    }
}
