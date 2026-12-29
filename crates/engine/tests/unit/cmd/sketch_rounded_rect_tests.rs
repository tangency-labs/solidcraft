//! Rounded Rectangle (#891): a 2-point rectangle whose corners are filleted alike, in one step.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::ConstraintKind;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn sketch() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

/// The evaluated (solved) sketch.
fn solved(s: &Session) -> solidcraft_sketch::Sketch {
    let id = s.active_sketch.expect("an open sketch");
    s.model.state().sketch(id).map(|ss| ss.sketch.clone()).expect("an evaluated sketch")
}

/// The corner arcs' radii, from the evaluated sketch.
fn radii(s: &Session, arcs: &[String]) -> Vec<f64> {
    let sk = solved(s);
    arcs.iter()
        .map(|id| {
            let i = sk.curves.iter().position(|c| &c.id == id).expect("arc in sketch");
            match &sk.curves[i].kind {
                solidcraft_sketch::CurveKind::Arc { c, a, .. } => sk.point(*c).unwrap().dist(sk.point(*a).unwrap()),
                k => panic!("{id} is not an arc: {k:?}"),
            }
        })
        .collect()
}

#[test]
fn a_rounded_rectangle_is_four_lines_and_four_equal_arcs_in_one_closed_profile() {
    let mut s = sketch();
    let r = run(&mut s, "sketch.rectangle.rounded", json!({"p0": [2, 3], "p1": [42, 23], "radius": 5}));
    let (curves, arcs) = (ids(&r["curves"]), ids(&r["arcs"]));
    assert_eq!(curves.len(), 8, "{r}");
    assert_eq!(arcs.len(), 4, "{r}");
    assert!(r["sides"]["bottom"].is_string() && r["sides"]["left"].is_string(), "{r}");
    assert!(r.get("corners").is_none(), "the sharp corners are gone: {r}");
    assert!(r["param"].is_string(), "one radius parameter: {r}");
    for radius in radii(&s, &arcs) {
        assert!((radius - 5.0).abs() < 1e-6, "{radius}");
    }
    let si = run(&mut s, "sketch.inspect", json!({}));
    let profiles = si["profiles"].as_array().expect("profiles");
    assert_eq!(profiles.len(), 1, "{si}");
    let area = profiles[0]["area_mm2"].as_f64().unwrap();
    let want = 40.0 * 20.0 - (4.0 - std::f64::consts::PI) * 25.0;
    assert!((area - want).abs() < 1e-6, "area {area}, want {want}");
    assert_ne!(si["status"], "conflict", "{si}");
    assert!(si["status"].as_str().is_none_or(|t| !t.contains("over")), "{si}");
    // Position and size remain free; the radius is dimensioned and the arcs are equal.
    assert_eq!(si["dof"], 4, "{si}");
}

#[test]
fn a_rounded_rectangle_is_one_undo_step() {
    let mut s = sketch();
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [0, 0], "p1": [30, 30], "radius": 4}));
    run(&mut s, "edit.undo", json!({}));
    let sk = solved(&s);
    assert!(sk.curves.is_empty(), "undo removes the whole shape: {:?}", sk.curves.iter().map(|c| &c.id).collect::<Vec<_>>());
}

#[test]
fn equal_rounded_rectangles_square_before_radius_validation_and_keep_one_size() {
    let mut s = sketch();
    // The raw 40 x 10 rectangle cannot take this radius; its square 40 x 40 can.
    let r = run(&mut s, "sketch.rectangle.rounded", json!({"p0": [1, 2], "p1": [41, 12], "radius": 8, "equal": true, "connect": false}));
    let area = |s: &mut Session| {
        let si = run(s, "sketch.inspect", json!({}));
        assert_ne!(si["status"], "conflict", "{si}");
        assert_eq!(si["profiles"].as_array().unwrap().len(), 1, "{si}");
        (si["profiles"][0]["area_mm2"].as_f64().unwrap(), si["dof"].as_i64().unwrap())
    };
    let (actual, dof) = area(&mut s);
    let corner_loss = (4.0 - std::f64::consts::PI) * 64.0;
    assert!((actual - (1600.0 - corner_loss)).abs() < 1e-6, "{actual}");
    assert_eq!(dof, 3);
    // One outer width dimension drives height, while the corner radius stays 8 mm.
    run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["left"], r["sides"]["right"]], "value": 30}));
    let (actual, dof) = area(&mut s);
    assert!((actual - (900.0 - corner_loss)).abs() < 1e-6, "{actual}");
    assert_eq!(dof, 2);
    for radius in radii(&s, &ids(&r["arcs"])) {
        assert!((radius - 8.0).abs() < 1e-6, "{radius}");
    }
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(solved(&s).curves.is_empty(), "equal, fillets and centre undo together");
}

