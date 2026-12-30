//! Split Face: the top of a box divided by a plane, by another body's face and by sketch curves.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// (kernel faces, volume) of a body: the merged count joins pieces of one surface back up.
fn faces_volume(s: &mut Session, b: &str) -> (u64, f64) {
    let m = run(s, "inspect.measure", json!({ "bodies": [b] }))["bodies"][0].clone();
    (m["kernel"]["faces"].as_u64().unwrap_or(0), m["volume_mm3"].as_f64().unwrap_or(0.0))
}

fn boxed() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    s
}

#[test]
fn split_a_face_by_a_plane() {
    let mut s = boxed();
    run(&mut s, "solid.split_face", json!({"faces": [[10, 15, 20]], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    let (f, v) = faces_volume(&mut s, "B");
    assert_eq!(f, 7);
    assert!((v - 24000.0).abs() < 1e-6 * 24000.0, "{v}");
    assert_eq!(s.doc.features.last().unwrap().kind.type_name(), "SplitFaceFeature");
}

#[test]
fn split_a_face_by_another_bodys_face() {
    let mut s = boxed();
    run(&mut s, "solid.box", json!({"corner": [-5, 10, 25], "length": 50, "width": 5, "height": 5, "body_name": "Tool"}));
    // The tool's face at y = 10, extended down through the box's top.
    run(&mut s, "solid.split_face", json!({"faces": [[20, 5, 20]], "body": "B", "tool": {"body": "Tool", "point": [20, 10, 27]}}));
    assert_eq!(faces_volume(&mut s, "B").0, 7);
}

#[test]
fn split_a_face_by_sketch_curves() {
    let mut s = boxed();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cuts"}));
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 35]]}));
    run(&mut s, "sketch.line", json!({"points": [[30, -5], [30, 35]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Cuts"}));
    let (f, v) = faces_volume(&mut s, "B");
    assert_eq!(f, 8, "two lines make three pieces of the top");
    assert!((v - 24000.0).abs() < 1e-6 * 24000.0, "{v}");
}

/// A spline splits the top along its exact shape, in one edge, not along the polyline it is
/// drawn with. A split saved before that (`drawn_polylines`) rebuilds along the polyline still.
#[test]
fn split_a_face_by_a_spline_along_its_exact_shape() {
    let mut s = boxed();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wave"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-5, 10], [10, 20], [20, 8], [30, 22], [45, 15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 2, 20]], "body": "B", "sketch": "Wave"}));
    let edges = |s: &mut Session| run(s, "model.edges", json!({"body": "B"}))["edges"].as_array().map_or(0, Vec::len);
    let (f, v) = faces_volume(&mut s, "B");
    assert_eq!(f, 7, "one spline makes two pieces of the top");
    assert!((v - 24000.0).abs() < 1e-6 * 24000.0, "{v}");
    // The box's 12 edges, the two sides the spline crosses cut in two, and one edge for the
    // spline across the top, its 4 spans being one smooth curve: 12 + 2 + 1.
    assert_eq!(edges(&mut s), 15);
    // The same design with the split as one saved before: it splits along the drawn polyline's
    // many short lines, as it was saved.
    let mut doc: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let split = doc["features"].as_array_mut().unwrap().iter_mut().rev().find(|f| f["type"] == "split_face").unwrap();
    split["drawn_polylines"] = Value::Bool(true);
    let mut old = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    assert!(edges(&mut old) > 40, "{}", edges(&mut old));
    assert_eq!(faces_volume(&mut old, "B").0, 7);
}

/// The document the 0.69.0 release CLI saved for the split above, which it built with one edge per
/// span of the spline (`…~1` to `…~4`, 18 edges in all). It keeps them, opened here and edited,
/// so the name and point a later feature holds for a span's edge (the second's, at its middle)
/// find that edge.
#[test]
fn a_split_saved_by_0_69_0_keeps_an_edge_for_each_span() {
    const SAVED: &str = r#"{"features":[{"body_names":["B"],"corner":[0.0,0.0,0.0],"height":"20","id":1,"length":"40","name":"Box1","operation":"new_body","param_names":["d1","d2","d3"],"requested_body_names":["B"],"suppressed":false,"type":"box","width":"30"},{"id":2,"name":"Wave","plane":{"name":"XY","type":"origin"},"sketch":{"constraints":[],"counters":{"p":5,"s":1},"curves":[{"construction":false,"degree":3,"id":"s1","pts":[1,2,3,4,5],"type":"spline"}],"points":[{"fixed":true,"id":"origin","pos":[0.0,0.0]},{"fixed":false,"id":"p1","pos":[-5.0,10.0]},{"fixed":false,"id":"p2","pos":[10.0,20.0]},{"fixed":false,"id":"p3","pos":[20.0,8.0]},{"fixed":false,"id":"p4","pos":[30.0,22.0]},{"fixed":false,"id":"p5","pos":[45.0,15.0]}]},"suppressed":false,"type":"sketch"},{"body":"B","face_names":["F1:+z"],"faces":[[20.0,2.0,20.0]],"id":3,"name":"SplitFace1","plane":{"name":"XY","type":"origin"},"sketch":2,"suppressed":false,"type":"split_face"}],"format":"solidcraft/98","name":"split","next_component_color_index":0,"next_id":4,"params":[],"units":"mm"}"#;
    let mut s = crate::session_new(solidcraft_doc::Document::from_json(SAVED).unwrap());
    s.refresh();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let edges = |s: &mut crate::Session| run(s, "model.edges", json!({"body": "B"}))["edges"].as_array().map_or(0, Vec::len);
    // 12 box edges, two of them cut in two, and an edge for each of the spline's 4 spans.
    assert_eq!(edges(&mut s), 18);
    let params = json!({"faces": [[20, 2, 20]], "body": "B", "sketch": 2});
    run(&mut s, "timeline.redefine", json!({"feature": 3, "command": "solid.split_face", "params": params}));
    assert_eq!(edges(&mut s), 18);
    let st = s.model.state();
    let body = st.body("B").unwrap();
    let near = solidcraft_kernel::api::record::Vec3::new(14.925431679043005, 13.845744704265002, 20.0);
    let name = "F1:+z#[F3:split:left]|F1:+z#[F3:split:right]~2";
    let hit = solidcraft_doc::naming::locate_edge(body, name, near).unwrap();
    assert!(hit.on_point);
}

/// A sheet trimmed by a spline of many spans has one edge along the cut, so it thickens to the
/// six faces of a slab. The sheet is 100 × 100 in XY (x from 0 to 100, y from -50 to 50) and
/// the spline crosses both its x sides; the piece kept below it has four edges, and thickening
/// it makes two caps and a wall for each: 6.
#[test]
fn a_sheet_trimmed_by_a_spline_thickens_to_six_faces() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Sheet"}));
    run(&mut s, "sketch.line", json!({"points": [[-50, 0], [50, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Sheet", "curves": ["l1"], "distance": 100, "body_name": "Sheet"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-10, 0], [15, 5], [45, 8], [80, 6], [110, 1]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.trim", json!({"body": "Sheet", "curves": {"sketch": "K"}, "keep": [50, -30, 0]}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": 3, "body_name": "P"}));
    assert_eq!(faces_volume(&mut s, "P").0, 6);
}

/// A wavy trim: ruled between the cut's edge and its offset, the side wall turned sharply at a
/// span's end and was refused. The sheet is flat, so the wall is the edge moved straight along the
/// thickness, one face, and the slab's volume is exactly its area, measured before Thicken, times
/// the thickness.
#[test]
fn a_wavy_trim_of_a_flat_sheet_thickens_with_one_wall_along_the_cut() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Q"}));
    run(&mut s, "sketch.line", json!({"points": [[-25.35, 0], [25.35, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Q", "curves": ["l1"], "distance": 44.9, "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points": [
            [-11.224999999999998, 4.8150494446801195], [-6.7349999999999985, -5.072239710585022],
            [-2.244999999999999, 5.302064123846322], [2.245000000000001, -9.896183117545023],
            [6.734999999999999, 8.139828502227772], [11.225000000000001, -7.720101262163249],
            [15.715, 12.586114728440714], [20.205, -3.6549983376162443],
            [24.694999999999997, 3.1583327365652827], [29.185, 8.785120374597309],
            [33.675, 11.722034371926052], [38.16499999999999, 6.156078375356027],
            [42.655, 0.19846467884392938], [47.144999999999996, 2.272594533283052],
            [51.63499999999999, -5.258687418167569], [56.125, 10.552899768392383]
        ]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.trim", json!({"body": "B", "curves": {"sketch": "K"}, "keep": [22.45, -22.815, 0]}));
    let area = run(&mut s, "model.faces", json!({"body": "B"}))["faces"][0]["area"].as_f64().unwrap();
    run(&mut s, "surface.thicken", json!({"bodies": ["B"], "thickness": 2.47, "body_name": "P"}));
    let (faces, volume) = faces_volume(&mut s, "P");
    // Two caps, the sheet's three straight sides and the cut's one wall.
    assert_eq!(faces, 6);
    assert!((volume - area * 2.47).abs() < 1e-6 * volume, "{volume} {area}");
}

/// A curved sheet trimmed by a wavy spline is cut span by span, so it thickens. The sheet is a spline extruded straight, so it has
/// no Gaussian curvature: thickened by `t` to one side, a sheet of area `A` gives `A t` less
/// `t² / 2` times the integral over it of the sum of its principal curvatures, and to the other
/// side `A t` plus that. So the symmetric volume is `A t`, and the two sides' volumes add to `2 A t`.
#[test]
fn a_wavy_trim_of_a_curved_sheet_thickens() {
    let volume = |thickness: f64, symmetric: bool| {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Q"}));
        run(
            &mut s,
            "sketch.spline.fit_point",
            json!({"points": [[-25.25, 0], [-10.1, 2.5250000000000004], [10.1, -2.5250000000000004], [25.25, 0]]}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Q", "curves": ["s1"], "distance": 42.5, "body_name": "B"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K"}));
        run(
            &mut s,
            "sketch.spline.fit_point",
            json!({"points": [
                [-10.625, -8.108951656036849], [-3.541666666666667, 4.916450996326867],
                [3.541666666666666, 11.710878189363216], [10.625, -10.603290275471808],
                [17.708333333333332, -1.6389788905882816], [24.791666666666664, -1.5616135012093926],
                [31.875, 4.917468355352592], [38.958333333333336, 7.3515180923559456],
                [46.041666666666664, -2.4648495241019965], [53.125, -1.5375833477961411]
            ]}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({"body": "B", "curves": {"sketch": "K"}, "keep": [21.25, -22.725, 0]}));
        let area = run(&mut s, "model.faces", json!({"body": "B"}))["faces"][0]["area"].as_f64().unwrap();
        run(&mut s, "surface.thicken", json!({"bodies": ["B"], "thickness": thickness, "symmetric": symmetric, "body_name": "P"}));
        (faces_volume(&mut s, "P").1, area * thickness.abs())
    };
    for t in [0.52, 0.13] {
        let (both, slab) = volume(t, true);
        assert!((both - slab).abs() < 2e-4 * slab, "{both} {slab}");
        let (one, slab) = volume(t, false);
        let (other, _) = volume(-t, false);
        assert!((one + other - 2.0 * slab).abs() < 4e-4 * slab, "{one} {other} {slab}");
    }
}

/// An ellipse cuts span by span, so a thickened sheet trimmed by it takes a round along the
/// cut. The sheet is 58.104 x 49.074 with an elliptical hole, a = 13 and b = 7.458, thickened by
/// t = 2.095, and one top edge of the hole (its tangent chain is the whole rim) is rounded with
/// r = 0.4. The round takes off a section of area r² (1 - π/4) whose centroid lies
/// d = r (10 - 3π) / (3 (4 - π)) out from the hole's wall, so by Pappus it takes
/// r² (1 - π/4) P + 2π r³ (10 - 3π) / 12, with P the ellipse's perimeter, 65.455_337_534
/// (Ramanujan: π (a + b) (1 + 3h / (10 + √(4 - 3h))), h = ((a - b) / (a + b))²).
#[test]
fn a_thickened_sheet_trimmed_by_an_ellipse_takes_a_round() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Q"}));
    run(&mut s, "sketch.line", json!({"points": [[-24.537, 0], [24.537, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Q", "curves": ["l1"], "distance": 58.104, "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    run(&mut s, "sketch.ellipse", json!({"center": [29.052, 0], "major": [42.052, 0], "minor_radius": 7.458}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.trim", json!({"body": "B", "curves": {"sketch": "K"}, "keep": [29.052, -23.31015, 0]}));
    run(&mut s, "surface.thicken", json!({"bodies": ["B"], "thickness": 2.095, "body_name": "P"}));
    let edge = [37.023_724_194_556_76, 5.891_225_505_406_696, 0.0];
    run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 0.4, "body": "P"}));
    let r: f64 = 0.4;
    let round = r * r * (1.0 - PI / 4.0) * 65.455_337_534 + 2.0 * PI * r * r * r * (10.0 - 3.0 * PI) / 12.0;
    let exact = 2.095 * (58.104 * 49.074 - PI * 13.0 * 7.458) - round;
    let volume = faces_volume(&mut s, "P").1;
    assert!((volume - exact).abs() < 1e-6 * exact, "{volume} {exact}");
}

/// A control point spline that crosses itself between its two spans, drawn about x = `0` on the
/// plane through `origin`. It is the cubic x = 5 (s³ − 3s), y = 5 s² for s in −3…3, its spans
/// meeting at s = 0 (the control points are its blossoms at the knots). x(s) = x(−s) and x = 0
/// give the crossing at s = ±√3, (0, 15). The loop between has area ∫ x dy =
/// 50 ∫ (s⁴ − 3s²) ds over −√3…√3, in size 120 √3.
///
/// Returns the areas of the loop, of the region below the curve and outside the loop for
/// x in ±40.625 (where s = ±2.5) and y from −10, and of the rest up to y = 50. Under one arm,
/// from the crossing to s = 2.5, the area is ∫ (5s² + 10) (15s² − 15) ds = 75 ∫ (s⁴ + s² − 2) ds
/// = 1480.468_75 − 60 √3; both arms give 2960.9375 − 120 √3, the loop included.
fn looped_spline(s: &mut Session, origin: [f64; 3]) -> [f64; 3] {
    run(s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K"}));
    run(s, "sketch.spline.control_point", json!({"points": [[-90, 45], [30, 15], [0, -15], [-30, 15], [90, 45]]}));
    run(s, "sketch.finish", json!({}));
    let lp = 120.0 * 3.0_f64.sqrt();
    let below = 2960.9375 - 2.0 * lp;
    [lp, below, 81.25 * 60.0 - below - lp]
}

fn face_areas(s: &mut Session, body: &str) -> Vec<f64> {
    let faces = run(s, "model.faces", json!({"body": body}))["faces"].as_array().cloned().unwrap_or_default();
    faces.iter().map(|f| f["area"].as_f64().unwrap_or(f64::NAN)).collect()
}

#[test]
fn a_split_by_a_spline_that_crosses_itself_gives_the_loop_its_own_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-40.625, -10, 0], "length": 81.25, "width": 60, "height": 5, "body_name": "B"}));
    let expected = looped_spline(&mut s, [0.0, 0.0, 0.0]);
    run(&mut s, "solid.split_face", json!({"faces": [[0, -5, 5]], "body": "B", "sketch": "K"}));
    let areas = face_areas(&mut s, "B");
    assert_eq!(areas.len(), 8, "{areas:?}");
    for want in expected {
        assert!(areas.iter().any(|a| (a - want).abs() < 1e-3 * want), "{want} {areas:?}");
    }
}

#[test]
fn a_trim_by_a_spline_that_crosses_itself_keeps_the_loop_once() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Q"}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [50, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Q", "curves": ["l1"], "distance": 81.25, "body_name": "B"}));
    let [lp, below, _] = looped_spline(&mut s, [40.625, 0.0, 8.0]);
    run(&mut s, "surface.trim", json!({"body": "B", "curves": {"sketch": "K"}, "keep": [78.625, 5, 0]}));
    // The point is right of the arm running up to the right, so the loop, which the curve runs
    // round the other way, is kept with the region below: two faces.
    let areas = face_areas(&mut s, "B");
    assert_eq!(areas.len(), 2, "{areas:?}");
    let kept: f64 = areas.iter().sum();
    assert!((kept - below - lp).abs() < 1e-3 * kept, "{below} {lp} {areas:?}");
}

/// A cylinder's side split by two splines is cut span by span, and the offset of one piece adds
/// exactly its area × (d + d² / 2R): d = 0.64 out from radius R = 18.2.
#[test]
fn a_cylinder_split_by_splines_offsets_a_piece_by_its_exact_volume() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [-13.8, 0, 0], "axis": "X", "radius": 18.2, "height": 27.6, "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 23.2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points": [
            [-20.700000000000003, -5.748423290266235], [-17.94, -9.140549381793253],
            [-15.180000000000003, 1.6021795152851515], [-12.420000000000002, -1.8692385528568307],
            [-9.660000000000002, -7.095635908616796], [-6.9, -2.876598646016048],
            [-4.140000000000001, -4.47563048967604], [-1.379999999999999, -10.184297426815172],
            [1.379999999999999, -9.05143998795131], [4.139999999999997, -7.901410109496323],
            [6.900000000000002, 3.1560892150970896], [9.660000000000004, 1.3245716618799919],
            [12.420000000000002, -8.322212495069182], [15.18, 1.2827769805401599],
            [17.940000000000005, -3.6422301539522928], [20.700000000000003, -4.518483644582165]
        ]}),
    );
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points": [
            [-20.700000000000003, 9.393976709733767], [-17.94, 6.001850618206748],
            [-15.180000000000003, 16.744579515285153], [-12.420000000000002, 13.27316144714317],
            [-9.660000000000002, 8.046764091383206], [-6.9, 12.265801353983953],
            [-4.140000000000001, 10.666769510323961], [-1.379999999999999, 4.958102573184829],
            [1.379999999999999, 6.090960012048692], [4.139999999999997, 7.240989890503678],
            [6.900000000000002, 18.298489215097092], [9.660000000000004, 16.466971661879995],
            [12.420000000000002, 6.82018750493082], [15.18, 16.42517698054016],
            [17.940000000000005, 11.500169846047708], [20.700000000000003, 10.623916355417837]
        ]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    let at = json!([0, -13.104000000000001, 12.630327945069357]);
    run(&mut s, "solid.split_face", json!({"faces": [at], "body": "B", "sketch": "K"}));
    let areas = face_areas(&mut s, "B");
    let before = faces_volume(&mut s, "B").1;
    run(&mut s, "solid.offset_face", json!({"body": "B", "faces": [at], "distance": 0.64}));
    let added = faces_volume(&mut s, "B").1 - before;
    let per_area = 0.64 + 0.64 * 0.64 / 36.4;
    assert!(areas.iter().any(|a| (a * per_area - added).abs() < 2e-4 * added), "{added} {areas:?}");
}

/// A triangle of three lines on the top: by default each side is extended across the face; with
/// `loops` the sides are joined first and the closed loop cuts out the triangle only. Open curves
/// are extended either way.
#[test]
fn split_a_face_by_a_closed_loop_of_lines() {
    let split = |loops: bool| {
        let mut s = boxed();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Loop"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 5], [30, 5], [20, 25]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.split_face", json!({"faces": [[20, 12, 20]], "body": "B", "sketch": "Loop", "loops": loops}));
        faces_volume(&mut s, "B")
    };
    let (f, v) = split(true);
    assert_eq!(f, 7, "the triangle and the rest of the top");
    assert!((v - 24000.0).abs() < 1e-6 * 24000.0, "{v}");
    assert!(split(false).0 > 7, "each side extended across the top");

    let mut s = boxed();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cuts"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [10, 20]]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 10], [30, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Cuts", "loops": true}));
    assert_eq!(faces_volume(&mut s, "B").0, 8, "two open lines still cut across the top");
}