#[test]
fn the_radius_parameter_drives_all_four_corners() {
    let mut s = sketch();
    let r = run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-10, -5], "p1": [30, 25], "radius": "3 mm"}));
    let arcs = ids(&r["arcs"]);
    let param = r["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "6 mm"}));
    for radius in radii(&s, &arcs) {
        assert!((radius - 6.0).abs() < 1e-6, "{radius}");
    }
}

#[test]
fn a_radius_too_large_or_not_positive_is_refused_and_draws_nothing() {
    for radius in [json!(10), json!(12), json!(0), json!(-2), json!("nope")] {
        let mut s = sketch();
        let err = s.execute("sketch.rectangle.rounded", &json!({"p0": [0, 0], "p1": [40, 20], "radius": radius}));
        assert!(err.is_err(), "radius {radius} accepted");
        let sk = solved(&s);
        assert!(sk.curves.is_empty(), "radius {radius} left curves behind");
    }
    let mut s = sketch();
    assert!(s.execute("sketch.rectangle.rounded", &json!({"p0": [0, 0], "p1": [40, 20]})).is_err(), "radius is required");
}

/// #7878: a rounded rectangle whose corner lands on an existing point (the far end of a line)
/// completes, as the plain rectangle does, and the vertex stays tied to the corner.
#[test]
fn a_rounded_rectangle_completes_from_an_existing_vertex() {
    let mut s = sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}))["curves"])[0].clone();
    let r = match s.execute("sketch.rectangle.rounded", &json!({"p0": [40, 0], "p1": [60, 20], "radius": 2})) {
        Ok(v) => v,
        Err(e) => panic!("the rounded rectangle refused the vertex: {e}"),
    };
    assert_eq!(ids(&r["arcs"]).len(), 4, "{r}");
    assert_eq!(ids(&r["curves"]).len(), 8, "{r}");
    let sk = solved(&s);
    // The vertex stays where it was, and the line's end stays tied to the corner.
    let at_vertex = |i: usize| sk.point(i).is_some_and(|p| (p.x - 40.0).abs() < 1e-6 && p.y.abs() < 1e-6);
    let end = sk.resolve_point(&format!("{line}.end")).expect("the line's end");
    assert!(at_vertex(end), "the line's end stays at the vertex");
    assert!(
        !sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if at_vertex(p) && at_vertex(q))),
        "the corner merges into the existing vertex instead of adding a Coincident constraint"
    );
    assert_eq!(
        sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, .. } if p == end)).count(),
        2,
        "the existing vertex is the rounded corner's virtual corner on both adjacent sides"
    );
    // The shape is whole: a 20 × 20 rectangle with 2 mm corners.
    let si = run(&mut s, "sketch.inspect", json!({}));
    let area = si["profiles"][0]["area_mm2"].as_f64().unwrap();
    let want = 20.0 * 20.0 - (4.0 - std::f64::consts::PI) * 4.0;
    assert!((area - want).abs() < 1e-6, "area {area}, want {want}: {si}");
}

/// Typed width and height (the drawing tool's boxes) dimension the overall size, between
/// opposite sides, not the straight part of a side.
#[test]
fn typed_width_and_height_measure_the_whole_rounded_rectangle() {
    let mut s = sketch();
    let r = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command": "sketch.rectangle.rounded", "params": {"p0": [1, 1], "p1": [31, 21], "radius": 4}, "dimensions": {"width": "50 mm", "height": 25}}),
    );
    assert!(r["dimensions"]["width"].is_object() && r["dimensions"]["height"].is_object(), "{r}");
    let si = run(&mut s, "sketch.inspect", json!({}));
    let area = si["profiles"][0]["area_mm2"].as_f64().unwrap();
    let want = 50.0 * 25.0 - (4.0 - std::f64::consts::PI) * 16.0;
    assert!((area - want).abs() < 1e-6, "area {area}, want {want}: {si}");
    assert_eq!(si["dof"], 2, "only the position is free: {si}");
}