#[test]
fn a_tool_that_misses_is_refused() {
    let mut s = boxed();
    let n = s.doc.features.len();
    assert!(s.execute("solid.split_face", &json!({"faces": [[10, 15, 20]], "plane": {"origin": [100, 0, 0], "normal": [1, 0, 0]}})).is_err());
    assert_eq!(s.doc.features.len(), n);
}

/// #15583: with several faces picked, the faces the tool crosses are split and those it misses
/// (here the box's ends, parallel to the plane) are left whole, with a warning naming them; a
/// tool that misses every picked face is still refused.
#[test]
fn faces_the_tool_misses_are_left_whole_beside_those_it_splits() {
    let mut s = boxed();
    let plane = json!({"origin": [20, 0, 0], "normal": [1, 0, 0]});
    let r = run(&mut s, "solid.split_face", json!({"faces": [[10, 15, 20], [40, 15, 10], [0, 15, 10]], "body": "B", "plane": plane}));
    let warning = r["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("does not cross 2 of the 3 picked faces"), "{r}");
    assert!(warning.contains("(40.000, 15.000, 10.000)") && warning.contains("(0.000, 15.000, 10.000)"), "{warning}");
    let (f, v) = faces_volume(&mut s, "B");
    assert_eq!(f, 7, "only the top is split");
    assert!((v - 24000.0).abs() < 1e-6 * 24000.0, "{v}");
    let n = s.doc.features.len();
    let ends = json!({"faces": [[40, 15, 10], [0, 15, 10]], "body": "B", "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}});
    assert!(s.execute("solid.split_face", &ends).is_err_and(|e| e.to_string().contains("does not cross")));
    assert_eq!(s.doc.features.len(), n);
}

#[test]
fn export_keeps_split_faces_through_later_features() {
    let mut s = boxed();
    run(&mut s, "solid.split_face", json!({"faces": [[10, 15, 20]], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    // A later feature rebuilds the body; the split stays a split in the file.
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 2}));
    let (f, _) = faces_volume(&mut s, "B");
    assert_eq!(f, 8);
    let dir = std::env::temp_dir().join(format!("solidcraft-split-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step = dir.join("split.step");
    run(&mut s, "file.export", json!({"path": step.to_string_lossy()}));
    let text = std::fs::read_to_string(&step).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    // Six box faces, the top's second piece and the fillet.
    assert_eq!(text.matches("ADVANCED_FACE(").count(), 8, "{text}");
}

#[test]
fn split_pieces_count_and_move_apart() {
    let mut s = boxed();
    run(&mut s, "solid.split_face", json!({"faces": [[10, 15, 20]], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    // Measure counts the two halves of the top as two faces.
    let m = run(&mut s, "inspect.measure", json!({ "bodies": ["B"] }))["bodies"][0].clone();
    assert_eq!(m["faces"].as_u64(), Some(7), "{m}");
    // Offset Face on one half moves that half only: a 20 × 30 step 5 high.
    run(&mut s, "solid.offset_face", json!({"faces": [[10, 15, 20]], "distance": 5}));
    let (_, v) = faces_volume(&mut s, "B");
    assert!((v - 27000.0).abs() < 1e-6 * 27000.0, "{v}");
    // And the other half down 3: a 20 × 30 pocket.
    run(&mut s, "solid.offset_face", json!({"faces": [[30, 15, 20]], "distance": -3}));
    let (_, v) = faces_volume(&mut s, "B");
    assert!((v - 25200.0).abs() < 1e-6 * 25200.0, "{v}");
}

/// The face of body `b` at `p`, its index and its name.
fn face_at(s: &Session, b: &str, p: [f64; 3]) -> (usize, String) {
    let st = s.model.state();
    let body = st.body(b).unwrap();
    let i = solidcraft_doc::appearance::face_index_at(body, solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2])).unwrap();
    (i, solidcraft_doc::naming::face_names(body)[i].clone())
}

/// The faces of body `b` with a look of their own, and the colour.
fn coloured(s: &Session, b: &str) -> Vec<(usize, [u8; 3])> {
    let st = s.model.state();
    let mut out: Vec<(usize, [u8; 3])> = s.doc.face_colors(st.body(b).unwrap()).into_iter().map(|(i, l)| (i, l.color)).collect();
    out.sort();
    out
}

/// The box's top split by a circle drawn on it (`r` a parameter): a disc and the ring around it.
fn disc_in_top() -> Session {
    let mut s = boxed();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "5 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius", "value": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[5, 5, 20]], "body": "B", "sketch": "Ring", "loops": true, "name": "Cut"}));
    s
}

/// Split Face names its pieces itself, as Extrude names its faces: the face they came from and
/// the feature with the piece's side of its tool. A disc cut out of the top is the top's piece
/// inside the loop, the ring the piece outside, neither the top's own name.
#[test]
fn split_face_names_its_pieces_by_their_side_of_the_tool() {
    let s = disc_in_top();
    let split = s.doc.find_feature("Cut").unwrap().id;
    let top = solidcraft_doc::naming::strip_piece(&face_at(&s, "B", [20., 15., 20.]).1).to_string();
    assert_eq!(face_at(&s, "B", [20., 15., 20.]).1, format!("{top}#[F{split}:split:in]"));
    assert_eq!(face_at(&s, "B", [5., 5., 20.]).1, format!("{top}#[F{split}:split:out]"));

    // A plane: the side its normal points to and the other.
    let mut s = boxed();
    run(&mut s, "solid.split_face", json!({"faces": [[10, 15, 20]], "plane": {"origin": [15, 0, 0], "normal": [1, 0, 0]}, "name": "Half"}));
    let split = s.doc.find_feature("Half").unwrap().id;
    let (_, low) = face_at(&s, "B", [5., 15., 20.]);
    let (_, high) = face_at(&s, "B", [30., 15., 20.]);
    assert!(low.ends_with(&format!("#[F{split}:split:-]")), "{low}");
    assert!(high.ends_with(&format!("#[F{split}:split:+]")), "{high}");
}

/// The disc alone takes a colour given to the disc (the ring keeps none), also once Offset Face
/// has raised it; a colour given to the top before the split stays on every piece.
#[test]
fn a_colour_on_a_split_piece_colours_that_piece_alone() {
    let mut s = disc_in_top();
    run(&mut s, "appearance.assign", json!({"body": "B", "faces": [[20, 15, 20]], "color": "#ff0000"}));
    let (disc, _) = face_at(&s, "B", [20., 15., 20.]);
    assert_eq!(coloured(&s, "B"), vec![(disc, [255, 0, 0])]);

    let mut s = disc_in_top();
    run(&mut s, "solid.offset_face", json!({"faces": [[20, 15, 20]], "distance": 2}));
    run(&mut s, "appearance.assign", json!({"body": "B", "faces": [[20, 15, 22]], "color": "#ff0000"}));
    let (disc, _) = face_at(&s, "B", [20., 15., 22.]);
    assert_eq!(coloured(&s, "B"), vec![(disc, [255, 0, 0])]);

    // Coloured before the split: the top's name, so every piece of it.
    let mut s = boxed();
    run(&mut s, "appearance.assign", json!({"body": "B", "faces": [[5, 5, 20]], "color": "#00ff00"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[5, 5, 20]], "body": "B", "sketch": "Ring", "loops": true}));
    let (disc, _) = face_at(&s, "B", [20., 15., 20.]);
    let (ring, _) = face_at(&s, "B", [5., 5., 20.]);
    let mut both = vec![(disc, [0, 255, 0]), (ring, [0, 255, 0])];
    both.sort();
    assert_eq!(coloured(&s, "B"), both);
}

/// Upstream edits that move and resize the pieces keep their names: a bigger circle, a longer box.
#[test]
fn split_piece_names_survive_upstream_edits() {
    let mut s = disc_in_top();
    let names = |s: &Session| (face_at(s, "B", [20., 15., 20.]).1, face_at(s, "B", [2., 2., 20.]).1);
    let before = names(&s);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "8 mm"}));
    assert_eq!(names(&s), before);
    run(&mut s, "appearance.assign", json!({"body": "B", "faces": [[20, 15, 20]], "color": "#ff0000"}));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "4 mm"}));
    let (disc, _) = face_at(&s, "B", [20., 15., 20.]);
    assert_eq!(coloured(&s, "B"), vec![(disc, [255, 0, 0])], "the colour follows the disc");
}