/// The corners take expressions over the design's parameters, as a 2-point rectangle's do: the
/// rounded rectangle follows them, and the radius is checked against the sides they work out to.
#[test]
fn corners_typed_as_expressions_follow_their_parameters() {
    let mut s = sketch();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "20 mm"}));
    let r = run(&mut s, "sketch.rectangle.rounded", json!({"p0": ["-W / 2", "-H / 2"], "p1": ["W / 2", "H / 2"], "radius": 3}));
    assert_eq!(ids(&r["arcs"]).len(), 4, "{r}");
    let area = |s: &mut Session| {
        let si = run(s, "sketch.inspect", json!({}));
        si["profiles"][0]["area_mm2"].as_f64().unwrap_or(f64::NAN)
    };
    let corners = (4.0 - std::f64::consts::PI) * 9.0;
    let a = area(&mut s);
    assert!((a - (40.0 * 20.0 - corners)).abs() < 1e-6, "area {a}");
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "70 mm"}));
    let a = area(&mut s);
    assert!((a - (70.0 * 20.0 - corners)).abs() < 1e-6, "area after W = 70 mm: {a}");
    // A radius the worked-out sides cannot take is refused, as for numbers.
    let too_big = s.execute("sketch.rectangle.rounded", &json!({"p0": [0, 0], "p1": ["W", "H / 4"], "radius": 3}));
    assert!(too_big.is_err(), "radius 3 mm on a 5 mm side: {too_big:?}");
}

/// #7908: a rounded rectangle has a centre point, held at the midpoint of a construction
/// diagonal between opposite corner arc centres. It stays in the middle when the size is
/// dimensioned or a parameter moves the corners, and it adds no freedom and nothing redundant.
#[test]
fn a_rounded_rectangle_keeps_a_centre_point_in_the_middle() {
    let centre_of = |s: &Session, r: &Value| {
        let sk = solved(s);
        let at = |id: &str| sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap_or_else(|| panic!("no point {id}: {r}"));
        let side = |k: &str| at(&format!("{}.start", r["sides"][k].as_str().unwrap_or_else(|| panic!("no {k} side: {r}"))));
        let centre = at(r["centre"].as_str().expect("a centre"));
        let diagonal = r["diagonal"].as_str().expect("a diagonal");
        let d = sk.curves.iter().find(|c| c.id == diagonal).expect("the diagonal in the sketch");
        assert!(d.construction, "the diagonal is construction: {r}");
        (centre, cad_values::Vec2::new(0.5 * (side("left").x + side("right").x), 0.5 * (side("bottom").y + side("top").y)))
    };
    // Plain: drawn in the middle, the outline unchanged, still 4 DOF (position and size).
    let mut s = sketch();
    let r = run(&mut s, "sketch.rectangle.rounded", json!({"p0": [2, 3], "p1": [42, 23], "radius": 5}));
    assert_eq!(ids(&r["curves"]).len(), 8, "the centre's diagonal is not part of the outline: {r}");
    let (centre, want) = centre_of(&s, &r);
    assert!(centre.dist(cad_values::Vec2::new(22.0, 13.0)) < 1e-9 && centre.dist(want) < 1e-9, "centre {centre:?}, want {want:?}");
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], 4, "the centre adds no freedom: {si}");
    assert_eq!(si["profiles"].as_array().map(Vec::len), Some(1), "{si}");
    assert!(si["status"].as_str().is_none_or(|t| !t.contains("over") && !t.contains("redundant")), "{si}");
    // Dimensioned: the size changes, the centre follows.
    let mut s = sketch();
    let d = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command": "sketch.rectangle.rounded", "params": {"p0": [1, 1], "p1": [31, 21], "radius": 4}, "dimensions": {"width": "50 mm", "height": 25}}),
    );
    let (centre, want) = centre_of(&s, &d);
    assert!(centre.dist(want) < 1e-6, "centre {centre:?}, want {want:?}: {d}");
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], 2, "only the position is free: {si}");
    // Parameter-driven corners: the centre stays at the origin as they move.
    let mut s = sketch();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    let r = run(&mut s, "sketch.rectangle.rounded", json!({"p0": ["-W / 2", -10], "p1": ["W / 2", 10], "radius": 3}));
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "70 mm"}));
    let (centre, want) = centre_of(&s, &r);
    assert!(centre.dist(cad_values::Vec2::ZERO) < 1e-6 && centre.dist(want) < 1e-6, "centre {centre:?}, want {want:?}");
}