/// A design saved before Split Face named its pieces holds the names the faces around them gave
/// them: the disc's the top's bare name, the ring's the top qualified by the box's sides. Those
/// still find the same pieces, so a later feature that picked one replays as it did.
#[test]
fn a_design_saved_before_finds_split_pieces_by_their_former_names() {
    let mut s = disc_in_top();
    run(&mut s, "solid.offset_face", json!({"faces": [[20, 15, 20]], "distance": 2, "name": "Raise"}));
    let raised = faces_volume(&mut s, "B").1;
    assert!((raised - (24000.0 + std::f64::consts::PI * 25.0 * 2.0)).abs() < 1e-6 * raised, "{raised}");
    let (disc, name) = face_at(&s, "B", [20., 15., 22.]);
    let top = solidcraft_doc::naming::strip_piece(&name).to_string();
    let k = s.doc.features.iter().position(|f| f.name == "Raise").unwrap();
    // As an older build saved the Offset Face's pick: the disc by the top's bare name, in a file
    // without the change that lets Offset Faces save a face's own name for all its pieces: not named
    // among its pending changes or, once format 99 has taken the change in, saved as format 98.
    let mut old: solidcraft_doc::Document = (*s.doc).clone();
    old.features[k].face_names = vec![top.clone()];
    let mut file: serde_json::Value = serde_json::from_str(&old.to_json()).unwrap();
    let change = "offset-faces-whole-split-face";
    match file.get_mut("format_pending").and_then(serde_json::Value::as_array_mut) {
        Some(pending) if pending.iter().any(|p| p == change) => pending.retain(|p| p != change),
        _ => {
            file["format"] = json!(solidcraft_doc::format::format_string(98));
            file.as_object_mut().unwrap().remove("format_pending");
        }
    }
    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    t.refresh();
    assert!(t.model.results.iter().all(|r| r.error.is_none()), "{:?}", t.model.results);
    assert!((faces_volume(&mut t, "B").1 - raised).abs() < 1e-9 * raised);
    // Saved by this build, the top's own name stands for every piece of it: the whole top rises.
    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&old.to_json()).unwrap());
    t.refresh();
    assert!(t.model.results.iter().all(|r| r.error.is_none()), "{:?}", t.model.results);
    let whole = 24000.0 + 40.0 * 30.0 * 2.0;
    assert!((faces_volume(&mut t, "B").1 - whole).abs() < 1e-9 * whole);
    // And the ring by the box's sides around it.
    let st = s.model.state();
    let (ring, _) = face_at(&s, "B", [2., 2., 20.]);
    let mut sides: Vec<String> = [[0., 15., 10.], [40., 15., 10.], [20., 0., 10.], [20., 30., 10.]].iter().map(|p| face_at(&s, "B", *p).1).collect();
    sides.sort();
    let ring_old = format!("{top}#[{}]", sides.join(","));
    let at = |n: &str, p: [f64; 3]| {
        solidcraft_doc::naming::locate_face(&st, n, solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2])).map(|h| h.face)
    };
    assert_eq!(at(&ring_old, [2., 2., 20.]), Some(ring));
    assert_eq!(at(&top, [20., 15., 22.]), Some(disc));
}

/// The same on a sheet with a flange on a flange, whose faces are named after the first flange's far
/// rim (`F4:bottom:F3:far:F2:side:l1`): a converted sheet's rims had such names up to 0.51.2, and
/// what keeps those (#42684) leaves these alone. Two faces are split, one after the other, and the
/// piece inside each loop answers to its face's bare name.
#[test]
fn split_pieces_of_a_flange_on_a_flange_keep_their_former_names() {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "T", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": 0.44, "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Plate", "profiles": [0]}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 40}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 40]], "height": 30}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, -15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let faces = [40., 38.].map(|z| face_at(&s, "Body1", [50., -15., z]).1);
    assert!(faces.iter().all(|name| name.contains(":far:")), "{faces:?}");
    for z in [40, 38] {
        run(&mut s, "solid.split_face", json!({"faces": [[20, -15, z]], "body": "Body1", "sketch": "Ring", "loops": true}));
    }
    let st = s.model.state();
    for (z, name) in [40., 38.].into_iter().zip(&faces) {
        let (disc, now) = face_at(&s, "Body1", [50., -15., z]);
        assert!(now.starts_with(name.as_str()) && now.ends_with(":split:in]"), "{now}");
        let found = solidcraft_doc::naming::locate_face(&st, name, solidcraft_kernel::api::record::Vec3::new(50., -15., z));
        assert_eq!(found.map(|hit| hit.face), Some(disc), "{name}");
        // The name finds the disc by itself, not by the point beside it.
        let found = solidcraft_doc::naming::locate_face(&st, name, solidcraft_kernel::api::record::Vec3::new(20., -15., z));
        assert_eq!(found.map(|hit| hit.face), Some(disc), "{name}, picked on the ring");
    }
}

/// A design the 0.49.1 release saved (its document as that build wrote it): a cylinder's side,
/// slotted by two boxes, split by a tilted plane; the two upper pieces split again by a vertical
/// plane; then one piece of each of those split by a diagonal one. The last two Split Faces hold
/// the names 0.49 gave those pieces of pieces (`F1:side#[F1:top,F2:-y,F3:-y]#1`).
const SPLIT_TWICE_049: &str = r#"{"features":[{"axis":[0.0,0.0,1.0],"base":[0.0,0.0,0.0],"body_names":["C"],"height":"30","id":1,"name":"Cylinder1","operation":"new_body","param_names":["d1","d2"],"radius":"20","suppressed":false,"type":"cylinder"},{"corner":[15.0,-3.0,10.0],"height":"30","id":2,"length":"10","name":"Box1","operation":"cut","param_names":["d3","d4","d5"],"suppressed":false,"type":"box","width":"6"},{"corner":[-25.0,-3.0,10.0],"height":"30","id":3,"length":"10","name":"Box2","operation":"cut","param_names":["d6","d7","d8"],"suppressed":false,"type":"box","width":"6"},{"body":"C","face_names":["F1:side"],"faces":[[0.0,-20.0,5.0]],"id":4,"name":"SplitFace1","plane":{"plane":{"origin":[0.0,0.0,15.0],"x_dir":[1.0,0.0,0.0],"y_dir":[0.0,0.9578262852211514,-0.28734788556634544]},"type":"custom"},"suppressed":false,"type":"split_face"},{"body":"C","face_names":["F1:side#[F1:top,F2:-y,F3:-y]","F1:side#[F1:top,F3:+y]"],"faces":[[0.0,-20.0,25.0],[0.0,20.0,25.0]],"id":5,"name":"SplitFace2","plane":{"plane":{"origin":[0.0,0.0,0.0],"x_dir":[0.0,1.0,0.0],"y_dir":[0.0,0.0,1.0]},"type":"custom"},"suppressed":false,"type":"split_face"},{"body":"C","face_names":["F1:side#[F1:top,F2:-y,F3:-y]#1"],"faces":[[-14.1,-14.1,25.0]],"id":6,"name":"SplitFace3","plane":{"plane":{"origin":[0.0,0.0,0.0],"x_dir":[0.7071067811865476,0.7071067811865476,-0.0],"y_dir":[0.0,0.0,1.0]},"type":"custom"},"suppressed":false,"type":"split_face"},{"body":"C","face_names":["F1:side#[F1:top,F3:+y]#2"],"faces":[[14.1,14.1,25.0]],"id":7,"name":"SplitFace4","plane":{"plane":{"origin":[0.0,0.0,0.0],"x_dir":[0.7071067811865476,0.7071067811865476,-0.0],"y_dir":[0.0,0.0,1.0]},"type":"custom"},"suppressed":false,"type":"split_face"}],"format":"solidcraft/68","name":"v6","next_component_color_index":0,"next_id":8,"params":[],"units":"mm"}"#;

/// The pieces of a piece of a split face answer to the names a design saved before Split Face
/// named its pieces holds (#24956): the 0.49 design rebuilds as the same features built today do.
/// The diagonal plane crosses only the piece each name was given to (the other piece of each pair
/// lies on the other side of x = 0, which the diagonal plane misses), so a name that found the
/// wrong piece would fail. A name both pieces of a pair answer to still asks for the piece to
/// be picked again.
#[test]
fn a_design_saved_before_finds_pieces_of_split_pieces_by_their_former_names() {
    let old = solidcraft_doc::Document::from_json(SPLIT_TWICE_049).unwrap();
    let mut t = crate::session_new(old.clone());
    t.refresh();
    let errors: Vec<_> = t.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 30, "body_name": "C"}));
    run(&mut s, "solid.box", json!({"corner": [15, -3, 10], "length": 10, "width": 6, "height": 30, "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [-25, -3, 10], "length": 10, "width": 6, "height": 30, "operation": "cut"}));
    run(&mut s, "solid.split_face", json!({"faces": [[0, -20, 5]], "body": "C", "plane": {"origin": [0, 0, 15], "normal": [0, 0.3, 1]}}));
    run(&mut s, "solid.split_face", json!({"faces": [[0, -20, 25], [0, 20, 25]], "body": "C", "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}}));
    let halves = faces_volume(&mut s, "C").0;
    run(&mut s, "solid.split_face", json!({"faces": [[-14.1, -14.1, 25]], "body": "C", "plane": {"origin": [0, 0, 0], "normal": [1, -1, 0]}}));
    run(&mut s, "solid.split_face", json!({"faces": [[14.1, 14.1, 25]], "body": "C", "plane": {"origin": [0, 0, 0], "normal": [1, -1, 0]}}));
    let (now, volume) = faces_volume(&mut s, "C");
    assert_eq!(now, halves + 2, "each of the last two Split Faces cuts one piece in two");
    let (then, v) = faces_volume(&mut t, "C");
    assert_eq!(then, now);
    assert!((v - volume).abs() < 1e-9 * volume, "{v} {volume}");
    // Without its number the name is either piece of the lower half's pair.
    let k = old.features.iter().position(|f| f.name == "SplitFace3").unwrap();
    let mut both = old;
    both.features[k].face_names = vec!["F1:side#[F1:top,F2:-y,F3:-y]".to_string()];
    let mut u = crate::session_new(both);
    u.refresh();
    let error = u.model.results.get(k).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("reselect"), "{error}");
}

// Split Face by 3D curves (#22414), on the scratch sheet: a circular arc 40 mm wide with an 8 mm
// rise (radius 29 mm, centre (20, -21)) in the XY plane, extruded 30 mm along Z. Its area is
// 29 · 2 asin(20/29) · 30 = 1324.17 mm². Face areas come from meshes, so they are checked to 0.1 %.

const R: f64 = 29.0;

fn half() -> f64 {
    (20.0 / R).det_asin()
}

/// The whole sheet's area.
fn sheet_area() -> f64 {
    R * 2.0 * half() * 30.0
}

/// The sheet, and a sketch `Marks` with 3D Sketch on, left open for the curves.
fn sheet() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [40, 0], "through": [20, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Arc", "curves": ["a1"], "distance": 30, "body_name": "Sheet"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    s
}

/// The areas of the sheet's faces, smallest first.
fn sheet_faces(s: &mut Session) -> Vec<f64> {
    let f = run(s, "model.faces", json!({"body": "Sheet"}));
    let mut a: Vec<f64> = f["faces"].as_array().cloned().unwrap_or_default().iter().map(|x| x["area"].as_f64().unwrap_or(f64::NAN)).collect();
    a.sort_by(f64::total_cmp);
    a
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs()
}

/// The sheet's height at `x`: y = sqrt(29² − (x − 20)²) − 21.
fn height(x: f64) -> f64 {
    (R * R - (x - 20.0) * (x - 20.0)).sqrt() - 21.0
}

/// A straight 3D line lying on the sheet along its length (x = 30), from edge to edge, swept along
/// the sheet's normal there (the default): it cuts along itself. The piece past it spans
/// asin(10/29) to asin(20/29) of the arc: 29 · (asin(20/29) − asin(10/29)) · 30 = 355.82 mm².
#[test]
fn split_face_by_a_3d_line_lying_on_a_curved_sheet() {
    let mut s = sheet();
    run(&mut s, "sketch.line3d", json!({"points": [[30.0, height(30.0), 0.0], [30.0, height(30.0), 30.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 8, 15]], "body": "Sheet", "sketch": "Marks"}));
    let a = sheet_faces(&mut s);
    let side = R * (half() - (10.0 / R).det_asin()) * 30.0;
    assert_eq!(a.len(), 2, "{a:?}");
    assert!(close(a[0], side) && close(a[1], sheet_area() - side), "{a:?} against {side} and {}", sheet_area() - side);
    assert!(close(a[0] + a[1], sheet_area()));
}

/// A 3D control point spline across the sheet from edge to edge (control points (0, 0, 10),
/// (20, 16, 0), (40, 0, 10): a quadratic whose plan view along Y is z = 5 + (x − 20)²/80), swept
/// along +Y. The piece on the z = 0 side is ∫ (5 + u²/80) · 29 / sqrt(29² − u²) du over -20..20
/// = 29 · (10 asin(20/29) + (29² asin(20/29) − 20 · 21) / 80) = 300.45 mm².
#[test]
fn split_face_by_a_3d_spline_across_a_curved_sheet() {
    let mut s = sheet();
    let w = run(&mut s, "sketch.spline3d.control_point", json!({"points": [[0, 0, 10], [20, 16, 0], [40, 0, 10]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 8, 15]], "body": "Sheet", "sketch": "Marks", "wires": [w], "direction": [0, 1, 0]}));
    let a = sheet_faces(&mut s);
    let near = R * (10.0 * half() + (R * R * half() - 20.0 * 21.0) / 80.0);
    assert_eq!(a.len(), 2, "{a:?}");
    // The mesh of a face trimmed by a free-form edge sags more than one trimmed by straight
    // lines (measured 300.80 and 1022.86): 0.2 % here. The kernel's own test checks the exact
    // areas to a millionth (crates/kernel/src/split_curves3d_tests.rs).
    let near_enough = |a: f64, b: f64| (a - b).abs() <= 2e-3 * b;
    assert!(near_enough(a[0], near) && near_enough(a[1], sheet_area() - near), "{a:?} against {near} and {}", sheet_area() - near);
    assert!(close(a[0] + a[1], sheet_area()));
    let solidcraft_doc::FeatureKind::SplitFace { wires, direction, .. } = &s.doc.features.last().unwrap().kind else { panic!("a Split Face") };
    assert_eq!((wires.clone(), direction.map(|d| d.0)), (vec![w], Some(solidcraft_kernel::api::record::Vec3::Y)));
}

/// A direction's length does not matter: the spline above swept along [0, 1e-13, 0] makes the
/// same split as along [0, 1, 0] (300.45 mm² on the near side), and is saved as given.
#[test]
fn a_tiny_split_direction_splits_as_its_unit_direction() {
    let mut s = sheet();
    let w = run(&mut s, "sketch.spline3d.control_point", json!({"points": [[0, 0, 10], [20, 16, 0], [40, 0, 10]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 8, 15]], "body": "Sheet", "sketch": "Marks", "wires": [w], "direction": [0, 1e-13, 0]}));
    let a = sheet_faces(&mut s);
    let near = R * (10.0 * half() + (R * R * half() - 20.0 * 21.0) / 80.0);
    assert_eq!(a.len(), 2, "{a:?}");
    assert!((a[0] - near).abs() <= 2e-3 * near, "{a:?} against {near}");
    let solidcraft_doc::FeatureKind::SplitFace { direction, .. } = &s.doc.features.last().unwrap().kind else { panic!("a Split Face") };
    assert_eq!(direction.map(|d| d.0), Some(solidcraft_kernel::api::record::Vec3::new(0.0, 1e-13, 0.0)));
}

/// A flat sketch's lines are swept along their direction's unit vector too: [0, 0, 1e-13] cuts the
/// box's top into three pieces like [0, 0, 1] (8 kernel faces), and is saved as given.
#[test]
fn a_tiny_split_direction_on_a_flat_sketch_splits_as_its_unit_direction() {
    let mut s = boxed();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cuts"}));
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 35]]}));
    run(&mut s, "sketch.line", json!({"points": [[30, -5], [30, 35]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Cuts", "direction": [0, 0, 1e-13]}));
    let (f, v) = faces_volume(&mut s, "B");
    assert_eq!(f, 8, "two lines make three pieces of the top");
    assert!((v - 24000.0).abs() < 1e-6 * 24000.0, "{v}");
    let solidcraft_doc::FeatureKind::SplitFace { direction, .. } = &s.doc.features.last().unwrap().kind else { panic!("a Split Face") };
    assert_eq!(direction.map(|d| d.0), Some(solidcraft_kernel::api::record::Vec3::new(0.0, 0.0, 1e-13)));
}

/// A design that holds a zero direction (the command never saves one) is refused when it is
/// rebuilt, for a flat sketch and for a 3D curve alike: it does not fall back to the face's normal.
#[test]
fn a_saved_zero_split_direction_is_refused_not_replaced_by_the_normal() {
    let zeroed = |s: &Session| {
        let mut doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let Some(solidcraft_doc::FeatureKind::SplitFace { direction, .. }) = doc.features.last_mut().map(|f| &mut f.kind) else {
            panic!("a Split Face")
        };
        *direction = Some(solidcraft_doc::Dir(solidcraft_kernel::api::record::Vec3::new(0.0, 0.0, 0.0)));
        let reopened = crate::session_new(doc);
        let id = reopened.doc.features.last().unwrap().id;
        reopened.model.result(id).and_then(|r| r.error.clone())
    };
    let mut s = boxed();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cuts"}));
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 35]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Cuts", "direction": [0, 0, 1]}));
    let flat = zeroed(&s);
    assert!(flat.as_ref().is_some_and(|e| e.contains("zero")), "{flat:?}");

    let mut s = boxed();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[5, 15, 20], [35, 15, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 10, 20]], "body": "B", "sketch": "Marks", "direction": [0, 0, 1]}));
    assert_eq!(faces_volume(&mut s, "B").0, 7);
    let curve = zeroed(&s);
    assert!(curve.as_ref().is_some_and(|e| e.contains("zero")), "{curve:?}");
}

/// The sheet's own cross-section at z = 15 as a 3D arc from edge to edge: swept along the mean
/// normal of the sheet at it (the default, in the arc's plane), it halves the sheet.
#[test]
fn split_face_by_a_3d_arc_halves_a_curved_sheet() {
    let mut s = sheet();
    run(&mut s, "sketch.arc3d", json!({"start": [0, 0, 15], "through": [20, 8, 15], "end": [40, 0, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 8, 5]], "body": "Sheet", "sketch": "Marks"}));
    let a = sheet_faces(&mut s);
    assert_eq!(a.len(), 2, "{a:?}");
    assert!(close(a[0], sheet_area() / 2.0) && close(a[1], sheet_area() / 2.0), "{a:?}");
}

/// Refused: a direction along the face all the way along the curve (the sheet would touch the
/// face, not cross it), a zero direction, a curve id the sketch does not have, and a curve whose
/// sheet misses the face. Nothing is added.
#[test]
fn split_face_by_3d_curves_refuses_a_tangent_sweep_and_a_miss() {
    let mut s = boxed();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[5, 15, 20], [35, 15, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    let n = s.doc.features.len();
    let tangent = s.execute("solid.split_face", &json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Marks", "direction": [0, 1, 0]}));
    assert!(tangent.as_ref().is_err_and(|e| e.to_string().contains("tangent")), "{tangent:?}");
    let zero = s.execute("solid.split_face", &json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Marks", "direction": [0, 0, 0]}));
    assert!(zero.as_ref().is_err_and(|e| e.to_string().contains("zero")), "{zero:?}");
    let unknown = s.execute("solid.split_face", &json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Marks", "wires": ["w99"]}));
    assert!(unknown.as_ref().is_err_and(|e| e.to_string().contains("w99")), "{unknown:?}");
    assert_eq!(s.doc.features.len(), n);
    // Along the top's normal (the default) the line cuts the top in two.
    run(&mut s, "solid.split_face", json!({"faces": [[20, 10, 20]], "body": "B", "sketch": "Marks"}));
    assert_eq!(faces_volume(&mut s, "B").0, 7);

    let mut s = sheet();
    run(&mut s, "sketch.line3d", json!({"points": [[50, 0, 0], [50, 0, 30]]}));
    run(&mut s, "sketch.finish", json!({}));
    // Beside the sheet it lies over none of it, so there is no normal to default to; along +Y its
    // sheet stands beside the face and misses it.
    let n = s.doc.features.len();
    let default = s.execute("solid.split_face", &json!({"faces": [[20, 8, 15]], "body": "Sheet", "sketch": "Marks"}));
    assert!(default.as_ref().is_err_and(|e| e.to_string().contains("give a direction")), "{default:?}");
    let miss = s.execute("solid.split_face", &json!({"faces": [[20, 8, 15]], "body": "Sheet", "sketch": "Marks", "direction": [0, 1, 0]}));
    assert!(miss.as_ref().is_err_and(|e| e.to_string().contains("does not cross")), "{miss:?}");
    assert_eq!(s.doc.features.len(), n);
}

/// A body placed 100 mm along +X (its own offset): a 3D line drawn where the body is shown, on its
/// top at world x = 110 (x = 10 in the body's own frame), cuts the 40 × 30 top into 10 · 30 = 300
/// and 30 · 30 = 900 mm². The curve is read in the body's stored frame, not at its world x = 110,
/// and the top is picked where it is shown, at world x = 120, as every face pick is (#30845).
#[test]
fn split_face_by_a_3d_line_on_a_placed_body() {
    use solidcraft_kernel::api::record::Vec3;
    let mut s = boxed();
    s.doc_mut().body_offsets.insert("B".into(), solidcraft_doc::rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[110, 5, 20], [110, 25, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[120, 15, 20]], "body": "B", "sketch": "Marks"}));
    assert_eq!(faces_volume(&mut s, "B").0, 7);
    let f = run(&mut s, "model.faces", json!({"body": "B"}));
    let mut a: Vec<f64> = f["faces"].as_array().cloned().unwrap_or_default().iter().map(|x| x["area"].as_f64().unwrap_or(f64::NAN)).collect();
    a.sort_by(f64::total_cmp);
    // Sides 600, 600, 800, 800, bottom 1200, and the top's two pieces.
    assert!(close(a[0], 300.0) && close(a[5], 900.0), "{a:?}");
}

/// A flat sketch and the box it splits in a component turned 90° about Z, the split made at the
/// top level: the sketch is on the component's XZ plane, whose normal is world X once turned, and
/// world X is given as the direction. The sketch's lines (x = 10 and x = 30 in the component) cut
/// the box's 40 × 20 front into 200, 400 and 200 mm², as they do with no direction. The front is
/// picked where it is shown. The sketch and the direction are read in the body's frame, so the
/// direction is not taken for one along the sketch's plane.
#[test]
fn a_flat_sketch_in_a_turned_component_splits_along_a_world_direction() {
    let split = |direction: Option<[f64; 3]>| {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Cuts"}));
        run(&mut s, "sketch.line", json!({"points": [[10, -30], [10, 30]]}));
        run(&mut s, "sketch.line", json!({"points": [[30, -30], [30, 30]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg"}));
        // The front (y = 0 in the component), picked where it is shown, as faces are: turned 90°
        // about Z, its point (20, 0, 10) is at (0, 20, 10) in the world.
        let mut p = json!({"faces": [[0, 20, 10]], "body": "B", "sketch": "Cuts"});
        if let Some(d) = direction {
            p["direction"] = json!(d);
        }
        run(&mut s, "solid.split_face", p);
        body_faces(&mut s, "B")
    };
    for direction in [None, Some([1.0, 0.0, 0.0]), Some([-1.0, 0.0, 0.0])] {
        let a = split(direction);
        assert_eq!(a.len(), 8, "{direction:?}: {a:?}");
        assert!(close(a[0], 200.0) && close(a[1], 200.0) && close(a[2], 400.0), "{direction:?}: {a:?}");
    }
}

/// A 60 × 60 × 20 `Plate` in a part moved and turned in the assembly, and at the top level a
/// sketch on its top where it is shown, with a line across it 20 from the part's y = 0 edge. Split
/// Face by that sketch cuts the top where the line is drawn, into 60 · 20 = 1200 and
/// 60 · 40 = 2400 mm². The sketch's plane used to be read in the plate's own frame, so the split
/// fell elsewhere (1258 and 2342 mm²).
#[test]
fn split_face_by_a_top_level_sketch_on_a_moved_and_turned_part() {
    use solidcraft_kernel::api::record::Vec3;
    let mut s = crate::session();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 20, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [30, 5, 2], "axis": [1, 2, 0], "angle": "35 deg"}));
    run(&mut s, "component.capture_position", json!({}));
    let placed = s.doc.component_transform(part["component"].as_u64().unwrap());
    let at = |x: f64, y: f64, z: f64| solidcraft_doc::apply_point(&placed, Vec3::new(x, y, z));
    let (o, x, y) = (at(20.0, 20.0, 20.0), solidcraft_doc::apply_vector(&placed, Vec3::X), solidcraft_doc::apply_vector(&placed, Vec3::Y));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [o.x, o.y, o.z], "x_dir": [x.x, x.y, x.z], "y_dir": [y.x, y.y, y.z]}, "name": "Cuts"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [50, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let top = at(30.0, 50.0, 20.0);
    run(&mut s, "solid.split_face", json!({"faces": [[top.x, top.y, top.z]], "body": "Plate", "sketch": "Cuts"}));
    let a = body_faces(&mut s, "Plate");
    // Four sides of 1200, the bottom of 3600, and the top's two pieces.
    assert_eq!(a.len(), 7, "{a:?}");
    assert!(a.iter().filter(|x| close(**x, 1200.0)).count() == 5 && close(a[5], 2400.0) && close(a[6], 3600.0), "{a:?}");
    // Moving the part afterwards, 10 mm along its own y, slides the top under the drawn line,
    // which now crosses it 10 mm from its edge: 600 and 3000 mm², split again where the line is
    // drawn rather than the old split moving away with the part.
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [10. * y.x, 10. * y.y, 10. * y.z], "space": "world"}));
    let a = body_faces(&mut s, "Plate");
    assert_eq!(a.len(), 7, "{a:?}");
    assert!(close(a[0], 600.0) && a.iter().filter(|x| close(**x, 1200.0)).count() == 4 && close(a[5], 3000.0) && close(a[6], 3600.0), "{a:?}");
}

/// `split-face-root-sketch-moved-part-0.62.0.sc` was saved by SolidCraft 0.62.0 from the design
/// above, when the top was split away from the drawn line (1258 and 2342 mm²). Opened now, the
/// rebuild beside the window says the plate came out differently and keeps it as saved; Undo
/// shows it rebuilt, split where the line is drawn.
#[test]
fn a_split_face_on_a_moved_part_saved_by_0_62_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-face-root-sketch-moved-part-0.62.0.sc");
    let mut opened = crate::session();
    // Opened in a window: the rebuild runs beside it and is taken by `settle_recheck`.
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let a = body_faces(&mut opened, "Plate");
    assert!(!a.iter().any(|x| close(*x, 2400.0)), "shown as 0.62.0 saved it at first: {a:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    let a = body_faces(&mut opened, "Plate");
    assert!(!a.iter().any(|x| close(*x, 2400.0)), "kept as saved: {a:?}");
    run(&mut opened, "edit.undo", json!({}));
    let a = body_faces(&mut opened, "Plate");
    assert!(a.len() == 7 && close(a[5], 2400.0) && close(a[6], 3600.0), "{a:?}");
}

/// `split-face-3d-arc-short-end-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: the
/// sheet above split by its cross-section at z = 15, drawn as a 3D arc stopping 0.005 mm short of
/// each straight edge, which left a 0.005 mm edge at each end (#37174). Rebuilt, the cut is one
/// edge of 29 · 2 asin(20/29) = 44.139 mm: with the two straight edges cut in two and the two end
/// arcs, 7 edges, none shorter than the 15 mm half of a side.
#[test]
fn a_3d_split_curve_saved_just_short_by_0_69_0_rebuilds_without_slivers() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-face-3d-arc-short-end-0.69.0.sc");
    let mut opened = crate::session();
    run(&mut opened, "doc.open", json!({"path": path}));
    let mut rebuilt = Session::new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
    rebuilt.refresh();
    let edges = run(&mut rebuilt, "model.edges", json!({"body": "Sheet"}))["edges"].as_array().cloned().unwrap_or_default();
    let lengths: Vec<f64> = edges.iter().filter_map(|e| e["length"].as_f64()).collect();
    assert_eq!(lengths.len(), 7, "{lengths:?}");
    assert!(lengths.iter().all(|l| *l > 14.9), "{lengths:?}");
    let cut = R * 2.0 * half();
    assert_eq!(lengths.iter().filter(|l| close(**l, cut)).count(), 3, "{lengths:?}");
}

/// The areas of body `b`'s faces, smallest first.
fn body_faces(s: &mut Session, b: &str) -> Vec<f64> {
    let f = run(s, "model.faces", json!({"body": b}));
    let mut a: Vec<f64> = f["faces"].as_array().cloned().unwrap_or_default().iter().map(|x| x["area"].as_f64().unwrap_or(f64::NAN)).collect();
    a.sort_by(f64::total_cmp);
    a
}