/// The profile's area and the freedom left, of a sketch with one closed profile that solves.
fn area_and_freedom(s: &mut Session) -> (f64, i64) {
    let si = run(s, "sketch.inspect", json!({}));
    assert_eq!(si["profiles"].as_array().map(Vec::len), Some(1), "{si}");
    assert!(si["status"].as_str().is_none_or(|t| !t.contains("conflict") && !t.contains("over") && !t.contains("redundant")), "{si}");
    (si["profiles"][0]["area_mm2"].as_f64().unwrap(), si["dof"].as_i64().unwrap())
}

/// Where the point or curve end `id` is.
fn place(s: &Session, id: &str) -> cad_values::Vec2 {
    let sk = solved(s);
    sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap_or_else(|| panic!("no point {id}"))
}

/// A corner's loss to a round of radius `r`, for all four.
fn rounds(r: f64) -> f64 {
    (4.0 - std::f64::consts::PI) * r * r
}

/// #8255: from the centre and a corner, in any quadrant. The centre point is where it was given: on
/// the origin it joins it, so only the size stays free and the shape grows about the origin.
#[test]
fn a_rounded_rectangle_from_its_centre_stays_centred() {
    for corner in [[20, 10], [-20, 10], [-20, -10], [20, -10]] {
        let mut s = sketch();
        let r = run(&mut s, "sketch.rectangle.rounded_center", json!({"center": [0, 0], "corner": corner, "radius": 3}));
        assert_eq!((ids(&r["curves"]).len(), ids(&r["arcs"]).len()), (8, 4), "{r}");
        let centre = r["centre"].as_str().expect("a centre").to_string();
        let (area, dof) = area_and_freedom(&mut s);
        assert!((area - (800.0 - rounds(3.0))).abs() < 1e-6, "{corner:?}: {area}");
        assert_eq!(dof, 2, "{corner:?}: the size only");
        run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["left"], r["sides"]["right"]], "value": 60}));
        let (area, dof) = area_and_freedom(&mut s);
        // The height is free, so the solve holds it only to its own tolerance.
        assert!((area - (1200.0 - rounds(3.0))).abs() < 1e-3, "{corner:?}: {area}");
        assert_eq!(dof, 1);
        assert!(place(&s, &centre).dist(cad_values::Vec2::ZERO) < 1e-6);
        let side = |k: &str| place(&s, &format!("{}.start", r["sides"][k].as_str().unwrap())).x;
        assert!((side("left") + 30.0).abs() < 1e-6 && (side("right") - 30.0).abs() < 1e-6, "{corner:?}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert!(solved(&s).curves.is_empty(), "one undo step");
    }
    // Off every point, or with `connect` off, its place stays free as well.
    for (centre, corner, connect) in [([5, 5], [25, 15], true), ([0, 0], [20, 10], false)] {
        let mut s = sketch();
        run(&mut s, "sketch.rectangle.rounded_center", json!({"center": centre, "corner": corner, "radius": 3, "connect": connect}));
        assert_eq!(area_and_freedom(&mut s).1, 4, "{centre:?}");
    }
    // On the end of a line it joins that end, whose own point stays.
    let mut s = sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[7, 7], [60, 47]], "construction": true}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.rectangle.rounded_center", json!({"center": [60, 47], "corner": [70, 60], "radius": "2 mm"}));
    let centre = r["centre"].as_str().unwrap();
    assert!(place(&s, centre).dist(place(&s, &format!("{line}.end"))) < 1e-9, "{r}");
    let (area, dof) = area_and_freedom(&mut s);
    assert!((area - (520.0 - rounds(2.0))).abs() < 1e-6, "{area}");
    assert_eq!(dof, 6, "the line's two ends and the size");
}

/// #8255: a centre and a corner typed as expressions place the shape, which follows them.
#[test]
fn a_rounded_rectangle_from_its_centre_follows_expressions() {
    let mut s = sketch();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    let r = run(&mut s, "sketch.rectangle.rounded_center", json!({"center": ["W", 0], "corner": ["W * 1.5", "W / 4"], "radius": "W / 10"}));
    let centre = r["centre"].as_str().unwrap().to_string();
    assert!((area_and_freedom(&mut s).0 - (800.0 - rounds(4.0))).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "80 mm"}));
    assert!(place(&s, &centre).dist(cad_values::Vec2::new(80.0, 0.0)) < 1e-6);
    let (area, dof) = area_and_freedom(&mut s);
    assert!((area - (3200.0 - rounds(8.0))).abs() < 1e-5, "{area}");
    assert_eq!(dof, 0);
}