/// A 3D line at world x = 10 splits the 40 × 30 top into 300 and 900 mm². Moving only the body
/// 2 mm along +X puts the line at x = 8 in the body's own frame: the split is built again there,
/// 8 · 30 = 240 and 32 · 30 = 960 mm², not reused at x = 10 (which would now show at x = 12).
/// Moving another body, or setting the same offset again, leaves the split as it was.
#[test]
fn split_face_by_a_3d_line_follows_its_body_offset() {
    use solidcraft_kernel::api::record::Vec3;
    let mut s = boxed();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[10, 5, 20], [10, 25, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Marks"}));
    let a = body_faces(&mut s, "B");
    assert!(close(a[0], 300.0) && close(a[5], 900.0), "{a:?}");

    let offset = solidcraft_doc::rigid(Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    s.doc_mut().body_offsets.insert("B".into(), offset);
    s.refresh();
    assert!(s.model.last_recomputed >= 1, "the split is built again");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let a = body_faces(&mut s, "B");
    assert_eq!(a.len(), 7, "{a:?}");
    assert!(close(a[0], 240.0) && close(a[5], 960.0), "{a:?}");

    // The same placement: nothing is built again.
    s.doc_mut().body_offsets.insert("B".into(), offset);
    s.doc_mut().body_offsets.insert("Other".into(), solidcraft_doc::rigid(Vec3::new(0.0, 50.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    assert_eq!(s.model.last_recomputed, 0, "an unchanged placement of B reuses the split");
    let a = body_faces(&mut s, "B");
    assert!(close(a[0], 240.0) && close(a[5], 960.0), "{a:?}");
}

/// The same with a flat sketch's line at x = 10 on the root's XY plane: moving only the body 2 mm
/// along +X puts the line at x = 8 in the body's own frame, so the split is built again there
/// (240 and 960 mm²), and the design opened afresh gives the same faces. Moving another body leaves
/// the split as it was.
#[test]
fn split_face_by_a_flat_sketch_line_follows_its_body_offset() {
    use solidcraft_kernel::api::record::Vec3;
    let mut s = boxed();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cuts"}));
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 35]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[20, 15, 20]], "body": "B", "sketch": "Cuts"}));
    let a = body_faces(&mut s, "B");
    assert!(close(a[0], 300.0) && close(a[5], 900.0), "{a:?}");

    let offset = solidcraft_doc::rigid(Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    s.doc_mut().body_offsets.insert("B".into(), offset);
    s.refresh();
    assert!(s.model.last_recomputed >= 1, "the split is built again");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let incremental = body_faces(&mut s, "B");
    assert_eq!(incremental.len(), 7, "{incremental:?}");
    assert!(close(incremental[0], 240.0) && close(incremental[5], 960.0), "{incremental:?}");
    let mut fresh = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let fresh = body_faces(&mut fresh, "B");
    assert_eq!(fresh.len(), incremental.len(), "{fresh:?} against {incremental:?}");
    assert!(fresh.iter().zip(&incremental).all(|(a, b)| close(*a, *b)), "{fresh:?} against {incremental:?}");

    s.doc_mut().body_offsets.insert("Other".into(), solidcraft_doc::rigid(Vec3::new(0.0, 50.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    assert_eq!(s.model.last_recomputed, 0, "an unchanged placement of B reuses the split");
    let a = body_faces(&mut s, "B");
    assert!(close(a[0], 240.0) && close(a[5], 960.0), "{a:?}");
}

#[cfg(feature = "solidcore")]
/// A canopy-like boundary surface from a 5 × 4 network of 3D sketch splines, its top split by a
/// closed 3D spline of 23 points swept along +Y. Each boundary curve of a strip of the tool's sheet
/// meets the face through a copy of the face's cache tree, and each copy used to compute again the
/// polar boxes (a pass over the whole control net each) its first copy had: 636 of them. The count
/// is the check, not the time, so the test holds under any load. A box depends only on the surface, its patch and the box asked for, so the copies
/// share the ones computed: 173 distinct boxes. The pieces are the same: 234 388.72 and
/// 1 807 848.90 mm² (measured before the change; the split's geometry is not touched by it).
#[test]
fn a_canopy_split_by_a_closed_3d_spline_computes_each_polar_box_once() {
    let surface = |s: f64, t: f64| [550.0 * s * (1.0 - 0.05 * t), 1780.0 * t, 1200.0 - 70.0 * s * s - 20.0 * t - 390.0 * t.det_powi(5)];
    let (nu, nv) = (5, 4);
    let ts: Vec<f64> = (0..nu).map(|i| 1.0 - (1.0 - f64::from(i) / f64::from(nu - 1)).det_powf(1.6)).collect();
    let ss: Vec<f64> = (0..nv).map(|j| -1.0 + 2.0 * f64::from(j) / f64::from(nv - 1)).collect();
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({"name": "Net"}));
    for &t in &ts {
        run(&mut s, "sketch.spline3d", json!({"points": ss.iter().map(|&u| surface(u, t)).collect::<Vec<_>>()}));
    }
    for &u in &ss {
        run(&mut s, "sketch.spline3d", json!({"points": ts.iter().map(|&t| surface(u, t)).collect::<Vec<_>>()}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let curve = |k: i32| json!({"sketch": "Net", "curves": [format!("w{}", k + 1)]});
    let u: Vec<Value> = (0..nu).map(curve).collect();
    let v: Vec<Value> = (0..nv).map(|j| curve(nu + j)).collect();
    run(&mut s, "surface.boundary", json!({"u": u, "v": v, "body_name": "Canopy"}));
    run(&mut s, "sketch.create3d", json!({"name": "Window"}));
    let n = 23;
    let mut pts: Vec<[f64; 3]> = (0..n)
        .map(|k| {
            let a = 2.0 * std::f64::consts::PI * f64::from(k) / f64::from(n);
            let (c, sn) = (a.det_cos(), a.det_sin());
            [380.0 * c.abs().sqrt().copysign(c), 1900.0, 950.0 + 90.0 * sn.abs().sqrt().copysign(sn)]
        })
        .collect();
    pts.push(pts[0]);
    run(&mut s, "sketch.spline3d", json!({"points": pts}));
    run(&mut s, "sketch.finish", json!({}));
    let built = solidcraft_kernel::polar_boxes_built();
    run(
        &mut s,
        "solid.split_face",
        json!({"faces": [[0.0, 890.0, 1200.0 - 10.0 - 390.0 / 32.0]], "body": "Canopy", "sketch": "Window", "loops": true, "direction": [0, 1, 0]}),
    );
    let boxes = solidcraft_kernel::polar_boxes_built() - built;
    let f = run(&mut s, "model.faces", json!({"body": "Canopy"}));
    let mut a: Vec<f64> = f["faces"].as_array().cloned().unwrap_or_default().iter().map(|x| x["area"].as_f64().unwrap_or(f64::NAN)).collect();
    a.sort_by(f64::total_cmp);
    assert_eq!(a.len(), 2, "{a:?}");
    assert!((a[0] - 234_388.724).abs() < 1e-2 && (a[1] - 1_807_848.896).abs() < 1e-2, "{a:?}");
    assert!(boxes <= 173, "the split computed {boxes} polar boxes, 173 are distinct");
}

/// Refs #12881: the five-point wavy spline surface from the triage reproduction.
/// Splitting changes only topology: the 60 × 10 × 40 block keeps its volume.
#[test]
fn split_a_face_by_an_extruded_wavy_spline_surface() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[60,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"40 mm"}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,-5,0],"x_dir":[1,0,0],"y_dir":[0,0,1]}}));
    run(&mut s, "sketch.spline.fit_point", json!({"points":[[-5,15],[12,25],[30,15],[48,25],[65,15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"distance":"20 mm","direction":"negative","curves":["s1"]}));
    run(&mut s, "solid.split_face", json!({"body":"Body1","faces":[[30,0,20]],"tool":{"body":"Body2","point":[30,5,15]}}));
    let measurement = run(&mut s, "inspect.measure", json!({"bodies": ["Body1"]}));
    let body = &measurement["bodies"][0];
    assert_eq!(body["closed"], true);
    assert_eq!(body["kernel"]["faces"], 7);
    // No material is removed by Split Face.
    let expected = 60.0 * 10.0 * 40.0;
    let volume = body["volume_mm3"].as_f64().unwrap();
    assert!((volume - expected).abs() < 1e-6 * expected, "{volume}");
}

/// Refs #12881: a line sketched on the face itself splits it, as the report asked.
/// The line crosses the 60 × 40 face at mid-height, so the face becomes two; Split Face
/// removes nothing, so the block keeps 60 × 10 × 40 mm³.
#[test]
fn split_a_face_by_a_line_sketched_on_it() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[60,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"40 mm"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":{"face":[30,0,20]}}))["sketch"].clone();
    run(&mut s, "sketch.line", json!({"points":[[-100,20],[100,20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"body":"Body1","faces":[[30,0,20]],"sketch":sketch}));
    let measurement = run(&mut s, "inspect.measure", json!({"bodies": ["Body1"]}));
    let body = &measurement["bodies"][0];
    assert_eq!(body["closed"], true);
    assert_eq!(body["kernel"]["faces"], 7);
    let expected = 60.0 * 10.0 * 40.0;
    let volume = body["volume_mm3"].as_f64().unwrap();
    assert!((volume - expected).abs() < 1e-6 * expected, "{volume}");
}

/// A circle projected onto the front of a cylinder (radius 40, height 100) and used to split its
/// side cuts the patch it lies on, ∫ 2 sqrt(15² − y²) · 40 / sqrt(1600 − y²) dy = 719.99 mm², and
/// leaves the back whole (#37175). A direction given sweeps it through the back too, and so does
/// a split saved before that (`swept_through`).
#[test]
fn a_projected_circle_splits_only_the_side_of_a_cylinder_it_lies_on() {
    let split = |direction: Value| {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 40, "height": 100, "body_name": "Cyl"}));
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "L"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 50], "radius": 15}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        let onto = json!({"curves": [{"sketch": "L", "curve": "c1"}], "face": [-40, 0, 50], "body": "Cyl", "direction": "curve"});
        run(&mut s, "sketch.project_to_surface", onto);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.split_face", json!({"faces": [[-40, 0, 50]], "body": "Cyl", "sketch": "P", "direction": direction}));
        s
    };
    let patches = |s: &mut Session| -> Vec<f64> {
        let f = run(s, "model.faces", json!({"body": "Cyl"}));
        let small = |a: &f64| (a - 719.99).abs() < 1.0;
        f["faces"].as_array().unwrap().iter().filter_map(|x| x["area"].as_f64()).filter(small).collect()
    };
    let mut s = split(Value::Null);
    assert_eq!((faces_volume(&mut s, "Cyl").0, patches(&mut s).len()), (4, 1));
    assert!(face_at(&s, "Cyl", [-40., 0., 50.]).1.ends_with(":split:in]"));
    assert!(face_at(&s, "Cyl", [40., 0., 50.]).1.ends_with(":split:out]"));
    let mut through = split(json!([1, 0, 0]));
    assert_eq!((faces_volume(&mut through, "Cyl").0, patches(&mut through).len()), (5, 2));

    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    doc["features"].as_array_mut().unwrap().iter_mut().rev().find(|f| f["type"] == "split_face").unwrap()["swept_through"] = Value::Bool(true);
    let mut old = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    assert_eq!(patches(&mut old).len(), 2, "a split saved before keeps both patches");
    // Edited it still does, until the edit gives it a direction and takes that away again.
    let redefine = |s: &mut Session, direction: Value| {
        let f = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SplitFace { .. })).unwrap().id;
        let params = json!({"faces": [[-40, 0, 50]], "body": "Cyl", "sketch": "P", "direction": direction});
        run(s, "timeline.redefine", json!({"feature": f, "command": "solid.split_face", "params": params}));
    };
    redefine(&mut old, Value::Null);
    assert_eq!(patches(&mut old).len(), 2, "an edited old split keeps both patches");
    redefine(&mut old, json!([1, 0, 0]));
    assert_eq!(patches(&mut old).len(), 2);
    redefine(&mut old, Value::Null);
    assert_eq!(patches(&mut old).len(), 1);
    redefine(&mut s, Value::Null);
    assert_eq!(patches(&mut s).len(), 1, "a new split stays on its side");
}

/// A 3D sketch `name` with a spline through the points `curve` of [`loops_on_a_wall`]. A loop `half`
/// degrees to each side is an ellipse of area π · 20 · (half in radians) · 12 where the wall is
/// unrolled.
fn spline_on_the_wall(s: &mut Session, name: &str, curve: &str) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    run(s, "sketch.spline3d", json!({"points": loops_on_a_wall()[curve]}));
    run(s, "sketch.finish", json!({}));
}

/// The curves and points on [`round_wall`]'s wall and a few others, as the fixture's `about` describes them.
fn loops_on_a_wall() -> Value {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-face-loops-on-a-wall.json");
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

/// Body `B`: a cylinder of radius 20 about z, 60 high; its wall is 2π · 20 · 60 = 7539.82 mm².
fn round_wall() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 20, "height": 60, "body_name": "B"}));
    s
}

/// The areas of `B`'s faces but its two ends of 400π mm², smallest first.
fn wall_pieces(s: &mut Session) -> Vec<f64> {
    let end = 400.0 * std::f64::consts::PI;
    body_faces(s, "B").into_iter().filter(|a| (a - end).abs() > 1e-3).collect()
}

/// A closed 3D curve past about a quarter turn to each side of a round wall can't be cut along in
/// one direction: the sheet meets the wall a second time and cut it in four or more pieces, with no
/// word (#43373). It is refused, with where the cut would also run and what to do. Up to 80° the
/// patch is the loop's, π · 20 · (80° in radians) · 12 = 1052.76 mm², with no warning, also with
/// the loop over the wall's seam and on a hole's wall.
#[test]
fn a_loop_too_far_round_a_wall_is_refused() {
    let area = |half: f64| std::f64::consts::PI * 240.0 * half.to_radians();
    for (middle, close, wide) in [(0, "80 round 0", "100 round 0"), (90, "80 round 90", "100 round 90"), (180, "80 round 180", "wide")] {
        let mut s = round_wall();
        spline_on_the_wall(&mut s, "W", close);
        let at = on_wall(middle);
        let r = run(&mut s, "solid.split_face", json!({"faces": [at], "body": "B", "sketch": "W"}));
        assert!(r["warning"].is_null(), "{r}");
        let a = wall_pieces(&mut s);
        let rest = 2400.0 * std::f64::consts::PI - area(80.0);
        assert!(a.iter().any(|x| (x - rest).abs() < 1.0), "{middle}: {a:?}");
        assert!((a.iter().sum::<f64>() - 2400.0 * std::f64::consts::PI).abs() < 0.01, "{middle}: {a:?}");

        let mut s = round_wall();
        spline_on_the_wall(&mut s, "W", wide);
        let n = s.doc.features.len();
        let r = s.execute("solid.split_face", &json!({"faces": [at], "body": "B", "sketch": "W"}));
        let said = r.as_ref().err().map(ToString::to_string).unwrap_or_default();
        assert!(said.contains("too far round the faces") && said.contains("First split the faces along"), "{middle}: {r:?}");
        // Only a saved split has the mark that lets it through: a command can't ask for it.
        let asked = s.execute("solid.split_face", &json!({"faces": [at], "body": "B", "sketch": "W", "cuts_off_curve": true}));
        assert!(asked.is_err(), "{middle}: {asked:?}");
        assert_eq!(s.doc.features.len(), n);
        assert_eq!(wall_pieces(&mut s).len(), 1, "nothing was split");
    }

    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 40, "height": 60, "body_name": "B"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 20, "height": 60, "operation": "cut", "targets": ["B"]}));
    spline_on_the_wall(&mut s, "Wide", "wide");
    let wide = s.execute("solid.split_face", &json!({"faces": [on_wall(180)], "body": "B", "sketch": "Wide"}));
    assert!(wide.as_ref().is_err_and(|e| e.to_string().contains("too far round the faces")), "{wide:?}");
    spline_on_the_wall(&mut s, "W", "80 round 180");
    run(&mut s, "solid.split_face", json!({"faces": [on_wall(180)], "body": "B", "sketch": "W"}));
    let a = body_faces(&mut s, "B");
    assert!(a.iter().any(|x| (x - area(80.0)).abs() < 1.0), "{a:?}");
}

/// The point of [`round_wall`] at `degrees`, half way up: one of the fixture's.
fn on_wall(degrees: u32) -> Value {
    let at = loops_on_a_wall()["at"][degrees.to_string()].clone();
    assert!(at.is_array(), "no point at {degrees} degrees in the fixture");
    at
}

/// What the refusal says to do works: a loop 100° to each side of -x, the wall first split by the
/// plane y = 0, then each half along its own half of the loop. The two patches are half of
/// π · 20 · (100° in radians) · 12 = 1315.95 each.
#[test]
fn a_wide_loop_is_cut_in_two_parts() {
    let mut s = round_wall();
    run(&mut s, "solid.split_face", json!({"faces": [on_wall(180)], "body": "B", "plane": "XZ"}));
    for (name, curve, at) in [("Left", "left", 210), ("Right", "right", 150)] {
        spline_on_the_wall(&mut s, name, curve);
        run(&mut s, "solid.split_face", json!({"faces": [on_wall(at)], "body": "B", "sketch": name}));
    }
    let half = std::f64::consts::PI * 120.0 * 100f64.to_radians();
    let a = body_faces(&mut s, "B");
    assert_eq!(a.iter().filter(|x| (**x - half).abs() < 0.5).count(), 2, "{a:?} {half}");
}

/// A flat circle right round the wall goes further than any loop above and is cut rightly, into
/// two halves of 1200π mm²: it is not refused and says nothing.
#[test]
fn a_ring_round_a_wall_still_splits_it() {
    let mut s = round_wall();
    spline_on_the_wall(&mut s, "W", "ring");
    let r = run(&mut s, "solid.split_face", json!({"faces": [[20, 0, 58]], "body": "B", "sketch": "W"}));
    assert!(r["warning"].is_null(), "{r}");
    let a = wall_pieces(&mut s);
    assert_eq!(a.len(), 2, "{a:?}");
    assert!(a.iter().all(|x| (x - 1200.0 * std::f64::consts::PI).abs() < 0.1), "{a:?}");
}

/// An open curve that turns away from the sweep, a helix of one turn, splits as before with a
/// warning; a straight line along the wall has none, though it cuts the far side too.
#[test]
fn a_helix_round_a_wall_is_split_with_a_warning() {
    let mut s = round_wall();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "H"}));
    run(&mut s, "sketch.helix", json!({"face": [20, 0, 30], "body": "B", "turns": 1, "start": {"angle": 10}, "end": {"angle": 370}}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "solid.split_face", json!({"faces": [[20, 0, 30]], "body": "B", "sketch": "H"}));
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("too far round the faces")), "{r}");

    let mut s = round_wall();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 20, 0], [0, 20, 60]]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "solid.split_face", json!({"faces": [on_wall(45)], "body": "B", "sketch": "L"}));
    assert!(r["warning"].is_null(), "{r}");
}

/// A 3D curve along the foot of a round boss, or the rim of a round pocket, with the flat face it is
/// on and the one behind both picked, divides the one behind: a disc of 64π = 201.06 mm² there. Flat
/// faces never turn away from the sweep, so it isn't refused; it says the cut is off the curve.
#[test]
fn an_edge_of_a_boss_or_pocket_still_splits_the_face_behind() {
    for (corner, height, base, operation, back) in [([-30, -30, -10], 10, [0, 0, 0], "join", -10.0), ([-30, -30, -20], 20, [0, 0, -10], "cut", -20.0)]
    {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": corner, "length": 60, "width": 60, "height": height, "body_name": "B"}));
        run(&mut s, "solid.cylinder", json!({"base": base, "radius": 8, "height": 10, "operation": operation, "targets": ["B"]}));
        spline_on_the_wall(&mut s, "W", "circle");
        let r = run(&mut s, "solid.split_face", json!({"faces": [[25, 25, 0], [25, 25, back]], "body": "B", "sketch": "W"}));
        let said = r["warning"].as_str().unwrap_or_default();
        assert!(said.contains("does not cross 1 of the 2") && said.contains("also runs where the curve is not"), "{operation}: {said}");
        assert!(!said.contains("too far round"), "{operation}: {said}");
        let a = body_faces(&mut s, "B");
        let discs = a.iter().filter(|x| (**x - 64.0 * std::f64::consts::PI).abs() < 0.01).count();
        assert_eq!(discs, 2, "{operation}: the boss's top or pocket's floor, and the new one: {a:?}");
    }
}

/// The loop 100° to each side, moved up so that it runs over the wall's top edge: what is left of
/// it on the wall can't be cut in one direction either, so it is refused, not cut wrongly without a word.
#[test]
fn a_wide_loop_over_the_edge_of_the_wall_is_refused() {
    let mut s = round_wall();
    spline_on_the_wall(&mut s, "W", "over the edge");
    let r = s.execute("solid.split_face", &json!({"faces": [[-20, 0, 10]], "body": "B", "sketch": "W"}));
    assert!(r.as_ref().is_err_and(|e| e.to_string().contains("too far round the faces")), "{r:?}");
}

/// What counts as off the curve goes by the curve and the wall, not by the body: a wide loop on a pin
/// of diameter 10 is refused on a plate of 2000 × 2000 as on a small one, and a 70° loop still cuts
/// its π · 5 · (70° in radians) · 4 = 76.76 mm² without a word.
#[test]
fn a_loop_on_a_small_pin_on_a_large_plate_is_looked_at() {
    for (size, curve, refused) in [(60.0, "pin 100", true), (2000.0, "pin 100", true), (2000.0, "pin 70", false)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-size / 2.0, -size / 2.0, -10], "length": size, "width": size, "height": 10, "body_name": "B"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 5, "height": 20, "operation": "join", "targets": ["B"]}));
        spline_on_the_wall(&mut s, "W", curve);
        let r = s.execute("solid.split_face", &json!({"faces": [[-5, 0, 18]], "body": "B", "sketch": "W"}));
        if refused {
            assert!(r.as_ref().is_err_and(|e| e.to_string().contains("too far round the faces")), "{size}: {r:?}");
        } else {
            assert!(r.as_ref().is_ok_and(|r| r["warning"].is_null()), "{r:?}");
            let a = body_faces(&mut s, "B");
            assert!(a.iter().any(|x| (x - 76.76).abs() < 0.05), "{a:?}");
        }
    }
}

/// A split by planar curves saved before is marked as an old one by the format step, which sees no
/// sketch; opened, it is not, so an edit to a wide 3D curve is refused as a new split is. One by a
/// 3D curve keeps the mark with its own sketch and loses it with another.
#[test]
fn an_old_split_by_planar_curves_does_not_take_a_wide_loop() {
    let mark = |s: &Session| {
        let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        for f in doc["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == "split_face") {
            f["cuts_off_curve"] = Value::Bool(true);
        }
        crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap())
    };
    let marked = |s: &Session| s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SplitFace { cuts_off_curve: true, .. }));
    for planar in [true, false] {
        let mut s = round_wall();
        if planar {
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "First"}));
            // The y axis of a sketch on XZ points down: z = 50.
            run(&mut s, "sketch.line", json!({"points": [[-30, -50], [30, -50]]}));
            run(&mut s, "sketch.finish", json!({}));
        } else {
            spline_on_the_wall(&mut s, "First", "small");
        }
        spline_on_the_wall(&mut s, "Wide", "wide");
        run(&mut s, "solid.split_face", json!({"faces": [on_wall(180)], "body": "B", "sketch": "First"}));
        let mut s = mark(&s);
        assert_eq!(marked(&s), !planar);
        // Replayed from a script, whose steps are read one by one, it is as it is opened.
        let mut script = run(&mut s, "timeline.export_script", json!({}))["script"].clone();
        for step in script["commands"].as_array_mut().unwrap().iter_mut().filter(|step| step["params"]["feature"]["type"] == "split_face") {
            step["params"]["feature"]["cuts_off_curve"] = Value::Bool(true);
        }
        let mut replayed = crate::session();
        for step in script["commands"].as_array().unwrap() {
            let params = solidcraft_engine::script_step_params(&script, step).unwrap();
            run(&mut replayed, step["command"].as_str().unwrap(), params);
        }
        assert_eq!(marked(&replayed), !planar);
        let id = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SplitFace { .. })).unwrap().id;
        let params = json!({"faces": [on_wall(180)], "body": "B", "sketch": "Wide"});
        let r = s.execute("timeline.redefine", &json!({"feature": id, "command": "solid.split_face", "params": params}));
        assert!(r.is_err() || s.model.result(id).unwrap().error.is_some(), "planar {planar}: {r:?}");
    }
}

/// The loop 100° to each side of -x as the 0.75.0 and 0.76.0 releases split and saved it, the wall
/// in four pieces of 2.512, 385.385, 1995.182 and 5156.743 mm². It opens, rebuilds and is edited
/// with those pieces, now with a warning; a direction given and taken away again makes it a new
/// split, which is refused, and Undo brings the saved one back.
#[test]
fn a_loop_too_far_round_saved_by_a_release_keeps_its_pieces() {
    let saved = [2.512, 385.385, 1995.182, 5156.743];
    let kept = |s: &mut Session| {
        let a = wall_pieces(s);
        a.len() == 4 && a.iter().zip(saved).all(|(a, b)| (a - b).abs() < 0.01)
    };
    for version in ["0.75.0", "0.76.0"] {
        let file = format!("src/tests/fixtures/split-face-loop-past-a-quarter-turn-{version}.sc");
        let mut opened = crate::session();
        run(&mut opened, "doc.open", json!({"path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file)}));
        assert!(kept(&mut opened), "{version}: opened, {:?}", wall_pieces(&mut opened));
        let mut s = crate::session_new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
        let id = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SplitFace { .. })).unwrap().id;
        let warned = |s: &Session| {
            let r = s.model.result(id).unwrap();
            r.error.is_none() && r.warning.as_deref().is_some_and(|w| w.contains("too far round the faces"))
        };
        assert!(kept(&mut s) && warned(&s), "{version}: rebuilt, {:?} {:?}", wall_pieces(&mut s), s.model.result(id).unwrap().warning);
        let redefine = |s: &mut Session, direction: Value| {
            let params = json!({"faces": [[-20, 0, 30]], "body": "B", "sketch": "W", "direction": direction});
            s.execute("timeline.redefine", &json!({"feature": id, "command": "solid.split_face", "params": params}))
        };
        redefine(&mut s, Value::Null).unwrap();
        assert!(kept(&mut s) && warned(&s), "{version}: edited, {:?}", wall_pieces(&mut s));
        run(&mut s, "edit.undo", json!({}));
        assert!(kept(&mut s) && warned(&s), "{version}: undone");
        redefine(&mut s, json!([1, 0, 0])).unwrap();
        assert_eq!(s.model.result(id).unwrap().warning, None, "a direction given sweeps as asked");
        let again = redefine(&mut s, Value::Null);
        let refused = again.is_err() || s.model.result(id).unwrap().error.is_some();
        assert!(refused, "{version}: a new split of this kind is refused: {again:?}");
        while !kept(&mut s) && s.execute("edit.undo", &json!({})).is_ok() {}
        assert!(kept(&mut s) && warned(&s), "{version}: undone to the saved split");
    }
}

/// The saved split changed field by field (`timeline.edit`) goes by the same rule: it keeps its
/// pieces while it keeps its sketch and has no direction. Another sketch, or a direction given and
/// taken away again, makes it a new split, which is refused, also when the edit asks for the mark.
#[test]
fn a_loop_too_far_round_edited_field_by_field_is_an_old_split_only_by_its_own_sketch() {
    let split = |s: &Session| s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SplitFace { .. })).unwrap().clone();
    let marked = |s: &Session| matches!(split(s).kind, solidcraft_doc::FeatureKind::SplitFace { cuts_off_curve: true, .. });
    let open = || {
        let mut s = crate::session();
        let file = "src/tests/fixtures/split-face-loop-past-a-quarter-turn-0.76.0.sc";
        run(&mut s, "doc.open", json!({"path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file)}));
        assert!(marked(&s));
        s
    };
    let edit = |s: &mut Session, set: Value| s.execute("timeline.edit", &json!({"feature": split(s).id, "set": set}));
    let refused = |s: &Session, r: &solidcraft_engine::Result<Value>| {
        let said = match r {
            Err(e) => e.to_string(),
            Ok(_) => s.model.result(split(s).id).unwrap().error.clone().unwrap_or_default(),
        };
        said.contains("too far round the faces")
    };

    let mut s = open();
    let saved = wall_pieces(&mut s);
    edit(&mut s, json!({"faces": [[-20, 0, 29]]})).unwrap();
    assert!(marked(&s) && wall_pieces(&mut s) == saved, "{:?} {saved:?}", wall_pieces(&mut s));
    edit(&mut s, json!({"direction": [1, 0, 0]})).unwrap();
    assert!(!marked(&s));
    for set in [json!({"direction": null}), json!({"direction": null, "cuts_off_curve": true})] {
        let r = edit(&mut s, set);
        assert!(refused(&s, &r) && !marked(&s), "{r:?}");
    }

    // The same loop in a sketch of its own before the split.
    let s = open();
    let first = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().clone();
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let mut second = serde_json::to_value(&first).unwrap();
    (second["id"], second["name"]) = (json!(900), json!("W2"));
    doc["features"].as_array_mut().unwrap().insert(0, second);
    doc["next_id"] = json!(901);
    let mut s = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    assert!(marked(&s));
    let r = edit(&mut s, json!({"sketch": 900}));
    assert!(refused(&s, &r), "{r:?}");
}

/// An old split by one 3D curve of a sketch that has planar curves too, edited to split by those
/// (`wires: []`), is a new split from then on: picking the sketch's wide loop after it is refused in
/// the session that edited it as in one that saved and opened it between, by either edit command.
#[test]
fn an_old_split_edited_to_planar_curves_is_new_before_and_after_it_is_saved() {
    let loops = loops_on_a_wall();
    let split = |s: &Session| s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SplitFace { .. })).unwrap().clone();
    let marked = |s: &Session| matches!(split(s).kind, solidcraft_doc::FeatureKind::SplitFace { cuts_off_curve: true, .. });
    let reopened = |json: &str| crate::session_new(solidcraft_doc::Document::from_json(json).unwrap());
    for redefine in [true, false] {
        let edit = |s: &mut Session, wires: Value| {
            let id = split(s).id;
            if redefine {
                let params = json!({"faces": [on_wall(180)], "body": "B", "sketch": "Both", "wires": wires});
                s.execute("timeline.redefine", &json!({"feature": id, "command": "solid.split_face", "params": params}))
            } else {
                s.execute("timeline.edit", &json!({"feature": id, "set": {"wires": wires}}))
            }
        };
        let mut s = round_wall();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Both"}));
        run(&mut s, "sketch.line", json!({"points": [[-30, -50], [30, -50]]}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        run(&mut s, "sketch.spline3d", json!({"points": loops["small"]}));
        run(&mut s, "sketch.spline3d", json!({"points": loops["wide"]}));
        run(&mut s, "sketch.finish", json!({}));
        let ids: Vec<String> = s
            .doc
            .features
            .iter()
            .find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Sketch { sketch, .. } => Some(sketch.wires.iter().map(|w| w.id.clone()).collect()),
                _ => None,
            })
            .unwrap();
        let [small, wide] = &ids[..] else { panic!("{ids:?}") };
        run(&mut s, "solid.split_face", json!({"faces": [on_wall(180)], "body": "B", "sketch": "Both", "wires": [small]}));
        let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["type"] == "split_face").unwrap()["cuts_off_curve"] = Value::Bool(true);
        let mut s = reopened(&doc.to_string());
        assert!(marked(&s), "an old split by a 3D curve it names");
        edit(&mut s, json!([small])).unwrap();
        assert!(marked(&s), "redefine {redefine}: the same curve");
        // The line at z = 50 cuts the wall into 2π · 20 · 50 and 2π · 20 · 10.
        edit(&mut s, json!([])).unwrap();
        let pieces = wall_pieces(&mut s);
        assert!(pieces.iter().any(|a| (a - 2000.0 * std::f64::consts::PI).abs() < 1e-3), "{pieces:?}");
        let mut opened = reopened(&s.doc.to_json());
        for (from, s) in [("edited", &mut s), ("reopened", &mut opened)] {
            assert!(!marked(s), "redefine {redefine}, {from}");
            let said = match edit(s, json!([wide])) {
                Err(e) => e.to_string(),
                Ok(_) => s.model.result(split(s).id).unwrap().error.clone().unwrap_or_default(),
            };
            assert!(said.contains("too far round the faces"), "redefine {redefine}, {from}: {said}");
        }
    }
}