/// #8255: the expressions typed for a corner stay on it in every quadrant round the centre, so the
/// shape grows with them and the centre stays where its own put it.
#[test]
fn a_rounded_rectangle_from_its_centre_follows_a_corner_in_any_quadrant() {
    for corner in [["W * 1.5", "W / 4"], ["W / 2", "W / 4"], ["W / 2", "-W / 4"], ["W * 1.5", "-W / 4"]] {
        let mut s = sketch();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
        let r = run(&mut s, "sketch.rectangle.rounded_center", json!({"center": ["W", 0], "corner": corner, "radius": 3}));
        let centre = r["centre"].as_str().unwrap().to_string();
        assert!((area_and_freedom(&mut s).0 - (800.0 - rounds(3.0))).abs() < 1e-6, "{corner:?}");
        run(&mut s, "parameters.change", json!({"name": "W", "expression": "80 mm"}));
        let (area, dof) = area_and_freedom(&mut s);
        assert!((area - (3200.0 - rounds(3.0))).abs() < 1e-5, "{corner:?}: {area}");
        assert!(place(&s, &centre).dist(cad_values::Vec2::new(80.0, 0.0)) < 1e-6, "{corner:?}");
        assert_eq!(dof, 0, "{corner:?}");
    }
}

/// #8255: `construction` draws the four corner arcs as construction too, not only the sides.
#[test]
fn a_rounded_rectangle_is_construction_all_the_way_round() {
    for (id, params) in [
        ("sketch.rectangle.rounded", json!({"p0": [0, 0], "p1": [40, 20]})),
        ("sketch.rectangle.rounded_center", json!({"center": [0, 0], "corner": [20, 10]})),
        ("sketch.rectangle.rounded_three_point", json!({"p0": [0, 0], "p1": [40, 0], "p2": [0, 20]})),
    ] {
        for construction in [false, true] {
            let mut s = sketch();
            let mut params = params.clone();
            params["radius"] = json!(3);
            params["construction"] = json!(construction);
            let r = run(&mut s, id, params);
            let drawn = ids(&r["curves"]);
            let sketch = solved(&s);
            let marked = sketch.curves.iter().filter(|c| drawn.contains(&c.id) && c.construction).count();
            assert_eq!((drawn.len(), marked), (8, if construction { 8 } else { 0 }), "{id}: {r}");
        }
    }
}

/// #8255: from its first edge at any angle and a point on the opposite one, on either side of it.
#[test]
fn a_rounded_rectangle_from_three_points_keeps_its_angle() {
    // The edge is 50 long (30, 40); the third point is 20 away from it, at any place along it.
    for (side, along) in [(1.0, 10.0), (-1.0, 10.0), (1.0, 70.0)] {
        let mut s = sketch();
        let third = [10.0 + 0.6 * along - side * 0.8 * 20.0, 5.0 + 0.8 * along + side * 0.6 * 20.0];
        let r = run(&mut s, "sketch.rectangle.rounded_three_point", json!({"p0": [10, 5], "p1": [40, 45], "p2": third, "radius": 4}));
        assert_eq!((ids(&r["curves"]).len(), ids(&r["arcs"]).len()), (8, 4), "{r}");
        for radius in radii(&s, &ids(&r["arcs"])) {
            assert!((radius - 4.0).abs() < 1e-6, "{radius}");
        }
        let (area, dof) = area_and_freedom(&mut s);
        assert!((area - (1000.0 - rounds(4.0))).abs() < 1e-6, "{side}: {area}");
        assert_eq!(dof, 5, "place, angle and size");
        // The first edge, less its two rounds, is the bottom; it starts at p0.
        let end = |k: &str, e: &str| place(&s, &format!("{}.{e}", r["sides"][k].as_str().unwrap()));
        let ends = [end("bottom", "start"), end("bottom", "end")];
        assert!(ends[0].dist(cad_values::Vec2::new(12.4, 8.2)) < 1e-6 && ends[1].dist(cad_values::Vec2::new(37.6, 41.8)) < 1e-6, "{ends:?}");
        let middle = cad_values::Vec2::new(25.0 - side * 8.0, 25.0 + side * 6.0);
        assert!(place(&s, r["centre"].as_str().unwrap()).dist(middle) < 1e-6, "the centre point");
        run(&mut s, "edit.undo", json!({}));
        assert!(solved(&s).curves.is_empty(), "one undo step");
    }
}