/// A planar curve drawn into an old split's sketch makes it split by that curve, a new split from
/// then on: with the line taken out again its wide loop is refused, whether or not the design is
/// saved and opened while the line is there. Undo brings the old split back with the sketch. An edit
/// that draws no planar curve that cuts leaves it an old split: a construction line, or the loop
/// deleted and drawn anew.
#[test]
fn an_old_split_whose_sketch_gets_a_planar_curve_is_new_before_and_after_it_is_saved() {
    let split = |s: &Session| s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SplitFace { .. })).unwrap().clone();
    let marked = |s: &Session| matches!(split(s).kind, solidcraft_doc::FeatureKind::SplitFace { cuts_off_curve: true, .. });
    let reopened = |s: &Session| crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let edit = |s: &mut Session, command: &str, params: Value| {
        run(s, "sketch.edit", json!({"sketch": "W"}));
        let made = run(s, command, params);
        // The split is after the sketch being edited, and its mark goes with the drawing of the curve.
        let new = !marked(s);
        run(s, "sketch.finish", json!({}));
        assert_eq!(!marked(s), new, "{command}: finishing the sketch changes nothing more");
        made["curves"][0].clone()
    };
    let line = |construction: bool| json!({"points": [[-30, 5], [30, 5]], "construction": construction});
    let state = |s: &Session| {
        let r = s.model.result(split(s).id).unwrap();
        (r.error.clone().unwrap_or_default(), r.warning.clone().unwrap_or_default())
    };
    let turned = "too far round the faces";
    let open = || {
        let mut s = crate::session();
        let file = "src/tests/fixtures/split-face-loop-past-a-quarter-turn-0.76.0.sc";
        run(&mut s, "doc.open", json!({"path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file)}));
        assert!(marked(&s));
        s
    };
    let mut s = open();
    let saved = wall_pieces(&mut s);
    assert_eq!(saved.len(), 4, "{saved:?}");
    let old = |s: &mut Session, when: &str| {
        let pieces = wall_pieces(s);
        let same = pieces.len() == 4 && pieces.iter().zip(&saved).all(|(a, b)| (a - b).abs() < 0.01);
        let (error, warning) = state(s);
        assert!(marked(s) && same && error.is_empty() && warning.contains(turned), "{when}: {pieces:?} {error} {warning}");
    };

    // The line cuts the wall at y = 5 on both sides.
    let drawn = edit(&mut s, "sketch.line", line(false));
    assert!(!marked(&s), "the line splits now");
    assert_eq!(wall_pieces(&mut s).len(), 3, "{:?}", wall_pieces(&mut s));
    run(&mut s, "edit.undo", json!({}));
    old(&mut s, "the line undone");
    run(&mut s, "edit.redo", json!({}));
    assert!(!marked(&s), "the line redone");
    let mut opened = reopened(&s);
    for (from, s) in [("edited", &mut s), ("reopened", &mut opened)] {
        edit(s, "sketch.delete", json!({"entities": [drawn]}));
        let (error, _) = state(s);
        assert!(!marked(s) && error.contains(turned), "{from}: {error}");
    }
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    old(&mut s, "both edits undone");

    // A construction line splits nothing.
    edit(&mut s, "sketch.line", line(true));
    old(&mut s, "a construction line");
    old(&mut reopened(&s), "a construction line, reopened");

    // The loop deleted and drawn anew: a sketch with no curves has no planar ones to split by.
    let mut s = open();
    let loop_id = s
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } => sketch.wires.first().map(|w| w.id.clone()),
            _ => None,
        })
        .unwrap();
    edit(&mut s, "sketch.delete", json!({"entities": [loop_id]}));
    let mut opened = reopened(&s);
    for (from, s) in [("edited", &mut s), ("reopened", &mut opened)] {
        assert!(marked(s), "{from}");
        edit(s, "sketch.spline3d", json!({"points": loops_on_a_wall()["wide"]}));
        old(s, from);
    }
}

/// A pattern or mirror copies an old split with its cut and warns: the copy cuts the second post's
/// wall into the pieces 0.76.0 and 0.77.0 make of it with the moved loop drawn there (they copy no
/// Split Face). Two of the pieces, 2380.567 mm² together, meet along the wall's seam, which lies the
/// same way round on either post. A pattern's copy lies to the seam as its source does, so its
/// pieces are the source's. A mirror moves the loop but not the seam of the wall it lands on, so
/// there the seam parts the same 2380.567 mm² elsewhere.
#[test]
fn a_copy_of_an_old_split_cuts_as_the_moved_loop_does_and_warns() {
    let source = [2.512, 385.385, 1995.182, 5156.743];
    let mirror = |origin: Value, normal: Value| json!({"features": ["Cut"], "plane": {"origin": origin, "normal": normal}});
    let cases = [
        ([80, 0, 0], "solid.pattern.rectangular", json!({"features": ["Cut"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 80}), source),
        ([80, 0, 0], "solid.mirror", mirror(json!([40, 0, 0]), json!([1, 0, 0])), [2.512, 246.780, 2133.787, 5156.743]),
        ([80, 80, 0], "solid.mirror", mirror(json!([40, 40, 0]), json!([1, 1, 0])), [2.512, 970.350, 1410.217, 5156.743]),
    ];
    for (post, command, params, copy) in cases {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-60, -60, -10], "length": 200, "width": 200, "height": 10, "body_name": "B"}));
        for base in [[0, 0, 0], post] {
            run(&mut s, "solid.cylinder", json!({"base": base, "radius": 20, "height": 60, "operation": "join", "targets": ["B"]}));
        }
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        run(&mut s, "sketch.spline3d", json!({"points": loops_on_a_wall()["wide"]}));
        run(&mut s, "sketch.finish", json!({}));
        let split = json!({"faces": [[-20, 0, 30]], "body": "B", "sketch": "W", "direction": [1, 0, 0], "name": "Cut"});
        run(&mut s, "solid.split_face", split);
        // As a release before the refusal saved it, with no direction.
        let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let cut = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["type"] == "split_face").unwrap();
        cut.as_object_mut().unwrap().remove("direction");
        cut["cuts_off_curve"] = Value::Bool(true);
        let mut s = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
        // Every face of the body, smallest first: the pieces of the walls, the posts' two tops of
        // 400π, and the plate's four sides, its bottom and what the posts leave of its top.
        let check = |s: &mut Session, walls: &[f64], when: &str| {
            let top = 400.0 * std::f64::consts::PI;
            let mut want = [walls, &[top, top, 2000.0, 2000.0, 2000.0, 2000.0, 40000.0, 40000.0 - 2.0 * top]].concat();
            want.sort_by(f64::total_cmp);
            let areas = body_faces(s, "B");
            let same = areas.len() == want.len() && areas.iter().zip(&want).all(|(a, w)| (a - w).abs() < 0.01);
            assert!(same, "{command} {params}, {when}: {areas:?}, not {want:?}");
        };
        check(&mut s, &[&source[..], &[7539.822]].concat(), "before");
        let r = run(&mut s, command, params.clone());
        assert!(r["error"].is_null() && r["warning"].as_str().is_some_and(|w| w.contains("too far round the faces")), "{r}");
        check(&mut s, &[source, copy].concat(), "copied");
    }
}