/// #8255: `equal` squares both new ways before the radius is checked, and keeps them square.
#[test]
fn equal_rounded_rectangles_from_a_centre_and_three_points_stay_square() {
    for (id, params) in [
        ("sketch.rectangle.rounded_center", json!({"center": [3, 2], "corner": [23, 4], "radius": 8, "equal": true})),
        ("sketch.rectangle.rounded_three_point", json!({"p0": [3, 2], "p1": [27, 34], "p2": [3, 4], "radius": 8, "equal": true})),
    ] {
        let mut s = sketch();
        let r = run(&mut s, id, params);
        let (area, dof) = area_and_freedom(&mut s);
        assert!((area - (1600.0 - rounds(8.0))).abs() < 1e-6, "{id}: {area}");
        assert_eq!(dof, if id.ends_with("center") { 3 } else { 4 }, "{id}");
        run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["left"], r["sides"]["right"]], "value": 30}));
        let area = area_and_freedom(&mut s).0;
        assert!((area - (900.0 - rounds(8.0))).abs() < 1e-5, "{id}: {area}");
    }
}

/// #8255: the drawing tools' typed sizes measure the whole shape, and the angle its first edge.
#[test]
fn typed_sizes_measure_the_whole_rounded_rectangle_drawn_either_way() {
    let mut s = sketch();
    let draw = |s: &mut Session, command: &str, params: Value, dimensions: Value| {
        run(s, "sketch.draw.dimensioned", json!({"command": command, "params": params, "dimensions": dimensions}))
    };
    draw(&mut s, "sketch.rectangle.rounded_center", json!({"center": [0, 0], "corner": [15, 10], "radius": 4}), json!({"width": 50, "height": 25}));
    let (area, dof) = area_and_freedom(&mut s);
    assert!((area - (1250.0 - rounds(4.0))).abs() < 1e-5, "{area}");
    assert_eq!(dof, 0, "centred on the origin");
    let mut s = sketch();
    let params = json!({"p0": [1, 1], "p1": [31, 1], "p2": [10, 21], "radius": 4});
    let r = draw(&mut s, "sketch.rectangle.rounded_three_point", params, json!({"length": 50, "angle": "30 deg", "width": 25}));
    let (area, dof) = area_and_freedom(&mut s);
    assert!((area - (1250.0 - rounds(4.0))).abs() < 1e-5, "{area}");
    assert_eq!(dof, 2, "only the place is free");
    let bottom = r["sides"]["bottom"].as_str().unwrap();
    let along = place(&s, &format!("{bottom}.end")) - place(&s, &format!("{bottom}.start"));
    assert!((along.angle().to_degrees() - 30.0).abs() < 1e-5, "{along:?}");
}

/// #8255: what makes no rectangle, or a radius too large for it, is refused and draws nothing.
#[test]
fn rounded_rectangles_that_cannot_be_drawn_change_nothing() {
    for (id, params) in [
        ("sketch.rectangle.rounded_center", json!({"center": [0, 0], "corner": [20, 0], "radius": 1})),
        ("sketch.rectangle.rounded_center", json!({"center": [0, 0], "corner": [20, 5], "radius": 5})),
        ("sketch.rectangle.rounded_center", json!({"center": [0, 0], "corner": [20, 5], "radius": -1})),
        ("sketch.rectangle.rounded_center", json!({"center": [0, 0], "corner": [20, 5]})),
        ("sketch.rectangle.rounded_center", json!({"center": [1e300, 0], "corner": [-1e300, 5], "radius": 1})),
        ("sketch.rectangle.rounded_three_point", json!({"p0": [3, 3], "p1": [3, 3], "p2": [9, 9], "radius": 1})),
        ("sketch.rectangle.rounded_three_point", json!({"p0": [0, 0], "p1": [30, 0], "p2": [9, 0], "radius": 1})),
        ("sketch.rectangle.rounded_three_point", json!({"p0": [0, 0], "p1": [30, 0], "p2": [9, 5], "radius": 2.5})),
        ("sketch.rectangle.rounded_three_point", json!({"p0": [0, 0], "p1": [30, 0], "p2": [9, 5], "radius": "nope"})),
        ("sketch.rectangle.rounded_three_point", json!({"p0": [-1e300, 0], "p1": [1e300, 1], "p2": [9, 1e300], "radius": 1})),
    ] {
        let mut s = sketch();
        let undo = s.undo.len();
        assert!(s.execute(id, &params).is_err(), "{id} {params}");
        assert!(solved(&s).curves.is_empty() && s.undo.len() == undo, "{id} {params}");
    }
}