/// The same saved split, exported as a script and replayed: each step is read as a design with that
/// one feature, and the split keeps its four pieces and the warning. So does a script the 0.76.0
/// release exported, whose steps don't have the mark and whose `about` names that release's format.
#[test]
fn a_loop_too_far_round_replayed_from_a_script_keeps_its_pieces() {
    let mut opened = crate::session();
    let file = "src/tests/fixtures/split-face-loop-past-a-quarter-turn-0.76.0.sc";
    run(&mut opened, "doc.open", json!({"path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file)}));
    let saved = wall_pieces(&mut opened);
    assert_eq!(saved.len(), 4, "{saved:?}");
    let exported = run(&mut opened, "timeline.export_script", json!({}))["script"].clone();
    let mut released = exported.clone();
    released["about"]["format"] = json!("solidcraft/105");
    released["about"].as_object_mut().unwrap().remove("format_pending");
    let mut unmarked = 0;
    for step in released["commands"].as_array_mut().unwrap() {
        let mark = step["params"]["feature"].as_object_mut().and_then(|f| f.remove("cuts_off_curve"));
        unmarked += usize::from(mark == Some(Value::Bool(true)));
    }
    assert_eq!(unmarked, 1, "the exported split has the mark");
    for (from, script) in [("this build", exported), ("0.76.0", released)] {
        let mut s = crate::session();
        for step in script["commands"].as_array().unwrap() {
            let params = solidcraft_engine::script_step_params(&script, step).unwrap();
            let r = run(&mut s, step["command"].as_str().unwrap(), params);
            assert!(r["error"].is_null(), "{from}: {r}");
        }
        let pieces = wall_pieces(&mut s);
        assert!(pieces.len() == 4 && pieces.iter().zip(&saved).all(|(a, b)| (a - b).abs() < 0.01), "{from}: {pieces:?}");
        let id = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SplitFace { .. })).unwrap().id;
        let warning = s.model.result(id).unwrap().warning.clone().unwrap_or_default();
        assert!(warning.contains("too far round the faces"), "{from}: {warning}");
    }
}

/// A point on the side of [`split_twice`]'s cylinder, `degrees` round it, on the copy mirrored
/// over YZ where `x` is negative.
fn on_side(x: f64, degrees: f64) -> [f64; 3] {
    let turn = degrees.to_radians();
    [x, 4.0 * turn.det_cos(), 4.0 * turn.det_sin()]
}

/// Splits `faces` of body `B` by the lines from the axis to `ends`, drawn on [`split_twice`]'s end.
fn split_side(s: &mut Session, name: &str, ends: &[[f64; 2]], faces: &[[f64; 3]]) {
    let end = json!({"origin": [11.5, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    run(s, "sketch.create", json!({"plane": end, "name": name}));
    for to in ends {
        run(s, "sketch.line", json!({"points": [[0, 0], to]}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.split_face", json!({"faces": faces, "body": "B", "sketch": name}));
}

/// A cylinder of radius 4 along X from 0 to 11.5, its seam at +Y (0 degrees). Its side is split at
/// 45, 90, 225 and 270 degrees, then the regions from 90 to 225 and from 270 to 405 degrees, the
/// second picked at `pick` degrees, along the line through the axis and `(y, z)`. The seam holds
/// the second region in two faces, 270 to 360 and 0 to 45 degrees.
fn split_twice(pick: f64, [y, z]: [f64; 2]) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 11.5, "operation": "new", "body_name": "B"}));
    split_side(&mut s, "First", &[[6.0, 6.0], [0.0, -8.0]], &[on_side(5.75, 150.0)]);
    split_side(&mut s, "Second", &[[y, z], [-y, -z]], &[on_side(5.75, 150.0), on_side(5.75, pick)]);
    s
}

/// A split line drawn along a cylinder's seam cuts nothing there where an earlier split already
/// left the seam between two faces, but it is a split line all the same: a colour on one side of
/// it stays on that side (#39630), through a later feature, on a mirrored copy and in a model
/// saved and taken up again.
#[test]
fn a_colour_stays_on_its_side_of_a_split_line_on_the_seam_of_a_split_face() {
    let red = [255_u8, 0, 0];
    let paint = |s: &mut Session, body: &str, at: [f64; 3]| {
        run(s, "appearance.assign", json!({"body": body, "faces": [at], "color": "#ff0000"}));
    };
    for degrees in [20.0, -20.0] {
        let mut s = split_twice(-20.0, [8.0, 0.0]);
        let at = on_side(5.75, degrees);
        let other = on_side(5.75, -degrees);
        assert_ne!(face_at(&s, "B", at).0, face_at(&s, "B", other).0, "the seam parts the region into two faces");
        paint(&mut s, "B", at);
        assert_eq!(coloured(&s, "B"), [(face_at(&s, "B", at).0, red)], "{degrees}");

        run(&mut s, "solid.offset_face", json!({"faces": [[11.5, 1, 1]], "distance": 1}));
        assert_eq!(coloured(&s, "B"), [(face_at(&s, "B", at).0, red)], "{degrees}, the end moved");

        run(&mut s, "solid.mirror", json!({"bodies": ["B"], "plane": "YZ"}));
        let copy = s.model.state().bodies.last().unwrap().name.clone();
        assert_ne!(copy, "B");
        let there = on_side(-5.75, degrees);
        paint(&mut s, &copy, there);
        assert_eq!(coloured(&s, &copy), [(face_at(&s, &copy, there).0, red)], "{degrees}, the copy");

        let saved = s.model.saved(&s.doc).unwrap();
        // Earlier versions refuse a whole saved model with a face record of more than five items.
        let names = saved.records["names"].as_array().unwrap();
        assert!(names.iter().any(|n| n.get("parted").is_some()), "the parted faces are saved");
        assert!(names.iter().flat_map(|n| n["info"].as_array().unwrap()).all(|i| i.as_array().unwrap().len() <= 5));
        s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
        assert_eq!(coloured(&s, "B"), [(face_at(&s, "B", at).0, red)], "{degrees}, saved");
        assert_eq!(coloured(&s, &copy), [(face_at(&s, &copy, there).0, red)], "{degrees}, the copy saved");
    }
}

/// A later split line across the coloured piece leaves the colour on both its parts, and still off
/// the piece on the other side of the line on the seam (#39630). A linked component asks the same
/// of a saved name when it takes over face colours, so each name stands for its own side alone.
#[test]
fn a_colour_stays_on_its_side_of_a_split_line_on_the_seam_when_its_piece_is_split_again() {
    for (degrees, parts) in [(20.0, vec![10.0, 35.0]), (-20.0, vec![-20.0])] {
        let mut s = split_twice(-20.0, [8.0, 0.0]);
        run(&mut s, "appearance.assign", json!({"body": "B", "faces": [on_side(5.75, degrees)], "color": "#ff0000"}));
        let name = face_at(&s, "B", on_side(5.75, degrees)).1;
        let stands_for = |s: &Session| -> Vec<usize> {
            let state = s.model.state();
            let body = state.body("B").unwrap();
            let named: Vec<usize> = (0..body.body.face_count()).filter(|i| solidcraft_doc::naming::face_has_look(body, *i, &name)).collect();
            solidcraft_doc::appearance::seam_connected_split_pieces(body, &name, &named)
        };
        assert_eq!(stands_for(&s), [face_at(&s, "B", on_side(5.75, degrees)).0], "{degrees}: {name}");

        // Cuts the piece from 0 to 45 degrees at 23.2 degrees.
        split_side(&mut s, "Third", &[[7.0, 3.0]], &[on_side(5.75, 20.0)]);
        let mut want: Vec<usize> = parts.iter().map(|d| face_at(&s, "B", on_side(5.75, *d)).0).collect();
        want.sort();
        want.dedup();
        assert_eq!(want.len(), parts.len(), "{degrees}: a face for each part");
        assert_eq!(coloured(&s, "B"), want.iter().map(|i| (*i, [255, 0, 0])).collect::<Vec<_>>(), "{degrees}: {name}");
        assert_eq!(stands_for(&s), want, "{degrees}: {name}, split again");
    }
}

/// The faces of body `b` at 20 and -20 degrees on [`split_twice`]'s side, `x` along it: two faces,
/// an eighth and a quarter of the side (radius 4, 11.5 long), so both split lines are there.
fn beside_the_seam(s: &Session, b: &str, x: f64) -> [usize; 2] {
    let found = [20.0, -20.0].map(|d| face_at(s, b, on_side(x, d)).0);
    let state = s.model.state();
    let faces = state.body(b).unwrap().body.faces(0.05).unwrap();
    let area = found.map(|i| faces.iter().find(|f| f.index == i).unwrap().area);
    let side = std::f64::consts::TAU * 4.0 * 11.5;
    assert!((area[0] - side / 8.0).abs() < 1e-3 && (area[1] - side / 4.0).abs() < 1e-3, "{b}: {area:?} of {side}");
    found
}

/// A linked component keeps the colours on both sides of a split line on the seam when its design
/// changes one (#39630). What Split Face recorded of the line is not saved with the link, only the
/// face names are: a colour on the piece the split did not pick (at 20 degrees) can still show on
/// the other piece too, until that has a colour of its own. So this asks nothing of the piece at
/// -20 degrees while only the other one has a colour.
#[test]
fn a_linked_component_keeps_colours_on_both_sides_of_a_split_line_on_the_seam() {
    let (red, green, blue) = ([255_u8, 0, 0], [0_u8, 255, 0], [0_u8, 0, 255]);
    let dir = std::env::temp_dir().join(format!("solidcraft-seam-split-linked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paint = |s: &mut Session, degrees: f64, color: &str| {
        run(s, "appearance.assign", json!({"body": "B", "faces": [on_side(5.75, degrees)], "color": color}));
    };
    let linked = |part: &mut Session, name: &str| {
        run(part, "file.save", json!({"path": dir.join(name)}));
        let mut s = crate::session();
        run(&mut s, "component.insert_design", json!({"path": dir.join(name)}));
        s
    };
    let update = |part: &mut Session, s: &mut Session| {
        run(part, "file.save", json!({}));
        let updated = run(s, "component.update_links", json!({}));
        assert_eq!(updated["updated"].as_array().unwrap().len(), 1, "{updated}");
    };

    // The design colours the piece the split picked: only that one, before and after the update.
    let mut part = split_twice(-20.0, [8.0, 0.0]);
    paint(&mut part, -20.0, "#ff0000");
    let mut s = linked(&mut part, "picked.sc");
    let [_, picked] = beside_the_seam(&s, "B", 5.75);
    assert_eq!(coloured(&s, "B"), [(picked, red)], "linked");
    paint(&mut part, -20.0, "#00ff00");
    update(&mut part, &mut s);
    assert_eq!(beside_the_seam(&s, "B", 5.75)[1], picked, "the split is still there");
    assert_eq!(coloured(&s, "B"), [(picked, green)], "updated");

    // The design colours the other piece, and the picked one has a colour given here.
    let mut part = split_twice(-20.0, [8.0, 0.0]);
    paint(&mut part, 20.0, "#ff0000");
    let mut s = linked(&mut part, "other.sc");
    paint(&mut s, -20.0, "#0000ff");
    let [other, picked] = beside_the_seam(&s, "B", 5.75);
    let both = |color: [u8; 3]| {
        let mut want = vec![(other, color), (picked, blue)];
        want.sort();
        want
    };
    assert_eq!(coloured(&s, "B"), both(red), "a colour of each");
    paint(&mut part, 20.0, "#00ff00");
    update(&mut part, &mut s);
    assert_eq!(beside_the_seam(&s, "B", 5.75), [other, picked], "the split is still there");
    assert_eq!(coloured(&s, "B"), both(green), "a colour of each, updated");
    let _ = std::fs::remove_dir_all(dir);
}

/// On a linked body too, a colour crosses the seam where the second split runs beside it.
#[test]
fn a_linked_component_s_colour_still_crosses_a_seam_no_split_line_runs_along() {
    let dir = std::env::temp_dir().join(format!("solidcraft-seam-crossed-linked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("part.sc");
    let mut part = split_twice(-40.0, [8.0, -3.0]);
    run(&mut part, "file.save", json!({"path": file}));
    let mut s = crate::session();
    run(&mut s, "component.insert_design", json!({"path": file}));
    run(&mut s, "appearance.assign", json!({"body": "B", "faces": [on_side(5.75, 20.0)], "color": "#ff0000"}));
    let mut want: Vec<(usize, [u8; 3])> = [20.0, -10.0, -40.0].map(|d| (face_at(&s, "B", on_side(5.75, d)).0, [255, 0, 0])).to_vec();
    want.sort();
    want.dedup();
    assert_eq!(want.len(), 3, "three faces");
    assert_eq!(coloured(&s, "B"), want);
    let _ = std::fs::remove_dir_all(dir);
}

/// Each copy of a pattern keeps a colour on its own side of the split line on the seam (#39630).
#[test]
fn a_colour_stays_on_its_side_of_a_split_line_on_the_seam_of_a_pattern_copy() {
    let red = [255_u8, 0, 0];
    for (first, second) in [(0, 1), (1, 0)] {
        let mut s = split_twice(-20.0, [8.0, 0.0]);
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["B"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
        let copy = s.model.state().bodies.last().unwrap().name.clone();
        assert_ne!(copy, "B");
        for (body, x, side) in [("B", 5.75, first), (copy.as_str(), 35.75, second)] {
            let at = on_side(x, [20.0, -20.0][side]);
            run(&mut s, "appearance.assign", json!({"body": body, "faces": [at], "color": "#ff0000"}));
        }
        assert_eq!(coloured(&s, "B"), [(beside_the_seam(&s, "B", 5.75)[first], red)], "{first}: the seed");
        assert_eq!(coloured(&s, &copy), [(beside_the_seam(&s, &copy, 35.75)[second], red)], "{second}: the copy");
    }
}

/// The seam alone parts no colour: where the second split runs beside it (at 339.4 degrees), the
/// region a colour was given to shows it on both sides of the seam, in all three of its faces.
#[test]
fn a_colour_still_crosses_a_seam_no_split_line_runs_along() {
    let mut s = split_twice(-40.0, [8.0, -3.0]);
    run(&mut s, "appearance.assign", json!({"body": "B", "faces": [on_side(5.75, 20.0)], "color": "#ff0000"}));
    let mut want: Vec<(usize, [u8; 3])> = [20.0, -10.0, -40.0].map(|d| (face_at(&s, "B", on_side(5.75, d)).0, [255, 0, 0])).to_vec();
    want.sort();
    want.dedup();
    assert_eq!(want.len(), 3, "three faces");
    assert_eq!(coloured(&s, "B"), want);
}

/// #42620: a wall that cuts across a tongue and ends there leaves the rest of the sheet on both
/// sides of its surface. One point to keep keeps the piece it is on.
#[test]
fn a_trim_by_a_wall_that_ends_beside_the_cut_keeps_the_piece_the_point_is_on() {
    for (keep, want) in [([5, 5, 0], 1300.0), ([20, 16, 0], 50.0), ([5, 35, 0], 1300.0)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({ "name": "T", "plane": "XY" }));
        run(&mut s, "sketch.line", json!({ "points": [[0, 0], [40, 0], [40, 40], [0, 40]], "closed": true }));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({ "sketch": "T", "body_name": "U" }));
        run(&mut s, "sketch.create", json!({ "name": "H", "plane": "XY" }));
        let hole = [[10, 10], [30, 10], [30, 30], [25, 30], [25, 15], [15, 15], [15, 30], [10, 30]];
        run(&mut s, "sketch.line", json!({ "points": hole, "closed": true }));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({ "body": "U", "curves": { "sketch": "H" }, "keep": [1, 1, 0] }));
        run(&mut s, "sketch.create", json!({ "name": "C", "plane": "XY" }));
        let points = json!([[14.999, 20.0], [18.333, 21.0], [21.667, 19.0], [25.001, 20.0]]);
        run(&mut s, "sketch.spline.control_knots", json!({ "points": points, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1] }));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({ "sketch": "C", "distance": 10, "direction": "symmetric", "body_name": "W", "curves": ["s1"] }));
        run(&mut s, "surface.trim", json!({ "body": "U", "tool": { "body": "W", "point": [20, 20, 0] }, "keep": keep }));
        let area = run(&mut s, "inspect.measure", json!({ "bodies": ["U"] }))["bodies"][0]["area_mm2"].as_f64().unwrap_or(f64::NAN);
        assert!((area - want).abs() < 1e-6 * want, "keep {keep:?}: {area}");
    }
}

/// #42620, the U: a wall across the left leg cuts its top off, the rest of its surface running on
/// across the right leg. A point on the right leg keeps the piece it is on.
#[test]
fn a_trim_across_one_leg_of_a_u_keeps_the_rest_for_a_point_on_the_other_leg() {
    for (keep, want) in [([35, 28, 0], 700.0), ([5, 30, 0], 200.0), ([20, 5, 0], 700.0)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({ "name": "T", "plane": "XY" }));
        let u = [[0, 0], [40, 0], [40, 35], [30, 35], [30, 10], [10, 10], [10, 35], [0, 35]];
        run(&mut s, "sketch.line", json!({ "points": u, "closed": true }));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({ "sketch": "T", "body_name": "U" }));
        run(&mut s, "sketch.create", json!({ "name": "C", "plane": "XY" }));
        let points = json!([[-0.001, 15.0], [3.333, 16.0], [6.667, 14.0], [10.001, 15.0]]);
        run(&mut s, "sketch.spline.control_knots", json!({ "points": points, "degree": 3, "knots": [0, 0, 0, 0, 1, 1, 1, 1] }));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({ "sketch": "C", "distance": 10, "direction": "symmetric", "body_name": "W", "curves": ["s1"] }));
        run(&mut s, "surface.trim", json!({ "body": "U", "tool": { "body": "W", "point": [5, 15, 0] }, "keep": keep }));
        let area = run(&mut s, "inspect.measure", json!({ "bodies": ["U"] }))["bodies"][0]["area_mm2"].as_f64().unwrap_or(f64::NAN);
        assert!((area - want).abs() < 1e-6 * want, "keep {keep:?}: {area}");
    }
}
