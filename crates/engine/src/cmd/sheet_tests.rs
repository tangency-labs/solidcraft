use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_io::DxfShape;

use super::Vec3;
use crate::Session;

fn dxf_has_layer(text: &str, name: &str) -> bool {
    solidcraft_io::read_dxf_file(text).unwrap().layers().iter().any(|layer| layer.name() == name)
}

/// How many entities the file puts on the layer `name`.
fn dxf_on_layer(text: &str, name: &str) -> usize {
    let file = solidcraft_io::read_dxf_file(text).unwrap();
    file.entities().iter().filter(|entity| file.layer(entity.layer()).unwrap().name() == name).count()
}

fn dxf_count(text: &str, predicate: impl Fn(&DxfShape) -> bool) -> usize {
    solidcraft_io::read_dxf_file(text).unwrap().entities().iter().filter(|entity| predicate(entity.geometry())).count()
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// The exact volume of the sheet's body, from its B-rep (not its facets).
fn exact_volume(s: &Session) -> f64 {
    s.model.state().bodies.first().map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume))
}

/// Simpson's rule for `f` over `a` to `b` in `n` (even) steps.
fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64, n: usize) -> f64 {
    let h = (b - a) / n as f64;
    let inner: f64 = (1..n).map(|i| f(a + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 }).sum();
    (f(a) + f(b) + inner) * h / 3.0
}

fn flat(s: &mut Session) -> Value {
    run(s, "sheet.flat_pattern", json!({}))
}

/// The frame of a sheet's base as a base flange's sketch has it: its origin on the face the
/// sketch is on, its axes the sketch's. (The base panel's own frame is on the sheet's surface,
/// the other face, its y the other way.)
fn base_frame(sh: &solidcraft_doc::SurfaceSheet) -> (cad_values::Vec3, cad_values::Vec3, cad_values::Vec3) {
    let place = sh.places[0].unwrap();
    (place.shift + place.z * sh.thickness, place.x, place.y * -1.0)
}

/// A w x h base flange on XY.
fn base(s: &mut Session, w: f64, h: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [w, h]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base"}));
}

fn rectangle_tool(s: &mut Session, name: &str, p0: [f64; 2], p1: [f64; 2]) {
    run(s, "sketch.create", json!({"plane":"XY","name":name}));
    run(s, "sketch.rectangle.two_point", json!({"p0":p0,"p1":p1}));
    run(s, "sketch.finish", json!({}));
}

#[test]
fn plain_solid_sheet_operations_explain_how_to_start_sheet_metal() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2.5}));
    let before = s.doc.to_json();
    for (command, params) in [
        ("sheet.flange", json!({"type": "edge", "edges": [[50, 0, 2.5]], "height": 15})),
        ("sheet.flat_pattern", json!({})),
        ("sheet.export_dxf", json!({"per_body": true})),
    ] {
        let error = s.execute(command, &params).unwrap_err();
        let crate::EngineError::BadParams { cmd, msg } = error else { panic!("{error}") };
        assert_eq!(cmd, command);
        assert_eq!(msg, "there is no sheet metal body: start one with Flange > Base, or turn a body into sheet metal with Convert to Sheet Metal");
        assert_eq!(s.doc.to_json(), before);
    }
    // #29495: Unfold and the other commands that name a plain solid say how it becomes sheet
    // metal; after Recognize Sheet Metal the same Unfold builds
    let body = s.model.state().bodies[0].name.clone();
    let hint = format!("`{body}` is not a sheet metal body; a solid of even thickness becomes one with Recognize Sheet Metal (sheet.recognize)");
    for (command, params) in
        [("sheet.unfold", json!({"body": body})), ("sheet.flat_pattern", json!({"body": body})), ("sheet.bend_notes.add", json!({"body": body}))]
    {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains(&hint), "{command}: {error}");
        assert_eq!(s.doc.to_json(), before, "{command}");
    }
    run(&mut s, "sheet.recognize", json!({"body": body}));
    run(&mut s, "sheet.unfold", json!({"body": body}));
}

#[test]
fn refold_with_no_unfolded_sheet_says_what_folds_a_sheet_and_what_bends_an_edge() {
    // #34334: a design that holds only a sketch has no sheet to fold back, so the refusal says
    // what Refold is for and what bends an edge instead of reading as the bending tool.
    let mut s = Session::default();
    rectangle_tool(&mut s, "Base", [0.0, 0.0], [100.0, 60.0]);
    let before = s.doc.to_json();
    let error = s.execute("sheet.refold", &json!({})).unwrap_err().to_string();
    assert!(error.contains("Refold folds back a sheet that Unfold laid flat"), "{error}");
    assert!(error.contains("to bend an edge, start a sheet with Flange"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn side_edge_flanges_across_a_bend_keep_their_relief_through_rebuild_and_reopen() {
    use cad_values::Vec3;

    for shape in ["round", "rectangular"] {
        for reverse in [false, true] {
            let mut s = Session::default();
            run(
                &mut s,
                "sheet.manage_rules",
                json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","gap":"0.5 mm","active":true}),
            );
            base(&mut s, 120.0, 90.0);
            run(&mut s, "sheet.flange", json!({"edges":[[60,0,2]],"height":"30 mm","angle":"90 deg"}));
            // The first flange's end at x = 120, halfway up its leg (from R + T = 3 to 30), on its
            // inside face (y = T).
            let side = Vec3::new(120.0, 2.0, 16.5);
            let mut edges = vec![json!([120, 45, 2]), json!([side.x, side.y, side.z])];
            if reverse {
                edges.reverse();
            }
            let before = s.doc.to_json();
            run(
                &mut s,
                "sheet.flange",
                json!({"edges":edges,"height":"20 mm","angle":"90 deg","position":"inside","corner_relief_shape":shape,"corner_relief":"4 mm"}),
            );
            assert!(no_errors_or_warnings(&s), "{shape}, reverse={reverse}: {:?}", s.model.results);
            let formed = volume(&mut s);
            let pattern = flat(&mut s);
            // Three bends meet at the base's corner (120, 0): the wall's (on the base's edge y = 0)
            // and the two new ones (on the base's edge x = 120 and on the wall's end). Their zones,
            // BA = (π/2)(R + K·T) = π wide outside the tangent lines R + T = 3 in from the edges,
            // end notched there, and the two new flanges, in one plane, are parted by the rule's
            // gap on the line halving their corner. So the corner lies open to that slit in the
            // flat, and the relief is cut from its open notch: no cut-out (the flat-first sheet
            // kept material all round it, a slot of its own). It is centered where the zones'
            // center lines cross, c = 3 − π/2 in from the edges y = 0 and x = 120 (the two new
            // bends' center lines are one line in the flat): a round of radius 2 about
            // (120 − c, c), or a square of side 4 along the bends, whose corners toward the base and
            // the wall lie in them, at (120 − c − 2, c + 2) and (120 − c − 2, c − 2).
            assert_eq!(pattern["cutouts"].as_array().map(Vec::len), Some(0), "{pattern}");
            let c = 3.0 - FRAC_PI_2;
            let (arcs, ends) = relief_drawing(&mut s);
            let at = |p: &cad_values::Vec2, x: f64, y: f64| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6;
            if shape == "round" {
                assert!(arcs.len() == 1 && at(&arcs[0].0, 120.0 - c, c) && (arcs[0].1 - 2.0).abs() < 1e-6, "{shape}, reverse={reverse}: {arcs:?}");
            } else {
                assert!(arcs.is_empty(), "{shape}, reverse={reverse}: {arcs:?}");
                for y in [c + 2.0, c - 2.0] {
                    assert!(ends.iter().any(|p| at(p, 120.0 - c - 2.0, y)), "{shape}, reverse={reverse}: no corner at y = {y}: {ends:?}");
                }
            }
            let body = &s.model.state().bodies[0].body;
            assert!(body.validity().is_empty() && body.shell_count() == 1);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before);
            run(&mut s, "edit.redo", json!({}));
            assert!((volume(&mut s) - formed).abs() < 1e-6);
            for command in ["sheet.unfold", "sheet.refold"] {
                run(&mut s, command, json!({}));
                assert!((volume(&mut s) - formed).abs() < formed * 1e-3);
            }
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert!(no_errors_or_warnings(&reopened), "{:?}", reopened.model.results);
            assert!((volume(&mut reopened) - formed).abs() < 1e-6);
            assert_eq!(flat(&mut reopened), pattern);
            let dxf = run(&mut reopened, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_owned();
            assert!(!solidcraft_io::read_dxf(&dxf).unwrap().is_empty());
        }
    }
}

#[test]
fn two_arc_sheet_cut_does_not_depend_on_the_sketch_plane_origin() {
    for offset in [0.0, 300.0, 1000.0, 10000.0, -10000.0] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name":"R1","thickness":"1.5 mm","bend_radius":"2 mm","k_factor":0.5,"active":true}));
        base(&mut s, 200.0, 100.0);
        run(&mut s, "sketch.create", json!({"plane":{"origin":[offset,offset,0],"x_dir":[1,0,0],"y_dir":[0,1,0]},"name":"Hole"}));
        for y in [55.0, 45.0] {
            let (start, end) = if y > 50.0 { (55.0, 45.0) } else { (45.0, 55.0) };
            run(
                &mut s,
                "sketch.arc.three_point",
                json!({"start":[start-offset,50.0-offset],"through":[50.0-offset,y-offset],"end":[end-offset,50.0-offset]}),
            );
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"Hole","profiles":"all","distance":"6 mm","direction":"symmetric","operation":"cut"}));
        let expected = (200.0 * 100.0 - PI * 25.0) * 1.5;
        assert!((volume(&mut s) - expected).abs() < 1e-5, "origin {offset}");
        let pattern = flat(&mut s);
        assert_eq!(pattern["cutouts"].as_array().map(Vec::len), Some(1));
        let body = &s.model.state().bodies[0].body;
        assert_eq!(body.classify_point(cad_values::Vec3::new(50.0, 50.0, 0.75)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(60.0, 50.0, 0.75)).unwrap(), solidcraft_kernel::PointClass::Inside);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((volume(&mut reopened) - expected).abs() < 1e-5);
        assert_eq!(flat(&mut reopened), pattern);
    }
}

#[test]
fn shallow_sheet_pocket_preserves_material_depth_export_undo_and_reopen() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Pocket", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Pocket","distance":1,"operation":"cut"}));
    assert!((volume(&mut s) - 14900.0).abs() < 1e-6);
    let f = flat(&mut s);
    assert_eq!(f["cutouts"], json!([]));
    assert_eq!(f["pockets"][0]["side"], "bottom");
    assert_eq!(f["pockets"][0]["depth_mm"], 1.0);
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
    assert!(dxf_has_layer(&dxf, "POCKET_BOTTOM_Z0.000000_TO_1.000000_MM"));
    assert_eq!(solidcraft_io::read_dxf(&dxf).unwrap().len(), 8);
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - 15000.0).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    for command in ["sheet.unfold", "sheet.refold"] {
        run(&mut s, command, json!({}));
        assert!((volume(&mut s) - 14900.0).abs() < 1e-6);
        let state = s.model.state();
        let body = &state.bodies[0].body;
        assert_eq!(body.classify_point(cad_values::Vec3::new(25.0, 25.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(25.0, 25.0, 1.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&mut reopened) - 14900.0).abs() < 1e-6);
    assert_eq!(flat(&mut reopened)["pockets"], f["pockets"]);
}

#[test]
fn planar_sheet_intersection_retains_exact_outline_and_islands() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Retain", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Retain","through_all":true,"direction":"symmetric","operation":"intersect"}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({}));
        }
        assert!((volume(&mut s) - 250.0).abs() < 1e-6);
        assert_eq!(flat(&mut s)["flat_size_mm"], json!([10.0, 10.0, 2.5]));
    }
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
    assert_eq!(solidcraft_io::read_dxf(&dxf).unwrap().len(), 4);
    let mut imported = Session::default();
    run(&mut imported, "sketch.insert_dxf", json!({"name":"Retained","text":dxf}));
    run(&mut imported, "sketch.finish", json!({}));
    run(&mut imported, "solid.extrude", json!({"sketch":"Retained","distance":2.5}));
    assert!((volume(&mut imported) - 250.0).abs() < 1e-6);
    // An annular retained region keeps its central hole, with no first-solid shortcut.
    let mut annulus = Session::default();
    base(&mut annulus, 100.0, 60.0);
    run(&mut annulus, "sketch.create", json!({"plane":"XY","name":"Ring"}));
    run(&mut annulus, "sketch.circle.center", json!({"center":[50,30],"radius":10}));
    run(&mut annulus, "sketch.circle.center", json!({"center":[50,30],"radius":5}));
    run(&mut annulus, "sketch.finish", json!({}));
    run(
        &mut annulus,
        "solid.extrude",
        json!({"sketch":"Ring","profiles":[{"point":[57,30]}],"through_all":true,"direction":"symmetric","operation":"intersect"}),
    );
    run(&mut annulus, "sheet.unfold", json!({}));
    let area: f64 = annulus.model.state().surface_sheets[0].shown().regions.iter().map(|r| r.area()).sum();
    assert!((area - PI * 75.0).abs() < 1e-8, "exact retained area: {area}");
    // inspect.measure integrates a tessellation; exact arc area is checked above.
    let measured = volume(&mut annulus);
    assert!((measured - PI * 75.0 * 2.5).abs() < 0.1, "measured={measured}");
    assert_eq!(flat(&mut annulus)["cutouts"].as_array().unwrap().len(), 1);
}

#[test]
fn overlapping_opposite_side_pockets_become_true_through_material() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Bottom", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Bottom","distance":1.5,"operation":"cut"}));
    rectangle_tool(&mut s, "Top", [25.0, 20.0], [35.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Top","start_offset":2.5,"direction":"negative","distance":1.5,"operation":"cut"}));
    let expected = 15000.0 - 100.0 * 1.5 * 2.0 + 50.0 * 0.5;
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({}));
        }
        assert!((volume(&mut s) - expected).abs() < 1e-6);
        assert_eq!(flat(&mut s)["cutouts"].as_array().unwrap().len(), 1);
        assert_eq!(flat(&mut s)["pockets"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn pockets_survive_forming_away_from_bends_and_refuse_bend_overlap_atomically() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Pocket", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Pocket","distance":1,"operation":"cut"}));
    run(&mut s, "sheet.flange", json!({"edges":[[50,0,2.5]],"height":20}));
    assert!((volume(&mut s) - (18972.62196081845 - 100.0)).abs() < 0.2);
    run(&mut s, "sheet.unfold", json!({}));
    let unfolded = volume(&mut s);
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - (18972.62196081845 - 100.0)).abs() < 0.2);
    assert!(unfolded > 14900.0);
    let mut cross = Session::default();
    base(&mut cross, 100.0, 60.0);
    rectangle_tool(&mut cross, "Pocket", [45.0, 20.0], [55.0, 30.0]);
    run(&mut cross, "solid.extrude", json!({"sketch":"Pocket","distance":1,"operation":"cut"}));
    let before = cross.doc.to_json();
    let undo = cross.undo.len();
    let error = cross.execute("sheet.fold", &json!({"points":[[50,0,2.5],[50,60,2.5]]})).unwrap_err().to_string();
    assert!(error.contains("pocket") && error.contains("bend"), "{error}");
    assert_eq!(cross.doc.to_json(), before);
    assert_eq!(cross.undo.len(), undo);
    assert!((volume(&mut cross) - 14900.0).abs() < 1e-6);
}

#[test]
fn unsupported_sheet_machining_is_atomic_but_true_no_change_is_allowed() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Taper", [20.0, 20.0], [30.0, 30.0]);
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let error = s.execute("solid.extrude", &json!({"sketch":"Taper","distance":1,"operation":"cut","taper":"5 deg"})).unwrap_err().to_string();
    assert!(error.contains("sheet") && error.contains("read back"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
    rectangle_tool(&mut s, "Outside", [120.0, 20.0], [130.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Outside","distance":1,"operation":"cut","taper":"5 deg"}));
    assert!((volume(&mut s) - 15000.0).abs() < 1e-6);
    rectangle_tool(&mut s, "All", [-20.0, -20.0], [120.0, 80.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"All","through_all":true,"direction":"symmetric","operation":"intersect"}));
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - 15000.0).abs() < 1e-6);
}

/// The same 5° tapered cut as above, run through the plate instead of stopping in it: its walls
/// run from face to face, and the sheet cuts it as its shadow, square through as a shop cuts it.
#[test]
fn a_tapered_cut_through_the_sheet_is_cut_as_its_shadow() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Taper", [20.0, 20.0], [30.0, 30.0]);
    // The sketch lies on the plate's face at z = 0 (the plate runs up to z = 2.5), and the cut runs
    // up 5 mm, out through the top face. A positive taper grows the profile as it goes, so the
    // section widens across the plate, from the sketch's 10 x 10 at z = 0 to 10 + 2 · 2.5 · tan 5°
    // square at z = 2.5. The shadow is that widest section taken through the thickness:
    // 15000 − 2.5 · (10 + 5 tan 5°)² = 15000 − 272.351 = 14727.649.
    run(&mut s, "solid.extrude", json!({"sketch":"Taper","distance":5,"operation":"cut","taper":"5 deg"}));
    let (t, side) = (2.5, 10.0 + 2.0 * 2.5 * 5f64.to_radians().det_tan());
    let want = 100.0 * 60.0 * t - t * side * side;
    assert!((volume(&mut s) - want).abs() < 1e-6, "{} vs {want}", volume(&mut s));
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1));
}

#[test]
fn empty_sheet_intersection_keeps_geometry_and_metadata_together() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Outside", [120.0, 20.0], [130.0, 30.0]);
    let before = s.doc.to_json();
    let result = s.execute("solid.extrude", &json!({"sketch":"Outside","through_all":true,"direction":"symmetric","operation":"intersect"}));
    assert!(result.as_ref().err().is_some_and(|e| e.to_string().contains("the intersection is empty")), "{result:?}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.model.state().bodies.len(), 1);
    assert_eq!(s.model.state().surface_sheets.len(), 1);
    assert!((volume(&mut s) - 15000.0).abs() < 1e-6);
}

#[test]
fn intersect_preserves_both_material_regions_of_a_logical_ring_sheet() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Ring"}));
    for radius in [10.0, 5.0] {
        run(&mut s, "sketch.circle.center", json!({"center":[50,30],"radius":radius}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch":"Ring","profiles":[{"point":[57,30]}],"through_all":true,"direction":"symmetric","operation":"cut"}),
    );
    rectangle_tool(&mut s, "Crop", [35.0, 15.0], [65.0, 45.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Crop","through_all":true,"direction":"symmetric","operation":"intersect"}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({}));
        }
        let state = s.model.state();
        let regions = state.surface_sheets[0].shown().regions;
        assert_eq!(regions.len(), 2);
        let area: f64 = regions.iter().map(|r| r.area()).sum();
        assert!((area - (900.0 - PI * 75.0)).abs() < 1e-8, "area={area}");
        let body = &state.bodies[0].body;
        assert_eq!(body.classify_point(cad_values::Vec3::new(50.0, 30.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(57.0, 30.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(64.0, 30.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(70.0, 30.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert!((volume(&mut s) - (900.0 - PI * 75.0) * 2.5).abs() < 0.2);
    }
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
    assert_eq!(solidcraft_io::read_dxf(&dxf).unwrap().len(), 6);
}

#[test]
fn machining_a_folded_parallel_panel_preserves_its_pocket_on_unfold() {
    use cad_values::Vec3;
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges":[[50,0,2.5]],"height":20}));
    // On the flange's outside face (y = 0), in the middle of its leg, its normal into the flange.
    run(&mut s, "sketch.create", json!({"name":"PanelPocket","plane":{"origin":[50.0, 0.0, 12.5],"x_dir":[1,0,0],"y_dir":[0,0,-1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2.0,-2.0],"p1":[2.0,2.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"PanelPocket","distance":1,"operation":"cut"}));
    assert!((volume(&mut s) - (18972.62196081845 - 16.0)).abs() < 0.2);
    run(&mut s, "sheet.unfold", json!({}));
    // The pocket in the flat, where the flat pattern has it.
    let pocket = flat(&mut s)["pockets"][0]["outline"].as_array().cloned().unwrap_or_default();
    let n = pocket.len().max(1) as f64;
    let c =
        pocket.iter().fold(cad_values::Vec2::ZERO, |sum, p| sum + cad_values::Vec2::new(p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)))
            / n;
    let state = s.model.state();
    let body = &state.bodies[0].body;
    assert_eq!(body.classify_point(Vec3::new(c.x, c.y, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
    assert_eq!(body.classify_point(Vec3::new(c.x, c.y, 1.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
    assert_eq!(flat(&mut s)["pockets"][0]["depth_mm"], 1.0);
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - (18972.62196081845 - 16.0)).abs() < 0.2);
}

#[test]
fn flipped_sheet_pocket_keeps_depth_in_the_local_thickness_direction() {
    let mut s = Session::default();
    rectangle_tool(&mut s, "Base", [0.0, 0.0], [100.0, 60.0]);
    run(&mut s, "sheet.flange", json!({"sketch":"Base","flip":true}));
    rectangle_tool(&mut s, "Pocket", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Pocket","distance":1,"direction":"negative","operation":"cut"}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({}));
        }
        assert!((volume(&mut s) - 14900.0).abs() < 1e-6);
        let state = s.model.state();
        assert_eq!(state.bodies[0].body.classify_point(cad_values::Vec3::new(25.0, 25.0, -0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(state.bodies[0].body.classify_point(cad_values::Vec3::new(25.0, 25.0, -1.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
    }
}

#[test]
fn multiple_profile_intersect_keeps_tool_union_for_solids_and_sheet_groups() {
    for sheet in [false, true] {
        let mut s = Session::default();
        if sheet {
            base(&mut s, 100.0, 60.0);
        } else {
            run(&mut s, "solid.box", json!({"length":100,"width":60,"height":2.5,"body_name":"Blank"}));
        }
        let target = s.model.state().bodies[0].name.clone();
        run(&mut s, "solid.box", json!({"corner":[200,0,0],"length":10,"width":10,"height":10,"body_name":"Control"}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"TwoIslands"}));
        for x in [20.0, 60.0] {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[x,20],"p1":[x+10.0,30]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"TwoIslands","operation":"intersect","distance":3,"targets":[target]}));
        assert!((volume(&mut s) - 1500.0).abs() < 1e-6);
        if sheet {
            for command in ["sheet.unfold", "sheet.refold"] {
                run(&mut s, command, json!({"body":target}));
                assert!((volume(&mut s) - 1500.0).abs() < 1e-6);
                assert_eq!(flat(&mut s)["outline"].as_array().unwrap().len(), 2);
            }
        }
        let state = s.model.state();
        for x in [25.0, 65.0] {
            assert!(
                state
                    .bodies
                    .iter()
                    .any(|b| b.body.classify_point(cad_values::Vec3::new(x, 25.0, 1.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
            );
        }
        assert!(
            !state
                .bodies
                .iter()
                .any(|b| b.body.classify_point(cad_values::Vec3::new(50.0, 25.0, 1.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
        );
        assert!(state.bodies.iter().any(|b| b.name == "Control"
            && b.body.classify_point(cad_values::Vec3::new(205.0, 5.0, 5.0)).unwrap() == solidcraft_kernel::PointClass::Inside));
    }
}

#[test]
fn deleting_sheet_material_prunes_cosmetic_threads_and_undo_restores_them() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"ThreadPlate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,60]}));
    run(&mut s, "sketch.circle.center", json!({"center":[50,30],"radius":5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"ThreadPlate","profiles":[{"point":[10,10]}]}));
    run(&mut s, "solid.thread", json!({"face":[55,30,1],"designation":"M10"}));
    assert_eq!(s.model.state().threads.len(), 1);
    rectangle_tool(&mut s, "All", [-10.0, -10.0], [110.0, 70.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"All","through_all":true,"direction":"symmetric","operation":"cut"}));
    assert!(s.model.state().bodies.is_empty());
    assert!(s.model.state().surface_sheets.is_empty());
    assert!(s.model.state().threads.is_empty());
    assert!(solidcraft_doc::world_state(&s.doc, &s.model.state()).unwrap().threads.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.state().threads.len(), 1);
}

#[test]
fn sheet_pocket_transfer_keeps_local_depth_world_pose_and_history() {
    use cad_values::Vec3;
    fn check(s: &Session, name: &str, owner: u64, local_origin: Vec3, local_y: Vec3, transferred: bool) {
        let state = s.model.state();
        let mb = state.body(name).unwrap();
        assert_eq!(mb.component, owner);
        assert_eq!(mb.transferred, transferred);
        let sh = state.surface_sheets.iter().find(|sh| sh.body == name).unwrap();
        let (origin, x, y) = base_frame(sh);
        assert!(origin.dist(local_origin) < 1e-8, "{origin:?}");
        assert!(x.dist(Vec3::X) < 1e-8);
        assert!(y.dist(local_y) < 1e-8);
        assert_eq!(sh.pockets.len(), 1);
        assert_eq!((sh.pockets[0].z0, sh.pockets[0].z1), (0.0, 1.0));
        let normal = x.cross(y);
        let cut = origin + x * 25.0 + y * 25.0 + normal * 0.5;
        let floor = origin + x * 25.0 + y * 25.0 + normal * 1.5;
        assert_eq!(mb.body.classify_point(cut).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(mb.body.classify_point(floor).unwrap(), solidcraft_kernel::PointClass::Inside);
        let world = s.world_state().unwrap();
        let body = &world.body(name).unwrap().body;
        let bounds = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().bounds();
        assert!(bounds.min.dist(Vec3::ZERO) < 1e-6, "{bounds:?}");
        assert!(bounds.max.dist(Vec3::new(100.0, 60.0, 2.5)) < 1e-6, "{bounds:?}");
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 1.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert!((solidcraft_kernel::measure(body).unwrap().volume - 14900.0).abs() < 1e-6);
    }
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Pocket", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Pocket","distance":1,"operation":"cut"}));
    let name = s.model.state().surface_sheets[0].body.clone();
    check(&s, &name, 0, Vec3::ZERO, Vec3::Y, false);
    let destination = run(&mut s, "component.create", json!({"name":"Machined","parent":0,"grounded":false}));
    let component = destination["component"].as_u64().unwrap();
    let occurrence = destination["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,20,10],"axis":[1,0,0],"angle":"90 deg","capture":true}));
    run(&mut s, "component.move_bodies", json!({"component":component,"bodies":[name]}));
    assert!(!s.doc.body_offsets.contains_key(&name), "recorded transfer must not leave a legacy placement offset");
    let origin = Vec3::new(-30.0, -10.0, 20.0);
    let y = Vec3::new(0.0, 0.0, -1.0);
    check(&s, &name, component, origin, y, true);
    run(&mut s, "edit.undo", json!({}));
    check(&s, &name, 0, Vec3::ZERO, Vec3::Y, false);
    run(&mut s, "edit.redo", json!({}));
    check(&s, &name, component, origin, y, true);
    run(&mut s, "component.activate", json!({"component":component}));
    for command in ["sheet.unfold", "sheet.refold"] {
        run(&mut s, command, json!({"body":name}));
        check(&s, &name, component, origin, y, true);
        let f = run(&mut s, "sheet.flat_pattern", json!({"body":name}));
        assert_eq!(f["pockets"][0]["side"], "bottom");
        assert_eq!(f["pockets"][0]["depth_mm"], 1.0);
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, &name, component, origin, y, true);
    run(&mut reopened, "component.activate", json!({"component":component}));
    run(&mut reopened, "sheet.unfold", json!({"body":name}));
    check(&reopened, &name, component, origin, y, true);
}

#[test]
fn base_and_edge_flange_follow_the_k_factor() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    assert!(rel(volume(&mut s), 15000.0) < 1e-9);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    // Oracle 68: flat = 60 − 5 + (π/2)(2.5 + 0.44·2.5) + 20 − 5.
    let want = 60.0 - 5.0 + FRAC_PI_2 * (2.5 + 0.44 * 2.5) + 15.0;
    let f = flat(&mut s);
    assert!((f["flat_size_mm"][1].as_f64().unwrap_or(0.0) - want).abs() < 1e-6, "{f}");
    assert_eq!(f["bends"][0]["direction"], "up");
    assert!(rel(volume(&mut s), 18972.622) < 1e-4, "{}", volume(&mut s));
    // An L run 100 along X: eight faces round its section and its two ends.
    let m = run(&mut s, "inspect.measure", json!({}));
    // The coplanar end pieces count together, while the raw sewn faces stay available.
    assert_eq!(m["total"]["faces"], 10, "{m}");
    assert_eq!(m["bodies"][0]["kernel"]["faces"], 14, "{m}");
    // The angle is a parameter: 45° (oracle 70 uses height 15).
    let names = s.doc.features.last().map(|f| f.param_names.clone()).unwrap_or_default();
    run(&mut s, "parameters.change", json!({"name": names[0], "expression": "15"}));
    run(&mut s, "parameters.change", json!({"name": names[1], "expression": "45 deg"}));
    assert!(rel(volume(&mut s), 18450.777) < 1e-4, "{}", volume(&mut s));
    assert!((flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(0.0) - 73.685298).abs() < 1e-5);
    // DXF: outline and an up bend line.
    let d = run(&mut s, "sheet.export_dxf", json!({}));
    let text = d["dxf"].as_str().unwrap_or_default();
    let file = solidcraft_io::read_dxf_file(text).unwrap();
    assert!(file.layers().iter().any(|layer| layer.name() == "BEND_UP") && file.layers().iter().any(|layer| layer.name() == "OUTLINE"), "{text}");
    assert!(s.execute("sheet.flange", &json!({"edges": [[50, 30, 40]], "height": 20})).is_err(), "not on an edge");
}

#[test]
fn rules_are_parameters() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "Thick", "expression": "1.5 mm"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Custom", "thickness": "Thick", "k_factor": 0.33, "bend_radius": "3 mm"}));
    base(&mut s, 80.0, 50.0);
    run(&mut s, "sheet.flange", json!({"edges": [[40, 50, 1.5], [40, 0, 1.5]], "height": 20}));
    // Oracle 71: 50 − 9 + 2·(π/2)(3 + 0.495) + 2·15.5 = 82.980.
    let want = 50.0 - 2.0 * 4.5 + 2.0 * FRAC_PI_2 * (3.0 + 0.33 * 1.5) + 2.0 * 15.5;
    assert!((flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(0.0) - want).abs() < 1e-6);
    assert!(rel(volume(&mut s), 10053.717) < 1e-4, "{}", volume(&mut s));
    // Thicker: everything follows.
    run(&mut s, "parameters.change", json!({"name": "Thick", "expression": "2 mm"}));
    let want = 50.0 - 2.0 * 5.0 + 2.0 * FRAC_PI_2 * (3.0 + 0.33 * 2.0) + 2.0 * 15.0;
    assert!((flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(0.0) - want).abs() < 1e-6);
    let l = run(&mut s, "sheet.rules", json!({}));
    assert_eq!(l["active"], "Custom", "{l}");
    assert!(s.execute("sheet.manage_rules", &json!({"name": "Bad", "k_factor": 3})).is_err());
}

/// A rule reads a bare number beside a parameter or `Thickness` in the design's unit, as a
/// feature does (#9015): in an inch design with `w` at 0.2 in, `w - 0.15` is a 0.05 in (1.27 mm)
/// sheet, not 5.08 mm less 0.15 mm, and `Thickness + 0.01` adds 0.01 in.
#[test]
fn a_rule_reads_a_bare_number_beside_a_parameter_in_the_designs_unit() {
    let built = |thickness: &str, bend_radius: &str| {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
        let reply = run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": thickness, "bend_radius": bend_radius, "active": true}));
        base(&mut s, 100.0, 60.0);
        let values = (reply["values"]["thickness"].as_f64().unwrap_or(f64::NAN), reply["values"]["bend_radius"].as_f64().unwrap_or(f64::NAN));
        (values, volume(&mut s))
    };
    let ((thickness, bend_radius), v) = built("w - 0.15", "Thickness + 0.01");
    assert!((thickness - 1.27).abs() < 1e-9 && (bend_radius - 1.524).abs() < 1e-9, "{thickness} mm thick, bend radius {bend_radius} mm");
    assert!(rel(v, 100.0 * 60.0 * 1.27) < 1e-9, "a 100 x 60 mm sheet 1.27 mm thick, not {v} mm³");
    let ((explicit, explicit_radius), _) = built("0.05 in", "Thickness + 0.01 in");
    assert!((explicit - thickness).abs() < 1e-9 && (explicit_radius - bend_radius).abs() < 1e-9, "{explicit} {explicit_radius}");
}

/// An inch design with a parameter `w` of 0.2 in and the active rule's thickness `w - 0.15`:
/// typed in this build, a 0.05 in (1.27 mm) sheet.
fn inch_rule(s: &mut Session) {
    run(s, "document.units", json!({"units": "in"}));
    run(s, "parameters.add", json!({"name": "w", "expression": "0.2 in"}));
    run(s, "sheet.manage_rules", json!({"name": "R", "thickness": "w - 0.15", "active": true}));
}

/// A rule saved before rules kept the unit they were typed in read `w - 0.15` as 0.15 mm less
/// than `w`, whatever the design's unit: an inch design saved then keeps its 4.93 mm sheet when
/// it opens, instead of turning into a 1.27 mm one.
#[test]
fn an_inch_design_saved_before_rules_kept_their_unit_keeps_its_sheet_thickness() {
    let mut s = Session::default();
    inch_rule(&mut s);
    base(&mut s, 100.0, 60.0);
    assert!(rel(volume(&mut s), 100.0 * 60.0 * 1.27) < 1e-9, "{}", volume(&mut s));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let rules = saved["sheet"]["rules"].as_array_mut().unwrap();
    assert_eq!(rules.len(), 1);
    for rule in rules {
        rule.as_object_mut().unwrap().remove("units");
    }
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert!(rel(volume(&mut old), 100.0 * 60.0 * (5.08 - 0.15)) < 1e-9, "{}", volume(&mut old));
}

/// The Sheet Metal Rules dialog sends every field on OK, typed or not. An OK that changes only the
/// material restates `w - 0.15` as it was, so the 0.62 inch design's 4.93 mm sheet stays 4.93 mm.
#[test]
fn restating_an_old_rules_fields_while_changing_its_material_keeps_its_sheet_thickness() {
    let mut s = Session::default();
    inch_rule(&mut s);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for rule in saved["sheet"]["rules"].as_array_mut().unwrap() {
        rule.as_object_mut().unwrap().remove("units");
    }
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    base(&mut old, 100.0, 60.0);
    assert!(rel(volume(&mut old), 100.0 * 60.0 * (5.08 - 0.15)) < 1e-9, "{}", volume(&mut old));
    let mut p = serde_json::Map::new();
    p.insert("name".into(), json!("R"));
    for (k, text, _) in old.doc.sheet_rule(Some("R")).fields() {
        if !text.is_empty() {
            p.insert(k.into(), json!(text));
        }
    }
    p.insert("material".into(), json!("Aluminium"));
    run(&mut old, "sheet.manage_rules", Value::Object(p));
    assert_eq!(old.doc.sheet_rule(Some("R")).material, "Aluminium");
    assert!(old.doc.sheet_rule(Some("R")).units.is_empty(), "{:?}", old.doc.sheet_rule(Some("R")).units);
    assert!(rel(volume(&mut old), 100.0 * 60.0 * (5.08 - 0.15)) < 1e-9, "{}", volume(&mut old));
}

/// Switching an inch design to millimetres keeps what its rule makes: `w - 0.15` stays a
/// 0.05 in (1.27 mm) sheet, and the rule's text is not changed.
#[test]
fn a_units_switch_keeps_what_a_sheet_rule_makes() {
    let mut s = Session::default();
    inch_rule(&mut s);
    base(&mut s, 100.0, 60.0);
    run(&mut s, "document.units", json!({"units": "mm"}));
    assert!(rel(volume(&mut s), 100.0 * 60.0 * 1.27) < 1e-9, "{}", volume(&mut s));
    assert_eq!(s.doc.sheet_rule(Some("R")).thickness, "w - 0.15");
}

/// A sheet metal part pasted from an inch design into a millimetre one keeps its thickness: its
/// rule comes along reading `w - 0.15` in inches, as where it was typed.
#[test]
fn a_sheet_part_pasted_into_a_design_in_other_units_keeps_its_thickness() {
    let mut source = Session::default();
    inch_rule(&mut source);
    let made = run(&mut source, "component.create", json!({"name": "Part"}));
    let (part, occurrence) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut source, "component.activate", json!({"component": part}));
    base(&mut source, 100.0, 60.0);
    assert!(rel(volume(&mut source), 100.0 * 60.0 * 1.27) < 1e-9, "{}", volume(&mut source));
    let copy = crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occurrence]]).unwrap();
    let mut s = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Default::default() };
    run(&mut s, "component.paste_from_design", json!({}));
    assert!(rel(volume(&mut s), 100.0 * 60.0 * 1.27) < 1e-9, "{}", volume(&mut s));
}

/// The Sheet Metal Rules dialog's OK after typing `bend_radius`: every field as it is, but that one.
fn retype_bend_radius(s: &mut Session, typed: &str) {
    let mut p = serde_json::Map::new();
    p.insert("name".into(), json!("R"));
    for (k, text, _) in s.doc.sheet_rule(Some("R")).fields() {
        if !text.is_empty() {
            p.insert(k.into(), json!(text));
        }
    }
    p.insert("bend_radius".into(), json!(typed));
    run(s, "sheet.manage_rules", Value::Object(p));
}

/// What is typed into a rule reads in the design's unit, even when the rule was typed in another
/// one: after an inch design turns to millimetres, `Thickness + 1` is a 2.27 mm radius. The
/// thickness `w - 0.15` still reads its inches, now written.
#[test]
fn what_is_typed_into_a_rule_after_a_units_switch_reads_in_the_new_unit() {
    let mut s = Session::default();
    inch_rule(&mut s);
    base(&mut s, 100.0, 60.0);
    run(&mut s, "document.units", json!({"units": "mm"}));
    retype_bend_radius(&mut s, "Thickness + 1");
    let rule = s.doc.sheet_rule(Some("R"));
    assert_eq!((rule.thickness.as_str(), rule.units.as_str()), ("w - 0.15 in", ""));
    let (vals, _) = s.doc.param_values();
    let values = s.doc.rule_values(&vals, &rule).unwrap();
    assert!((values.thickness - 1.27).abs() < 1e-9 && (values.bend_radius - 2.27).abs() < 1e-9, "{values:?}");
    assert!(rel(volume(&mut s), 100.0 * 60.0 * 1.27) < 1e-9, "{}", volume(&mut s));
}

/// The same on a rule a paste brought from an inch design into a millimetre one.
#[test]
fn what_is_typed_into_a_pasted_rule_reads_in_the_designs_unit() {
    let mut source = Session::default();
    inch_rule(&mut source);
    let made = run(&mut source, "component.create", json!({"name": "Part"}));
    let (part, occurrence) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut source, "component.activate", json!({"component": part}));
    base(&mut source, 100.0, 60.0);
    let copy = crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occurrence]]).unwrap();
    let mut s = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Default::default() };
    run(&mut s, "component.paste_from_design", json!({}));
    retype_bend_radius(&mut s, "Thickness + 1");
    let rule = s.doc.sheet_rule(Some("R"));
    let (vals, _) = s.doc.param_values();
    let values = s.doc.rule_values(&vals, &rule).unwrap();
    assert!((values.thickness - 1.27).abs() < 1e-9 && (values.bend_radius - 2.27).abs() < 1e-9, "{values:?}");
    assert!(rel(volume(&mut s), 100.0 * 60.0 * 1.27) < 1e-9, "{}", volume(&mut s));
}

/// A field whose bare number can't be given its unit (inside a call) is not read another way in
/// silence: the edit is refused, naming it.
#[test]
fn a_rule_edit_that_would_change_an_untouched_field_is_refused() {
    let mut s = Session::default();
    inch_rule(&mut s);
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "max(w - 0.15, 0.01)"}));
    run(&mut s, "document.units", json!({"units": "mm"}));
    let before = s.doc.sheet_rule(Some("R"));
    let e = s.execute("sheet.manage_rules", &json!({"name": "R", "bend_radius": "Thickness + 1"})).unwrap_err().to_string();
    assert!(e.contains("`thickness`") && e.contains("reads in in"), "{e}");
    assert_eq!(s.doc.sheet_rule(Some("R")), before);
}

/// A refused rule names the value at fault and its range (#9625): a thickness too large is not
/// "not positive", and a negative bend radius is not blamed on the K-factor (or the other way).
#[test]
fn a_refused_rule_names_the_value_at_fault() {
    let mut s = Session::default();
    let refused =
        |s: &mut Session, p: Value| s.execute("sheet.manage_rules", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} was accepted"));
    let e = refused(&mut s, json!({"name": "R", "thickness": 10000}));
    assert!(e.contains("the sheet thickness must be more than 0 and less than 10000 mm") && !e.contains("positive"), "{e}");
    let e = refused(&mut s, json!({"name": "R", "thickness": 0}));
    assert!(e.contains("the sheet thickness must be more than 0 and less than 10000 mm"), "{e}");
    let e = refused(&mut s, json!({"name": "R", "thickness": 2, "bend_radius": -1}));
    assert!(e.contains("the bend radius must not be negative") && !e.contains("K-factor"), "{e}");
    let e = refused(&mut s, json!({"name": "R", "thickness": 2, "k_factor": 3}));
    assert!(e.contains("the K-factor must be between 0 and 1") && !e.contains("bend radius"), "{e}");
    // A bend radius of 0 is refused: no material bends to a knife edge (see
    // `a_bend_radius_of_0_is_refused_wherever_it_is_given`).
    let e = refused(&mut s, json!({"name": "R", "thickness": 2, "bend_radius": 0}));
    assert!(e.contains("the bend radius must be more than 0") && !e.contains("negative"), "{e}");
}

/// A rule a sheet metal feature uses is not deleted: the feature would quietly take another
/// rule's thickness. A feature uses the rule it names, or the active rule when it names none.
/// An 80 x 50 base flange is 80 · 50 · T: 4000 mm³ at 1 mm, 12000 mm³ at 3 mm.
#[test]
fn a_rule_a_sheet_feature_uses_is_not_deleted() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Thin", "thickness": "1 mm"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Thick", "thickness": "3 mm", "active": true}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Spare", "thickness": "2 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "rule": "Thin", "name": "Named"}));
    assert!(rel(volume(&mut s), 4000.0) < 1e-9, "{}", volume(&mut s));
    let refused = |s: &mut Session, name: &str| {
        s.execute("sheet.manage_rules", &json!({"name": name, "delete": true}))
            .err()
            .map(|e| e.to_string())
            .unwrap_or_else(|| panic!("deleting {name} was accepted"))
    };
    // The rule a feature names.
    let e = refused(&mut s, "Thin");
    assert!(e.contains("`Thin`") && e.contains("Named"), "{e}");
    assert!(rel(volume(&mut s), 4000.0) < 1e-9, "the part kept its rule: {}", volume(&mut s));
    // A rule nothing uses is deleted.
    run(&mut s, "sheet.manage_rules", json!({"name": "Spare", "delete": true}));
    // The active rule, which a feature that names no rule follows.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Second"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [180, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Second", "name": "Following"}));
    assert!(rel(volume(&mut s), 16000.0) < 1e-9, "{}", volume(&mut s));
    let e = refused(&mut s, "Thick");
    assert!(e.contains("`Thick`") && e.contains("Following") && !e.contains("Named"), "{e}");
    assert!(rel(volume(&mut s), 16000.0) < 1e-9, "{}", volume(&mut s));
    let listed = run(&mut s, "sheet.rules", json!({}));
    assert_eq!(listed["active"], "Thick", "{listed}");
    // Once no feature uses it, the rule is deleted.
    run(&mut s, "timeline.delete", json!({"feature": "Following"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Thick", "delete": true}));
    let listed = run(&mut s, "sheet.rules", json!({}));
    let names: Vec<&str> = listed["rules"].as_array().into_iter().flatten().filter_map(|r| r["rule"]["name"].as_str()).collect();
    assert_eq!(names, ["Thin"], "{listed}");
}

/// A feature that names the built-in steel rule is built of steel, 2.5 mm thick, in a design that
/// has rules of its own too, whichever of them is active. An 80 x 50 base flange is then
/// 80 · 50 · 2.5 = 10000 mm³; at the design's 1 mm rule it would be 4000 mm³.
#[test]
fn a_feature_naming_the_built_in_steel_rule_is_steel_beside_the_designs_own_rules() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Thin", "thickness": "1 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    let steel = solidcraft_doc::sheet::SheetRule::steel().name;
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "rule": steel}));
    assert!(rel(volume(&mut s), 10000.0) < 1e-9, "{}", volume(&mut s));
    // Another rule made active changes nothing for it.
    run(&mut s, "sheet.manage_rules", json!({"name": "Mid", "thickness": "2 mm", "active": true}));
    assert!(rel(volume(&mut s), 10000.0) < 1e-9, "{}", volume(&mut s));
}

/// A rule made from the standard library (#18304) takes the gauge's thickness and keeps its own
/// working radius; its K-factor is the bend model's estimate at that R/T, said so in the reply.
/// An edge flange's flat is then the closed form: the base and the leg, each short of the outer
/// sharp by R + T, and the bend's allowance (π/2)(R + K·T).
#[test]
fn a_library_material_flattens_by_its_closed_form_bend_allowance() {
    // 5052-H32 14 ga: 0.0641 in at the default rule's R = T, air bent: the soft column's 0.40 for
    // R/T from T to 3T. 6061-T6 14 ga at R = 3T: the same band, so 0.40 again.
    for (material, radius_over_t, radius) in [("Aluminium 5052-H32", 1.0, None), ("Aluminium 6061-T6", 3.0, Some("3 * Thickness"))] {
        let mut s = Session::default();
        let mut p = json!({"name": "Stock", "material": material, "gauge": "14 ga", "active": true});
        if let Some(r) = radius {
            p["bend_radius"] = json!(r);
        }
        let made = run(&mut s, "sheet.manage_rules", p);
        assert_eq!(made["rule"]["material"], material, "{made}");
        assert_eq!(made["rule"]["k_factor"], "0.40", "{made}");
        let notes = made["notes"].to_string();
        assert!(notes.contains("estimate from the generic air chart") && !notes.contains("minimum"), "{made}");
        let t = 0.0641 * 25.4;
        let r = radius_over_t * t;
        assert!((made["values"]["thickness"].as_f64().unwrap_or(0.0) - t).abs() < 1e-12, "{made}");
        assert!((made["values"]["bend_radius"].as_f64().unwrap_or(0.0) - r).abs() < 1e-12, "{made}");
        base(&mut s, 100.0, 60.0);
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, t]], "height": 20}));
        let want = (60.0 - (r + t)) + FRAC_PI_2 * (r + 0.40 * t) + (20.0 - (r + t));
        let f = flat(&mut s);
        assert!((f["flat_size_mm"][1].as_f64().unwrap_or(0.0) - want).abs() < 1e-6, "{material}: {f}");
        assert!((f["bends"][0]["allowance"].as_f64().unwrap_or(0.0) - FRAC_PI_2 * (r + 0.40 * t)).abs() < 1e-6, "{material}: {f}");
        // The material is saved with the rule, and reads back.
        let saved = s.doc.to_json();
        assert!(saved.contains(&format!("\"material\": \"{material}\"")) || saved.contains(&format!("\"material\":\"{material}\"")), "{saved}");
        let listed = run(&mut s, "sheet.rules", json!({}));
        assert_eq!(listed["rules"][0]["rule"]["material"], material, "{listed}");
    }
}

/// A library pick whose radius is under the material's published minimum says so in the design's length unit: 6061-T6 at
/// 16 ga is 0.0508 in (1.29032 mm) thick with a minimum of twice that, which an inch design says in inches and a
/// millimetre design in millimetres.
#[test]
fn the_note_about_a_radius_under_the_minimum_names_its_lengths_in_the_designs_unit() {
    let note = |units: &str| {
        let mut s = Session::default();
        s.doc_mut().units = units.into();
        let made =
            run(&mut s, "sheet.manage_rules", json!({"name": "AL", "material": "Aluminium 6061-T6", "gauge": "16", "bend_radius": "Thickness"}));
        made["notes"].to_string()
    };
    let mm = note("mm");
    assert!(mm.contains("the bend radius 1.290 mm is under Aluminium 6061-T6's published minimum of 2.581 mm at 1.290 mm thick"), "{mm}");
    let inch = note("in");
    assert!(
        inch.contains("the bend radius 0.0508 in is under Aluminium 6061-T6's published minimum of 0.1016 in at 0.0508 in thick")
            && !inch.contains(" mm"),
        "{inch}"
    );
}

#[test]
fn library_rules_keep_the_values_given_beside_them_and_refuse_what_the_library_lacks() {
    let mut s = Session::default();
    let made = run(&mut s, "sheet.manage_rules", json!({"name": "SS", "material": "stainless steel 304", "gauge": "16", "k_factor": 0.42}));
    assert_eq!(made["rule"]["k_factor"], "0.42", "{made}");
    assert!(made.get("notes").is_none(), "a K-factor given is no estimate: {made}");
    // A metric thickness is picked as a gauge is.
    let metric = run(&mut s, "sheet.manage_rules", json!({"name": "SS2", "material": "Stainless steel 304", "gauge": "2 mm"}));
    assert_eq!(metric["rule"]["thickness"], "2 mm", "{metric}");
    // Bottoming at R = T reads the hard column's 0.48.
    let bottomed =
        run(&mut s, "sheet.manage_rules", json!({"name": "SSB", "material": "Stainless steel 304", "gauge": "16", "bend_method": "bottoming"}));
    assert_eq!(bottomed["rule"]["k_factor"], "0.48", "{bottomed}");
    // 6061-T6 at 1T is under its published minimum (2T at 16 ga): kept, and said.
    let tight = run(&mut s, "sheet.manage_rules", json!({"name": "AL", "material": "Aluminium 6061-T6", "gauge": "16", "bend_radius": "Thickness"}));
    assert_eq!(tight["rule"]["bend_radius"], "Thickness", "{tight}");
    assert!(tight["notes"].to_string().contains("under Aluminium 6061-T6's published minimum of 2.581 mm"), "{tight}");
    assert_eq!(made["rule"]["thickness"], "0.0625 in", "{made}");
    assert_eq!(made["rule"]["material"], "Stainless steel 304", "{made}");
    // A rule that unfolds from a chart's 90° bend deduction goes back to its K-factor when a gauge
    // is picked for it: the chart value was for the thickness it had (#6794). Said in the notes,
    // with the estimate that is now the rule's K-factor (hard column at R = T, air: 0.45).
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "Chart", "thickness": "2 mm", "bend_radius": "Thickness", "unfold_method": "deduction", "unfold_value": "3.5 mm"}),
    );
    let picked = run(&mut s, "sheet.manage_rules", json!({"name": "Chart", "material": "Stainless steel 304", "gauge": "16"}));
    assert_eq!((picked["rule"]["unfold_method"].as_str(), picked["rule"]["unfold_value"].as_str()), (Some("k_factor"), Some("")), "{picked}");
    assert_eq!(picked["rule"]["k_factor"], "0.45", "{picked}");
    let notes = picked["notes"].to_string();
    assert!(notes.contains("now unfolds from its K-factor") && notes.contains("estimate from the generic air chart"), "{picked}");
    // A pick that says how the rule unfolds keeps the chart method, with no K-factor estimate:
    // T 0.0625 in = 1.5875 mm, R = T, BD90 2.7 mm gives BA90 = 4·T − 2.7 = 3.65, K = 3.65/(π/2·T) − 1.
    let kept = run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "Chart", "material": "Stainless steel 304", "gauge": "16", "unfold_method": "deduction", "unfold_value": "2.7 mm"}),
    );
    assert_eq!((kept["rule"]["unfold_method"].as_str(), kept["rule"]["unfold_value"].as_str()), (Some("deduction"), Some("2.7 mm")), "{kept}");
    assert!((kept["values"]["k_factor"].as_f64().unwrap_or(0.0) - (3.65 / (FRAC_PI_2 * 1.5875) - 1.0)).abs() < 1e-12, "{kept}");
    assert!(!kept.to_string().contains("estimate"), "{kept}");
    // A material of one's own is a label.
    let own = run(&mut s, "sheet.manage_rules", json!({"name": "Galv", "material": "Galvanneal", "thickness": "1.6 mm"}));
    assert_eq!(own["rule"]["material"], "Galvanneal", "{own}");
    let refused =
        |s: &mut Session, p: Value| s.execute("sheet.manage_rules", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} was accepted"));
    // 128 characters, counted as characters, not bytes.
    let accented = run(&mut s, "sheet.manage_rules", json!({"name": "Accented", "material": "é".repeat(128), "thickness": "2 mm"}));
    assert_eq!(accented["rule"]["material"], "é".repeat(128));
    let before = s.doc.to_json();
    let e = refused(&mut s, json!({"name": "X", "material": "Copper C110", "gauge": "16", "bend_method": "folding"}));
    assert!(e.contains("air, bottoming or coining"), "{e}");
    let e = refused(&mut s, json!({"name": "X", "gauge": "16"}));
    assert!(e.contains("`gauge` needs `material`"), "{e}");
    let e = refused(&mut s, json!({"name": "X", "material": "Titanium", "gauge": "16"}));
    assert!(e.contains("not in the standard library") && e.contains("Aluminium 5052-H32"), "{e}");
    let e = refused(&mut s, json!({"name": "X", "material": "Stainless steel 304", "gauge": "13"}));
    assert!(e.contains("no gauge `13`") && e.contains("14 ga"), "{e}");
    let e = refused(&mut s, json!({"name": "X", "material": "é".repeat(129)}));
    assert!(e.contains("128 characters"), "{e}");
    let e = refused(&mut s, json!({"name": "X", "material": "a\nb"}));
    assert!(e.contains("one line"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    // A rule without a material saves without the field, as designs did before.
    let mut plain = Session::default();
    run(&mut plain, "sheet.manage_rules", json!({"name": "Plain", "thickness": "2 mm"}));
    assert!(!plain.doc.to_json().contains("\"material\""));
    let lib = run(&mut s, "sheet.rule_library", json!({"material": "copper c110"}));
    let rules = lib["rules"].as_array().cloned().unwrap_or_default();
    // 8 Brown & Sharpe gauges and the 12 metric thicknesses.
    assert_eq!(rules.len(), 8 + 12, "{lib}");
    assert!(rules.iter().all(|r| r["material"] == "Copper C110" && r["sources"].as_array().is_some_and(|s| !s.is_empty())), "{lib}");
    assert!(lib["sources"].as_array().is_some_and(|s| s.len() >= 5), "{lib}");
    assert!(s.execute("sheet.rule_library", &json!({"material": "unobtainium"})).is_err());
}

/// Every bend keeps an inside radius. At 0 the inside fiber would close to nothing (all of its
/// length compressed away), which no press brake or forming tool makes, and the bend could not be
/// built either: its end wall would join a line on one face of the sheet to an arc on the other.
/// So a radius of 0 is refused wherever it is given: in a rule, on a fold, on a flange (an edge
/// or a contour flange), and as a hem's gap (its bend's inside radius is half the gap). Each refusal leaves the design as it was.
#[test]
fn a_bend_radius_of_0_is_refused_wherever_it_is_given() {
    let mut s = Session::default();
    let e = s.execute("sheet.manage_rules", &json!({"name": "Sharp", "thickness": 1.2, "bend_radius": 0})).unwrap_err().to_string();
    assert!(e.contains("the bend radius must be more than 0"), "{e}");
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 1.2, "bend_radius": 1.2, "active": true}));
    base(&mut s, 100.0, 60.0);
    for (command, p) in [
        ("sheet.fold", json!({"points": [[80, 0, 1.2], [80, 60, 1.2]], "fixed": [10, 30, 1.2], "radius": 0})),
        ("sheet.flange", json!({"edges": [[50, 0, 1.2]], "height": 20, "radius": 0})),
        ("sheet.hem", json!({"edges": [[50, 0, 1.2]], "length": 8, "gap": 0})),
    ] {
        let before = s.doc.to_json();
        let e = s.execute(command, &p).unwrap_err().to_string();
        let knife = if command == "sheet.hem" { "the hem gap must be more than 0" } else { "the bend radius must be more than 0" };
        assert!(e.contains(knife) && (command != "sheet.hem" || e.contains("knife edge")), "{command}: {e}");
        assert_eq!(s.doc.to_json(), before, "{command}");
    }
    // A contour flange's own radius as well.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -100, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "name": "Contour"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, -30]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    let contour = json!({"type": "contour", "sketch": "Contour", "curves": ["l1", "l2"], "distance": 20, "radius": 0});
    let e = match s.execute("sheet.flange", &contour) {
        Ok(r) => format!("built: {r}"),
        Err(e) => e.to_string(),
    };
    assert!(e.contains("the bend radius must be more than 0"), "contour: {e}");
    assert_eq!(s.doc.to_json(), before, "contour");
}

/// A negative bend radius on an edge flange or a path flange is refused for what it is, as it is on a fold, a jog
/// and a contour flange, and not as a joint that "turns more than 0 and at most a half turn, round a radius of 0 or
/// more". A radius of 0 keeps its own refusal. Each refusal leaves the design as it was.
#[test]
fn a_negative_bend_radius_on_an_edge_or_path_flange_is_refused_as_negative() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 1.2, "bend_radius": 1.2, "active": true}));
    base(&mut s, 100.0, 60.0);
    let mut path = Session::default();
    path_sketch(&mut path, json!([[0, 10], [-20, 30]]));
    let edge = json!({"edges": [[50, 0, 1.2]], "height": 20});
    let along = json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p1"]});
    let mut wrong = Vec::new();
    for (what, session, command, params) in
        [("an edge flange", &mut s, "sheet.flange", edge), ("a path flange", &mut path, "sheet.path_flange", along)]
    {
        for radius in [json!(-1), json!("-0.001 mm"), json!("-1 mm"), json!(0)] {
            let mut p = params.clone();
            p["radius"] = radius.clone();
            let before = session.doc.to_json();
            let want = if radius == json!(0) { "the bend radius must be more than 0" } else { "the bend radius must not be negative" };
            match session.execute(command, &p) {
                Ok(_) => wrong.push(format!("{what}, radius {radius}: was built")),
                Err(e) => {
                    let says = e.to_string();
                    if !says.contains(want) || says.contains("joint") {
                        wrong.push(format!("{what}, radius {radius}: {says}"));
                    }
                    if session.doc.to_json() != before {
                        wrong.push(format!("{what}, radius {radius}: the design changed"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A bend's angle, radius, gap or setback given as no number or expression (a number past 1e9,
/// `true`, a list) is refused naming it, never read as left out. Before, an angle of 1e10 bent a
/// flange or a fold to the default 90° and a radius of `true` took the rule's. Each refusal leaves
/// the design as it was; left out or blank, the default still applies.
#[test]
fn a_bend_value_that_is_no_number_is_refused_naming_it() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 1.2, "bend_radius": 1.2, "active": true}));
    base(&mut s, 100.0, 60.0);
    let line = json!([[80, 0, 1.2], [80, 60, 1.2]]);
    let cases: [(&str, Value, &[&str]); 3] = [
        (
            "sheet.flange",
            json!({"edges": [[50, 0, 1.2]], "height": 20}),
            &["angle", "radius", "corner_relief", "offset", "start_setback", "end_extension"],
        ),
        ("sheet.fold", json!({"points": line, "fixed": [10, 30, 1.2]}), &["angle", "radius"]),
        ("sheet.hem", json!({"edges": [[50, 0, 1.2]], "length": 8}), &["gap"]),
    ];
    let before = s.doc.to_json();
    let mut wrong = Vec::new();
    for (command, p, keys) in &cases {
        for key in *keys {
            for (given, want) in [
                (json!(1e10), format!("`{key}` must be a number between -1e9 and 1e9")),
                (json!(true), format!("`{key}` must be a number or an expression")),
                (json!([]), format!("`{key}` must be a number or an expression")),
            ] {
                let mut q = p.clone();
                q[*key] = given.clone();
                match s.execute(command, &q) {
                    Ok(_) => wrong.push(format!("{command} {key}={given}: accepted")),
                    Err(e) if !e.to_string().contains(&want) => wrong.push(format!("{command} {key}={given}: {e}")),
                    Err(_) => {}
                }
                assert_eq!(s.doc.to_json(), before, "{command} {key}={given}");
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // Blank, as a dialog's empty field: the default 90° and the rule's radius.
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 1.2]], "height": 20, "angle": "", "radius": " "}));
}

/// A rule value given as no number or expression (a number past 1e9, `true`, a list) is refused
/// naming it, never left out. Before, `thickness: 1e12` made a rule of the default thickness and
/// `bend_radius: true` kept the rule's old radius, both reported as done. Each refusal leaves the
/// design as it was; left out or blank, the value is still kept.
#[test]
fn a_rule_value_that_is_no_number_is_refused_naming_it() {
    let mut s = Session::default();
    let rule = json!({"name": "R", "thickness": 3, "k_factor": 0.3, "bend_radius": 2, "active": true});
    let before = s.doc.to_json();
    let mut wrong = Vec::new();
    for key in ["thickness", "k_factor", "bend_radius", "gap", "relief_width", "relief_depth", "corner_relief", "hem_gap"] {
        for (given, want) in [
            (json!(1e12), format!("`{key}` must be a number between -1e9 and 1e9")),
            (json!(true), format!("`{key}` must be a number or an expression")),
            (json!([]), format!("`{key}` must be a number or an expression")),
        ] {
            let mut q = rule.clone();
            q[key] = given.clone();
            match s.execute("sheet.manage_rules", &q) {
                Ok(_) => wrong.push(format!("new rule {key}={given}: accepted")),
                Err(e) if !e.to_string().contains(&want) => wrong.push(format!("new rule {key}={given}: {e}")),
                Err(_) => {}
            }
            assert_eq!(s.doc.to_json(), before, "{key}={given}");
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // On a rule that exists, the same: the old value is no answer.
    run(&mut s, "sheet.manage_rules", rule);
    let kept = s.doc.to_json();
    let e = s.execute("sheet.manage_rules", &json!({"name": "R", "bend_radius": true})).unwrap_err().to_string();
    assert!(e.contains("`bend_radius` must be a number or an expression"), "{e}");
    assert_eq!(s.doc.to_json(), kept);
    // Blank, as a dialog's empty field, keeps the value.
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "bend_radius": " ", "k_factor": ""}));
    assert_eq!(s.doc.to_json(), kept);
}

/// #9623: `Thickness` in a rule's expressions is the rule's thickness, also when the design has a
/// parameter of that name; the rule's own `thickness` may still use that parameter.
#[test]
fn thickness_in_a_rule_is_the_rules_even_beside_a_parameter_of_that_name() {
    fn build(param: Option<&str>, rule: Value) -> (Value, f64) {
        let mut s = Session::default();
        if let Some(e) = param {
            run(&mut s, "parameters.add", json!({"name": "Thickness", "expression": e}));
        }
        run(&mut s, "sheet.manage_rules", rule);
        base(&mut s, 100.0, 50.0);
        let t = s.model.state().surface_sheets[0].thickness;
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, t], [100, 25, t]], "height": 20}));
        let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failing.is_empty(), "{failing:?}");
        let l = run(&mut s, "sheet.rules", json!({}));
        let values = l["rules"].as_array().and_then(|r| r.iter().find(|r| r["rule"]["name"] == "R")).map(|r| r["values"].clone()).unwrap_or_default();
        (values, volume(&mut s))
    }
    let rule = json!({"name": "R", "thickness": 2, "k_factor": 0.5, "bend_radius": 2, "corner_relief_shape": "round", "active": true});
    let (want, v) = build(None, rule.clone());
    for (k, x) in [("thickness", 2.0), ("gap", 2.0), ("relief_width", 2.0), ("relief_depth", 1.0), ("corner_relief", 8.0), ("bend_radius", 2.0)] {
        assert_eq!(want[k].as_f64(), Some(x), "{k}: {want}");
    }
    // By hand (T 2, R 2, K 0.5, the gap Thickness = 2): the base past both bends' tangent lines,
    // 96 x 46; the bends' zones, BA = 3π/2 wide, 96 and 46 long to the corner's notch; the
    // flanges, 16 past their zones, each closed to T + g/√2 short of the corner; less the round
    // relief 8 across at the corner (see corner_relief_takes_with), 2 thick (K 0.5).
    let ba = 1.5 * PI;
    let short = 2.0 + 2.0 / std::f64::consts::SQRT_2;
    let area = 96.0 * 46.0 + ba * (96.0 + 46.0) + 16.0 * ((100.0 - short) + (50.0 - short))
        - corner_relief_takes_with((2.0, 2.0, 0.5, 2.0), 90.0, true, 8.0);
    assert!(rel(v, area * 2.0) < 1e-4, "{v} vs {}", area * 2.0);
    let (got, w) = build(Some("10 mm"), rule);
    assert_eq!(got, want);
    assert!(rel(w, v) < 1e-9, "{w} against {v}");
    // A bend radius of `Thickness` is the rule's 2 mm, not the parameter's 10.
    let rule = json!({"name": "R", "thickness": 2, "k_factor": 0.5, "bend_radius": "Thickness", "corner_relief_shape": "round", "active": true});
    let (got, w) = build(Some("10 mm"), rule);
    assert_eq!(got, want);
    assert!(rel(w, v) < 1e-9, "{w} against {v}");
    // The rule's thickness itself reads the design's `Thickness`, and the rest follow it.
    let rule =
        json!({"name": "R", "thickness": "Thickness", "k_factor": 0.5, "bend_radius": "Thickness", "corner_relief_shape": "round", "active": true});
    let (got, w) = build(Some("2 mm"), rule);
    assert_eq!(got, want);
    assert!(rel(w, v) < 1e-9, "{w} against {v}");
}

/// A hem closed to a millionth of a millimetre has a volume (#38455): the plate, 80 deep, half a
/// ring from r = gap / 2 to r + t for the bend, and a leg of what is left of the hem's length:
/// 50558.584 mm3 for the first, 52798.584 mm3 and 15128.429 mm3 for the others.
#[test]
fn a_hem_closed_to_a_millionth_of_a_millimetre_is_measured() {
    let gap = 1e-6;
    for (t, bend, width, length) in [(4.0, 6.0, 140.0, 8.0), (4.0, 4.0, 140.0, 12.0), (1.5, 1.5, 100.0, 20.0)] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "S", "thickness": t, "bend_radius": bend, "k_factor": 0.44, "active": true}));
        base(&mut s, width, 80.0);
        run(&mut s, "sheet.hem", json!({"edges": [[width / 2.0, 80, 0]], "length": length, "gap": gap}));
        let r = gap / 2.0;
        let want = width * (80.0 * t + PI / 2.0 * t * (t + 2.0 * r) + (length - r - t) * t);
        let got = exact_volume(&s);
        assert!((got - want).abs() < 1e-3, "{t} thick, {length} long: {got} vs {want}");
    }
}

#[test]
fn contour_flange_hem_and_tray() {
    // Oracle 72.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "name": "Contour"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, -30], [70, -30]], "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Contour", "curves": ["l1", "l2", "l3"], "distance": 50}));
    assert!(rel(volume(&mut s), 12097.622) < 1e-4, "{}", volume(&mut s));
    assert!((flat(&mut s)["flat_size_mm"][0].as_f64().unwrap_or(0.0) - 96.309734).abs() < 1e-5);
    run(
        &mut s,
        "sheet.flange",
        json!({
            "type": "contour",
            "sketch": "Contour",
            "curves": ["l1", "l2", "l3"],
            "distance": 50,
            "radius": "1.5 mm",
            "orientation": "side2",
            "symmetric": true
        }),
    );
    let feature = s.doc.features.last().map(|f| &f.kind);
    assert!(matches!(
        feature,
        Some(crate::doc::FeatureKind::SheetContour { radius: Some(radius), orientation: Some(orientation), symmetric: true, .. })
            if radius == "1.5 mm" && orientation == "side2"
    ));
    // The built sheet's bends take the flange's own radius, not the rule's.
    assert!(
        s.model
            .state()
            .surface_sheets
            .last()
            .is_some_and(|sheet| !sheet.bends.is_empty() && sheet.bends.iter().all(|bend| (bend.radius - 1.5).abs() < 1e-9))
    );
    // Oracle 73: flange, then a flat hem of 8.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    run(&mut s, "sheet.hem", json!({"edges": [[50, 0, 20]], "length": 8}));
    assert!(rel(volume(&mut s), 21332.046) < 1e-4, "{}", volume(&mut s));
    let b = flat(&mut s)["bends"].clone();
    assert!(b.as_array().is_some_and(|a| a.iter().any(|x| (x["angle_deg"].as_f64().unwrap_or(0.0) - 180.0).abs() < 1e-9)), "{b}");
    // A tray: four flanges at once stop at each other's bends.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 2.5], [100, 30, 2.5], [50, 0, 2.5], [0, 30, 2.5]], "height": 25}));
    let f = flat(&mut s);
    // Oracle 69: 100 − 10 + 2·5.655 + 2·20 = 141.310 across.
    assert!((f["flat_size_mm"][0].as_f64().unwrap_or(0.0) - (90.0 + 2.0 * FRAC_PI_2 * 3.6 + 40.0)).abs() < 1e-6, "{f}");
    let v = volume(&mut s);
    // Each flange runs on past its bend toward the corner until the inner corners are the
    // rule's gap apart (diagonally): 5 − (2.5 + 2.5/√2) = 0.732 at each of 8 ends.
    let section = PI / 4.0 * (25.0 - 6.25) + 2.5 * 20.0;
    let ext = 5.0 - (2.5 + 2.5 / std::f64::consts::SQRT_2);
    let want = 90.0 * 50.0 * 2.5 + section * (2.0 * 90.0 + 2.0 * 50.0) + 8.0 * ext * 2.5 * 20.0;
    assert!(rel(v, want) < 1e-4 && rel(v, 29666.234) < 1e-4, "{v} {want}");
}

/// A contour flange of `pts` (in the XZ plane, sketch y running down the world z) with the options
/// of `extra`, under a rule of thickness 2.5 and bend radius 2.5.
fn options_contour_session(pts: &[[f64; 2]], distance: f64, extra: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 2.5, "k_factor": 0.44, "bend_radius": 2.5, "active": true}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "name": "Contour"}));
    let ids: Vec<String> = (1..pts.len()).map(|i| format!("l{i}")).collect();
    run(&mut s, "sketch.line", json!({"points": pts, "ids": ids}));
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"type": "contour", "sketch": "Contour", "curves": ids, "distance": distance});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    let r = run(&mut s, "sheet.flange", p);
    assert!(r.get("error").is_none(), "{r}");
    s
}

/// A contour flange's options (#6790) on a sheet made from surfaces (#6748): the profile lies on
/// the surface's face (`side1`), through the middle (`center`) or on the other face (`side2`) of
/// the 2.5 sheet, so the metal reaches 0, 1.25 or 2.5 the other way from the first line; the
/// distance runs one way across the sketch plane (0 to 50) or, symmetric, each way (-50 to 50);
/// and the bends take the flange's own radius, 1.5, where the rule's is 2.5.
#[test]
fn contour_flange_orientation_thickness_width_direction_and_radius() {
    let pts = [[0.0, 0.0], [40.0, 0.0], [40.0, -30.0]];
    let geometry = |orientation: &str, symmetric: bool| {
        let s = options_contour_session(&pts, 50.0, json!({"radius": "1.5 mm", "orientation": orientation, "symmetric": symmetric}));
        let bends = s.model.state().surface_sheets.last().map(|sheet| sheet.bends.iter().map(|b| b.radius).collect::<Vec<f64>>());
        assert_eq!(bends, Some(vec![1.5]), "{orientation} {symmetric}");
        let mut s = s;
        let b = bbox(&mut s);
        let at = |end: &str, axis: usize| b[end][axis].as_f64().unwrap_or(f64::NAN);
        (at("min", 1), at("max", 1), at("min", 2))
    };
    let side1_min_z = geometry("side1", false).2;
    for (orientation, expected_z) in [("center", -1.25), ("side1", 0.0), ("side2", -2.5)] {
        for (symmetric, expected_y) in [(false, (0.0, 50.0)), (true, (-50.0, 50.0))] {
            let actual = geometry(orientation, symmetric);
            assert!((actual.0 - expected_y.0).abs() < 1e-8 && (actual.1 - expected_y.1).abs() < 1e-8, "{orientation} {symmetric}: {actual:?}");
            assert!((actual.2 - side1_min_z - expected_z).abs() < 1e-8, "{orientation} {symmetric}: {actual:?}");
        }
    }
}

/// A profile with a sharp corner at an arc: a 30 mm line along x, then at a right angle a quarter
/// turn of radius 10 about (20, 0) down to (20, −10), under a rule 2 thick. The arc does not run
/// on into the line, so at every orientation the flange meets the same limit, an arc not tangent
/// to the curve beside it (#15576), named the same way. The orientation adds no refusal of its own.
#[test]
fn contour_flange_orientation_meets_the_same_limit_at_a_sharp_corner_at_an_arc() {
    let h = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    for orientation in ["side1", "center", "side2"] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 2, "k_factor": 0.5, "bend_radius": 2, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sharp"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [30, 0], "end": [20, -10], "through": [20.0 + h, -h], "id": "a1"}));
        run(&mut s, "sketch.finish", json!({}));
        let p = json!({"sketch": "Sharp", "curves": ["l1", "a1"], "distance": 50, "rule": "R", "orientation": orientation});
        let e = s.execute("sheet.flange", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("the arc `a1` is not tangent to the curve beside it"), "{orientation}: {e}");
    }
}

/// The orientation reaches every bend of a chain, not only the first line (#6790): in each bend
/// the sketched profile's corner, the virtual sharp of the reference lines, lies where the
/// surfaces' sharp is moved by the orientation, and the flat material of either panel ends a
/// setback `radius * tan(angle / 2)` from that corner along the reference surface, the radius being
/// the bend's inside radius and, across the sheet from its inner face to the reference, the
/// thickness (`center`: half of it; the reference on the inner face: none, on the outer: all).
#[test]
fn contour_flange_orientation_tracks_all_segments_of_a_bent_chain() {
    use cad_values::Vec3;
    use solidcraft_feature_sheet_metal::JointKind;
    let pts = [[0.0, 0.0], [100.0, 0.0], [200.0, 25.0], [260.0, 110.0]];
    let (t, r) = (2.5, 1.5);
    let world = |p: [f64; 2]| Vec3::new(p[0], 0.0, -p[1]);
    for (orientation, depth) in [("center", t / 2.0), ("side1", 0.0), ("side2", t)] {
        let s = options_contour_session(&pts, 50.0, json!({"radius": "1.5 mm", "orientation": orientation}));
        let Some(sheet) = s.model.state().surface_sheets.last().cloned() else { panic!("no surface sheet") };
        assert_eq!(sheet.sheet.joints.len(), pts.len() - 2, "{orientation}");
        for (i, joint) in sheet.sheet.joints.iter().enumerate() {
            let JointKind::Bend(bend) = &joint.kind else { panic!("{orientation}: joint {i} is no bend") };
            let direction = |k: usize| {
                let v = Vec3::new(pts[k + 1][0] - pts[k][0], 0.0, -(pts[k + 1][1] - pts[k][1]));
                v / v.len()
            };
            let (before, after) = (direction(i), direction(i + 1));
            let angle = before.dot(after).clamp(-1.0, 1.0).det_acos();
            // Material lies on the right of the travel: a turn to the left is away from it.
            let toward = [pts[i + 1][0] - pts[i][0], pts[i + 1][1] - pts[i][1]];
            let onward = [pts[i + 2][0] - pts[i + 1][0], pts[i + 2][1] - pts[i + 1][1]];
            let toward_material = toward[0] * onward[1] - toward[1] * onward[0] < 0.0;
            assert_eq!(bend.toward_material, toward_material, "{orientation}: bend {i}");
            assert!((bend.radius - r).abs() < 1e-9 && (bend.angle - angle).abs() < 1e-9, "{orientation}: bend {i}");
            // The reference surface lies `depth` across from the face of the sheet's surfaces,
            // which is the bend's inner face where it turns away from the material.
            let reach = if toward_material { t - depth } else { depth };
            let setback = (r + reach) * (angle / 2.0).det_tan();
            let corner = world(pts[i + 1]);
            for (anchor, way) in [(joint.a, before * -1.0), (joint.b, after)] {
                let Some(place) = sheet.places.get(anchor.panel).copied().flatten() else { panic!("{orientation}: no place") };
                // The panel's sharp, moved onto the reference surface (its z runs to the material),
                // and the tangent line the flat material ends at, the bend's setback from it.
                let sharp = place.point(anchor.origin.extend(0.0)) + place.z * depth;
                let tangent = sharp + way * bend.setback(t);
                let expected = corner + way * setback;
                assert!(tangent.dist(expected) < 1e-6, "{orientation}, bend {i}: tangent {tangent:?}, expected {expected:?}");
            }
        }
    }
}

/// Main's #15287, on a sheet made from surfaces (#6748): a contour flange takes tangent arcs, and a
/// drawn arc is a rolled panel that keeps its own radius (a modelled cylinder face is a roll, a
/// sharp corner a bend at the rule's radius), so its development is the roll's, with the numbers
/// main gave the bend.
#[test]
fn contour_flange_takes_tangent_arcs_and_develops_their_bends() {
    // A 90° arc after a 30 mm line and before a 20 mm line. The chain turns toward the material,
    // so the arc is the outer surface: radius 10 with the roll's inner radius 10 - 2 = 8.
    // Developed length = 30 + (π/2)(8 + 0.5·2) + 20.
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 2, "k_factor": 0.5, "bend_radius": 2, "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
    let h = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.arc.three_point", json!({"start": [30, 0], "end": [40, -10], "through": [30.0 + h, -10.0 + h], "id": "a1"}));
    run(&mut s, "sketch.line", json!({"points": [[40, -10], [40, -30]], "ids": ["l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "sheet.flange", json!({"sketch": "Arc", "curves": ["l1", "a1", "l2"], "distance": 50, "rule": "R"}));
    assert!(r.get("error").is_none(), "{r}");
    // The developed length is the flat's longer side, whichever axis it lies on; the other is
    // the flange's 50.
    let (f, [across, got]) = contour_flat(&mut s);
    let want = 50.0 + FRAC_PI_2 * (8.0 + 0.5 * 2.0);
    assert!((got - want).abs() < 1e-6 && (across - 50.0).abs() < 1e-6, "{got} vs {want}: {f}");
    // One roll, no bend: inside radius 8, a quarter turn, as wide in the flat as its neutral arc.
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(0), "{f}");
    let rolls = f["roll_table"].as_array().cloned().unwrap_or_default();
    assert_eq!(rolls.len(), 1, "{f}");
    assert!((rolls[0]["radius"].as_f64().unwrap_or(0.0) - 8.0).abs() < 1e-9, "{f}");
    assert!((rolls[0]["angle_deg"].as_f64().unwrap_or(0.0) - 90.0).abs() < 1e-9, "{f}");
    assert!((rolls[0]["width"].as_f64().unwrap_or(0.0) - FRAC_PI_2 * 9.0).abs() < 1e-9, "{f}");
    // Main's #15364: the same chain listed out of order builds the same flange, the curves put
    // in chain order before their segments are joined.
    run(&mut s, "edit.undo", json!({}));
    let r = run(&mut s, "sheet.flange", json!({"sketch": "Arc", "curves": ["l1", "l2", "a1"], "distance": 50, "rule": "R"}));
    assert!(r.get("error").is_none(), "{r}");
    let (f, [across, got]) = contour_flat(&mut s);
    assert!((got - want).abs() < 1e-6 && (across - 50.0).abs() < 1e-6, "{got} vs {want}: {f}");
    // A 180° half pipe alone: outer radius 56 and 1.5 thick, with no flat panel before or
    // after it.
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 1.5, "k_factor": 0.5, "bend_radius": 1.5, "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Trough"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [56, 0], "end": [-56, 0], "through": [0, -56], "id": "a1"}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "sheet.flange", json!({"sketch": "Trough", "curves": ["a1"], "distance": 100, "rule": "R", "flip": true}));
    assert!(r.get("error").is_none(), "{r}");
    let want = PI / 2.0 * (56.0f64.det_powi(2) - 54.5f64.det_powi(2)) * 100.0;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    let b = bbox(&mut s);
    assert!((b["min"][1].as_f64().unwrap_or(f64::NAN) + 56.0).abs() < 1e-6, "{b}");
    assert!(b["max"][1].as_f64().unwrap_or(f64::NAN).abs() < 1e-6, "{b}");
    let (f, [across, got]) = contour_flat(&mut s);
    let want = PI * (54.5 + 0.5 * 1.5);
    assert!((got - want).abs() < 1e-6 && (across - 100.0).abs() < 1e-6, "{got} vs {want}: {f}");
}

/// The rule the curved contour flanges below are made under: 2 thick, K 0.4 (its bend radius, 2,
/// is no tangent corner's).
fn curved_contour_rule(s: &mut Session) {
    run(
        s,
        "sheet.manage_rules",
        json!({"name": "Curved", "thickness": "2 mm", "bend_radius": "2 mm", "gap": "0.5 mm", "k_factor": "0.4", "active": true}),
    );
}

/// A contour flange's flat pattern, once every feature built, and its two sides, the shorter
/// first.
fn contour_flat(s: &mut Session) -> (Value, [f64; 2]) {
    let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failing.is_empty(), "{failing:?}");
    let f = flat(s);
    let side = |k: usize| f["flat_size_mm"][k].as_f64().unwrap_or(f64::NAN);
    let (a, b) = (side(0), side(1));
    let sides = if a <= b { [a, b] } else { [b, a] };
    (f, sides)
}

/// A contour flange through a tangent arc rolls the arc (#6748): a 30 mm line, a quarter turn of
/// radius 8 tangent to it, and a 20 mm line, pushed 50 along the sketch's normal under a rule 2
/// thick, K 0.4. The arc is a roll that keeps its own radius, joined to the lines by seams: the
/// flat has no bend. Its material on the right of the travel (counterclockwise round the arc) lies
/// outside the arc, so the drawn arc is the roll's inside, R 8, and its outside R 10. The develop
/// engine lays a roll out at its neutral surface, which for a roll lies at mid-thickness, K 0.5
/// whatever the rule's K (`ROLL_K` in `Flatten::of`: R + 0.5·T with the material outward,
/// R − 0.5·T inward), here 8 + 1 = 9: the flat is 30 + (π/2)·9 + 20 = 64.137167 long and 50
/// across. Flipped, the material lies inside the arc: the drawn arc is the roll's outside, R 8,
/// its inside 6, its neutral surface 7, and the flat 30 + (π/2)·7 + 20 = 60.995574 long. The
/// folded volume is the lines' 2·50·(30 + 20) = 5000 and the roll's ring sector,
/// (π/2)(10² − 8²)/2·50 = 450π (flipped (π/2)(8² − 6²)/2·50 = 350π): 6413.716694 (6099.557429).
/// With the neutral surface at mid-thickness that is the flat's area times T exactly:
/// 2·50·(50 + 4.5π) = 5000 + 450π (flipped 2·50·(50 + 3.5π) = 5000 + 350π).
#[test]
fn a_contour_flange_rolls_a_tangent_arc_at_its_own_radius() {
    for (flip, neutral, ring) in [(false, 9.0, 450.0 * PI), (true, 7.0, 350.0 * PI)] {
        let mut s = Session::default();
        curved_contour_rule(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
        let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [30, 8], "start": [30, 0], "sweep": 90}));
        let arc = arc["created"]["curves"][0].clone();
        run(&mut s, "sketch.line", json!({"points": [[38, 8], [38, 28]], "ids": ["l2"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "contour", "sketch": "Profile", "curves": ["l1", arc, "l2"], "distance": 50, "flip": flip}));
        let (f, sides) = contour_flat(&mut s);
        // 30 + (π/2)·9 + 20 = 64.137167 by 50 (flipped 30 + (π/2)·7 + 20 = 60.995574 by 50).
        let length = 30.0 + FRAC_PI_2 * neutral + 20.0;
        assert!((sides[0] - 50.0).abs() < 1e-6 && (sides[1] - length).abs() < 1e-6, "flip {flip}: {sides:?} vs {length}");
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(0), "flip {flip}: {f}");
        assert_eq!(f["rolls"].as_u64(), Some(1), "flip {flip}: {f}");
        // 5000 + 450π = 6413.716694 (flipped 5000 + 350π = 6099.557429), which is
        // 2·64.137167·50 = 6413.716694 (flipped 2·60.995574·50 = 6099.557429).
        let v = volume(&mut s);
        assert!(rel(v, 5000.0 + ring) < 1e-9, "flip {flip}: {v} vs {}", 5000.0 + ring);
        assert!(rel(v, 2.0 * length * 50.0) < 1e-9, "flip {flip}: {v}");
    }
}

/// A single half turn is a half pipe (#6748): an arc of radius 20 round 180°, pushed 50, a sheet
/// of one roll and no planar panel at all, under a rule 2 thick, K 0.4. With its material on the
/// right of the (counterclockwise) travel, outside the arc, the drawn arc is its inside: Ri 20,
/// Ro 22, and the volume (π/2)(Ro² − Ri²)·50 = (π/2)·84·50 = 2100π = 6597.344573. Flipped, the
/// material lies inside the arc: Ro 20, Ri 18, (π/2)·76·50 = 1900π = 5969.026042. Its flat is the
/// roll laid out at its neutral radius, at mid-thickness for a roll (K 0.5, not the rule's 0.4),
/// Ri + 0.5·T: 50 by π·21 = 65.973446 (flipped π·19 = 59.690260).
#[test]
fn a_contour_flange_of_one_half_turn_is_a_half_pipe() {
    for (flip, ri) in [(false, 20.0), (true, 18.0)] {
        let mut s = Session::default();
        curved_contour_rule(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "sweep": 180}));
        let arc = arc["created"]["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "contour", "sketch": "Profile", "curves": [arc], "distance": 50, "flip": flip}));
        let (f, sides) = contour_flat(&mut s);
        // (π/2)(22² − 20²)·50 = 2100π (flipped (π/2)(20² − 18²)·50 = 1900π).
        let ro: f64 = ri + 2.0;
        let want = FRAC_PI_2 * (ro * ro - ri * ri) * 50.0;
        let v = volume(&mut s);
        assert!(rel(v, want) < 1e-9, "flip {flip}: {v} vs {want}");
        // 50 by π·(Ri + 0.5·2): π·21 = 65.973446 (flipped π·19 = 59.690260).
        let around = PI * (ri + 0.5 * 2.0);
        assert!((sides[0] - 50.0).abs() < 1e-6 && (sides[1] - around).abs() < 1e-6, "flip {flip}: {sides:?} vs {around}");
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(0), "flip {flip}: {f}");
    }
}

/// A contour flange's arc is a roll: the sheet runs on into it, so the arc must run on into the
/// curve beside it (#15576). An arc that turns away from the line beside it would bend on the
/// edge of the roll, and no bend is laid out on a roll's edge, so the flange is refused, naming
/// the arc, and the design keeps no sheet.
#[test]
fn a_contour_flange_refuses_an_arc_that_is_not_tangent_to_the_curve_beside_it() {
    for flip in [false, true] {
        let mut s = Session::default();
        curved_contour_rule(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
        // An arc from (30, 0) to (50, 20) that turns away from the line: its tangent at (30, 0)
        // is not the line's own way, so it does not run on into it.
        run(&mut s, "sketch.arc.three_point", json!({"start": [30, 0], "end": [50, 20], "through": [45, 5], "id": "a1"}));
        run(&mut s, "sketch.line", json!({"points": [[50, 20], [50, 50]], "ids": ["l2"]}));
        run(&mut s, "sketch.finish", json!({}));
        let features = s.doc.features.len();
        let flange = json!({"type": "contour", "sketch": "Profile", "curves": ["l1", "a1", "l2"], "distance": 30, "flip": flip});
        let error = s.execute("sheet.flange", &flange).unwrap_err().to_string();
        assert!(error.contains("the arc `a1` is not tangent to the curve beside it"), "flip {flip}: {error}");
        assert!(error.contains("(#15576)"), "flip {flip}: {error}");
        assert_eq!(s.doc.features.len(), features, "flip {flip}: the flange is not kept");
        assert!(s.model.state().surface_sheets.is_empty(), "flip {flip}: no sheet");
    }
}

/// A contour flange along a free-form curve is refused (#15743), and the design keeps no sheet. A
/// quarter of the ellipse with half axes 40 and 20, from (40, 0) round to (0, 20), is the conic
/// through the apex (40, 20) with ρ = √2 − 1, of weight ρ/(1 − ρ) = 1/√2. Pushed out 30, its panel
/// would be the curve's extrusion, a free-form surface: developable, but with no closed-form
/// flat, as the curve's own length ∫ √(40² sin²θ + 20² cos²θ) dθ over [0, π/2] (48.442241) is an
/// elliptic integral, and its neutral surface's an offset of it. Only a line's panel (a plane) and
/// a circular arc's (a roll) have one: the flange is refused, naming the curve, either way round.
#[test]
fn a_contour_flange_along_an_elliptical_arc_is_refused() {
    for flip in [false, true] {
        let mut s = Session::default();
        curved_contour_rule(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        let conic = run(&mut s, "sketch.conic", json!({"start": [40, 0], "end": [0, 20], "apex": [40, 20], "rho": std::f64::consts::SQRT_2 - 1.0}));
        let conic = conic["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        let features = s.doc.features.len();
        let flange = json!({"type": "contour", "sketch": "Profile", "curves": [conic], "distance": 30, "flip": flip});
        let error = s.execute("sheet.flange", &flange).unwrap_err().to_string();
        let along = format!("not supported yet: a contour flange along `{}`", conic.as_str().unwrap_or_default());
        assert!(error.contains(&along) && error.contains("(#15743)"), "flip {flip}: {error}");
        assert_eq!(s.doc.features.len(), features, "flip {flip}: the flange is not kept");
        assert!(s.model.state().surface_sheets.is_empty(), "flip {flip}: no sheet");
    }
}

/// A 150 x 100 base on a 2 mm rule with one 40 mm wall on its left edge: the part a chained
/// flap (#4094) is made on.
fn wall_bracket(s: &mut Session) {
    run(
        s,
        "sheet.manage_rules",
        json!({"name": "Demo", "thickness": "2 mm", "bend_radius": "2 mm", "gap": "0.5 mm", "k_factor": "0.4", "active": true}),
    );
    base(s, 150.0, 100.0);
    run(s, "sheet.flange", json!({"edges": [[0, 50, 2]], "height": 40}));
}

/// `then` bends one flange after another, each on the far edge of the one before, in one feature
/// and one undo step: the same part as picking each far edge by hand.
#[test]
fn an_edge_flange_can_carry_further_bends() {
    let mut chained = Session::default();
    wall_bracket(&mut chained);
    let walls = chained.doc.features.len();
    run(&mut chained, "sheet.flange", json!({"edges": [[1, 0, 20]], "height": 40, "angle": "45 deg", "then": [{"angle": "45 deg", "height": 80}]}));
    assert_eq!(chained.model.state().bodies.len(), 1, "the flap is part of the sheet, not a second body");
    assert_eq!(chained.doc.features.len(), walls + 2, "one flange per bend");
    let flat_chained = flat(&mut chained);
    assert_eq!(flat_chained["bends"].as_array().map(Vec::len), Some(3), "the wall's bend and the flap's two");
    let directions: Vec<&str> = flat_chained["bends"].as_array().into_iter().flatten().filter_map(|b| b["direction"].as_str()).collect();
    assert_eq!(directions, ["up", "up", "up"], "a further bend turns the way the one before did");
    // Each 45° bend of the flap takes (pi/4) x (radius + K x thickness) = (pi/4) x (2 + 0.4 x 2) of flat length.
    let allowance = PI / 4.0 * (2.0 + 0.4 * 2.0);
    let quarter: Vec<f64> = flat_chained["bends"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| (b["angle_deg"].as_f64().unwrap_or(0.0) - 45.0).abs() < 1e-6)
        .filter_map(|b| b["allowance"].as_f64())
        .collect();
    assert_eq!(quarter.len(), 2, "{flat_chained}");
    assert!(quarter.iter().all(|a| rel(*a, allowance) < 1e-9), "{quarter:?} vs {allowance}");

    let mut by_hand = Session::default();
    wall_bracket(&mut by_hand);
    run(&mut by_hand, "sheet.flange", json!({"edges": [[1, 0, 20]], "height": 40, "angle": "45 deg"}));
    run(&mut by_hand, "sheet.flange", json!({"edges": [[30.3, -28.3, 20]], "height": 80, "angle": "45 deg"}));
    assert!(rel(volume(&mut chained), volume(&mut by_hand)) < 1e-9, "{} vs {}", volume(&mut chained), volume(&mut by_hand));
    assert_eq!(flat_chained["bends"], flat(&mut by_hand)["bends"]);

    // One undo takes the whole chain back.
    run(&mut chained, "edit.undo", json!({}));
    assert_eq!(chained.doc.features.len(), walls);
}

#[test]
fn an_edge_flange_with_further_bends_returns_the_named_feature_or_the_last_bend() {
    for (name, returned_bend) in [(Some(" Sides "), 0), (None, 1), (Some("  "), 1)] {
        let mut s = Session::default();
        wall_bracket(&mut s);
        let start = s.doc.features.len();
        let mut params = json!({"edges": [[1, 0, 20]], "height": 40, "angle": "45 deg", "then": [{"angle": "45 deg", "height": 80}]});
        if let Some(name) = name {
            params["name"] = json!(name);
        }
        let reply = run(&mut s, "sheet.flange", params);
        let bends = &s.doc.features[start..];
        assert_eq!(bends.len(), 2);
        if returned_bend == 0 {
            assert_eq!(bends[0].name, "Sides");
        }
        assert_eq!(reply["feature"], bends[returned_bend].id, "{name:?}");
        assert_eq!(reply["name"], bends[returned_bend].name, "{name:?}");
    }
}

#[test]
fn further_bends_are_checked_before_anything_is_made() {
    let mut s = Session::default();
    wall_bracket(&mut s);
    let features = s.doc.features.len();
    let edges = json!([[1, 0, 20]]);
    for (what, then) in [
        ("not a list", json!("45 deg")),
        ("a bend without a height", json!([{"angle": "45 deg"}])),
        ("an unknown key", json!([{"height": 10, "radius": 1}])),
        ("too many bends", Value::Array((0..17).map(|_| json!({"angle": "10 deg", "height": 10})).collect())),
        ("a bad expression", json!([{"height": "10 deg"}])),
    ] {
        let r = s.execute("sheet.flange", &json!({"edges": edges, "height": 40, "angle": "45 deg", "then": then}));
        assert!(r.is_err(), "{what}: {r:?}");
        assert_eq!(s.doc.features.len(), features, "{what}: nothing is left behind");
    }
    // `then` belongs to edge flanges.
    let r = s.execute("sheet.flange", &json!({"sketch": "Base", "then": [{"height": 10}]}));
    assert!(r.is_err(), "{r:?}");
}

/// A further bend with `flip` turns the other way: an offset (a jog) in one command, the same part
/// as flipping the second flange by hand.
#[test]
fn a_further_bend_can_turn_the_other_way() {
    let mut chained = Session::default();
    wall_bracket(&mut chained);
    run(
        &mut chained,
        "sheet.flange",
        json!({"edges": [[1, 0, 20]], "height": 40, "angle": "45 deg", "then": [{"angle": "45 deg", "height": 60, "flip": true}]}),
    );
    assert_eq!(chained.model.state().bodies.len(), 1);
    let directions: Vec<String> =
        flat(&mut chained)["bends"].as_array().into_iter().flatten().filter_map(|b| b["direction"].as_str().map(str::to_string)).collect();
    assert_eq!(directions, ["up", "up", "down"], "the flap's second bend turns back");

    let mut by_hand = Session::default();
    wall_bracket(&mut by_hand);
    run(&mut by_hand, "sheet.flange", json!({"edges": [[1, 0, 20]], "height": 40, "angle": "45 deg"}));
    run(&mut by_hand, "sheet.flange", json!({"edges": [[30.3, -28.3, 20]], "height": 60, "angle": "45 deg", "flip": true}));
    assert!(rel(volume(&mut chained), volume(&mut by_hand)) < 1e-9, "{} vs {}", volume(&mut chained), volume(&mut by_hand));

    // `flip` must be true or false.
    let r = chained.execute("sheet.flange", &json!({"edges": [[1, 0, 20]], "height": 10, "then": [{"height": 10, "flip": "yes"}]}));
    assert!(r.is_err(), "{r:?}");
}

/// The wall bracket with a path sketched across the end edge of its wall, at half its height: the
/// lines through `points` (sketch coordinates, x and y as the world's).
fn path_sketch(s: &mut Session, points: Value) {
    wall_bracket(s);
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Path"}));
    let ids: Vec<String> = (1..points.as_array().map_or(0, Vec::len)).map(|k| format!("p{k}")).collect();
    run(s, "sketch.line", json!({"points": points, "ids": ids}));
    run(s, "sketch.finish", json!({}));
}

/// A path flange makes the flanges its path's lines draw, each line one flange as long as the
/// line and each corner one bend: the same part as the edge flange with further bends, in one
/// feature and one body.
#[test]
fn a_path_flange_follows_its_path() {
    let a = 40.0 / 2f64.sqrt();
    let mut made = Session::default();
    path_sketch(&mut made, json!([[0, 0], [a, -a], [a + 80.0, -a]]));
    let features = made.doc.features.len();
    run(&mut made, "sheet.path_flange", json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p1", "p2"]}));
    assert_eq!(made.doc.features.len(), features + 1, "one feature");
    assert_eq!(made.model.state().bodies.len(), 1, "the flap is part of the sheet");
    let directions: Vec<String> =
        flat(&mut made)["bends"].as_array().into_iter().flatten().filter_map(|b| b["direction"].as_str().map(str::to_string)).collect();
    assert_eq!(directions, ["up", "up", "up"]);

    let mut chained = Session::default();
    wall_bracket(&mut chained);
    run(&mut chained, "sheet.flange", json!({"edges": [[1, 0, 20]], "height": 40, "angle": "45 deg", "then": [{"angle": "45 deg", "height": 80}]}));
    assert!(rel(volume(&mut made), volume(&mut chained)) < 1e-9, "{} vs {}", volume(&mut made), volume(&mut chained));
    // Drawn from its far end, the path is the same.
    let mut reversed = Session::default();
    path_sketch(&mut reversed, json!([[a + 80.0, -a], [a, -a], [0, 0]]));
    run(&mut reversed, "sheet.path_flange", json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p1", "p2"]}));
    assert!(rel(volume(&mut reversed), volume(&mut chained)) < 1e-9, "{} vs {}", volume(&mut reversed), volume(&mut chained));
    // The lines given in any order are the same path.
    let mut jumbled = Session::default();
    path_sketch(&mut jumbled, json!([[0, 0], [a, -a], [a + 80.0, -a]]));
    run(&mut jumbled, "sheet.path_flange", json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p2", "p1"]}));
    assert!(rel(volume(&mut jumbled), volume(&mut chained)) < 1e-9, "{} vs {}", volume(&mut jumbled), volume(&mut chained));
    // One undo takes the whole flap away.
    run(&mut made, "edit.undo", json!({}));
    assert_eq!(made.doc.features.len(), features);
}

/// Which way the path turns says which way each bend goes: a jog turns back, and a path that
/// leaves the sheet the other way starts with a bend down.
#[test]
fn a_path_flange_turns_the_way_its_path_turns() {
    let a = 40.0 / 2f64.sqrt();
    let mut jog = Session::default();
    path_sketch(&mut jog, json!([[0, 0], [a, -a], [a, -a - 60.0]]));
    run(&mut jog, "sheet.path_flange", json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p1", "p2"]}));
    let directions: Vec<String> =
        flat(&mut jog)["bends"].as_array().into_iter().flatten().filter_map(|b| b["direction"].as_str().map(str::to_string)).collect();
    assert_eq!(directions, ["up", "up", "down"]);
    let mut by_hand = Session::default();
    wall_bracket(&mut by_hand);
    run(
        &mut by_hand,
        "sheet.flange",
        json!({"edges": [[1, 0, 20]], "height": 40, "angle": "45 deg", "then": [{"angle": "45 deg", "height": 60, "flip": true}]}),
    );
    assert!(rel(volume(&mut jog), volume(&mut by_hand)) < 1e-9, "{} vs {}", volume(&mut jog), volume(&mut by_hand));
    let box_of = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["bbox"].clone();
    assert_eq!(box_of(&mut jog), box_of(&mut by_hand), "the same place, not only the same size");

    let mut down = Session::default();
    path_sketch(&mut down, json!([[0, 0], [-a, -a]]));
    run(&mut down, "sheet.path_flange", json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p1"]}));
    let mut by_hand = Session::default();
    wall_bracket(&mut by_hand);
    run(&mut by_hand, "sheet.flange", json!({"edges": [[1, 0, 20]], "height": 40, "angle": "45 deg", "flip": true}));
    assert_eq!(box_of(&mut down), box_of(&mut by_hand));
}

/// A path that cannot be bent is refused, and the design stays as it was.
#[test]
fn a_path_flange_refuses_a_path_it_cannot_bend() {
    let mut s = Session::default();
    // Straight on from the wall: no bend.
    path_sketch(&mut s, json!([[0, 0], [0, -40]]));
    let features = s.doc.features.len();
    let r = s.execute("sheet.path_flange", &json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p1"]}));
    assert!(r.as_ref().is_err_and(|e| e.to_string().contains("straight on")), "{r:?}");
    assert_eq!(s.doc.features.len(), features);
    // Too short for its bend.
    let r = s.execute("sheet.path_flange", &json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p1"], "radius": "200 mm"}));
    assert!(r.is_err(), "{r:?}");
    // No curves, no edge, an unknown curve.
    for p in [
        json!({"edge": [1, 0, 20], "sketch": "Path", "curves": []}),
        json!({"sketch": "Path", "curves": ["p1"]}),
        json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["nope"]}),
    ] {
        assert!(s.execute("sheet.path_flange", &p).is_err(), "{p}");
    }
    // A path along the edge instead of across it.
    let mut along = Session::default();
    wall_bracket(&mut along);
    run(&mut along, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Path"}));
    run(&mut along, "sketch.line", json!({"points": [[0, 10], [-20, 30]], "ids": ["p1"]}));
    run(&mut along, "sketch.finish", json!({}));
    let r = along.execute("sheet.path_flange", &json!({"edge": [1, 0, 20], "sketch": "Path", "curves": ["p1"]}));
    assert!(r.as_ref().is_err_and(|e| e.to_string().contains("across the edge")), "{r:?}");
}

#[test]
fn unfold_cut_refold_and_convert() {
    // Oracle 74: two flanges, unfold, a slot across the bend, refold.
    let mut s = Session::default();
    base(&mut s, 80.0, 50.0);
    run(&mut s, "sheet.flange", json!({"edges": [[40, 50, 2.5], [40, 0, 2.5]], "height": 20}));
    let folded = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!((m["bodies"][0]["bbox"]["max"][2].as_f64().unwrap_or(0.0) - 2.5).abs() < 1e-6, "{m}");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [35, -12], "p1": [45, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    run(&mut s, "sheet.refold", json!({}));
    let v = volume(&mut s);
    assert!(v < folded - 300.0, "{v} {folded}");
    assert!(rel(v, 15800.304) < 1e-4, "{v}");
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1));
    // Convert a plate.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2.5, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, 2.5]}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    assert!(rel(volume(&mut s), 18972.622) < 1e-4, "{}", volume(&mut s));
    // Thickening takes the faces picked (#6748): a rod picked on its end is a disc of the rule's
    // thickness, not a plate as thick as the rod is long; a block thicker at one end, picked on
    // its thin face, is that face's sheet at the plate's own thickness.
    let mut t = Session::default();
    run(&mut t, "solid.cylinder", json!({"radius": 10, "height": 30, "body_name": "Rod"}));
    run(&mut t, "sheet.convert", json!({"body": "Rod", "face": [0, 0, 30]}));
    let f = flat(&mut t);
    assert!(rel(f["thickness"].as_f64().unwrap_or(0.0), 2.5) < 1e-9 && rel(f["flat_size_mm"][0].as_f64().unwrap_or(0.0), 20.0) < 1e-4, "{f}");
    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"length": 100, "width": 60, "height": 2.5, "body_name": "Block"}));
    run(&mut t, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 60, "height": 10, "operation": "join"}));
    run(&mut t, "sheet.convert", json!({"body": "Block", "face": [50, 30, 2.5]}));
    let f = flat(&mut t);
    assert!(rel(f["thickness"].as_f64().unwrap_or(0.0), 2.5) < 1e-9, "{f}");
    let size = (f["flat_size_mm"][0].as_f64().unwrap_or(0.0), f["flat_size_mm"][1].as_f64().unwrap_or(0.0));
    assert!(rel(size.0.max(size.1), 80.0) < 1e-9 && rel(size.0.min(size.1), 60.0) < 1e-9, "{f}");
}

/// #17544: a hem on a wall that a cut in the flat has shortened runs along what is left of the
/// wall's edge. A 100 x 100 sheet folded 90° along Y 30, cut back to X 60 in the flat and refolded
/// is the same part as a 60 x 100 sheet folded there, and the same hem on either is the same: the
/// hem used to run the wall's original 100 and stand out to X 100.
#[test]
fn a_hem_on_a_wall_shortened_by_a_cut_runs_along_what_the_cut_left() {
    let folded = |s: &mut Session, w: f64| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [w, 0], [w, 100], [0, 100]], "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "sheet.flange", json!({"type": "base", "sketch": "Flat", "name": "Base"}));
        run(s, "sheet.fold", json!({"points": [[0, 30, 2.5], [w, 30, 2.5]], "angle": "90 deg", "fixed": [w / 2.0, 70, 2.5], "name": "FoldB"}));
    };
    let hem = |s: &mut Session| run(s, "sheet.hem", json!({"edges": [[30, 29, 30]], "length": 5, "gap": 2, "name": "Hem"}));
    let box_of = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    let mut cut = Session::default();
    folded(&mut cut, 100.0);
    run(&mut cut, "sheet.unfold", json!({}));
    run(&mut cut, "solid.box", json!({"corner": [60, -1, -1], "length": 41, "width": 102, "height": 6, "operation": "cut", "name": "Trim"}));
    run(&mut cut, "sheet.refold", json!({}));
    hem(&mut cut);
    let mut narrow = Session::default();
    folded(&mut narrow, 60.0);
    hem(&mut narrow);
    let (b, want) = (box_of(&mut cut), box_of(&mut narrow));
    assert!((b["max"][0].as_f64().unwrap_or(f64::NAN) - 60.0).abs() < 1e-6, "{b}");
    for (end, axis) in [("min", 0), ("min", 1), ("min", 2), ("max", 0), ("max", 1), ("max", 2)] {
        let (got, wanted) = (b[end][axis].as_f64().unwrap_or(f64::NAN), want[end][axis].as_f64().unwrap_or(f64::NAN));
        assert!((got - wanted).abs() < 1e-6, "{end} {axis}: {b} vs {want}");
    }
    assert!(rel(volume(&mut cut), volume(&mut narrow)) < 1e-6, "{} vs {}", volume(&mut cut), volume(&mut narrow));
}

/// A pattern of a cut made in the flat is a set of cuts in the flat, kept like the cut itself: in
/// the flat pattern and refolded, its count following a parameter. A circular pattern too, and a
/// pattern of a cut through a folded sheet. They were refused ("this sheet machining cannot be
/// preserved in its flat material").
#[test]
fn a_pattern_of_a_cut_in_the_flat_is_kept_like_the_cut() {
    let cutouts = |s: &mut Session| flat(s)["cutouts"].as_array().map(Vec::len);
    let slot = |s: &mut Session| {
        rectangle_tool(s, "Slot", [10.0, 10.0], [14.0, 30.0]);
        run(s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "operation": "cut", "direction": "symmetric", "name": "Slot_Cut"}));
    };
    // A 4 x 20 slot through the 2.5 mm sheet.
    let each = 4.0 * 20.0 * 2.5;
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "N", "expression": "3", "unit": ""}));
    base(&mut s, 80.0, 50.0);
    run(&mut s, "sheet.flange", json!({"edges": [[40, 50, 2.5]], "height": 20}));
    let folded = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    slot(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Slot_Cut"], "dir1": [1, 0, 0], "count1": "N", "spacing1": 15}));
    assert_eq!(cutouts(&mut s), Some(3));
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), folded - 3.0 * each) < 1e-9, "{} vs {}", volume(&mut s), folded - 3.0 * each);
    assert_eq!(cutouts(&mut s), Some(3));
    run(&mut s, "parameters.change", json!({"name": "N", "expression": "5"}));
    assert_eq!(cutouts(&mut s), Some(5));
    assert!(rel(volume(&mut s), folded - 5.0 * each) < 1e-9, "{} vs {}", volume(&mut s), folded - 5.0 * each);

    // Half a turn about the middle of the base: the copy lands at (66, 20) to (70, 40).
    let mut s = Session::default();
    base(&mut s, 80.0, 50.0);
    run(&mut s, "sheet.flange", json!({"edges": [[40, 50, 2.5]], "height": 20}));
    let folded = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    slot(&mut s);
    run(&mut s, "solid.pattern.circular", json!({"features": ["Slot_Cut"], "axis": {"origin": [40, 25, 0], "dir": [0, 0, 1]}, "count": 2}));
    run(&mut s, "sheet.refold", json!({}));
    assert_eq!(cutouts(&mut s), Some(2));
    assert!(rel(volume(&mut s), folded - 2.0 * each) < 1e-9, "{} vs {}", volume(&mut s), folded - 2.0 * each);

    // Through the base of the folded sheet, never unfolded.
    let mut s = Session::default();
    base(&mut s, 80.0, 50.0);
    run(&mut s, "sheet.flange", json!({"edges": [[40, 50, 2.5]], "height": 20}));
    let folded = volume(&mut s);
    slot(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Slot_Cut"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 15}));
    assert_eq!(cutouts(&mut s), Some(4));
    assert!(rel(volume(&mut s), folded - 4.0 * each) < 1e-9, "{} vs {}", volume(&mut s), folded - 4.0 * each);
}

/// Hole copies on a folded flange keep their cut-outs when unfolded, rebuilt and reopened.
#[test]
fn a_pattern_of_holes_in_a_flange_is_kept_in_the_flat_material() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "N", "expression": "3", "unit": ""}));
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 2.5]], "height": 20}));
    let folded = volume(&mut s);
    let each = PI * 2.0 * 2.0 * 2.5;
    run(&mut s, "solid.hole", json!({"position": [10, 60, 12], "diameter": 4, "name": "WallHole"}));
    assert!(rel(volume(&mut s), folded - each) < 1e-9);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["WallHole"], "dir1": [1, 0, 0], "count1": "N", "spacing1": 20}));
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(3));
    assert!(rel(volume(&mut s), folded - 3.0 * each) < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "N", "expression": "5"}));
    let pattern = flat(&mut s);
    assert_eq!(pattern["cutouts"].as_array().map(Vec::len), Some(5));
    assert!(rel(volume(&mut s), folded - 5.0 * each) < 1e-9);
    run(&mut s, "sheet.unfold", json!({}));
    assert_eq!(flat(&mut s)["cutouts"], pattern["cutouts"]);
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), folded - 5.0 * each) < 1e-9);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(flat(&mut reopened)["cutouts"], pattern["cutouts"]);
    assert!(rel(volume(&mut reopened), folded - 5.0 * each) < 1e-9);
}

#[test]
fn patterned_sheet_holes_cut_only_the_source_targets() {
    for (cut_sheet, cut_box) in [(true, false), (false, true), (true, true)] {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        let sheet_name = s.model.state().surface_sheets[0].body.clone();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 5, "corner": [0, 0, 10], "body_name": "Neighbor"}));
        let mut targets = Vec::new();
        if cut_sheet {
            targets.push(sheet_name.clone());
        }
        if cut_box {
            targets.push("Neighbor".to_owned());
        }
        run(&mut s, "solid.hole", json!({"position": [10, 10, 15], "diameter": 4, "targets": targets, "name": "Hole"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
        for (name, thickness, cut) in [(sheet_name, 2.5, cut_sheet), ("Neighbor".to_owned(), 5.0, cut_box)] {
            let measured = run(&mut s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
            let removed = if cut { 3.0 * PI * 2.0 * 2.0 * thickness } else { 0.0 };
            assert!(rel(measured, 100.0 * 60.0 * thickness - removed) < 1e-9, "{name}: {measured}");
        }
        assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(if cut_sheet { 3 } else { 0 }));
    }
}

/// Material joined in the flat, one sheet thick in the plane of a panel, becomes part of that
/// panel as a cut made there does: kept in the flat pattern and refolded, its size following a
/// parameter. A tab on the base's free edge and one beside the flange's panel. A join that
/// reaches into the bend zone keeps the warning that the flat pattern can't include it.
#[test]
fn a_join_in_the_flat_is_kept_like_a_cut() {
    // The rule's 2.5 mm sheet, R 2.5, K 0.44: the flange on y = 50 sets the base back to y = 45 and
    // bends across BA = π/2·(2.5 + 0.44·2.5); its panel runs on from y = 45 + BA, x 0 to 80.
    let (t, ba) = (2.5, FRAC_PI_2 * (2.5 + 0.44 * 2.5));
    let tab = |s: &mut Session, name: &str, points: Value| {
        run(s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(s, "sketch.line", json!({"points": points, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": name, "distance": t, "operation": "join", "name": format!("{name}_Join")}))
    };
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "TabW", "expression": "10 mm"}));
    base(&mut s, 80.0, 50.0);
    run(&mut s, "sheet.flange", json!({"edges": [[40, 50, 2.5]], "height": 20}));
    let folded = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    let unfolded = volume(&mut s);
    // 15 x TabW on the base's free edge at x = 80.
    let out = tab(&mut s, "Base_Tab", json!([["80 mm", "10 mm"], ["95 mm", "10 mm"], ["95 mm", "10 mm + TabW"], ["80 mm", "10 mm + TabW"]]));
    assert!(out["warning"].is_null(), "{out}");
    assert!(rel(volume(&mut s), unfolded + 15.0 * 10.0 * t) < 1e-9, "{}", volume(&mut s));
    // 10 x 5 beside the flange's panel, 3 mm past its bend.
    let y = 45.0 + ba + 3.0;
    let out = tab(&mut s, "Panel_Tab", json!([[80, y], [90, y], [90, y + 5.0], [80, y + 5.0]]));
    assert!(out["warning"].is_null(), "{out}");
    let added = |w: f64| 15.0 * w * t + 10.0 * 5.0 * t;
    assert!(rel(volume(&mut s), unfolded + added(10.0)) < 1e-9, "{}", volume(&mut s));
    assert!((flat(&mut s)["flat_size_mm"][0].as_f64().unwrap_or(0.0) - 95.0).abs() < 1e-9);
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), folded + added(10.0)) < 1e-9, "{} vs {}", volume(&mut s), folded + added(10.0));
    run(&mut s, "parameters.change", json!({"name": "TabW", "expression": "20 mm"}));
    assert!(rel(volume(&mut s), folded + added(20.0)) < 1e-9, "{} vs {}", volume(&mut s), folded + added(20.0));
    // One join with a tab on each: each joins the panel it is beside.
    let mut s = Session::default();
    base(&mut s, 80.0, 50.0);
    run(&mut s, "sheet.flange", json!({"edges": [[40, 50, 2.5]], "height": 20}));
    let folded = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tabs"}));
    run(&mut s, "sketch.line", json!({"points": [[80, 10], [95, 10], [95, 20], [80, 20]], "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[80, y], [90, y], [90, y + 5.0], [80, y + 5.0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let out = run(&mut s, "solid.extrude", json!({"sketch": "Tabs", "distance": t, "operation": "join"}));
    assert!(out["warning"].is_null(), "{out}");
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), folded + added(10.0)) < 1e-9, "{} vs {}", volume(&mut s), folded + added(10.0));
    // Into the bend zone (it starts at y = 45): the generic path, with its warning.
    let mut s = Session::default();
    base(&mut s, 80.0, 50.0);
    run(&mut s, "sheet.flange", json!({"edges": [[40, 50, 2.5]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    let out = tab(&mut s, "Zone_Tab", json!([[80, 40], [90, 40], [90, 48], [80, 48]]));
    assert!(out["warning"].as_str().is_some_and(|w| w.contains("can't include this change")), "{out}");
    // The same two tabs in a 1 mm sheet (R 1.18) and a 3 mm one (R 3), each joined one sheet
    // thick: kept, refolded and following the parameter alike.
    for (t, r) in [(1.0, 1.18), (3.0, 3.0)] {
        let what = format!("T {t} R {r}");
        let ba = FRAC_PI_2 * (r + 0.44 * t);
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "TabW", "expression": "10 mm"}));
        let rule = json!({"name": "Rule", "active": true, "thickness": format!("{t} mm"), "k_factor": "0.44", "bend_radius": format!("{r} mm")});
        run(&mut s, "sheet.manage_rules", rule);
        base(&mut s, 80.0, 50.0);
        run(&mut s, "sheet.flange", json!({"edges": [[40, 50, t]], "height": 20}));
        let folded = volume(&mut s);
        run(&mut s, "sheet.unfold", json!({}));
        let unfolded = volume(&mut s);
        let join = |s: &mut Session, name: &str, points: Value| {
            run(s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(s, "sketch.line", json!({"points": points, "closed": true}));
            run(s, "sketch.finish", json!({}));
            run(s, "solid.extrude", json!({"sketch": name, "distance": t, "operation": "join"}))
        };
        let out = join(&mut s, "Base_Tab", json!([["80 mm", "10 mm"], ["95 mm", "10 mm"], ["95 mm", "10 mm + TabW"], ["80 mm", "10 mm + TabW"]]));
        assert!(out["warning"].is_null(), "{what}: {out}");
        // The panel starts BA past the base, set back R + T from y = 50.
        let y = 50.0 - (r + t) + ba + 3.0;
        let out = join(&mut s, "Panel_Tab", json!([[80, y], [90, y], [90, y + 5.0], [80, y + 5.0]]));
        assert!(out["warning"].is_null(), "{what}: {out}");
        let added = |w: f64| 15.0 * w * t + 10.0 * 5.0 * t;
        assert!(rel(volume(&mut s), unfolded + added(10.0)) < 1e-9, "{what}: {}", volume(&mut s));
        run(&mut s, "sheet.refold", json!({}));
        assert!(rel(volume(&mut s), folded + added(10.0)) < 1e-9, "{what}: {} vs {}", volume(&mut s), folded + added(10.0));
        run(&mut s, "parameters.change", json!({"name": "TabW", "expression": "20 mm"}));
        assert!(rel(volume(&mut s), folded + added(20.0)) < 1e-9, "{what}: {} vs {}", volume(&mut s), folded + added(20.0));
    }
}

/// A plate (15, -20) (0, 0) (-100, 0) (-100, -20) with a 20 mm inside flange on its slanted edge
/// (2 mm sheet, R 2, K 0.5: the folded sheet holds its flat area times the thickness), unfolded,
/// and a triangle cut out with a corner on the bend line: where the line ends on the plate's
/// edge at (-5, 0), the triangle on the bend or on the base, or in the line's middle. The refold
/// failed ("sew: face 10: This wire is not simple.").
#[test]
fn a_cut_out_with_a_corner_on_a_bend_line_refolds() {
    // The base (10, -20) (-5, 0) (-100, 0) (-100, -20): 2050; the bend 25 x 3π/2; the flange 25 x 16.
    let area = 2450.0 + 37.5 * PI;
    // The bend's free end at (-5, 0) is the plate's edge y = 0 carried through the bend from the
    // part's surfaces, square through the sheet. Across the bend w = 0.8 x + 0.6 y, the zone from
    // w = -4, and along it v = -0.6 x + 0.8 y, the edge runs v = -0.75 w on the plate's surface,
    // whose sharp lies at w = -2; the plate's surface lies R = 2 from the bend's axis and its
    // neutral surface R + K T = 3, so on the plate's half of the zone the end runs
    // v = f(w) = 3 - 1.5 tan((w + 4) / 3). The triangle, (w, v) = (-4, 3) (-3, 1) (-1.8, 2.6), lies
    // in that half, and cuts what of it lies under f: from its edge (-4, 3)-(-3, 1) up to f, then
    // from (-3, 1)-(-1.8, 2.6) up to f, as far as f meets that edge. (1 mm² where the end ran
    // straight on along y = 0, 2 where it ran square across.) The flat follows f by a spline
    // within 1e-3 mm of it, here over less than 2 mm of it.
    let end_cut = {
        let f_int = |w: f64| 3.0 * w + 4.5 * ((w + 4.0) / 3.0).det_cos().det_ln();
        let f = |w: f64| 3.0 - 1.5 * ((w + 4.0) / 3.0).det_tan();
        let bc = |w: f64| 1.0 + 4.0 / 3.0 * (w + 3.0);
        let mut w: f64 = -2.5;
        for _ in 0..50 {
            let slope = -0.5 / ((w + 4.0) / 3.0).det_cos().det_powi(2) - 4.0 / 3.0;
            w -= (f(w) - bc(w)) / slope;
        }
        (f_int(-3.0) - f_int(-4.0) - 2.0) + (f_int(w) - f_int(-3.0) - ((w + 3.0) + 2.0 / 3.0 * (w + 3.0).det_powi(2)))
    };
    assert!((end_cut - 1.311581).abs() < 1e-6, "{end_cut}");
    let cases = [
        ([[-5.0, 0.0], [-3.0, -1.0], [-3.0, 1.0]], end_cut, 2e-3),
        ([[-5.0, 0.0], [-7.0, -1.0], [-6.0, -3.0]], 2.5, 3e-6),
        ([[2.5, -10.0], [2.1, -12.8], [-0.3, -9.6]], 4.0, 3e-6),
        ([[2.5, -10.0], [4.7, -9.6], [3.5, -8.0]], 2.0, 3e-6),
    ];
    for (triangle, cut, tol) in cases {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Rule", "active": true, "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "2 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.line", json!({"points": [[15, -20], [0, 0], [-100, 0], [-100, -20]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Outline", "rule": "Rule"}));
        run(&mut s, "sheet.flange", json!({"edges": [[7.5, -10, 2]], "height": 20, "radius": 2, "position": "inside"}));
        // The measure follows the bend by facets.
        let folded = volume(&mut s);
        assert!(rel(folded, area * 2.0) < 1e-4, "{folded} vs {}", area * 2.0);
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cutout"}));
        run(&mut s, "sketch.line", json!({"points": triangle, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cutout", "through_all": true, "direction": "symmetric", "operation": "cut"}));
        assert!((volume(&mut s) / 2.0 - (area - cut)).abs() < tol, "{triangle:?} flat: {}", volume(&mut s));
        run(&mut s, "sheet.refold", json!({}));
        let refolded = volume(&mut s);
        assert!((folded - refolded - cut * 2.0).abs() < 0.01, "{triangle:?} refolded: {refolded}, {} less", folded - refolded);
    }
}

/// Plates with an inside flange on a slanted edge (2 mm sheet, R 2, K 0.5: the folded sheet
/// holds its flat area times the thickness), unfolded, and a triangle cut out across the bend
/// line with a corner 0.05 µm beside the line, or on it at x = 84.0764335, a border between
/// two cells of the 1e-6 mm grid the sew finds vertices on. The refold failed ("sew: a
/// degenerate edge", "sew: face 13: This wire is not closed."); it loses the triangle.
#[test]
fn a_cut_corner_a_hair_from_a_bend_line_refolds() {
    let root820 = 820f64.sqrt();
    let cases = [
        // Base 1750, bend 25 x 3π/2, flange 25 x 26; a triangle of 4 mm².
        (
            [[0.0, 0.0], [100.0, 0.0], [85.0, 20.0], [0.0, 20.0]],
            [92.5, 10.0, 2.0],
            30.0,
            [[87.49999996, 9.99999997], [85.49999996, 7.99999997], [89.49999996, 7.99999997]],
            2400.0 + 37.5 * PI,
            4.0,
        ),
        // The edge is √820 long; the base loses 4 mm along its normal: 2444 − 4√820; the bend
        // √820 x 3π/2, the flange √820 x 36; a triangle of 3 mm².
        (
            [[0.0, 0.0], [100.0, 0.0], [88.0, 26.0], [0.0, 26.0]],
            [94.0, 13.0, 2.0],
            40.0,
            [[84.0764335, 24.9558467078], [82.0764335, 22.9558467078], [86.0764335, 23.9558467078]],
            2444.0 + root820 * (32.0 + 3.0 * PI / 2.0),
            3.0,
        ),
    ];
    for (outline, edge, height, triangle, area, cut) in cases {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Rule", "active": true, "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "2 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Outline", "rule": "Rule"}));
        run(&mut s, "sheet.flange", json!({"edges": [edge], "height": height, "radius": 2, "position": "inside"}));
        // The measure follows the bend by facets.
        let folded = volume(&mut s);
        assert!(rel(folded, area * 2.0) < 1e-4, "{folded} vs {}", area * 2.0);
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cutout"}));
        run(&mut s, "sketch.line", json!({"points": triangle, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cutout", "through_all": true, "direction": "symmetric", "operation": "cut"}));
        assert!(rel(volume(&mut s), (area - cut) * 2.0) < 1e-9, "flat: {}", volume(&mut s));
        run(&mut s, "sheet.refold", json!({}));
        let refolded = volume(&mut s);
        assert!((folded - refolded - cut * 2.0).abs() < 0.01, "refolded: {refolded}, {} less", folded - refolded);
    }
}

/// #37952: a hole drilled straight down with its middle on a flange's outer face, through the
/// flange's bend. Its outline leaves the wall for the bend right on the bend's line, to rounding,
/// and 0.70.0 lost the bend there: the part came out in two pieces, not bent, without a word. On a 100 x 60 plate,
/// T 2, with a wall 30 high along y = 0 and a hole of radius `r` = 5 cut up to z = 10, the folded
/// sheet less the hole, taken at each place as wide as it is at its widest through the thickness
/// (the cut stands square to the sheet), is with `e = R + T`:
/// `100 (T (60 - e) + T (30 - e) + π/4 (e² - R²))` less `2 r T (10 - e)` on the wall, less
/// `T (R + T/2) ∫ 2 √(r² - e² (1 - cos φ)²) dφ` over the bend's quarter turn (while the root is
/// real), less `T ∫ 2 √(r² - y²) dy` from `e` to `r` on the plate (R 1.5 only: at R 6 the hole ends
/// in the bend).
#[test]
fn a_hole_drilled_on_a_flanges_outer_face_goes_through_its_bend() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let bends = |s: &mut Session| run(s, "sheet.export_bend_table", json!({"format": "json"}))["bends"].as_u64();
    let want = |bend: f64| {
        let (t, r, e) = (2.0, 5.0_f64, bend + 2.0);
        let sum = |a: f64, b: f64, f: &dyn Fn(f64) -> f64| {
            let n = 200_000;
            (0..n).map(|i| f(a + (b - a) * (f64::from(i) + 0.5) / f64::from(n))).sum::<f64>() * (b - a) / f64::from(n)
        };
        let wide = |y: f64| 2.0 * (r * r - y * y).max(0.0).sqrt();
        let quarter = std::f64::consts::FRAC_PI_2;
        let whole = 100.0 * (t * (60.0 - e) + t * (30.0 - e) + quarter / 2.0 * (e * e - bend * bend));
        let plate = if r > e { t * sum(e, r, &wide) } else { 0.0 };
        whole - 2.0 * r * t * (10.0 - e) - t * (bend + t / 2.0) * sum(0.0, quarter, &|phi| wide(e * (1.0 - cad_geom::det::cos(phi)))) - plate
    };
    for bend in [1.5, 6.0] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Q", "active": true, "thickness": 2, "k_factor": 0.44, "bend_radius": bend, "gap": 0.5}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 30}));
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [50, 0, -10], "axis": "Z", "operation": "cut"}));
        let v = volume(&mut s);
        assert!((v - want(bend)).abs() < 2e-3, "R {bend}: {v} of {}", want(bend));
        assert!(bends(&mut s) >= Some(1), "R {bend}: the bend is there");
        let body = s.model.state().bodies.first().expect("the part").body.clone();
        assert!(body.shell_count() == 1 && body.validity().is_empty(), "R {bend}: {:?}", body.validity());
    }

    // The part as 0.70.0 saved it, in two pieces, opens as saved, says that it came out differently, and
    // Undo shows it with its bend.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/flange-face-drill-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 17132.66945;
    assert!((volume(&mut s) - saved).abs() < 1e-3, "opened as 0.70.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((volume(&mut s) - saved).abs() < 1e-3, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let v = volume(&mut s);
    assert!((v - want(1.5)).abs() < 2e-3 && bends(&mut s) >= Some(1), "rebuilt: {v}");
}

/// #35449: after unfolding a slanted-edge flange (`material_outside`, 5 mm sheet, R 20, K 0.44,
/// 89.3°), cutting across the curved end of the bend zone and refolding must keep the 89.3° R20
/// bend on one closed solid shell with the cut's material removed, instead of silently dropping
/// the bend and leaving two flat shells.
#[test]
fn a_flat_cut_across_the_curved_bend_end_of_a_slanted_flange_refolds() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "S5", "thickness": "5 mm", "k_factor": 0.44, "bend_radius": "20 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [-720.0, 0.0], [-720.0, 1290.3076], [-420.0, 1290.3076]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [[-210.0, 645.1538, 5.0]], "height": "200 mm", "angle": "89.3 deg", "position": "material_outside"}),
    );
    let before_table = run(&mut s, "sheet.export_bend_table", json!({"format": "json"}));
    assert_eq!(before_table["bends"].as_u64(), Some(1), "before cut: {before_table}");

    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[-25.0, -2.0], [14.1144, 4.5943], [40.4511, 13.167], [155.4013, 54.9992], [600.0, 200.0], [600.0, -200.0], [-25.0, -200.0]], "closed": true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": "50 mm", "symmetric": true, "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));

    let table = run(&mut s, "sheet.export_bend_table", json!({"format": "json"}));
    let measure = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(table["bends"].as_u64(), Some(1), "refold must preserve the 89.3 deg R20 bend: table={table}, measure={measure}");
    let state = s.model.state();
    let body = state.bodies.first().expect("sheet body");
    assert_eq!(body.body.shell_count(), 1, "refolded sheet must be one closed shell");
    assert!(body.body.validity().is_empty(), "refolded sheet must be valid: {:?}", body.body.validity());
}

/// #7278 (#2009): a 40 mm inside wall on a 100 x 60 base, its top cut to a slant from z 40 at
/// x 0 to z 20 at x 100, then a 20 mm edge flange picked on the slanted edge, inside and outside:
/// the flange runs along that edge, end to end. T 1, R 1, K 0.5, so the folded volume is the flat
/// area times T. Before the new flange: the base less the R + T = 2 strip under the wall's bend,
/// 6000 − 200; the bend 100 x BA, BA = (π/2)(R + K T) = 3π/4; the wall's leg 100 x 38; less the
/// cut's triangle 100 x 20 / 2: 8600 + 75π = 8835.619449. The slanted edge is L = √10400 =
/// 101.980390 long. Inside, the bend starts R + T in from the edge, so a strip L x 2 of the wall
/// goes and the new leg is 20 − 2: + L(3π/4 + 16) = 10707.591327. Outside, the wall keeps its
/// material: + L(3π/4 + 18) = 10911.552108. (Kernel cases until main closed tests/kernel-cases/.)
#[test]
fn an_edge_flange_runs_along_the_slanted_edge_a_cut_left() {
    let l = 10400f64.sqrt();
    let before = 8600.0 + 75.0 * PI;
    for (position, area) in [("inside", before + l * (0.75 * PI + 16.0)), ("outside", before + l * (0.75 * PI + 18.0))] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "T", "thickness": "1.0 mm", "active": true, "bend_radius": "1.0 mm", "k_factor": 0.5}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "height": 40, "angle": 90, "position": "inside", "edges": [[50, 0, 1.0]]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Slant"}));
        run(&mut s, "sketch.line", json!({"points": [[-10, 42], [110, 18], [110, 50], [-10, 50]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Slant", "through_all": true, "direction": "symmetric", "operation": "cut"}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "height": 20, "angle": 90, "position": position, "edges": [[50, 1, 30]]}));
        let got = flat_area(&flat(&mut s));
        assert!(rel(got, area) < 1e-9, "{position}: the flat is {got} mm², not {area}");
        let v = volume(&mut s);
        assert!(rel(v, area) < 1e-6, "{position}: the folded sheet holds {v} mm³, not {area}");
    }
}

/// A 100 x 60 plate (2 mm sheet, R 2, K 0.5) with a 42 mm flange (R 1) outside its bottom edge,
/// unfolded, and a notch cut off the flat flange's free corner: an arc from the side edge,
/// through (0.6, 0.6) from the corner, to the free edge, closed by lines through a point outside
/// the sheet. The arc leaves the side edge 1.7997505 mm from the corner, in the folded flange at
/// a height of 42 − 1.7997505 = 40.2002495 mm: a border between two cells of the 1e-6 mm grid the
/// sew finds vertices on, and the arc's end and the edge's, worked out apart, differ by 7e-13
/// mm. The refold failed ("sew: face 5: This wire is not closed."); it loses the notch.
#[test]
fn a_notch_whose_arc_ends_on_a_grid_border_refolds() {
    let t = 1.7997505;
    // The flat flange ends at 39 + the bend allowance (π/2)(R + K T) = 39 + π below the plate.
    let free = -(42.0 - 1.0 - 2.0 + FRAC_PI_2 * (1.0 + 0.5 * 2.0));
    let flat = 6000.0 + 100.0 * PI + 100.0 * 39.0;
    // The notch is the triangle corner, end, end less the circle's segment over its chord; the
    // circle's centre (a, a) from the corner is as far from (0.6, 0.6) as from the arc's ends.
    let a = (t * t - 0.72) / (2.0 * t - 2.4);
    let r2 = 2.0 * (a - 0.6) * (a - 0.6);
    let angle = 2.0 * (t * 2f64.sqrt() / (2.0 * r2.sqrt())).det_asin();
    let notch = t * t / 2.0 - r2 / 2.0 * (angle - angle.det_sin());
    assert!((notch - 0.88421).abs() < 1e-5, "{notch}");
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Rule", "active": true, "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "2 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, 60], [0, 60]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Outline", "rule": "Rule"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 42, "radius": 1, "position": "outside"}));
    // The measure follows the bend by facets.
    let folded = volume(&mut s);
    assert!(rel(folded, flat * 2.0) < 1e-4, "{folded} vs {}", flat * 2.0);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cutout"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [t, free], "through": [0.6, free + 0.6], "end": [0.0, free + t]}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, free + t], [-1.0, -44.0]]}));
    run(&mut s, "sketch.line", json!({"points": [[-1.0, -44.0], [t, free]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cutout", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(rel(volume(&mut s), (flat - notch) * 2.0) < 1e-6, "flat: {}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    let refolded = volume(&mut s);
    assert!((folded - refolded - notch * 2.0).abs() < 0.01, "refolded: {refolded}, {} less", folded - refolded);
}

/// An inside flange on a 100 x 60 plate (2 mm sheet, R 1, K 0.5) closes at every whole-degree
/// turn of the plate. The flange's setback trims the plate at corners rounded to the nanometre,
/// and the bend zone's corners beside them are not, so the two copies of a corner differ by a
/// fraction of a nanometre. At 62° the trimmed corner lies on a border of the 1e-6 mm grid the
/// sew finds vertices on (x = 100 cos 62° - 3 sin 62° = 44.2983135); its copies fell on either
/// side, and the flange failed ("sew: the faces do not close"). The sew's weld of edge ends a
/// hair apart joins them.
#[test]
fn an_inside_flange_on_a_turned_plate_closes_at_every_turn() {
    // The plate less the 3 mm setback, a quarter annulus (radii 1 and 3) and a 17 mm leg, 100 long.
    let want = 100.0 * 57.0 * 2.0 + PI * 2.0 * 100.0 + 17.0 * 2.0 * 100.0;
    let mut failed = Vec::new();
    for k in 0..90 {
        let turn = (k as f64).to_radians();
        let at = |x: f64, y: f64| [x * turn.det_cos() - y * turn.det_sin(), x * turn.det_sin() + y * turn.det_cos()];
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.line", json!({"points": [at(0.0, 0.0), at(100.0, 0.0), at(100.0, 60.0), at(0.0, 60.0)], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Outline"}));
        let [x, y] = at(50.0, 0.0);
        let flange = json!({"edges": [[x, y, 2]], "height": 20, "angle": 90, "radius": 1, "position": "inside"});
        if let Err(e) = s.execute("sheet.flange", &flange) {
            failed.push(format!("{k}°: {e}"));
            continue;
        }
        assert!(rel(volume(&mut s), want) < 1e-4, "{k}°: {} vs {want}", volume(&mut s));
    }
    assert!(failed.is_empty(), "{} of 90 turns: {failed:?}", failed.len());
}

/// A sketch line across a 100 x 60 plate's top face at x = 40.
fn fold_line(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": 2.5, "name": "FoldLine"}));
    run(s, "sketch.line", json!({"points": [[40, 0], [40, 60]], "ids": ["fl"]}));
    run(s, "sketch.finish", json!({}));
}

fn bbox(s: &mut Session) -> Value {
    run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone()
}

#[test]
fn fold_takes_the_bend_out_of_the_flat_sheet() {
    let (t, r, k) = (2.5, 2.5, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    fold_line(&mut s);
    run(&mut s, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl"}));
    // The flat pattern keeps its size; the bend's centre line is the sketch line.
    let f = flat(&mut s);
    assert!((f["flat_size_mm"][0].as_f64().unwrap_or(0.0) - 100.0).abs() < 1e-6, "{f}");
    assert!((f["flat_size_mm"][1].as_f64().unwrap_or(0.0) - 60.0).abs() < 1e-6, "{f}");
    assert!((f["bends"][0]["allowance"].as_f64().unwrap_or(0.0) - ba).abs() < 1e-9, "{f}");
    // Folded: the zone's flat volume BA·T·w becomes the bend's θ·T·(R + T/2)·w.
    let want = 15000.0 - ba * t * 60.0 + FRAC_PI_2 * t * (r + t / 2.0) * 60.0;
    assert!(rel(volume(&mut s), want) < 1e-4, "{} {want}", volume(&mut s));
    // The smaller side (x < 40) stands up: outer face at the zone start less R + T, leg 40 − BA/2
    // tall above the bend.
    let b = bbox(&mut s);
    assert!((b["min"][0].as_f64().unwrap_or(0.0) - (40.0 + ba / 2.0 - r - t)).abs() < 1e-6, "{b}");
    assert!((b["max"][2].as_f64().unwrap_or(0.0) - (t + r + 40.0 - ba / 2.0)).abs() < 1e-6, "{b}");
    assert!((b["max"][0].as_f64().unwrap_or(0.0) - 100.0).abs() < 1e-6, "{b}");
}

#[test]
fn fold_positions_fixed_side_and_flip() {
    let (t, r, k) = (2.5, 2.5, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let case = |p: Value| {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        fold_line(&mut s);
        let mut q = json!({"sketch": "FoldLine", "curve": "fl"});
        for (k, v) in p.as_object().into_iter().flatten() {
            q[k] = v.clone();
        }
        run(&mut s, "sheet.fold", q);
        bbox(&mut s)
    };
    let x0 = |b: &Value| b["min"][0].as_f64().unwrap_or(f64::NAN);
    // Start: the bend starts at the line (on the fixed side), so the folded outer face is R + T
    // short of it. End: the bend ends there. Mould: the outer face lands on the line.
    assert!((x0(&case(json!({"position": "start"}))) - (40.0 - r - t)).abs() < 1e-6);
    assert!((x0(&case(json!({"position": "end"}))) - (40.0 + ba - r - t)).abs() < 1e-6);
    assert!((x0(&case(json!({"position": "mould"}))) - 40.0).abs() < 1e-6);
    // Keep the small side: the large one (x > 40) stands up instead.
    let b = case(json!({"fixed": [10, 30, 2.5]}));
    assert!((b["max"][0].as_f64().unwrap_or(0.0) - (40.0 - ba / 2.0 + r + t)).abs() < 1e-6, "{b}");
    assert!((b["max"][2].as_f64().unwrap_or(0.0) - (t + r + 60.0 - ba / 2.0)).abs() < 1e-6, "{b}");
    // Flipped: folds down, below the sheet.
    let b = case(json!({"flip": true}));
    assert!((b["min"][2].as_f64().unwrap_or(0.0) + (r + 40.0 - ba / 2.0)).abs() < 1e-6, "{b}");
    // A 45° fold: the leg leans.
    let b = case(json!({"angle": "45 deg"}));
    assert!(b["max"][2].as_f64().unwrap_or(0.0) < t + r + 40.0 - ba / 2.0);
}

/// A 10 x 60 x 1 strip, bend radius 0.5 and K-factor 0.45, its top face at z = 1.
fn strip(s: &mut Session) {
    run(s, "sheet.manage_rules", json!({"name": "Strip", "thickness": "1 mm", "k_factor": 0.45, "bend_radius": "0.5 mm", "active": true}));
    base(s, 10.0, 60.0);
}

/// The strip folded across y = 20 by `angle`, the side at y < 20 staying, with `extra`'s
/// parameters on top: its box, or the fold's refusal.
fn fold_strip(angle: &str, extra: Value) -> Result<Value, String> {
    let mut s = Session::default();
    strip(&mut s);
    let mut q = json!({"points": [[0, 20, 1], [10, 20, 1]], "angle": angle, "fixed": [5, 5, 1]});
    for (key, v) in extra.as_object().into_iter().flatten() {
        q[key] = v.clone();
    }
    s.execute("sheet.fold", &q).map_err(|e| e.to_string())?;
    Ok(bbox(&mut s))
}

/// A fold of 180° lays the side that moves back over the side that stays, parallel to it, two
/// inner radii above its top face: a half turn of bend whose zone takes the K-factor's allowance
/// out of the flat, as at any other angle. Unfolded, and in the flat pattern, it is the strip.
#[test]
fn a_fold_of_180_degrees_lays_the_moving_side_back_over_the_sheet() {
    let (t, r, k, w) = (1.0, 0.5, 0.45, 10.0);
    let ba = PI * (r + k * t);
    let mut s = Session::default();
    strip(&mut s);
    run(&mut s, "sheet.fold", json!({"points": [[0, 20, 1], [10, 20, 1]], "angle": "180 deg", "fixed": [5, 5, 1]}));
    // The zone's flat volume BA·T·w becomes the half turn's π·T·(R + T/2)·w: 601.5708.
    let folded = 600.0 - ba * t * w + PI * t * (r + t / 2.0) * w;
    assert!(rel(volume(&mut s), folded) < 1e-6, "{} vs {folded}", volume(&mut s));
    // The zone runs from 20 − BA/2; the bend's outside reaches R + T past its start, and the
    // 40 − BA/2 leg lies back from there, from z = T + 2R to 2T + 2R.
    let b = bbox(&mut s);
    let at = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    assert!((at(&b["min"][1]) - (20.0 - ba / 2.0 - (40.0 - ba / 2.0))).abs() < 1e-6, "{b}");
    assert!((at(&b["max"][1]) - (20.0 - ba / 2.0 + r + t)).abs() < 1e-6, "{b}");
    assert!(at(&b["min"][2]).abs() < 1e-6 && (at(&b["max"][2]) - (2.0 * t + 2.0 * r)).abs() < 1e-6, "{b}");
    // 8 planes and 2 half cylinders, the inner of radius R and the outer of R + T: their ends are
    // half circles, 2 of each radius, however the kernel splits them.
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!((m["bodies"][0]["face_types"]["plane"].as_u64(), m["bodies"][0]["face_types"]["cylinder"].as_u64()), (Some(8), Some(2)), "{m}");
    let body = &s.model.state().bodies[0].body;
    let arcs: Vec<(f64, f64)> = (0..body.edge_count())
        .filter_map(|e| match body.edge_curve_kind(e) {
            solidcraft_kernel::EdgeCurveKind::Circle { radius, span, .. } => Some((radius, span)),
            _ => None,
        })
        .collect();
    let turn_at = |radius: f64| arcs.iter().filter(|a| (a.0 - radius).abs() < 1e-9).map(|a| a.1).sum::<f64>();
    assert!((turn_at(r) - 2.0 * PI).abs() < 1e-6 && (turn_at(r + t) - 2.0 * PI).abs() < 1e-6, "{arcs:?}");
    assert!(arcs.iter().all(|a| (a.0 - r).abs() < 1e-9 || (a.0 - r - t).abs() < 1e-9), "{arcs:?}");
    // The flat pattern is the strip, with one bend of 180°.
    let f = flat(&mut s);
    assert!((at(&f["flat_size_mm"][0]) - 10.0).abs() < 1e-6 && (at(&f["flat_size_mm"][1]) - 60.0).abs() < 1e-6, "{f}");
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(1), "{f}");
    assert!((at(&f["bends"][0]["angle_deg"]) - 180.0).abs() < 1e-9 && at(&f["bends"][0]["included_angle_deg"]).abs() < 1e-9, "{f}");
    assert!((at(&f["bends"][0]["allowance"]) - ba).abs() < 1e-9, "{f}");
    // Unfolded it is the strip; refolded, the fold again.
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s), 600.0) < 1e-6, "{}", volume(&mut s));
    let b = bbox(&mut s);
    assert!([10.0, 60.0, 1.0].iter().enumerate().all(|(i, v)| (at(&b["max"][i]) - at(&b["min"][i]) - v).abs() < 1e-6), "{b}");
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), folded) < 1e-6, "{}", volume(&mut s));
}

/// A fold of 180° takes its line's position, its fixed side, flip and its own radius as a fold
/// of any angle does. An angle past 180° is refused, but one a rounding past it is 180°. Its
/// outer faces are parallel, so it has no mould line, and a mould fold near 180°, whose bend
/// starts (R + T)·tan(θ/2) back from its line, is refused where that start is off the panel.
#[test]
fn a_fold_of_180_degrees_takes_its_options_and_has_no_mould_line() {
    let (t, r, k) = (1.0, 0.5, 0.45);
    let ba = PI * (r + k * t);
    let at = |b: &Value, end: &str, i: usize| b[end][i].as_f64().unwrap_or(f64::NAN);
    let near = |x: f64, want: f64| (x - want).abs() < 1e-6;
    let folded = |extra: Value| fold_strip("180 deg", extra).unwrap_or_else(|e| panic!("{e}"));
    // Start: the zone starts at the line; end: it ends there. The leg is what lies past the zone.
    let b = folded(json!({"position": "start"}));
    assert!(near(at(&b, "max", 1), 20.0 + r + t) && near(at(&b, "min", 1), 20.0 - (40.0 - ba)), "{b}");
    let b = folded(json!({"position": "end"}));
    assert!(near(at(&b, "max", 1), 20.0 - ba + r + t) && near(at(&b, "min", 1), 20.0 - ba - 40.0), "{b}");
    // Flipped: the leg lies under the sheet, from z = −2R − T to −2R.
    let b = folded(json!({"flip": true}));
    assert!(near(at(&b, "min", 2), -2.0 * r - t) && near(at(&b, "max", 2), t), "{b}");
    // Radius 1: a wider zone and a leg 2R above the top face.
    let ba1 = PI * (1.0 + k * t);
    let b = folded(json!({"radius": "1 mm"}));
    assert!(near(at(&b, "max", 1), 20.0 - ba1 / 2.0 + 1.0 + t) && near(at(&b, "max", 2), 2.0 * t + 2.0), "{b}");
    // Fixed on the far side: the 20 mm side lies back over the 40 mm one.
    let b = folded(json!({"fixed": [5, 50, 1]}));
    assert!(near(at(&b, "min", 1), 20.0 + ba / 2.0 - r - t) && near(at(&b, "max", 1), 60.0) && near(at(&b, "max", 2), 2.0 * t + 2.0 * r), "{b}");
    // A rounding past 180° is 180°; past that, refused.
    assert_eq!(fold_strip("180.0000000001 deg", json!({})), fold_strip("180 deg", json!({})));
    let e = fold_strip("180.001 deg", json!({})).err().unwrap_or_default();
    assert!(e.contains("the fold angle must be more than 0° and at most 180°"), "{e}");
    // No mould line at 180°; near it, the bend would start 1.5·tan(89.99995°) = 1718873 mm back.
    let e = fold_strip("180 deg", json!({"position": "mould"})).err().unwrap_or_default();
    assert!(e.contains("a fold of 180° has no mould line"), "{e}");
    let e = fold_strip("179.9999 deg", json!({"position": "mould"})).err().unwrap_or_default();
    assert!(e.contains("at its mould line the fold's bend starts 1718873.") && e.contains("past the panel's edge"), "{e}");
}

/// A hem on the side edge of the panel a fold of 180° keeps, over the face the fold's leg doesn't
/// lie over: the two legs lie apart, one above the strip and one below, and close no corner.
/// The hem runs the panel's edge up to the fold's zone, 20 − BA/2; its bend is a half turn of
/// radius 0.5, its leg 3 − 1.5 long.
#[test]
fn a_hem_beside_a_fold_of_180_degrees_over_the_other_face() {
    let (t, r, k, w) = (1.0, 0.5, 0.45, 10.0);
    let ba = PI * (r + k * t);
    let mut s = Session::default();
    strip(&mut s);
    run(&mut s, "sheet.fold", json!({"points": [[0, 20, 1], [10, 20, 1]], "angle": "180 deg", "fixed": [5, 5, 1]}));
    run(&mut s, "sheet.hem", json!({"edges": [[0, 9, 1]], "length": 3, "gap": 1}));
    let (len, leg) = (20.0 - ba / 2.0, 3.0 - r - t);
    let folded = 600.0 - ba * t * w + PI * t * (r + t / 2.0) * w;
    let want = folded + leg * t * len + PI * t * (r + t / 2.0) * len;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    let b = bbox(&mut s);
    let at = |end: &str, i: usize| b[end][i].as_f64().unwrap_or(f64::NAN);
    assert!((at("min", 0) + r + t).abs() < 1e-6 && (at("min", 2) + 2.0 * r + t).abs() < 1e-6 && (at("max", 2) - 2.0 * (r + t)).abs() < 1e-6, "{b}");
    let f = flat(&mut s);
    assert!((f["flat_size_mm"][0].as_f64().unwrap_or(0.0) - (10.0 + ba + leg)).abs() < 1e-6, "{f}");
    assert!((f["flat_size_mm"][1].as_f64().unwrap_or(0.0) - 60.0).abs() < 1e-6, "{f}");
}

/// The same hem over the face the fold's leg lies over would lie inside that leg. A fold of 180°
/// is a hem there: the side hem closes the corner with it as with another hem, and is refused as
/// a hem whose leg overlaps another hem's is. The sheet keeps its fold.
#[test]
fn a_hem_beside_a_fold_of_180_degrees_over_the_same_face_is_refused() {
    let mut s = Session::default();
    strip(&mut s);
    run(&mut s, "sheet.fold", json!({"points": [[0, 20, 1], [10, 20, 1]], "angle": "180 deg", "fixed": [5, 5, 1]}));
    let folded = volume(&mut s);
    assert!(s.execute("sheet.hem", &json!({"edges": [[0, 9, 0]], "length": 3, "gap": 1})).is_err());
    assert!(rel(volume(&mut s), folded) < 1e-12, "{} vs {folded}", volume(&mut s));
}

/// A jog's two bends and an edge flange's bend stay below 180°: a jog of 180° has no wall to run
/// between them, and a flange of 180° is a hem.
#[test]
fn a_jog_or_flange_of_180_degrees_is_refused() {
    let mut s = Session::default();
    strip(&mut s);
    let jog = json!({"points": [[0, 20, 1], [10, 20, 1]], "offset": 5, "angle": "180 deg", "fixed": [5, 5, 1]});
    let e = s.execute("sheet.jog", &jog).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("the fold angle must be between 0 and 180°"), "{e}");
    let e =
        s.execute("sheet.flange", &json!({"edges": [[5, 0, 1]], "height": 10, "angle": "180 deg"})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("the flange angle must be between 0 and 180°"), "{e}");
}

/// A fold line across the 100 x 60 plate's top face at x = `x_fold`, a parameter now `x` mm.
fn fold_line_at(s: &mut Session, x: f64) {
    run(s, "parameters.add", json!({"name": "x_fold", "expression": format!("{x} mm")}));
    run(s, "sketch.create", json!({"plane": "XY", "offset": 2.5, "name": "FoldLine"}));
    run(s, "sketch.line", json!({"points": [[x, 0.0], [x, 60.0]], "ids": ["fl"], "connect": false}));
    run(s, "sketch.constraint.horizontal_vertical", json!({"line": "fl", "mode": "vertical"}));
    run(s, "sketch.dimension", json!({"entities": ["origin", "fl.start"], "type": "horizontal", "value": "x_fold"}));
    run(s, "sketch.finish", json!({}));
}

/// The side the last feature, a fold, keeps put.
fn fold_stays(s: &Session) -> Option<solidcraft_doc::FoldSide> {
    match s.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::SheetFold { stays, .. }) => *stays,
        _ => None,
    }
}

/// A fold given a fixed point turns it into the side that stays as it is made, and keeps that
/// side wherever its line goes after (#6748). On the 100 x 60 plate folded at x = 60 with the
/// point at x = 80, the smaller side, right of the line drawn along +y as seen from the top (the
/// sheet's surface), stays put. Moved to x = 90, past the point, the line still keeps its right
/// side put: the 90 mm side left of it stands up, though the point now lies on it.
#[test]
fn a_fold_keeps_the_side_its_fixed_point_picked_when_its_line_moves_past_the_point() {
    let (t, r, k) = (2.5, 2.5, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    fold_line_at(&mut s, 60.0);
    run(&mut s, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl", "fixed": [80, 30, 2.5]}));
    assert_eq!(fold_stays(&s), Some(solidcraft_doc::FoldSide::Right));
    // The left side stands up as in fold_takes_the_bend_out_of_the_flat_sheet, its line at x:
    // the outer face at the zone's end, x + BA/2, less R + T; the leg x − BA/2 tall above the
    // bend; the right side flat out to x = 100.
    let check = |s: &mut Session, x: f64| {
        let b = bbox(s);
        assert!((b["min"][0].as_f64().unwrap_or(0.0) - (x + ba / 2.0 - r - t)).abs() < 1e-6, "{x}: {b}");
        assert!((b["max"][0].as_f64().unwrap_or(0.0) - 100.0).abs() < 1e-6, "{x}: {b}");
        assert!((b["max"][2].as_f64().unwrap_or(0.0) - (t + r + x - ba / 2.0)).abs() < 1e-6, "{x}: {b}");
    };
    check(&mut s, 60.0);
    run(&mut s, "parameters.change", json!({"name": "x_fold", "expression": "90 mm"}));
    assert_eq!(fold_stays(&s), Some(solidcraft_doc::FoldSide::Right));
    check(&mut s, 90.0);
}

/// Takes `stays` out of every fold in a design's file: the file a version from before folds kept
/// their side wrote (which also kept a fold's fixed point, put back where a test needs it).
fn strip_stays(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.get("type").and_then(Value::as_str) == Some("sheet_fold") {
                m.remove("stays");
            }
            m.values_mut().for_each(strip_stays);
        }
        Value::Array(a) => a.iter_mut().for_each(strip_stays),
        _ => {}
    }
}

/// A design saved before folds kept their side (a fold with no `stays`, with and without a fixed
/// point) gets each fold's side once, as it opens: the side the fold made then, the one making it
/// now stores. A parameter edit after that keeps it, where the side would have been decided again
/// from the areas (the line at x = 40: the left side is the smaller now) or from the point (the
/// line at x = 90: the point at x = 80 is left of it now).
#[test]
fn an_older_designs_fold_gets_its_side_once_as_it_opens_and_keeps_it() {
    use solidcraft_doc::FoldSide::{Left, Right};
    let (t, r, k) = (2.5, 2.5, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let near = |a: &Value, b: &Value| {
        let at = |v: &Value, m: &str, i: usize| v[m][i].as_f64().unwrap_or(f64::NAN);
        ["min", "max"].iter().all(|m| (0..3).all(|i| (at(a, m, i) - at(b, m, i)).abs() < 1e-9))
    };
    for (fixed, side, to) in [(None, Left, 40.0), (Some([80.0, 30.0, 2.5]), Right, 90.0)] {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        fold_line_at(&mut s, 60.0);
        let mut p = json!({"sketch": "FoldLine", "curve": "fl"});
        if let Some(f) = fixed {
            p["fixed"] = json!(f);
        }
        run(&mut s, "sheet.fold", p);
        assert_eq!(fold_stays(&s), Some(side), "{fixed:?}");
        let made = bbox(&mut s);
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        strip_stays(&mut file);
        let mut older = solidcraft_doc::Document::from_json(&file.to_string()).unwrap();
        // A fold made then kept the point it was given, which the one made now does not.
        if let Some([x, y, z]) = fixed {
            for f in &mut older.features {
                if let solidcraft_doc::FeatureKind::SheetFold { fixed: kept, .. } = &mut f.kind {
                    *kept = Some(solidcraft_doc::Position(cad_values::Vec3::new(x, y, z)));
                }
            }
        }
        assert!(older.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SheetFold { stays: None, .. })), "{fixed:?}");
        let mut s = Session::new(older);
        assert_eq!(fold_stays(&s), Some(side), "{fixed:?}: converted as it opens");
        let opened = bbox(&mut s);
        assert!(near(&opened, &made), "{fixed:?}: {opened} {made}");
        run(&mut s, "parameters.change", json!({"name": "x_fold", "expression": format!("{to} mm")}));
        assert_eq!(fold_stays(&s), Some(side), "{fixed:?}");
        // The side that moves stands up as in fold_takes_the_bend_out_of_the_flat_sheet, its line
        // at `to`: the right side's outer face at the zone's start, to − BA/2, plus R + T, its leg
        // 100 − to − BA/2 tall above the bend; the left side's at the zone's end, to + BA/2, less
        // R + T, its leg to − BA/2 tall.
        let (lo, hi, top) = match side {
            Left => (0.0, to - ba / 2.0 + r + t, t + r + 100.0 - to - ba / 2.0),
            Right => (to + ba / 2.0 - r - t, 100.0, t + r + to - ba / 2.0),
        };
        let b = bbox(&mut s);
        assert!((b["min"][0].as_f64().unwrap_or(f64::NAN) - lo).abs() < 1e-6, "{fixed:?}: {b}");
        assert!((b["max"][0].as_f64().unwrap_or(f64::NAN) - hi).abs() < 1e-6, "{fixed:?}: {b}");
        assert!((b["max"][2].as_f64().unwrap_or(f64::NAN) - top).abs() < 1e-6, "{fixed:?}: {b}");
    }
}

/// The last design format before folds kept their side (`fold-side-as-before`, format 97).
const BEFORE_FOLD_SIDE: u32 = 96;

/// A fold saved before folds kept their side, with no fixed point, folds the side it folded then
/// as the design opens (#10606): the larger side of the base itself (x < 60 here), though a tall
/// flange on the other side holds more of the sheet, which a fold made now keeps.
#[test]
fn an_older_designs_fold_keeps_the_side_the_build_that_saved_it_kept() {
    use solidcraft_doc::FoldSide::{Left, Right};
    let as_before = |d: &solidcraft_doc::Document| {
        d.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SheetFold { side_as_before: true, .. }))
    };
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2.5]], "height": 50}));
    fold_line_at(&mut s, 60.0);
    run(&mut s, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl"}));
    assert_eq!(fold_stays(&s), Some(Right));
    let made = bbox(&mut s);
    let volume_made = volume(&mut s);
    // The file such a build saved: no side on the fold, and a format before this change's (the
    // last without `fold-side-as-before`, which 0.69.0 folded into format 97).
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    strip_stays(&mut file);
    file["format"] = json!(solidcraft_doc::format::format_string(BEFORE_FOLD_SIDE));
    file.as_object_mut().unwrap().remove("format_pending");
    let older = solidcraft_doc::Document::from_json(&file.to_string()).unwrap();
    assert!(as_before(&older));
    let mut s = Session::new(older);
    assert_eq!(fold_stays(&s), Some(Left), "converted as it opens");
    assert!(!as_before(&s.doc), "the side is kept in `stays`, the mark dropped");
    // The base's left end lies where it was; folded the other way, it stood up from x = 60.
    let opened = bbox(&mut s);
    let min_x = |b: &Value| b["min"][0].as_f64().unwrap_or(f64::NAN);
    assert!(min_x(&opened).abs() < 1e-6, "{opened}");
    assert!(min_x(&made) > 50.0, "{made}");
    assert!((volume(&mut s) - volume_made).abs() < 1e-6 * volume_made);
}

#[test]
fn fold_carries_flanges_on_the_moving_side() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    // A flange on the left edge, then a fold between it and the rest.
    run(&mut s, "sheet.flange", json!({"edges": [[0, 30, 2.5]], "height": 20}));
    let v0 = volume(&mut s);
    fold_line(&mut s);
    run(&mut s, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl", "fixed": [90, 30, 2.5]}));
    // The flange rode along: it is above the plate now, nothing left at z < 0.
    let b = bbox(&mut s);
    assert!(b["min"][2].as_f64().unwrap_or(-1.0) > -1e-6, "{b}");
    let ba = FRAC_PI_2 * (2.5 + 0.44 * 2.5);
    let want = v0 - ba * 2.5 * 60.0 + FRAC_PI_2 * 2.5 * (2.5 + 1.25) * 60.0;
    assert!(rel(volume(&mut s), want) < 1e-4, "{} {want}", volume(&mut s));
    assert!(flat(&mut s)["bends"].as_array().map(Vec::len) == Some(2));
    // Errors: off the sheet, through the flange's bend.
    let mut e = Session::default();
    base(&mut e, 100.0, 60.0);
    assert!(e.execute("sheet.fold", &json!({"points": [[40, 0, 30], [40, 60, 30]]})).is_err());
    assert!(e.execute("sheet.fold", &json!({"points": [[40, 0, 2.5], [40, 60, 2.5]], "position": "sideways"})).is_err());
    assert!(e.execute("sheet.fold", &json!({"points": [[0.5, 0, 2.5], [0.5, 60, 2.5]]})).is_err(), "no material past the bend");
}

#[test]
fn fold_on_a_flange_panel() {
    let (t, r, k) = (2.5, 2.5, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 30}));
    let flat0 = flat(&mut s)["flat_size_mm"].clone();
    let v0 = volume(&mut s);
    // The flange stands up at the plate's y = 0 edge: its outer face is the body's min y.
    let y = bbox(&mut s)["min"][1].as_f64().unwrap_or(f64::NAN);
    run(&mut s, "sheet.fold", json!({"points": [[10, y, 18], [90, y, 18]]}));
    let f = flat(&mut s);
    for i in 0..2 {
        assert!(
            (f["flat_size_mm"][i].as_f64().unwrap_or(0.0) - flat0[i].as_f64().unwrap_or(1.0)).abs() < 1e-6,
            "the flat pattern keeps its size: {f}"
        );
    }
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(2));
    let len = f["bends"][1]["length"].as_f64().unwrap_or(0.0);
    assert!(len > 90.0, "{f}");
    let want = v0 - ba * t * len + FRAC_PI_2 * t * (r + t / 2.0) * len;
    assert!(rel(volume(&mut s), want) < 1e-4, "{} {want}", volume(&mut s));
    // The top part now leans over the plate (folded up, toward its top face).
    let b = bbox(&mut s);
    assert!(b["max"][2].as_f64().unwrap_or(99.0) < 25.0, "{b}");
    // Folding across the flange's own bend is refused.
    assert!(s.execute("sheet.fold", &json!({"points": [[50, y, 2], [50, y, 25]]})).is_err());
}

/// Main's #15365, on a sheet made from surfaces (#6748): a bend radius far below the sheet's
/// thickness but above 0 (0.0005 on a 1.2 sheet) keeps both its cylindrical faces, inner and
/// outer, and the body stays one closed shell. (Its radius-0 half is refused here: see
/// `a_bend_radius_of_0_is_refused_wherever_it_is_given`.)
#[test]
fn a_tiny_bend_radius_keeps_both_cylindrical_faces() {
    let (t, k, w) = (1.2, 0.44, 60.0);
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Tiny", "thickness": t, "k_factor": k, "bend_radius": 0.0005, "active": true}));
    base(&mut s, 100.0, w);
    let fixed = json!([10, 30, t]);
    run(&mut s, "sheet.fold", json!({"points": [[80, 0, t], [80, w, t]], "fixed": fixed, "flip": false, "radius": 0.0005}));
    let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failing.is_empty(), "{failing:?}");
    let body = &s.model.state().bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1, "{:?}", body.validity());
    let cylinders = body.faces(1e-6).map(|f| f.iter().filter(|f| f.plane_normal.is_none()).count()).unwrap_or(0);
    assert_eq!(cylinders, 2, "a tiny radius keeps both cylindrical faces");
}

#[test]
fn fold_through_cut_outs() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    // A slot across the fold line (edges along and across the bend).
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 20], "p1": [50, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    let mut plain = Session::default();
    base(&mut plain, 100.0, 60.0);
    fold_line(&mut plain);
    run(&mut plain, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl"}));
    fold_line(&mut s);
    run(&mut s, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl"}));
    let f = flat(&mut s);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1), "{f}");
    let (v, vp) = (volume(&mut s), volume(&mut plain));
    // The slot takes 20 x 20 of the flat sheet; across the bend it removes the bend's share.
    assert!(v < vp - 900.0 && v > vp - 1100.0, "{v} {vp}");
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - (15000.0 - 1000.0)).abs() < 1e-3, "{}", volume(&mut s));
    // A round hole across the bend folds too: its edge runs over the bend as a curve on the
    // bend's cylinder, and unfolds to the same round hole.
    let mut c = Session::default();
    base(&mut c, 100.0, 60.0);
    run(&mut c, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut c, "sketch.circle.center", json!({"center": [40, 30], "radius": 5}));
    run(&mut c, "sketch.finish", json!({}));
    run(&mut c, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    fold_line(&mut c);
    run(&mut c, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl"}));
    let f = flat(&mut c);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1), "{f}");
    let folded = volume(&mut c);
    assert!(folded < 15000.0 - 150.0, "{folded}");
    run(&mut c, "sheet.unfold", json!({}));
    let want = 15000.0 - std::f64::consts::PI * 25.0 * 2.5;
    assert!((volume(&mut c) - want).abs() < 0.05, "{} vs {want}", volume(&mut c));
}

#[test]
fn flange_edges_are_named_and_follow_the_base_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 100}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let base = s.doc.features.last().map_or(0, |f| f.id);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2.5]], "height": 20, "name": "Side"}));
    let side = s.doc.find_feature("Side").cloned().unwrap();
    // The model's name for the edge picked: where the base's rim on the sketch line `l2` meets
    // its top (#7990: a sheet has no edge names of its own).
    assert_eq!(side.edge_names, vec![format!("F{base}:side:l2|F{base}:top")]);
    let v0 = volume(&mut s);
    // Narrower base: the flange stays on the right edge (now at x = 40).
    let name = d["param"].as_str().or_else(|| d["name"].as_str()).map(str::to_string).unwrap_or_else(|| "d1".into());
    run(&mut s, "parameters.change", json!({"name": name, "expression": "40"}));
    let b = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    let w = b["max"][0].as_f64().unwrap_or(0.0) - b["min"][0].as_f64().unwrap_or(0.0);
    assert!((w - 40.0).abs() < 1e-3 && b["max"][2].as_f64().unwrap_or(0.0) > 19.0, "{b}");
    assert!(volume(&mut s) < v0);
    let id = side.id;
    assert_eq!(s.model.result(id).and_then(|r| r.warning.clone()), None);
    // A hem on the flange's far edge is named after the flange's far rim, which is named after
    // the base's rim the flange stands on.
    let top = b["max"][2].as_f64().unwrap_or(0.0);
    let x = b["max"][0].as_f64().unwrap_or(0.0);
    run(&mut s, "sheet.hem", json!({"edges": [[x, 30, top]], "length": 6, "name": "H"}));
    let h = s.doc.find_feature("H").cloned().unwrap();
    assert!(h.edge_names[0].contains(&format!("F{id}:far:F{base}:side:l2")), "{:?}", h.edge_names);
}

/// A flange or hem keeps its named edge when the point picked on it ends up at an end of it, a
/// corner of the plate: there the pick is as near the edge beside it, and read there it took
/// whichever of the two came first in the plate's outline, whatever the name said. First as a
/// user meets it: an edge picked where the plate's end then moves to (its width or height
/// changed), on each side of a 200 x 60 plate. Then a saved pick at each end of each edge.
#[test]
fn a_named_edge_picked_at_its_corner_keeps_its_flange_and_hem() {
    fn plate(s: &mut Session) -> (String, String) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 60]}));
        let param = |d: Value| d["param"].as_str().or_else(|| d["name"].as_str()).map(str::to_string).unwrap_or_default();
        let width = param(run(s, "sketch.dimension", json!({"entities": ["l1"], "value": 200})));
        let height = param(run(s, "sketch.dimension", json!({"entities": ["l2"], "value": 60})));
        run(s, "sketch.finish", json!({}));
        run(s, "sheet.flange", json!({"sketch": "Base"}));
        (width, height)
    }
    fn edge(s: &mut Session, hem: bool, at: [f64; 2]) {
        let at = [at[0], at[1], 2.5];
        if hem {
            run(s, "sheet.hem", json!({"edges": [at], "length": 9, "name": "Edge"}));
        } else {
            run(s, "sheet.flange", json!({"edges": [at], "height": 30, "name": "Edge"}));
        }
        assert!(no_errors_or_warnings(s), "{:?}", s.model.results);
        let named = s.doc.find_feature("Edge").map(|f| f.edge_names.clone()).unwrap_or_default();
        assert!(named.first().is_some_and(|n| !n.is_empty()), "{named:?}");
    }
    for hem in [false, true] {
        // Picked on an edge where the plate's end comes to: the same part as the edge picked at
        // its middle on the smaller plate.
        for (pick, mid, width, height) in [
            ([100.0, 0.0], [50.0, 0.0], "100", "60"),
            ([100.0, 60.0], [50.0, 60.0], "100", "60"),
            ([0.0, 30.0], [0.0, 15.0], "200", "30"),
            ([200.0, 30.0], [200.0, 15.0], "200", "30"),
        ] {
            let case = format!("hem {hem}, picked at {pick:?}, plate {width} x {height}");
            let mut want = Session::default();
            let (w, h) = plate(&mut want);
            run(&mut want, "parameters.change", json!({"name": w, "expression": width}));
            run(&mut want, "parameters.change", json!({"name": h, "expression": height}));
            edge(&mut want, hem, mid);
            let mut s = Session::default();
            let (w, h) = plate(&mut s);
            edge(&mut s, hem, pick);
            run(&mut s, "parameters.change", json!({"name": w, "expression": width}));
            run(&mut s, "parameters.change", json!({"name": h, "expression": height}));
            assert!(no_errors_or_warnings(&s), "{case}: {:?}", s.model.results);
            let (got, v) = (volume(&mut s), volume(&mut want));
            assert!(rel(got, v) < 1e-9, "{case}: {got} vs {v}");
        }
        // A saved pick at either end of an edge, its name kept.
        for (mid, ends) in [
            ([100.0, 0.0], [[0.0, 0.0], [200.0, 0.0]]),
            ([200.0, 30.0], [[200.0, 0.0], [200.0, 60.0]]),
            ([100.0, 60.0], [[200.0, 60.0], [0.0, 60.0]]),
            ([0.0, 30.0], [[0.0, 60.0], [0.0, 0.0]]),
        ] {
            for end in ends {
                let case = format!("hem {hem}, edge at {mid:?}, saved pick at {end:?}");
                let mut s = Session::default();
                plate(&mut s);
                edge(&mut s, hem, mid);
                let v0 = volume(&mut s);
                let corner = solidcraft_doc::Position(cad_values::Vec3::new(end[0], end[1], 2.5));
                {
                    let doc = std::sync::Arc::make_mut(&mut s.doc);
                    for f in doc.features.iter_mut().filter(|f| f.name == "Edge") {
                        match &mut f.kind {
                            solidcraft_doc::FeatureKind::SheetFlange { edges, .. } => edges.iter_mut().for_each(|e| e.point = corner),
                            solidcraft_doc::FeatureKind::SheetHem { edges, .. } => edges.iter_mut().for_each(|e| *e = corner),
                            _ => {}
                        }
                    }
                }
                s.refresh();
                assert!(no_errors_or_warnings(&s), "{case}: {:?}", s.model.results);
                let v1 = volume(&mut s);
                assert!(rel(v1, v0) < 1e-9, "{case}: {v1} vs {v0}");
            }
        }
    }
}

/// With no fixed side, the larger side stays whichever side of the line it is on (QA s22).
#[test]
fn fold_keeps_the_larger_side_either_way() {
    for (w, line, moving_right) in [(60.0, 40.0, true), (100.0, 40.0, false)] {
        let mut s = Session::default();
        base(&mut s, w, 40.0);
        run(&mut s, "sheet.fold", json!({"points": [[line, 0, 2.5], [line, 40, 2.5]]}));
        let b = bbox(&mut s);
        let (x0, x1) = (b["min"][0].as_f64().unwrap_or(0.0), b["max"][0].as_f64().unwrap_or(0.0));
        if moving_right {
            assert!(x0.abs() < 1e-6 && x1 < line + 5.0, "the left (larger) part stays: {b}");
        } else {
            assert!((x1 - w).abs() < 1e-6 && x0 > line - 5.0, "the right (larger) part stays: {b}");
        }
    }
}

/// A 100 x 60 plate with a 90° flange up from its y = 0 edge (steel: 2.5 thick, R = T, K 0.44).
/// The flange's inner face is the plane y = 2.5 and its outer face y = 0; it stands from z = 5.
fn plate_with_flange(s: &mut Session) {
    base(s, 100.0, 60.0);
    run(s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
}

/// A circle sketch on `plane`, finished.
fn circle_sketch(s: &mut Session, name: &str, plane: Value, center: [f64; 2], diameter: f64) -> Value {
    let made = run(s, "sketch.create", json!({"plane": plane, "name": name}));
    run(s, "sketch.circle.center", json!({"center": center, "diameter": diameter}));
    run(s, "sketch.finish", json!({}));
    made
}

fn cut_through(s: &mut Session, sketch: &str) {
    run(s, "solid.extrude", json!({"sketch": sketch, "through_all": true, "direction": "negative", "operation": "cut"}));
}

fn contains(s: &Session, p: [f64; 3]) -> bool {
    s.model
        .state()
        .bodies
        .first()
        .is_some_and(|b| b.body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside)
}

#[test]
fn a_sketch_on_a_flange_face_attaches_to_its_panel() {
    // Sketch coordinates on a sheet face are the flat pattern's: the flange panel starts at
    // y = 5 − BA and runs on toward −y, so a hole 7 mm up the face is at y = 5 − BA − 7.
    let ba = FRAC_PI_2 * (2.5 + 0.44 * 2.5);
    let hole = PI * 1.8 * 1.8 * 2.5;
    let mut s = Session::default();
    plate_with_flange(&mut s);
    let v0 = volume(&mut s);
    let made = circle_sketch(&mut s, "Holes", json!({"face": [50, 2.5, 12]}), [30.0, 5.0 - ba - 7.0], 3.6);
    assert_eq!(made["attachment"], "exact_face");
    // The sketch keeps the face's name, the model's: the flange's top, after the base's rim on the
    // sketch line `l1` it stands on.
    let sketch = s.doc.find_feature("Holes").cloned().unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &sketch.kind else { panic!("{:?}", sketch.kind) };
    let name = solidcraft_doc::face_anchor::plane_face_anchor(plane).map(|a| a.target.name.clone()).unwrap_or_default();
    assert!(name.starts_with('F') && name.contains(":top:F") && name.ends_with(":side:l1"), "{name}");
    // A cut through the flange from that sketch is a round hole 7 mm up the face, at x = 30.
    run(&mut s, "solid.extrude", json!({"sketch": "Holes", "distance": 2.5, "direction": "negative", "operation": "cut"}));
    assert!((v0 - volume(&mut s) - hole).abs() < 0.1, "{}", v0 - volume(&mut s));
    assert!(!contains(&s, [30.0, 1.25, 12.0]) && contains(&s, [30.0, 1.25, 14.5]) && contains(&s, [33.0, 1.25, 12.0]));
    let f = flat(&mut s);
    let cut = f["cutouts"][0].as_array().cloned().unwrap_or_default();
    assert!(!cut.is_empty(), "{f}");
    for p in &cut {
        let (x, y) = (p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN));
        assert!(((x - 30.0).det_hypot(y - (5.0 - ba - 7.0)) - 1.8).abs() < 1e-3, "({x}, {y})");
    }
    // `fixed: true` still freezes the picked plane instead of attaching to the panel.
    let frozen = circle_sketch(&mut s, "Frozen", json!({"face": [50, 2.5, 12], "fixed": true}), [0.0, 0.0], 1.0);
    assert_eq!(frozen["attachment"], "fixed");
}

/// The same sketch on the flange face of the design opened again from a file that keeps its
/// model: the face's frame is still the flat pattern's, so the hole drawn 7 mm up the face in it
/// is cut where it is in the design never saved, at x = 30, z = 12.
#[test]
fn a_sketch_on_a_flange_face_of_a_reopened_design_is_in_the_flat_patterns_frame() {
    let ba = FRAC_PI_2 * (2.5 + 0.44 * 2.5);
    let mut s = Session::default();
    plate_with_flange(&mut s);
    let path = std::env::temp_dir().join(format!("solidcraft-flange-frame-{}.solidcraft", std::process::id()));
    std::fs::write(&path, s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap()).unwrap();
    let mut t = Session::default();
    let opened = t.execute("doc.open", &json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    opened.unwrap();
    assert!(t.model.results.iter().zip(&s.model.results).all(|(a, b)| a.ms == b.ms), "taken from the file, not evaluated");
    let made = circle_sketch(&mut t, "Holes", json!({"face": [50, 2.5, 12]}), [30.0, 5.0 - ba - 7.0], 3.6);
    assert_eq!(made["attachment"], "exact_face");
    run(&mut t, "solid.extrude", json!({"sketch": "Holes", "distance": 2.5, "direction": "negative", "operation": "cut"}));
    assert!(!contains(&t, [30.0, 1.25, 12.0]) && contains(&t, [30.0, 1.25, 14.5]) && contains(&t, [33.0, 1.25, 12.0]));
}

/// The thickness of a sheet comes from a parameter: the flange's face moves with it, and a
/// sketch frozen on the old plane cuts a blind pocket in the thicker sheet. The attached
/// sketch cuts the same hole as one drawn on the thicker sheet in the first place.
#[test]
fn a_sketch_on_a_sheet_face_follows_the_sheet_when_its_thickness_changes() {
    let build = |t: f64, then: Option<f64>| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "T", "expression": format!("{t} mm")}));
        run(&mut s, "sheet.manage_rules", json!({"name": "AL", "thickness": "T", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
        base(&mut s, 100.0, 60.0);
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, t]], "height": 20}));
        // The hole is drawn 10 mm up the 2 mm flange, in the flat pattern: its bend ends at
        // y = T + R = 3 and the bend allowance is (R + T/2)·π/2 = π. The coordinates stay as they are.
        let flat_y = 3.0 - PI - 10.0;
        circle_sketch(&mut s, "Holes", json!({"face": [50, t, 12]}), [30.0, flat_y], 6.0);
        run(&mut s, "sketch.create", json!({"plane": {"face": [10, 30, t]}, "offset": "5 mm", "name": "Above"}));
        run(&mut s, "sketch.finish", json!({}));
        let v0 = volume(&mut s);
        cut_through(&mut s, "Holes");
        if let Some(t2) = then {
            let r = run(&mut s, "parameters.change", json!({"name": "T", "expression": format!("{t2} mm")}));
            assert_eq!(r["errors"], json!([]), "{r}");
        }
        (s, v0)
    };
    let (mut grown, _) = build(2.0, Some(3.0));
    let (mut direct, v_direct) = build(3.0, None);
    let (vg, vd) = (volume(&mut grown), volume(&mut direct));
    // The hole is the cylinder Ø6 × 3 through the thicker sheet, as if drawn there at first.
    assert!((v_direct - vd - PI * 9.0 * 3.0).abs() < 0.1, "{}", v_direct - vd);
    assert!(rel(vg, vd) < 1e-9, "{vg} {vd}");
    let (fg, fd) = (flat(&mut grown), flat(&mut direct));
    assert_eq!(fg["pockets"], json!([]), "a blind pocket instead of the hole: {fg}");
    assert_eq!(fg["cutouts"], fd["cutouts"]);
    // The thicker flange's panel starts at flat y = 4 − 3.927 and z = T + R = 4, so the hole is
    // 10.215 mm up it: through the whole 3 mm.
    assert!(!contains(&grown, [30.0, 1.5, 14.2]) && !contains(&grown, [30.0, 0.2, 14.2]) && contains(&grown, [30.0, 1.5, 19.0]));
    // The sketch offset from the base's top face moved up with it: 3 + 5.
    let plane = run(&mut grown, "sketch.inspect", json!({"sketch": "Above"}))["plane"]["origin"][2].as_f64().unwrap_or(f64::NAN);
    assert!((plane - 8.0).abs() < 1e-9, "{plane}");
}

#[test]
fn sketches_on_the_top_and_bottom_faces_of_a_sheet_survive_unfold_refold_and_reopen() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    // The top face's coordinates are the base sketch's; the bottom face's mirror y, as seen from below.
    circle_sketch(&mut s, "Top", json!({"face": [30, 20, 2.5]}), [30.0, 20.0], 4.0);
    circle_sketch(&mut s, "Bottom", json!({"face": [60, 20, 0]}), [60.0, -20.0], 4.0);
    cut_through(&mut s, "Top");
    cut_through(&mut s, "Bottom");
    let want = 15000.0 - 2.0 * PI * 4.0 * 2.5;
    assert!((volume(&mut s) - want).abs() < 0.1, "{}", volume(&mut s));
    let holes = |f: &Value| {
        let mut centres: Vec<(f64, f64)> = f["cutouts"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|c| {
                let pts: Vec<(f64, f64)> = c
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|p| (p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN)))
                    .collect();
                let n = pts.len().max(1) as f64;
                (pts.iter().map(|p| p.0).sum::<f64>() / n, pts.iter().map(|p| p.1).sum::<f64>() / n)
            })
            .collect();
        centres.sort_by(|a, b| a.0.total_cmp(&b.0));
        centres
    };
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({}));
        }
        let centres = holes(&flat(&mut s));
        assert_eq!(centres.len(), 2, "{centres:?}");
        assert!((centres[0].0 - 30.0).abs() < 0.01 && (centres[0].1 - 20.0).abs() < 0.01, "{centres:?}");
        assert!((centres[1].0 - 60.0).abs() < 0.01 && (centres[1].1 - 20.0).abs() < 0.01, "{centres:?}");
        assert!((volume(&mut s) - want).abs() < 0.1);
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&mut reopened) - want).abs() < 0.1);
    assert_eq!(holes(&flat(&mut reopened)), holes(&flat(&mut s)));
}

#[test]
fn a_sketch_made_on_the_unfolded_sheet_lands_on_the_flange_after_refolding() {
    let ba = FRAC_PI_2 * (2.5 + 0.44 * 2.5);
    let mut s = Session::default();
    plate_with_flange(&mut s);
    let v0 = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    // Unfolded, the flange lies in the sheet's plane: the one flat face covers it too.
    let y = 5.0 - ba - 7.0;
    circle_sketch(&mut s, "Holes", json!({"face": [30, y, 2.5]}), [30.0, y], 3.6);
    cut_through(&mut s, "Holes");
    run(&mut s, "sheet.refold", json!({}));
    assert!((v0 - volume(&mut s) - PI * 1.8 * 1.8 * 2.5).abs() < 0.1, "{}", v0 - volume(&mut s));
    assert!(!contains(&s, [30.0, 1.25, 12.0]) && contains(&s, [30.0, 1.25, 14.5]));
}

#[test]
fn a_sketch_on_a_sheet_face_reports_a_lost_attachment_instead_of_moving_to_another_face() {
    let mut s = Session::default();
    plate_with_flange(&mut s);
    circle_sketch(&mut s, "Holes", json!({"face": [50, 2.5, 12]}), [30.0, -8.0], 3.6);
    let id = s.doc.find_feature("Holes").map(|f| f.id).unwrap_or(0);
    let status = |s: &Session| s.placed_document().sketch_face_attachment(id, &s.model);
    assert!(matches!(status(&s), solidcraft_doc::FaceAttachmentStatus::Healthy { .. }), "{:?}", status(&s));
    // With the flange suppressed there is no such face; the base's top face is not a substitute.
    run(&mut s, "timeline.suppress", json!({"feature": "EdgeFlange1", "suppressed": true}));
    let error = run(&mut s, "timeline.inspect", json!({"feature": "Holes"}))["error"].as_str().unwrap_or_default().to_string();
    assert!(!error.is_empty(), "the sketch's face is gone");
    let solidcraft_doc::FaceAttachmentStatus::Lost { message, repair_plane } = status(&s) else { panic!("{:?}", status(&s)) };
    assert!(message.contains("lost face attachment") && repair_plane.is_some(), "{message}");
    // Redefine Sketch Plane repairs it on another face, here the base's top (its sketch keeps its geometry).
    let repaired = run(&mut s, "sketch.redefine", json!({"sketch": "Holes", "plane": {"face": [10, 30, 2.5]}}));
    assert_eq!(repaired["attachment"], "exact_face");
    assert!(run(&mut s, "timeline.inspect", json!({"feature": "Holes"}))["error"].is_null());
    assert!(matches!(status(&s), solidcraft_doc::FaceAttachmentStatus::Healthy { .. }));
    // The flange is back, and a sketch attached to it again is healthy.
    run(&mut s, "timeline.suppress", json!({"feature": "EdgeFlange1", "suppressed": false}));
    let again = run(&mut s, "sketch.redefine", json!({"sketch": "Holes", "plane": {"face": [50, 2.5, 12]}}));
    assert_eq!(again["attachment"], "exact_face");
    assert!(run(&mut s, "timeline.inspect", json!({"feature": "Holes"}))["error"].is_null());
    assert!(matches!(status(&s), solidcraft_doc::FaceAttachmentStatus::Healthy { .. }));
}

/// The last design format without `sheet-face-names`, which 0.45.0-rc.4 folded into format 62
/// (`crates/doc/src/format/v62/sheet-face-names.rs`). A fixed number, not `FORMAT - 1`, so the
/// older design stays older when later changes are pending.
const BEFORE_SHEET_FACE_NAMES: u32 = 61;

/// A design saved before #6748 keeps a sketch on a base flange's sheet by the sheet's own name for
/// its face, with no anchor: `sheet:Body1:base:top`, `sheet:Body1:base:bottom`. It opens with each
/// sketch on that face by the model's name for it, `F<base flange>:top` and `:bottom` (format
/// 62's sheet-face-names), and their holes cut the sheet as they did: the 100 x 60 x 2.5 plate,
/// 15000 mm³, less two 4 mm holes through it, 2 · π · 2² · 2.5 = 20π ≈ 62.83 mm³.
#[test]
fn sketches_saved_on_a_base_flanges_faces_by_the_sheets_names_open_on_those_faces() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    circle_sketch(&mut s, "Top", json!({"face": [30, 20, 2.5]}), [30.0, 20.0], 4.0);
    circle_sketch(&mut s, "Bottom", json!({"face": [60, 20, 0]}), [60.0, -20.0], 4.0);
    cut_through(&mut s, "Top");
    cut_through(&mut s, "Bottom");
    let want = 15000.0 - 2.0 * PI * 4.0 * 2.5;
    assert!((volume(&mut s) - want).abs() < 0.1, "{}", volume(&mut s));
    let b = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SheetBase { .. })).map_or(0, |f| f.id);
    // As a design from before saved them: by the sheet's names for the faces, with no anchor, at
    // the last format without sheet-face-names.
    let mut older: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for (sketch, side) in [("Top", "top"), ("Bottom", "bottom")] {
        let f = older["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == sketch).unwrap();
        let plane = f["plane"].as_object_mut().unwrap();
        plane.remove("anchor");
        plane.insert("name".into(), json!(format!("sheet:Body1:base:{side}")));
    }
    older["format"] = json!(solidcraft_doc::format::format_string(BEFORE_SHEET_FACE_NAMES));
    older.as_object_mut().unwrap().remove("format_pending");
    let doc = solidcraft_doc::Document::from_json(&older.to_string()).unwrap();
    for (sketch, side) in [("Top", "top"), ("Bottom", "bottom")] {
        let Some(solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { name, anchor: None, .. }, .. }) =
            doc.find_feature(sketch).map(|f| &f.kind)
        else {
            panic!("{sketch}: {:?}", doc.find_feature(sketch));
        };
        assert_eq!(name.as_deref(), Some(format!("F{b}:{side}").as_str()));
    }
    let mut reopened = Session::new(doc);
    assert!(
        reopened.model.results.iter().all(|x| x.error.is_none()),
        "{:?}",
        reopened.model.results.iter().map(|x| (&x.name, &x.error)).collect::<Vec<_>>()
    );
    assert!((volume(&mut reopened) - want).abs() < 0.1, "{}", volume(&mut reopened));
}

#[test]
fn renaming_a_sheet_body_keeps_its_sketches_on_their_faces() {
    let mut s = Session::default();
    plate_with_flange(&mut s);
    let v0 = volume(&mut s);
    circle_sketch(&mut s, "Holes", json!({"face": [50, 2.5, 12]}), [30.0, -8.0], 3.6);
    run(&mut s, "sketch.create", json!({"plane": {"face": [10, 30, 2.5]}, "offset": "5 mm", "name": "Above"}));
    run(&mut s, "sketch.finish", json!({}));
    let base = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SheetBase { .. })).map_or(0, |f| f.id);
    run(&mut s, "body.rename", json!({"body": "Body1", "name": "Bracket"}));
    for (sketch, face) in [("Holes", ":side:l1".to_string()), ("Above", format!("F{base}:top"))] {
        let feature = s.doc.find_feature(sketch).cloned().unwrap();
        let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &feature.kind else { panic!("{:?}", feature.kind) };
        let anchor = solidcraft_doc::face_anchor::plane_face_anchor(plane);
        assert!(anchor.is_some_and(|a| a.target.body == "Bracket" && a.target.name.ends_with(&face)), "{sketch}: {:?}", feature.kind);
        assert!(run(&mut s, "timeline.inspect", json!({"feature": sketch}))["error"].is_null(), "{sketch}");
    }
    cut_through(&mut s, "Holes");
    assert!((v0 - volume(&mut s) - PI * 1.8 * 1.8 * 2.5).abs() < 0.1, "{}", v0 - volume(&mut s));
}

/// A tray shrunk by a parameter change unfolds like the same tray built at that size. The
/// sketch solved again leaves its corners ~1e-13 mm off, and the flat pattern's planar
/// arrangement used to drop a bend zone through a gap that small: "planar region arrangement
/// failed", for W alone or both sizes, at 72° or 90°, while growing the tray worked.
#[test]
fn tray_shrunk_by_a_parameter_unfolds_like_one_built_at_that_size() {
    for angle in [72.0, 90.0] {
        let tray = |s: &mut Session, w: f64, h: f64| {
            run(s, "parameters.add", json!({"name": "W", "expression": format!("{w} mm")}));
            run(s, "parameters.add", json!({"name": "H", "expression": format!("{h} mm")}));
            run(s, "sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
            run(s, "sketch.create", json!({"plane": "XY", "name": "Tray"}));
            run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [w, h]}));
            run(s, "sketch.constraint.fix", json!({"entities": ["p1"]}));
            run(s, "sketch.dimension", json!({"entities": ["l1"], "value": "W"}));
            run(s, "sketch.dimension", json!({"entities": ["l2"], "value": "H"}));
            run(s, "sketch.finish", json!({}));
            run(s, "sheet.flange", json!({"type": "base", "sketch": "Tray"}));
            let edges = json!([[w / 2.0, 0, 2], [w, h / 2.0, 2], [w / 2.0, h, 2], [0, h / 2.0, 2]]);
            run(s, "sheet.flange", json!({"type": "edge", "edges": edges, "height": 38.6, "angle": angle}));
            run(s, "sheet.unfold", json!({}));
        };
        let mut direct = Session::default();
        tray(&mut direct, 400.0, 300.0);
        let want = flat(&mut direct)["flat_size_mm"].clone();
        let mut shrunk = Session::default();
        tray(&mut shrunk, 2000.0, 2500.0);
        for (name, expr) in [("W", "400 mm"), ("H", "300 mm")] {
            let r = run(&mut shrunk, "parameters.change", json!({"name": name, "expression": expr}));
            assert_eq!(r["errors"], json!([]), "{angle}° {name} = {expr}: {r}");
        }
        let got = flat(&mut shrunk)["flat_size_mm"].clone();
        for k in 0..3 {
            assert!((got[k].as_f64().unwrap() - want[k].as_f64().unwrap()).abs() < 1e-9, "{angle}°: {got} {want}");
        }
        assert!(rel(volume(&mut shrunk), volume(&mut direct)) < 1e-9, "{angle}°");
    }
}

/// A 55 x 30 plate whose bottom edge bends up by 1 in 100 over its last 5 mm, with a flange on
/// the straight 50 mm, unfolds at any turn. The flange keeps its start rounded to the
/// nanometre, so its bend zone meets the plate a fraction of a nanometre off the corner, and
/// the bent piece of edge, a hair from the zone's edge, crosses it a few hundredths of a
/// micrometre before the corner. Split there, the piece left a sliver shorter than the
/// tolerance, which the flat pattern's union took for a second way out of the corner and
/// closed as a loop of its own: "planar region arrangement failed" at 46 of these 90 turns.
#[test]
fn a_flange_beside_a_slightly_bent_edge_unfolds_at_any_turn() {
    // Base 55 x 30 less the 5 x 0.05 triangle under the bent piece; bend π and leg 17 along 50.
    let area = 55.0 * 30.0 - 5.0 * 0.05 / 2.0 + 50.0 * (PI + 17.0);
    let mut failed = Vec::new();
    for k in 0..90 {
        let turn = (k as f64).to_radians();
        let at = |x: f64, y: f64| [x * turn.det_cos() - y * turn.det_sin(), x * turn.det_sin() + y * turn.det_cos()];
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        let outline = [(95.0, 50.05), (100.0, 50.0), (150.0, 50.0), (150.0, 80.0), (95.0, 80.0)].map(|(x, y)| at(x, y));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Outline"}));
        let [x, y] = at(125.0, 50.0);
        run(&mut s, "sheet.flange", json!({"edges": [[x, y, 2]], "height": 20, "angle": 90, "radius": 1, "position": "outside"}));
        if let Err(e) = s.execute("sheet.unfold", &json!({})) {
            failed.push(format!("{k}°: {e}"));
            continue;
        }
        let f = flat(&mut s);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{k}°: {f}");
        assert!((flat_area(&f) - area).abs() < 1e-6, "{k}°: {} vs {area}", flat_area(&f));
        assert!(rel(volume(&mut s), area * 2.0) < 1e-4, "{k}°: {} vs {}", volume(&mut s), area * 2.0);
    }
    assert!(failed.is_empty(), "{} of 90 turns: {failed:?}", failed.len());
}

#[test]
fn the_bend_table_and_the_dxf_follow_what_flat_cuts_leave_of_a_bend() {
    // A 200 x 100 plate with a 40 mm flange along y = 0: the bend's centre line runs at y = -pi/2
    // (R 1, T 2, K 0.5: a bend allowance of pi) from x = 0 to 200.
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "2 mm", "active": true}));
    base(&mut s, 200.0, 100.0);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 0, 2]], "height": 40, "angle": 90, "radius": 1, "position": "outside"}));
    // (bend number, length, start x, end x) of every row; all on the centre line.
    let rows = |s: &mut Session| -> Vec<(u64, f64, f64, f64)> {
        let f = flat(s);
        let num = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        f["bends"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|b| {
                assert!((num(&b["start"][1]) + FRAC_PI_2).abs() < 1e-9 && (num(&b["end"][1]) + FRAC_PI_2).abs() < 1e-9, "{b}");
                (b["bend"].as_u64().unwrap_or(0), num(&b["length"]), num(&b["start"][0]), num(&b["end"][0]))
            })
            .collect()
    };
    let close = |got: &[(u64, f64, f64, f64)], want: &[(u64, f64, f64, f64)]| {
        got.len() == want.len()
            && got.iter().zip(want).all(|(g, w)| g.0 == w.0 && (g.1 - w.1).abs() < 1e-9 && (g.2 - w.2).abs() < 1e-9 && (g.3 - w.3).abs() < 1e-9)
    };
    // The DXF's bend lines: both ends' x of every LINE along the centre line, left to right; the
    // BEND_UP layer holds nothing else.
    let bend_lines = |s: &mut Session| -> Vec<(f64, f64)> {
        let text = run(s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
        let file = solidcraft_io::read_dxf_file(&text).unwrap();
        let on_layer = file.entities().iter().filter(|entity| file.layer(entity.layer()).unwrap().name() == "BEND_UP").count();
        let mut found: Vec<(f64, f64)> = solidcraft_io::read_dxf(&text)
            .unwrap()
            .iter()
            .filter_map(|g| match g {
                solidcraft_io::Geom2::Line(a, b) if (a.y + FRAC_PI_2).abs() < 1e-6 && (b.y + FRAC_PI_2).abs() < 1e-6 => {
                    Some((a.x.min(b.x), a.x.max(b.x)))
                }
                _ => None,
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(found.len(), on_layer, "{text}");
        found
    };
    assert!(close(&rows(&mut s), &[(1, 200.0, 0.0, 200.0)]), "{:?}", rows(&mut s));
    assert_eq!(bend_lines(&mut s).len(), 1);
    // A flat cut takes the flange's left half, its bend and a strip of the base.
    run(&mut s, "sheet.unfold", json!({}));
    rectangle_tool(&mut s, "Half", [-10.0, -60.0], [100.0, 10.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Half", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    assert!(close(&rows(&mut s), &[(1, 100.0, 100.0, 200.0)]), "{:?}", rows(&mut s));
    let lines = bend_lines(&mut s);
    assert!(lines.len() == 1 && (lines[0].0 - 100.0).abs() < 1e-6 && (lines[0].1 - 200.0).abs() < 1e-6, "{lines:?}");
    let csv = run(&mut s, "sheet.export_bend_table", json!({}));
    let text = csv["text"].as_str().unwrap_or_default();
    assert_eq!((text.lines().count(), csv["bends"].as_u64()), (2, Some(1)), "{text}");
    assert!(
        text.lines()
            .nth(1)
            .is_some_and(|l| l.contains(",1,90.000000000,up,1.000000000,3.141592654,100.000000000,100.000000000,") && l.ends_with(",90.000000000")),
        "{text}"
    );
    // A slot across what is left splits the bend: a row and a line for each piece, both bend 1.
    run(&mut s, "sheet.unfold", json!({}));
    rectangle_tool(&mut s, "Slot", [140.0, -20.0], [160.0, 10.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    assert!(close(&rows(&mut s), &[(1, 40.0, 100.0, 140.0), (1, 40.0, 160.0, 200.0)]), "{:?}", rows(&mut s));
    let lines = bend_lines(&mut s);
    assert!(lines.len() == 2 && (lines[0].1 - 140.0).abs() < 1e-6 && (lines[1].0 - 160.0).abs() < 1e-6, "{lines:?}");
    let csv = run(&mut s, "sheet.export_bend_table", json!({}));
    assert_eq!((csv["text"].as_str().unwrap_or_default().lines().count(), csv["bends"].as_u64()), (3, Some(2)));
    // Unfolded, the flat pattern lists the same pieces.
    run(&mut s, "sheet.unfold", json!({}));
    assert!(close(&rows(&mut s), &[(1, 40.0, 100.0, 140.0), (1, 40.0, 160.0, 200.0)]), "{:?}", rows(&mut s));
}

/// The flat pattern's area: its outline loops less its cut-outs.
fn flat_area(f: &Value) -> f64 {
    let loops = |k: &str| -> f64 {
        let all = f[k].as_array().cloned().unwrap_or_default();
        all.iter()
            .map(|l| {
                let pts: Vec<(f64, f64)> = l
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|q| (q[0].as_f64().unwrap_or(f64::NAN), q[1].as_f64().unwrap_or(f64::NAN)))
                    .collect();
                polygon_area(&pts)
            })
            .sum()
    };
    loops("outline") - loops("cutouts")
}

#[test]
fn an_edge_flange_made_after_a_cut_runs_along_the_edge_the_cut_left() {
    // A 200 x 100 plate, its bottom left 100 x 60 cut away, then a flange picked on what is left of
    // the bottom edge (x 100 … 200): it used to span the whole original edge, x 0 … 200, its left
    // half standing beside nothing.
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "2 mm", "active": true}));
    base(&mut s, 200.0, 100.0);
    rectangle_tool(&mut s, "Corner", [-10.0, -10.0], [100.0, 60.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Corner", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!((volume(&mut s) - 14_000.0 * 2.0).abs() < 1e-6);
    run(&mut s, "sheet.flange", json!({"edges": [[150, 0, 2]], "height": 40, "angle": 90, "radius": 1, "position": "outside"}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = f["bends"].as_array().cloned().unwrap_or_default();
    assert_eq!(bends.len(), 1, "{f}");
    let x = |k: &str| bends[0][k][0].as_f64().unwrap_or(f64::NAN);
    let (lo, hi) = (x("start").min(x("end")), x("start").max(x("end")));
    assert!((lo - 100.0).abs() < 1e-9 && (hi - 200.0).abs() < 1e-9 && (bends[0]["length"].as_f64().unwrap_or(0.0) - 100.0).abs() < 1e-9, "{f}");
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{f}");
    // The flat pattern: the plate less the cut, and the flange (π of bend, 37 of panel) on 100 mm.
    assert!((flat_area(&f) - (14_000.0 + 100.0 * (PI + 37.0))).abs() < 1e-6, "{}", flat_area(&f));
    // Folded: the bend keeps its volume (K 0.5); the flange stands on x 100 … 200 only.
    let want = (14_000.0 + 100.0 * (PI + 37.0)) * 2.0;
    assert!((volume(&mut s) - want).abs() < 1e-3 * want, "{} vs {want}", volume(&mut s));
    assert!(contains(&s, [150.0, -2.0, 20.0]) && !contains(&s, [50.0, -2.0, 20.0]));
    let state = s.model.state();
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1);
    for command in ["sheet.unfold", "sheet.refold"] {
        run(&mut s, command, json!({}));
        assert!((volume(&mut s) - want).abs() < 1e-3 * want, "{command}: {}", volume(&mut s));
    }
}

/// #32315: a base flange with rule A (K 0.3) and an edge flange given rule B (K 0.9). The edge
/// flange took its sheet's rule and built without a word, its bend unfolding at K 0.3 (allowance
/// π/2 × (2 + 0.3 × 2) = 4.084 mm), not B's 5.969. A rule other than the sheet's is now refused,
/// saying whose rule the flange takes and which that is, and nothing is added. The sheet's own
/// rule asks for what the flange does anyway: it builds the part no rule builds.
#[test]
fn an_edge_flange_given_another_rule_than_its_sheets_is_refused() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "A", "thickness": 2, "bend_radius": 2, "k_factor": 0.3, "active": true}));
    run(&mut s, "sheet.manage_rules", json!({"name": "B", "thickness": 2, "bend_radius": 2, "k_factor": 0.9}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Outline", "rule": "A", "name": "Base"}));
    let features = s.doc.features.len();
    // B is the active rule now, so the sheet's rule is the one it was made with, not the active one.
    run(&mut s, "sheet.manage_rules", json!({"name": "B", "active": true}));
    let edge = |rule: Value| json!({"type": "edge", "edges": [[50, 50, 2]], "height": 30, "angle": 90, "name": "Edge", "rule": rule});
    for rule in [json!("B"), json!("Unknown"), json!(7)] {
        let e = s.execute("sheet.flange", &edge(rule.clone())).expect_err(&rule.to_string()).to_string();
        assert!(e.contains("`rule` is only for base and contour flanges") && e.contains("the sheet it stands on uses `A`"), "{e}");
        assert_eq!(s.doc.features.len(), features);
    }
    // The bend table of the part with no rule given (null is no rule, as for the other keys).
    let allowance = FRAC_PI_2 * (2.0 + 0.3 * 2.0);
    let built = |s: &mut Session, rule: Value| {
        run(s, "sheet.flange", edge(rule));
        let table = run(s, "sheet.export_bend_table", json!({"format": "json"})).to_string();
        assert!(table.contains("\"A\"") || table.contains("\\\"A\\\""), "{table}");
        assert!(table.contains(&format!("{allowance:.3}")), "{allowance:.3} in {table}");
        let volume = volume(s);
        run(s, "edit.undo", json!({}));
        (table, volume)
    };
    let plain = built(&mut s, Value::Null);
    assert_eq!(s.doc.features.len(), features);
    // The sheet's own rule builds the same part.
    assert_eq!(built(&mut s, json!("A")), plain);
}

/// A 200 x 100 plate (2 mm, K 0.5) with `cut`, a rectangle between two corners, cut through it.
fn plate_with_a_cut(s: &mut Session, cut: [[f64; 2]; 2]) {
    run(s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
    base(s, 200.0, 100.0);
    rectangle_tool(s, "Cut", cut[0], cut[1]);
    run(s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "direction": "symmetric", "operation": "cut"}));
}

/// A flange picked on the edge inside a notch is on that edge (#5306): the notch's bottom (y 30,
/// x 80 … 120) bends 90° up, inside (setback 3), its outer face on the edge (y 30 … 32), the base
/// set back under it; the plate's outer edge beside the notch keeps no flange. A flange picked on
/// an edge of a hole (a cut-out inside the plate) is on that edge too, never the outline's nearest:
/// a tongue laid out in the hole (see `a_flange_on_a_holes_edge_is_a_tongue_laid_out_in_the_hole`),
/// which 40 high runs 4 + π past this hole's far edge, 30 up, and is refused.
#[test]
fn an_edge_flange_picked_inside_a_notch_is_on_the_notchs_edge() {
    let mut s = Session::default();
    plate_with_a_cut(&mut s, [[80.0, -10.0], [120.0, 30.0]]);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 40, "angle": 90, "position": "inside"}));
    let f = flat(&mut s);
    let bends = f["bends"].as_array().cloned().unwrap_or_default();
    let span = |b: &Value| {
        let (x0, x1) = (b["start"][0].as_f64().unwrap_or(f64::NAN), b["end"][0].as_f64().unwrap_or(f64::NAN));
        (x0.min(x1), x0.max(x1), b["start"][1].as_f64().unwrap_or(f64::NAN))
    };
    assert_eq!(bends.len(), 1, "{f}");
    let (lo, hi, y) = span(&bends[0]);
    assert!((lo - 80.0).abs() < 1e-9 && (hi - 120.0).abs() < 1e-9 && y > 30.0, "{f}");
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{f}");
    for (p, inside) in [
        ([100.0, 31.0, 20.0], true),
        ([100.0, 30.5, 0.5], false),
        ([100.0, 34.0, 1.0], true),
        ([40.0, 1.0, 20.0], false),
        ([160.0, 1.0, 20.0], false),
        ([40.0, 0.2, 0.2], true),
    ] {
        assert_eq!(contains(&s, p), inside, "{p:?}");
    }
    let state = s.model.state();
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1);
    drop(state);

    let mut s = Session::default();
    plate_with_a_cut(&mut s, [[80.0, 30.0], [120.0, 60.0]]);
    let error = s.execute("sheet.flange", &json!({"edges": [[100, 30, 2]], "height": 40, "angle": 90})).unwrap_err().to_string();
    assert!(error.contains(&format!("a flange on a hole's edge runs {:.3} mm past the hole's edge when laid flat", 4.0 + PI)), "{error}");
}

/// Refs #5306: picks inside a cut notch must hinge there, rather than on the base's outer edge.
#[test]
fn notch_edge_flange_keeps_the_picked_edge_after_a_solid_cut() {
    // The attachment's 100 x 50 base loses a 32 x 20 notch, with 2.5 mm stock:
    // V = (5000 - 640) * 2.5 = 10900. Each inside flange's outer face stays
    // on its picked edge; its far cap at z = 10 has area edge length * 2.5.
    // Its centre lies half a thickness into the remaining plate: -x at the
    // left notch wall, +y at the back, and +x at the right wall.
    for (pick, centre, cap_area) in [
        ([34.5, 10.0, 2.5], [33.25, 10.0, 10.0], 50.0),
        ([50.5, 20.0, 2.5], [50.5, 21.25, 10.0], 80.0),
        ([66.5, 10.0, 2.5], [67.75, 10.0, 10.0], 50.0),
    ] {
        let mut s = Session::default();
        run(
            &mut s,
            "sheet.manage_rules",
            json!({"name":"Report", "thickness":"2.5 mm", "bend_radius":"2.5 mm", "k_factor":0.4, "gap":"0.5 mm", "active":true}),
        );
        base(&mut s, 100.0, 50.0);
        run(&mut s, "sketch.create", json!({"plane":"XY", "offset":2.5, "name":"Notch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[34.5,-5.5], "p1":[66.5,20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"Notch", "distance":-5, "operation":"cut"}));
        assert!((volume(&mut s) - 10900.0).abs() < 1e-6);
        run(&mut s, "sheet.flange", json!({"edges":[pick], "height":10, "angle":90, "position":"inside", "flip":false}));
        assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
        let inspected = run(&mut s, "document.inspect", json!({"measure":true}));
        assert_eq!(inspected["bodies"].as_array().map(Vec::len), Some(1));
        assert_eq!(inspected["bodies"][0]["closed"], true);
        let faces = run(&mut s, "model.faces", json!({"body":"Body1"}));
        let caps: Vec<_> =
            faces["faces"].as_array().unwrap().iter().filter(|f| (f["centroid"][2].as_f64().unwrap_or(f64::NAN) - 10.0).abs() < 1e-6).collect();
        assert_eq!(caps.len(), 1, "{faces}");
        let cap = caps[0];
        assert!((cap["area"].as_f64().unwrap_or(f64::NAN) - cap_area).abs() < 1e-6, "{cap}");
        for (axis, expected) in centre.into_iter().enumerate() {
            assert!((cap["centroid"][axis].as_f64().unwrap_or(f64::NAN) - expected).abs() < 1e-6, "{cap}");
        }
    }
}

/// A 200 x 100 plate (2 mm, K 0.5, R 1) with a hole cut through it, the hole's corners drawn in
/// turn (lines between them).
fn plate_with_a_hole(s: &mut Session, corners: &[[f64; 2]]) {
    run(s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
    base(s, 200.0, 100.0);
    run(s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    for (k, p) in corners.iter().enumerate() {
        run(s, "sketch.line", json!({"points": [p, corners[(k + 1) % corners.len()]]}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "direction": "symmetric", "operation": "cut"}));
}

/// Whether the sheet's body is one valid shell.
fn one_valid_shell(s: &Session) -> bool {
    let state = s.model.state();
    state.bodies.len() == 1 && state.bodies[0].body.validity().is_empty() && state.bodies[0].body.shell_count() == 1
}

/// A flange on a hole's edge is an internal flange, or tongue: a 200 x 100 plate (2 mm, K 0.5,
/// R 1) with a 40 x 60 hole (x 80 … 120, y 30 … 90), its bottom edge bent 90° up, 40 high, inside.
/// It gives up the rule's relief width, 2, at each corner of the hole (x 82 … 118), and its bend
/// reliefs lie there, inside the hole: the hole's sides stay as drawn, straight from the reliefs'
/// notches under its corners (from 1 under the tangent line, y 26, to the hole's edge) to its far
/// edge. Its flat lies in the hole: the plate's tangent line 3 in from the edge (y 27), the bend π
/// wide (its line at 27 + π/2), the flange's 37 on to its tip at 64 + π, and with the hole round
/// it the reliefs are one cut-out. Folded, it stands on the hole's edge with its outer face there
/// (y 28 … 30: over the plate, as a flange set inside an outline's edge stands), and the hole lies
/// open behind it.
#[test]
fn a_flange_on_a_holes_edge_is_a_tongue_laid_out_in_the_hole() {
    let mut s = Session::default();
    plate_with_a_cut(&mut s, [[80.0, 30.0], [120.0, 90.0]]);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 40, "angle": 90, "position": "inside"}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = f["bends"].as_array().cloned().unwrap_or_default();
    assert_eq!(bends.len(), 1, "{f}");
    let at = |k: &str| (bends[0][k][0].as_f64().unwrap_or(f64::NAN), bends[0][k][1].as_f64().unwrap_or(f64::NAN));
    let ((x0, y0), (x1, y1)) = (at("start"), at("end"));
    assert!((x0.min(x1) - 82.0).abs() < 1e-9 && (x0.max(x1) - 118.0).abs() < 1e-9, "{f}");
    assert!((y0 - (27.0 + FRAC_PI_2)).abs() < 1e-9 && (y1 - y0).abs() < 1e-12, "{f}");
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{f}");
    let cutouts = f["cutouts"].as_array().cloned().unwrap_or_default();
    assert_eq!(cutouts.len(), 1, "{f}");
    let corners: Vec<(f64, f64)> = cutouts[0]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|q| (q[0].as_f64().unwrap_or(f64::NAN), q[1].as_f64().unwrap_or(f64::NAN)))
        .collect();
    // The hole's sides run straight from the reliefs' notches (y 26) to its far edge: no step.
    let tip = 64.0 + PI;
    let want = [(80.0, 26.0), (82.0, 26.0), (82.0, tip), (118.0, tip), (118.0, 26.0), (120.0, 26.0), (120.0, 90.0), (80.0, 90.0)];
    assert_eq!(corners.len(), want.len(), "{corners:?}");
    for w in want {
        assert!(corners.iter().any(|c| (c.0 - w.0).abs() < 1e-6 && (c.1 - w.1).abs() < 1e-6), "{w:?} not in {corners:?}");
    }
    // By hand: the plate less the hole, the reliefs' notches 2 x 4 under its corners and the
    // tangent line's 3 x 36, and the tongue, π + 37 by 36. K 0.5 keeps the solid the flat, 2 thick.
    let area = 20_000.0 - 2_400.0 - 2.0 * 8.0 - 3.0 * 36.0 + 36.0 * (PI + 37.0);
    assert!((flat_area(&f) - area).abs() < 1e-6, "{} vs {area}", flat_area(&f));
    assert!((volume(&mut s) - 2.0 * area).abs() < 1e-6, "{}", volume(&mut s));
    for (p, inside) in [
        // The tongue, standing on the hole's edge, 40 high from the plate's underside.
        ([100.0, 29.0, 20.0], true),
        ([100.0, 29.0, 39.5], true),
        ([100.0, 29.0, 40.5], false),
        ([100.0, 31.0, 20.0], false),
        ([81.0, 29.0, 20.0], false),
        // The hole, open behind it; a relief's notch under its corner; the plate round them, its
        // sides as drawn.
        ([100.0, 50.0, 1.0], false),
        ([81.0, 27.0, 1.0], false),
        ([79.0, 40.0, 1.0], true),
        ([79.0, 27.0, 1.0], true),
        ([100.0, 20.0, 1.0], true),
        ([100.0, 95.0, 1.0], true),
    ] {
        assert_eq!(contains(&s, p), inside, "{p:?}");
    }
    assert!(one_valid_shell(&s));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(no_errors_or_warnings(&reopened), "{:?}", reopened.model.results);
    assert!((volume(&mut reopened) - 2.0 * area).abs() < 1e-6);
    assert_eq!(flat(&mut reopened), f);
    for command in ["sheet.unfold", "sheet.refold"] {
        run(&mut s, command, json!({}));
        assert!((volume(&mut s) - 2.0 * area).abs() < 1e-6, "{command}: {}", volume(&mut s));
    }
}

/// A tongue on each edge of a hole, in each bend position, at 90°, 45° and 135° and bent down (the
/// edge picked on the plate's underside), builds one valid shell: one bend the edge's length less
/// the relief width, 2, at each end, the solid the flat, 2 thick (K 0.5), and the cut-out exactly
/// as long as the hole along the edge (the reliefs inside the hole, its sides as drawn). At 90°
/// inside, by hand: the plate less the hole, the reliefs' notches 2 x 4 under its corners and the
/// tangent line's 3 along the tongue, and the tongue, π + 17 along it.
#[test]
fn tongues_build_on_every_edge_of_a_hole_in_every_position() {
    for (edge, pick, len) in
        [("bottom", [100.0, 30.0], 40.0), ("right", [120.0, 60.0], 60.0), ("top", [100.0, 90.0], 40.0), ("left", [80.0, 60.0], 60.0)]
    {
        for position in ["inside", "outside", "middle", "material_outside", "tangent"] {
            for (angle, z) in [(90.0, 2.0), (45.0, 2.0), (135.0, 2.0), (90.0, 0.0)] {
                let case = format!("{edge} edge, {position}, {angle}° picked at z {z}");
                let mut s = Session::default();
                plate_with_a_cut(&mut s, [[80.0, 30.0], [120.0, 90.0]]);
                run(&mut s, "sheet.flange", json!({"edges": [[pick[0], pick[1], z]], "height": 20, "angle": angle, "position": position}));
                assert!(no_errors_or_warnings(&s), "{case}: {:?}", s.model.results);
                assert!(one_valid_shell(&s), "{case}");
                let f = flat(&mut s);
                let bends = f["bends"].as_array().cloned().unwrap_or_default();
                assert!(bends.len() == 1 && (bends[0]["length"].as_f64().unwrap_or(0.0) - (len - 4.0)).abs() < 1e-9, "{case}: {f}");
                let points: Vec<(f64, f64)> = f["cutouts"][0]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|q| (q[0].as_f64().unwrap_or(f64::NAN), q[1].as_f64().unwrap_or(f64::NAN)))
                    .collect();
                let along = |c: fn(&(f64, f64)) -> f64| {
                    points.iter().map(c).fold(f64::NEG_INFINITY, f64::max) - points.iter().map(c).fold(f64::INFINITY, f64::min)
                };
                let reach = if len == 40.0 { along(|p| p.0) } else { along(|p| p.1) };
                assert!((reach - len).abs() < 1e-6, "{case}: the cut-out reaches {reach} along the edge, not the hole's {len}: {f}");
                let area = flat_area(&f);
                assert!((volume(&mut s) - 2.0 * area).abs() < 1e-6, "{case}: {} vs {}", volume(&mut s), 2.0 * area);
                if position == "inside" && angle == 90.0 {
                    let want = 20_000.0 - 2_400.0 - 2.0 * 8.0 - 3.0 * (len - 4.0) + (len - 4.0) * (PI + 17.0);
                    assert!((area - want).abs() < 1e-6, "{case}: {area} vs {want}");
                }
            }
        }
    }
}

/// A tongue whose flat does not lie clear in its hole (40 x 60, its bottom edge bent) is refused,
/// saying why, and the document is left as it was: one that runs past the hole's far edge, or
/// ends on it. The reliefs inside the hole leave room beside whatever bends from its edge: a hem
/// there, or a flange on the tongue's tip, builds where it fits in the hole and is refused where it
/// runs past. With no relief width in the rule there is no such room: a hem lies along the hole's
/// sides, and a flange as wide as the hole still may not end on its far edge. A tongue on a step 20 wide in the
/// hole's edge, its reliefs inside the step, takes a hem or a flange of its own alike.
#[test]
fn a_tongue_that_does_not_lie_clear_in_its_hole_is_refused() {
    let hole = [[80.0, 30.0], [120.0, 90.0]];
    let refused = |s: &mut Session, command: &str, p: Value| {
        let before = s.doc.to_json();
        let error = s.execute(command, &p).unwrap_err().to_string();
        assert_eq!(s.doc.to_json(), before, "{error}");
        error
    };
    // Too long: 70 high, its tip at 24 + π + 70, past the hole's far edge (y 90) by 4 + π.
    let mut s = Session::default();
    plate_with_a_cut(&mut s, hole);
    let error = refused(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 70, "angle": 90}));
    assert!(error.contains(&format!("a flange on a hole's edge runs {:.3} mm past the hole's edge when laid flat", 4.0 + PI)), "{error}");
    // As long as the hole: its tip on the far edge, where it would stay joined.
    let error = refused(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 66.0 - PI, "angle": 90}));
    assert!(error.contains("a flange on a hole's edge ends on the hole's edge when laid flat"), "{error}");
    // Far too long (#9961): 150 high, its tip at 24 + π + 150, past the plate's edge (y 100) too,
    // and its middle past the hole's far edge: refused alike, 84 + π past.
    let error = refused(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 150, "angle": 90, "position": "inside"}));
    assert!(error.contains(&format!("a flange on a hole's edge runs {:.3} mm past the hole's edge when laid flat", 84.0 + PI)), "{error}");
    // A hem, x 82 … 118: from the edge (y 30) π·1.5 of bend and length − 2.5 of leg, inside the
    // hole at 10 and 12.212 past its far edge at 70.
    for (length, fits) in [(10.0, true), (70.0, false)] {
        let mut s = Session::default();
        plate_with_a_cut(&mut s, hole);
        let p = json!({"edges": [[100, 30, 2]], "length": length, "gap": 1});
        if fits {
            run(&mut s, "sheet.hem", p);
            assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
            let f = flat(&mut s);
            assert!((volume(&mut s) - 2.0 * flat_area(&f)).abs() < 1e-6);
        } else {
            let error = refused(&mut s, "sheet.hem", p);
            assert!(error.contains(&format!("a hem on a hole's edge runs {:.3} mm past the hole's edge", 30.0 + 1.5 * PI + 67.5 - 90.0)), "{error}");
        }
    }
    // A flange on the tip of a tongue 20 high (its top, y 28 … 30 at z 20): the tongue's flat ends
    // at 44 + π, the second bend's tangent line 3 under that, its π of bend and height − 3 of leg
    // on to 38 + 2π + height, short of the hole's far edge (y 90) at 10 and 2π − 2 past it at 50.
    for (height, fits) in [(10.0, true), (50.0, false)] {
        let mut s = Session::default();
        plate_with_a_cut(&mut s, hole);
        run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 20, "angle": 90}));
        let p = json!({"edges": [[100, 30, 20]], "height": height, "angle": 90});
        if fits {
            run(&mut s, "sheet.flange", p);
            assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
            let f = flat(&mut s);
            assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
            assert!((volume(&mut s) - 2.0 * flat_area(&f)).abs() < 1e-6);
        } else {
            let error = refused(&mut s, "sheet.flange", p);
            assert!(error.contains(&format!("a flange on a flange in a hole runs {:.3} mm past the hole's edge", 2.0 * PI - 2.0)), "{error}");
        }
    }
    // No relief width in the rule: nothing parts what bends from the hole's edge from its sides.
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "relief_width": "0 mm", "active": true}),
    );
    base(&mut s, 200.0, 100.0);
    rectangle_tool(&mut s, "Cut", hole[0], hole[1]);
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    // Its flat ends at 24 + height + π: on the far edge (y 90) at 66 − π.
    let error = refused(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 66.0 - PI, "angle": 90}));
    assert!(error.contains("a flange on a hole's edge ends on the hole's edge when laid flat"), "{error}");
    let error = refused(&mut s, "sheet.hem", json!({"edges": [[100, 30, 2]], "length": 10, "gap": 1}));
    assert!(error.contains("a hem on a hole's edge lies along the hole's sides when laid flat"), "{error}");
    // A narrow tongue: the hole's bottom edge steps down 2 over its middle 20 (y 28).
    let stepped = [[80.0, 30.0], [90.0, 30.0], [90.0, 28.0], [110.0, 28.0], [110.0, 30.0], [120.0, 30.0], [120.0, 90.0], [80.0, 90.0]];
    for (height, fits) in [(45.0, true), (55.0, false)] {
        let mut s = Session::default();
        plate_with_a_hole(&mut s, &stepped);
        run(&mut s, "sheet.flange", json!({"edges": [[100, 28, 2]], "height": 20, "angle": 90}));
        // On its top (y 26 … 28 at z 20): the tongue's flat ends at 42 + π, the second bend's
        // tangent line 3 under that, its π of bend and height − 3 of leg on to 36 + 2π + height,
        // short of the hole's far edge (y 90) at 45 and 1 + 2π past it at 55.
        let p = json!({"edges": [[100, 28, 20]], "height": height, "angle": 90});
        if fits {
            run(&mut s, "sheet.flange", p);
            assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
            let f = flat(&mut s);
            assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
            assert!((volume(&mut s) - 2.0 * flat_area(&f)).abs() < 1e-6);
        } else {
            let error = refused(&mut s, "sheet.flange", p);
            assert!(error.contains(&format!("a flange on a flange in a hole runs {:.3} mm past the hole's edge", 1.0 + 2.0 * PI)), "{error}");
        }
    }
    for (length, fits) in [(10.0, true), (70.0, false)] {
        let mut s = Session::default();
        plate_with_a_hole(&mut s, &stepped);
        let p = json!({"edges": [[100, 28, 2]], "length": length, "gap": 1});
        if fits {
            run(&mut s, "sheet.hem", p);
            assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
        } else {
            // From the edge (y 28): π·1.5 of bend and 67.5 of leg, 10.212 past the hole at 90.
            let error = refused(&mut s, "sheet.hem", p);
            assert!(error.contains(&format!("a hem on a hole's edge runs {:.3} mm past the hole's edge", 28.0 + 1.5 * PI + 67.5 - 90.0)), "{error}");
        }
    }
}

/// With no relief width in the rule, a flange on a hole's edge (40 x 60) takes the edge's whole
/// width and the blank is cut with no width along its sides. T 2, R 1, K 0.5: the bend starts 3
/// outside the hole (y 27), takes π/2 · (1 + 1) = π of the flat, and the leg is 20 − 3 = 17, so
/// each cut runs 17 + π and the two lie 40 apart. The flat is the plate 200 x 100 less the hole
/// 40 x 60, less the 40 x 3 under the bend, plus the tongue 40 x (17 + π): 18160 + 40π, and the
/// folded body is that by 2 (at K 0.5 the bend keeps its volume).
#[test]
fn a_flange_as_wide_as_its_hole_is_cut_free_along_its_sides() {
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "relief_width": "0 mm", "active": true}),
    );
    plate_with_a_cut(&mut s, [[80.0, 30.0], [120.0, 90.0]]);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 20, "angle": 90}));
    assert!(one_valid_shell(&s), "{:?}", s.model.results);
    let area = 18_160.0 + 40.0 * PI;
    assert!((volume(&mut s) - 2.0 * area).abs() < 1e-6);
    let f = flat(&mut s);
    assert!((flat_area(&f) - area).abs() < 1e-6, "{f}");
    let slits: Vec<[[f64; 2]; 2]> = serde_json::from_value(f["slits"].clone()).unwrap();
    assert_eq!(slits.len(), 2, "{f}");
    for [a, b] in &slits {
        assert!(((a[0] - b[0]).det_hypot(a[1] - b[1]) - (17.0 + PI)).abs() < 1e-6, "{f}");
    }
    let middle = |[a, b]: [[f64; 2]; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let (m, n) = (middle(slits[0]), middle(slits[1]));
    assert!(((m[0] - n[0]).det_hypot(m[1] - n[1]) - 40.0).abs() < 1e-6, "{f}");
}

/// Tongues on a hole's opposite edges (40 x 60) are laid out in it together: 20 high each they fit;
/// 35 high each flat reaches 29 + π into the hole from its edge (its tangent line 3 outside the
/// hole, π of bend and 32 of leg), together 2π − 2 more than the hole's 60, and they are refused.
/// One feature or two alike. Two at a corner of the hole run into each other there, added by two
/// features; picked together in one, they end on the corner's diagonal (see
/// `flanges_on_a_holes_edges_picked_together_end_on_its_corners_diagonals`).
#[test]
fn tongues_on_opposite_edges_share_their_hole_and_two_at_a_corner_are_refused() {
    let hole = [[80.0, 30.0], [120.0, 90.0]];
    for one_feature in [true, false] {
        let flanges = |s: &mut Session, edges: [[f64; 3]; 2], height: f64| {
            if one_feature {
                s.execute("sheet.flange", &json!({"edges": edges, "height": height, "angle": 90}))
            } else {
                run(s, "sheet.flange", json!({"edges": [edges[0]], "height": height, "angle": 90}));
                s.execute("sheet.flange", &json!({"edges": [edges[1]], "height": height, "angle": 90}))
            }
        };
        let mut s = Session::default();
        plate_with_a_cut(&mut s, hole);
        flanges(&mut s, [[100.0, 30.0, 2.0], [100.0, 90.0, 2.0]], 20.0).unwrap();
        assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
        let f = flat(&mut s);
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
        // Each tongue 36 wide (the relief width given up at the hole's corners), its reliefs'
        // notches 2 x 4 under them and its tangent line's 3 x 36 taken from the plate.
        let area = 20_000.0 - 2_400.0 - 2.0 * (2.0 * 8.0 + 3.0 * 36.0) + 2.0 * 36.0 * (PI + 17.0);
        assert!((flat_area(&f) - area).abs() < 1e-6 && (volume(&mut s) - 2.0 * area).abs() < 1e-6, "{}", flat_area(&f));
        let mut s = Session::default();
        plate_with_a_cut(&mut s, hole);
        let error = flanges(&mut s, [[100.0, 30.0, 2.0], [100.0, 90.0, 2.0]], 35.0).unwrap_err().to_string();
        let want = 2.0 * (29.0 + PI) - 60.0;
        assert!(error.contains(&format!("two flanges on opposite edges of a hole run {want:.3} mm into each other")), "{one_feature}: {error}");
        // Two at a corner of the hole: added by two features, the first ends square there and the
        // second's flat runs into it, refused; picked together, they end on the corner's
        // diagonal (see `flanges_on_a_holes_edges_picked_together_end_on_its_corners_diagonals`).
        let mut s = Session::default();
        plate_with_a_cut(&mut s, hole);
        let made = flanges(&mut s, [[100.0, 30.0, 2.0], [80.0, 60.0, 2.0]], 20.0);
        if one_feature {
            assert!(made.is_ok() && no_errors_or_warnings(&s) && one_valid_shell(&s), "{made:?}: {:?}", s.model.results);
        } else {
            let error = made.unwrap_err().to_string();
            assert!(error.contains("two flanges at a corner of a hole run into each other when laid flat"), "{one_feature}: {error}");
        }
    }
}

/// Edge flanges picked together on edges that meet at a corner of a hole (#11903): laid flat
/// beside their edges in the hole, they would run into each other there. The feature slits the
/// corner first, along its bisector into the plate: each flange then ends on the corner's
/// diagonal as on #11903's flat with its slits drawn, giving up no relief there, and the corner
/// opens up as they rise. The 200 x 100 plate (2 mm, K 0.5, R 1, the rule's gap a thickness) with
/// its 40 x 60 hole, all four edges 15 high: picked on the plate's face, each bends away from
/// the material (its sharp 2 inside its edge). Folded, the outside of a bend, 3 from its axis, gets
/// furthest past the side it ends on `turn` = 66.738° round, where 3 cos a sin² a = 1: by
/// 3 sin a − 2 + cot a = 1.186 (laid flat, π − 2 = 1.142), so each slit is 2 + 2 · 1.186 cos 45°
/// wide. Each
/// bend runs between the slits' sides on its anchor: its edge less (w / 2) / sin 45° at each end,
/// and 2 more where the sides lie 2 further apart. One valid shell, no piece of the flat over
/// another (its area the solid's over 2, K 0.5 keeping the volume), and the same unfolded and
/// refolded. Before, refused: "two flanges at a corner of a hole run into each other".
#[test]
fn flanges_on_a_holes_edges_picked_together_end_on_its_corners_diagonals() {
    let turn = (2.0 / 3f64.sqrt() * 70f64.to_radians().det_cos()).det_acos();
    let wide = 2.0 + 2.0 * (3.0 * turn.det_sin() - 2.0 + 1.0 / turn.det_tan()) * FRAC_1_SQRT_2;
    let cut = wide / 2.0 / FRAC_1_SQRT_2 - 2.0;
    for (edges, lengths) in [
        (json!([[100, 30, 2], [80, 60, 2]]), vec![40.0 - cut - 2.0, 60.0 - cut - 2.0]),
        (
            json!([[100, 30, 2], [120, 60, 2], [100, 90, 2], [80, 60, 2]]),
            vec![40.0 - 2.0 * cut, 60.0 - 2.0 * cut, 40.0 - 2.0 * cut, 60.0 - 2.0 * cut],
        ),
    ] {
        let mut s = Session::default();
        plate_with_a_cut(&mut s, [[80.0, 30.0], [120.0, 90.0]]);
        run(&mut s, "sheet.flange", json!({"edges": edges, "height": 15, "angle": 90}));
        assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{edges}: {:?}", s.model.results);
        let folded = volume(&mut s);
        let f = flat(&mut s);
        let mut got: Vec<f64> = f["bends"].as_array().cloned().unwrap_or_default().iter().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect();
        let mut want = lengths.clone();
        got.sort_by(f64::total_cmp);
        want.sort_by(f64::total_cmp);
        assert!(got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-9), "{edges}: {got:?} vs {want:?}");
        assert!((folded - 2.0 * flat_area(&f)).abs() < 1e-6, "{edges}: the flat's pieces overlap: {} vs {}", folded, 2.0 * flat_area(&f));
        run(&mut s, "sheet.unfold", json!({}));
        assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{edges}: unfolded {:?}", s.model.results);
        assert!(rel(volume(&mut s), folded) < 1e-9, "{edges}: unfolded {} vs {folded}", volume(&mut s));
        run(&mut s, "sheet.refold", json!({}));
        assert!(rel(volume(&mut s), folded) < 1e-9, "{edges}: refolded {} vs {folded}", volume(&mut s));
    }
}

/// A tray on an L of `t` sheet (K 0.5), its outline turning in at (50, 50) by `corner` degrees,
/// with a flange 30 high at `angle` on each edge there, picked together from the L's top face or
/// its `bottom`; and the least distance between the two flanges' metal, measured face to face on
/// the folded body.
fn flanges_at_an_inside_corner([t, r, gap]: [f64; 3], angle: f64, corner: f64, bottom: bool) -> (Session, f64) {
    let (sin, cos) = corner.to_radians().det_sin_cos();
    let mut s = Session::default();
    let mm = |v: f64| format!("{v} mm");
    let rule = json!({"name": "G", "thickness": mm(t), "k_factor": 0.5, "bend_radius": mm(r), "gap": mm(gap), "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    let (far, up) = (50.0 + 80.0 * cos, 50.0 + 80.0 * sin);
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [140, 0], [140, 50], [50, 50], [far, up], [0, up]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Tray"}));
    let z = if bottom { 0.0 } else { t };
    let edges = json!([[95, 50, z], [50.0 + 40.0 * cos, 50.0 + 40.0 * sin, z]]);
    run(&mut s, "sheet.flange", json!({"body": "Tray", "edges": edges, "height": 30, "angle": format!("{angle} deg")}));
    let made = format!("F{}", s.doc.features.last().map_or(0, |f| f.id));
    let faces = run(&mut s, "model.faces", json!({"body": "Tray"}))["faces"].as_array().cloned().unwrap_or_default();
    // The faces of the flange on the outline's side `side`: its bend's ends and outside, its panel's.
    let of = |side: &str| -> Vec<Value> {
        let own = |n: &str| maker(n).split('.').next() == Some(&made) && n.ends_with(side) && !n.contains("inner") && !n.contains("top");
        faces.iter().filter(|f| own(f["name"].as_str().unwrap_or_default())).map(|f| f["index"].clone()).collect()
    };
    let (a, b) = (of("side:l3"), of("side:l4"));
    assert!(a.len() > 3 && b.len() > 3, "each flange's faces are named after its edge: {faces:?}");
    let mut least = f64::INFINITY;
    for i in &a {
        for j in &b {
            let face = |k: &Value| json!({"type": "face", "body": "Tray", "index": k});
            let got = run(&mut s, "inspect.measure", json!({"items": [face(i), face(j)]}));
            least = least.min(got["distance_mm"].as_f64().unwrap_or(f64::NAN));
        }
    }
    (s, least)
}

/// The gap is the gap at an inside corner too: two flanges there are the rule's gap apart, metal to
/// metal, where they come closest, at any bend angle and corner, and a gap of a tenth of the
/// thickness keeps them apart as a whole one does. The slit between them took up only what they
/// move laid flat, and folded the outside of each bend reaches further out than its flat does early
/// in its turn: with T 2, R 2 and a gap of 2 they were 1.332 apart at 45 degrees, 1.734 at 90 and
/// 0.727 at 120, and with a gap of 0.2 they ran through each other.
#[test]
fn flanges_at_an_inside_corner_are_the_gap_apart_where_they_come_closest() {
    for (rule @ [t, _, gap], angle, corner, bottom) in [
        ([2.0, 2.0, 2.0], 45.0, 90.0, false),
        ([2.0, 2.0, 2.0], 90.0, 90.0, false),
        ([2.0, 2.0, 2.0], 120.0, 90.0, false),
        ([2.0, 2.0, 0.2], 30.0, 90.0, false),
        ([2.0, 2.0, 0.2], 70.0, 90.0, false),
        ([2.0, 2.0, 0.2], 90.0, 90.0, true),
        ([2.0, 4.0, 2.0], 90.0, 90.0, false),
        ([3.0, 1.5, 0.3], 45.0, 90.0, false),
        ([2.0, 2.0, 1.0], 45.0, 60.0, false),
        ([2.0, 2.0, 1.0], 90.0, 120.0, false),
        ([2.0, 2.0, 1.0], 120.0, 120.0, true),
    ] {
        let (mut s, least) = flanges_at_an_inside_corner(rule, angle, corner, bottom);
        let case = format!("T, R, gap {rule:?}, {angle} deg, a corner of {corner}, bottom {bottom}");
        assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{case}: {:?}", s.model.results);
        // A bend's ends are drawn by curves within a thousandth of theirs, here within 4e-5.
        assert!((least - gap).abs() < 1e-4, "{case}: {least} apart");
        let (solid, blank) = (exact_volume(&s), flat_area(&flat(&mut s)) * t);
        assert!(rel(blank, solid) < 1e-9, "{case}: {solid} from a flat of {blank}");
    }
}

/// A tray 0.69.1 saved with two flanges nearer each other than its gap at such a corner says it
/// came out differently when it opens.
#[test]
fn a_tray_saved_with_less_than_the_gap_at_an_inside_corner_says_it_came_out_differently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inside-corner-gap.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-inside-corner-gap-0.69.1.sc")).unwrap();
    let mut s = Session::default();
    let opened = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(opened.to_string().contains("came out differently"), "{opened}");
}

/// Edge flanges picked together on the two edges at the corner an L's outline turns in at: laid
/// flat beside their edges, both would take the square at that corner. As at a hole's corner,
/// the feature slits the corner along its bisector and each flange ends on its diagonal: one
/// valid shell, no piece of the flat over another (its area the solid's over 2, K 0.5), the same
/// unfolded. Before, it built with both flats over the corner's square, the flat's outline
/// hiding it: the flat 147.418 mm² short of the solid's 50104.142 mm³ over 2 (#11903's geometry
/// on the outline).
#[test]
fn flanges_on_both_edges_at_an_outlines_inside_corner_end_on_its_diagonal() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [200, 0], [200, 80], [100, 80], [100, 150], [0, 150], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"edges": [[150, 80, 2], [100, 115, 2]], "height": 15, "angle": 90}));
    assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
    let folded = volume(&mut s);
    let f = flat(&mut s);
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
    assert!((folded - 2.0 * flat_area(&f)).abs() < 1e-6, "the flat's pieces overlap: {} vs {}", folded, 2.0 * flat_area(&f));
    run(&mut s, "sheet.unfold", json!({}));
    assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "unfolded {:?}", s.model.results);
    assert!(rel(volume(&mut s), folded) < 1e-9, "unfolded {} vs {folded}", volume(&mut s));
}

/// A hole's edge split into stretches bends each to its own side, height and angle, all laid out
/// in the hole side by side (their bends butting at the junctions): one valid shell, the solid
/// the flat, 2 thick (K 0.5).
#[test]
fn a_tongue_on_stretches_of_a_holes_edge_bends_each_its_own_way() {
    for (case, segments) in [
        ("down, up, down", json!([{"from": 0, "to": 0.3, "flip": true}, {"from": 0.3, "to": 0.7}, {"from": 0.7, "to": 1, "flip": true}])),
        ("20 and 30 high", json!([{"from": 0, "to": 0.5, "height": "20 mm"}, {"from": 0.5, "to": 1, "height": "30 mm"}])),
        ("45° and 90°", json!([{"from": 0, "to": 0.5, "angle": "45 deg"}, {"from": 0.5, "to": 1}])),
    ] {
        let mut s = Session::default();
        plate_with_a_cut(&mut s, [[80.0, 30.0], [120.0, 90.0]]);
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [{"point": [100, 30, 2], "segments": segments}], "height": "20 mm", "angle": "90 deg"}),
        );
        assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{case}: {:?}", s.model.results);
        let f = flat(&mut s);
        assert!((volume(&mut s) - 2.0 * flat_area(&f)).abs() < 1e-6, "{case}");
    }
}

/// A tongue's ends set back from its hole's corners stand where their set-backs put them, square
/// across the edge, in place of the relief width it gives up there otherwise: 5 at each end of the
/// hole's 40 mm bottom edge leave a bend of 30 (x 85 … 115), its reliefs beside it in the hole.
/// Extended, its flat runs on past its bend's ends: by 1 at each end it stays in the hole (x 81 …
/// 119) and the bend keeps its 36 (x 82 … 118); by 3 it would run 1 past each of the hole's sides
/// onto the plate, and it is refused, the document left as it was.
#[test]
fn a_tongue_set_back_from_its_holes_corners_or_extended_past_its_bends_ends() {
    let hole = [[80.0, 30.0], [120.0, 90.0]];
    let tongue = |ends: [(&str, &str); 2]| {
        let mut p = json!({"edges": [[100, 30, 2]], "height": 20, "angle": 90});
        for (k, v) in ends {
            p[k] = json!(v);
        }
        p
    };
    for (ends, length) in
        [([("start_setback", "5 mm"), ("end_setback", "5 mm")], 30.0), ([("start_extension", "1 mm"), ("end_extension", "1 mm")], 36.0)]
    {
        let mut s = Session::default();
        plate_with_a_cut(&mut s, hole);
        run(&mut s, "sheet.flange", tongue(ends));
        assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{ends:?}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = f["bends"].as_array().cloned().unwrap_or_default();
        assert!(bends.len() == 1 && (bends[0]["length"].as_f64().unwrap_or(0.0) - length).abs() < 1e-9, "{ends:?}: {f}");
        assert!((volume(&mut s) - 2.0 * flat_area(&f)).abs() < 1e-6, "{ends:?}");
    }
    let mut s = Session::default();
    plate_with_a_cut(&mut s, hole);
    let before = s.doc.to_json();
    let error = s.execute("sheet.flange", &tongue([("start_extension", "3 mm"), ("end_extension", "3 mm")])).unwrap_err().to_string();
    assert!(error.contains("a flange on a hole's edge") && error.contains("when laid flat"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// Flanges on two stretches of a hole's split edge lie side by side in the hole when laid flat,
/// sharing the junction's line, and must not overlap there: the 40 mm bottom edge split in two,
/// 20 and 30 high, a flange 10 high on the shorter tongue's tip builds; extended 1.5 at each end,
/// its flat would reach 1.5 past the junction onto the taller tongue's, and it is refused.
#[test]
fn flanges_on_two_stretches_of_a_holes_split_edge_must_not_overlap_when_laid_flat() {
    let mut s = Session::default();
    plate_with_a_cut(&mut s, [[80.0, 30.0], [120.0, 90.0]]);
    let segments = json!([{"from": 0, "to": 0.5, "height": "20 mm"}, {"from": 0.5, "to": 1, "height": "30 mm"}]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [{"point": [100, 30, 2], "segments": segments}], "height": "20 mm", "angle": "90 deg"}),
    );
    assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
    // The shorter tongue's tip (its top, y 28 … 30 at z 20): on whichever stretch it stands.
    let x = if contains(&s, [90.0, 29.0, 25.0]) { 110.0 } else { 90.0 };
    let tip = |extension: &str| json!({"edges": [[x, 30, 20]], "height": 10, "angle": 90, "start_extension": extension, "end_extension": extension});
    let mut fits = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut fits, "sheet.flange", tip("0 mm"));
    assert!(no_errors_or_warnings(&fits) && one_valid_shell(&fits), "{:?}", fits.model.results);
    let before = s.doc.to_json();
    let error = s.execute("sheet.flange", &tip("1.5 mm")).unwrap_err().to_string();
    assert!(error.contains("flanges on two stretches of a hole's split edge run into each other when laid flat"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// A hem on what a cut in the flat left of a hole's edge gives up the bend relief's width only at
/// the hole's corner it keeps: a plate's bottom flange cut, unfolded, by a box across its bend
/// and over the hole's bottom edge from x 80 to 100, a hem picked on the rest (x 100 … 120) runs
/// 18, from the cut to the relief's 2 short of the hole's corner: not 16 (given up at the cut as
/// well), nor 20 (its flat along the hole's side).
#[test]
fn a_hem_on_a_holes_edge_a_cut_shortened_gives_up_the_relief_width_only_at_the_holes_corner() {
    let mut s = Session::default();
    plate_with_a_cut(&mut s, [[80.0, 30.0], [120.0, 90.0]]);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 0, 2]], "height": 20, "angle": 90}));
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "solid.box", json!({"corner": [60, -30, -1], "length": 40, "width": 65, "height": 6, "operation": "cut", "name": "Trim"}));
    run(&mut s, "sheet.refold", json!({}));
    run(&mut s, "sheet.hem", json!({"edges": [[110, 30, 2]], "length": 10, "gap": 1}));
    assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let lengths: Vec<f64> = f["bends"].as_array().into_iter().flatten().filter_map(|b| b["length"].as_f64()).collect();
    assert!(lengths.iter().any(|l| (l - 18.0).abs() < 1e-9), "{lengths:?}: {f}");
}

/// A tongue follows its hole through the history: the hole moved 30 to the left by a parameter,
/// the tongue moves with it (its bend from x 52 … 88, the relief width inside the hole's corners),
/// and the sheet unfolds, refolds and reopens alike. In a hole with rounded corners (r 5) it takes
/// the straight edge between them, less the relief width at each end (x 87 … 113).
#[test]
fn a_tongue_follows_its_hole_and_takes_the_straight_edge_between_rounded_corners() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "HX", "expression": "80 mm"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
    base(&mut s, 200.0, 100.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [80, 30], "p1": [120, 90]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 60}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": "HX"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "vertical", "value": 30}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 20, "angle": 90}));
    let span = |s: &mut Session| {
        let f = flat(s);
        let x = |k: &str| f["bends"][0][k][0].as_f64().unwrap_or(f64::NAN);
        (x("start").min(x("end")), x("start").max(x("end")))
    };
    assert_eq!(span(&mut s), (82.0, 118.0));
    let r = run(&mut s, "parameters.change", json!({"name": "HX", "expression": "50 mm"}));
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{:?}", s.model.results);
    assert_eq!(span(&mut s), (52.0, 88.0));
    let area = 20_000.0 - 2_400.0 - 2.0 * 8.0 - 3.0 * 36.0 + 36.0 * (PI + 17.0);
    assert!((volume(&mut s) - 2.0 * area).abs() < 1e-6, "{}", volume(&mut s));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(no_errors_or_warnings(&reopened), "{:?}", reopened.model.results);
    assert_eq!(span(&mut reopened), (52.0, 88.0));
    for command in ["sheet.unfold", "sheet.refold"] {
        run(&mut s, command, json!({}));
        assert!((volume(&mut s) - 2.0 * area).abs() < 1e-6, "{command}: {}", volume(&mut s));
    }

    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
    base(&mut s, 200.0, 100.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    let h = 5.0 * (1.0 - 0.5f64.sqrt());
    for (a, b, through) in [
        ([85.0, 30.0], [115.0, 30.0], None),
        ([115.0, 30.0], [120.0, 35.0], Some([120.0 - h, 30.0 + h])),
        ([120.0, 35.0], [120.0, 85.0], None),
        ([120.0, 85.0], [115.0, 90.0], Some([120.0 - h, 90.0 - h])),
        ([115.0, 90.0], [85.0, 90.0], None),
        ([85.0, 90.0], [80.0, 85.0], Some([80.0 + h, 90.0 - h])),
        ([80.0, 85.0], [80.0, 35.0], None),
        ([80.0, 35.0], [85.0, 30.0], Some([80.0 + h, 30.0 + h])),
    ] {
        match through {
            Some(t) => run(&mut s, "sketch.arc.three_point", json!({"start": a, "end": b, "through": t})),
            None => run(&mut s, "sketch.line", json!({"points": [a, b]})),
        };
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    for position in ["inside", "outside", "tangent"] {
        let mut t = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        run(&mut t, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 20, "angle": 90, "position": position}));
        assert!(no_errors_or_warnings(&t) && one_valid_shell(&t), "{position}: {:?}", t.model.results);
        assert_eq!(span(&mut t), (87.0, 113.0), "{position}");
    }
}

/// A tongue on a hole's edge between two slits run out from the hole's corners, the collar's flat
/// as #11903's reporter draws it: each slit parts the bend's end from the plate already, so the
/// tongue gives up no relief width there, and its bend's ends and its sides follow the slits'
/// inner sides. A 200 x 100 plate (2 mm, K 0.5, R 1) with a 40 x 60 hole (x 80 … 120, y 30 … 90)
/// and a slit √2 wide from each lower corner, 45° down and out: the bottom edge, x 81 … 119, bent
/// 90° up, 20 high, inside. The plate gives up what lies between the slits' inner sides from its
/// tangent line (y 27) to the hole's edge, ∫ (98 − 2y) dy = 123; the zone, from the slits' inner
/// sides on that line (x 78 … 122) to the flange's tangent line (x 80 … 120), is 42π; the
/// flange's leg, 17 from 40 wide narrowing by 2 a mm to 6, is 391. K 0.5 keeps the volume as it
/// folds. Its bend runs between the slits' sides on its anchor (y 28): 42. The plate past each
/// slit keeps its band, the bend's band ending along the slit, where a square end would cross
/// it. Set outside, 15 high, the plate gives up nothing: its bend runs on its anchor (y 31) for
/// 36, the zone from 38 wide at the hole's edge to 34 is 36π, and the leg, 12 from 34 wide to
/// 10, is 264. The slits' sides meet 20 high: an outside flange that high is refused. Before,
/// the sew refused it ("ambiguous edge contact": a square relief left a sliver of the zone
/// beside each slit).
#[test]
fn a_tongue_between_slits_at_its_holes_corners_follows_them() {
    let hole = [
        [80.0, 90.0],
        [80.0, 31.0],
        [70.0, 21.0],
        [71.0, 20.0],
        [81.0, 30.0],
        [119.0, 30.0],
        [129.0, 20.0],
        [130.0, 21.0],
        [120.0, 31.0],
        [120.0, 90.0],
    ];
    for (position, height, bend, area) in [("inside", 20, 42.0, 268.0 + 42.0 * PI), ("outside", 15, 36.0, 264.0 + 36.0 * PI)] {
        let mut s = Session::default();
        plate_with_a_hole(&mut s, &hole);
        let plate = volume(&mut s);
        run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": height, "angle": 90, "position": position}));
        assert!(no_errors_or_warnings(&s) && one_valid_shell(&s), "{position}: {:?}", s.model.results);
        let folded = volume(&mut s);
        assert!((folded - plate - 2.0 * area).abs() < 1e-6, "{position}: grown {} vs {}", folded - plate, 2.0 * area);
        let f = flat(&mut s);
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(1), "{position}: {f}");
        let length = f["bends"][0]["length"].as_f64().unwrap_or(f64::NAN);
        assert!((length - bend).abs() < 1e-9, "{position}: {length}");
        run(&mut s, "sheet.unfold", json!({}));
        assert!(no_errors_or_warnings(&s), "{position}: unfolded {:?}", s.model.results);
        assert!(one_valid_shell(&s), "{position}: unfolded in one piece");
        assert!(rel(volume(&mut s), folded) < 1e-9, "{position}: K 0.5 keeps the volume, {} vs {folded}", volume(&mut s));
    }
    let mut s = Session::default();
    plate_with_a_hole(&mut s, &hole);
    let e = s.execute("sheet.flange", &json!({"edges": [[100, 30, 2]], "height": 20, "angle": 90, "position": "outside"})).unwrap_err().to_string();
    assert!(e.contains("the edges beside it close the flange before it reaches its height"), "{e}");
}

#[test]
fn edge_flanges_on_either_side_of_a_notch_span_the_side_they_were_picked_on() {
    // A notch 40 wide and 30 deep in the middle of the bottom edge leaves x 0 … 80 and 120 … 200 of
    // it. A 90° flange 40 high set inside (setback 3, BA π, panel 37) spans the side it was picked
    // on and takes its setback off that side alone; picked on both sides, each has its own.
    for (edges, sides) in
        [(json!([[160, 0, 2]]), [false, true]), (json!([[40, 0, 2]]), [true, false]), (json!([[40, 0, 2], [160, 0, 2]]), [true, true])]
    {
        let mut s = Session::default();
        plate_with_a_cut(&mut s, [[80.0, -10.0], [120.0, 30.0]]);
        run(&mut s, "sheet.flange", json!({"edges": edges, "height": 40, "angle": 90}));
        assert!(no_errors_or_warnings(&s), "{edges}: {:?}", s.model.results);
        let f = flat(&mut s);
        let want: Vec<(f64, f64)> = [(0.0, 80.0), (120.0, 200.0)].into_iter().zip(sides).filter_map(|(span, on)| on.then_some(span)).collect();
        let mut bends: Vec<(f64, f64)> = f["bends"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|b| {
                let (x0, x1) = (b["start"][0].as_f64().unwrap_or(f64::NAN), b["end"][0].as_f64().unwrap_or(f64::NAN));
                (x0.min(x1), x0.max(x1))
            })
            .collect();
        bends.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(
            bends.len() == want.len() && bends.iter().zip(&want).all(|(b, w)| (b.0 - w.0).abs() < 1e-9 && (b.1 - w.1).abs() < 1e-9),
            "{edges}: {f}"
        );
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{edges}: {f}");
        // The plate less the notch, and for each flange 80 × (π + 37) less the 80 × 3 it set back.
        let area = 20_000.0 - 40.0 * 30.0 + want.len() as f64 * 80.0 * (PI + 37.0 - 3.0);
        assert!((flat_area(&f) - area).abs() < 1e-6, "{edges}: {}", flat_area(&f));
        assert!(rel(volume(&mut s), area * 2.0) < 1e-4, "{edges}: {} vs {}", volume(&mut s), area * 2.0);
        // A flange stands with its outer face on the edge (y 0 … 2); a side without one keeps the
        // base up to the edge, which the bend's round outer corner leaves free.
        for (x, on) in [40.0, 160.0].into_iter().zip(sides) {
            assert_eq!(contains(&s, [x, 1.0, 20.0]), on, "{edges}: a flange at x {x}");
            assert_eq!(contains(&s, [x, 0.2, 0.2]), !on, "{edges}: the base's own edge at x {x}");
        }
        let state = s.model.state();
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty() && body.shell_count() == 1, "{edges}");
        for command in ["sheet.unfold", "sheet.refold"] {
            run(&mut s, command, json!({}));
            assert!(rel(volume(&mut s), area * 2.0) < 1e-4, "{edges}, {command}: {}", volume(&mut s));
        }
    }
    // An edge that a cut has taken whole is refused: there is no edge where it was.
    let mut s = Session::default();
    plate_with_a_cut(&mut s, [[-10.0, -10.0], [210.0, 30.0]]);
    let e = s.execute("sheet.flange", &json!({"edges": [[100, 0, 2]], "height": 40})).map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("no free edge of the sheet lies at (100.000, 0.000, 2.000)"), "{e}");
}

/// A hole cut in the flat that only just crosses the line a bend starts at folds with the sheet. Its edge in
/// the bend starts and ends on that line, and rounding took it for one before the bend: about half the holes
/// 0.02 to 0.3 mm past the line were refused ("no exact pcurve"). At K 0.5 the hole takes its area times the
/// thickness, folded as flat.
#[test]
fn a_hole_that_only_just_crosses_a_bend_line_folds() {
    for (radius, past) in [2.0, 4.0, 8.0].into_iter().flat_map(|r| [0.02, 0.04, 0.06, 0.1, 0.12, 0.2, 0.3].map(|d| (r, d))) {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "K half", "thickness": 2, "k_factor": 0.5, "bend_radius": 4, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        // Bent outside, the bend starts on the edge, x = 100.
        run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 40, "position": "outside"}));
        let whole = volume(&mut s);
        run(&mut s, "sheet.unfold", json!({}));
        let tool = json!({"radius": radius, "height": 20, "base": [100.0 - radius + past, 30, -10], "axis": "Z", "operation": "cut"});
        run(&mut s, "solid.cylinder", tool);
        run(&mut s, "sheet.refold", json!({}));
        let left = whole - PI * radius * radius * 2.0;
        assert!((volume(&mut s) - left).abs() < 1e-3, "Ø{} {past} past: {} for {left}", radius * 2.0, volume(&mut s));
    }
}

#[test]
fn an_edge_flange_beside_a_ledge_as_tall_as_its_setback_or_a_little_taller_folds() {
    // A 100 x 60 plate (2 mm, K 0.5) with a ledge 3 wide beside the right end of its bottom edge,
    // and a 90° flange 20 high on that edge, radius 1: setback 3 inside, half of it in the
    // middle; BA π, panel 17. The flange spans the edge picked, x 0 … 100: a ledge as tall as
    // the setback goes with the strip the setback takes, one 0.05 taller keeps that sliver above
    // the bend line, and the bend runs under the ledge either way (a ledge a hair shorter or
    // taller doesn't move it 3 mm). Both used to fail with "sew: a degenerate edge": the first
    // square to the axes, the second turned off them (a 5-12-13 slope) in the middle.
    for turn in [0.0, (5.0f64 / 13.0).det_asin()] {
        let at = |x: f64, y: f64| [x * turn.det_cos() - y * turn.det_sin(), x * turn.det_sin() + y * turn.det_cos()];
        for (position, setback) in [("inside", 3.0), ("middle", 3.0 / 2.0)] {
            for taller in [0.0, 0.05] {
                let len = 100.0;
                let what = format!("{position}, ledge {setback} + {taller}, turned {turn:.4}");
                let ledge = setback + taller;
                let mut s = Session::default();
                run(
                    &mut s,
                    "sheet.manage_rules",
                    json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}),
                );
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
                let outline = [(0.0, 0.0), (100.0, 0.0), (100.0, ledge), (97.0, ledge), (97.0, 60.0), (0.0, 60.0)].map(|(x, y)| at(x, y));
                run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "sheet.flange", json!({"sketch": "Outline"}));
                let [x, y] = at(50.0, 0.0);
                run(&mut s, "sheet.flange", json!({"edges": [[x, y, 2]], "height": 20, "angle": 90, "radius": 1, "position": position}));
                assert!(no_errors_or_warnings(&s), "{what}: {:?}", s.model.results);
                let f = flat(&mut s);
                let bends = f["bends"].as_array().cloned().unwrap_or_default();
                assert!(bends.len() == 1 && (bends[0]["length"].as_f64().unwrap_or(0.0) - len).abs() < 1e-6, "{what}: {f}");
                assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{what}: {f}");
                // The base 97 wide above the bend line (and the sliver), and len × (π + 17) of bend
                // and flange.
                let area = 97.0 * (60.0 - setback) + 3.0 * taller + len * (PI + 17.0);
                assert!((flat_area(&f) - area).abs() < 1e-6, "{what}: {}", flat_area(&f));
                assert!(rel(volume(&mut s), area * 2.0) < 1e-4, "{what}: {} vs {}", volume(&mut s), area * 2.0);
                // The flange's outer face lies 3 − setback outside the edge (y setback − 3 … − 1);
                // it stands over the ledge only where the bend runs on. The base stops at x = 97.
                let here = |x: f64, y: f64, z: f64| {
                    let [x, y] = at(x, y);
                    contains(&s, [x, y, z])
                };
                assert!(here(50.0, setback - 2.0, 10.0) && here(95.0, 10.0, 1.0) && !here(98.5, 10.0, 1.0), "{what}");
                assert!(here(98.5, setback - 2.0, 10.0), "{what}");
                let state = s.model.state();
                let body = &state.bodies[0].body;
                assert!(body.validity().is_empty() && body.shell_count() == 1, "{what}");
                for command in ["sheet.unfold", "sheet.refold"] {
                    run(&mut s, command, json!({}));
                    assert!(rel(volume(&mut s), area * 2.0) < 1e-4, "{what}, {command}: {}", volume(&mut s));
                }
            }
        }
    }
}

#[test]
fn an_edge_flange_on_a_flange_runs_along_what_a_flat_cut_left_of_its_far_edge() {
    // A 40 high wall on the plate's bottom edge (outside: BA π, panel 37), its far edge at
    // y = -(π + 37) in the flat. Unfolded, a cut takes x 0 … 60 of that edge, up to y = -30. A
    // 15 high flange picked on the rest of the edge (the wall's inner face is y = -1, its top
    // z = 40) spans x 60 … 200.
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
    base(&mut s, 200.0, 100.0);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 0, 2]], "height": 40, "angle": 90, "position": "outside"}));
    run(&mut s, "sheet.unfold", json!({}));
    rectangle_tool(&mut s, "Corner", [-10.0, -50.0], [60.0, -30.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Corner", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    run(&mut s, "sheet.flange", json!({"edges": [[130, -1, 40]], "height": 15, "angle": 90, "position": "outside"}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = f["bends"].as_array().cloned().unwrap_or_default();
    let spans: Vec<(f64, f64)> = bends
        .iter()
        .map(|b| {
            let (x0, x1) = (b["start"][0].as_f64().unwrap_or(f64::NAN), b["end"][0].as_f64().unwrap_or(f64::NAN));
            (x0.min(x1), x0.max(x1))
        })
        .collect();
    let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    assert!(spans.len() == 2 && close(spans[0], (0.0, 200.0)) && close(spans[1], (60.0, 200.0)), "{f}");
    // The plate, the wall less the cut's 60 × (π + 7), and 140 × (π + 12) of the flange on it.
    let area = 20_000.0 + 200.0 * (PI + 37.0) - 60.0 * (PI + 7.0) + 140.0 * (PI + 12.0);
    assert!((flat_area(&f) - area).abs() < 1e-6, "{}", flat_area(&f));
    assert!(rel(volume(&mut s), area * 2.0) < 1e-4, "{} vs {}", volume(&mut s), area * 2.0);
    // It lies over the plate from the wall (z 41 … 43, y 0 … 12), on x 60 … 200 only.
    assert!(contains(&s, [130.0, 6.0, 42.0]) && !contains(&s, [30.0, 6.0, 42.0]));
}

#[test]
fn an_edge_flange_is_refused_on_the_bend_line_of_a_flange() {
    // The flange's bend runs between the plate's edge (y = 5) and the panel's edge (y = 2.5,
    // z = 5). Either is a bend line, not a free edge: a flange there left a second flange with a
    // gap and a sheet of two shells.
    let mut s = Session::default();
    plate_with_flange(&mut s);
    let before = volume(&mut s);
    for pick in [[50.0, 5.0, 2.5], [50.0, 5.0, 0.0], [50.0, 2.5, 5.0], [50.0, 0.0, 5.0]] {
        let e = s.execute("sheet.flange", &json!({"edges": [pick], "height": 10}));
        assert!(e.as_ref().is_err_and(|e| e.to_string().contains("bend line")), "{pick:?}: {e:?}");
        assert!(rel(volume(&mut s), before) < 1e-9, "{pick:?} changed the sheet");
    }
    // A free edge still takes one, and the sheet stays in one piece.
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 2.5]], "height": 10}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    assert!(volume(&mut s) > before);
}

#[test]
fn a_flange_bent_inside_keeps_the_base_sketchs_arcs_in_the_flat_pattern_and_the_dxf() {
    // A 200 x 100 plate with its corners rounded 8, drawn as arcs, and a 40 high flange on its
    // bottom edge (2 mm, R 1, K 0.5: setback 3 inside, half of it in the middle; BA π, panel
    // 37). With the bend inside or in the middle the base is cut back through the two lower
    // arcs: the DXF's outline was about 150 LINEs then, every arc as chords a quarter
    // millimetre long, where the bend outside gives 6 LINEs and 4 ARCs: each of the flange's
    // sides is one line through its bend and its panel (their union has no vertex where the
    // two sides meet in line).
    let h = 8.0 * (1.0 - 0.5f64.sqrt());
    // ∫ √(64 − z²): the area under an arc of radius 8, from its centre's height on.
    let under = |z: f64| z / 2.0 * (64.0 - z * z).sqrt() + 32.0 * (z / 8.0).det_asin();
    for (position, setback) in [("outside", 0.0f64), ("middle", 3.0 / 2.0), ("inside", 3.0)] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[8, 0], [192, 0]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [192, 0], "end": [200, 8], "through": [200.0 - h, h]}));
        run(&mut s, "sketch.line", json!({"points": [[200, 8], [200, 92]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [200, 92], "end": [192, 100], "through": [200.0 - h, 100.0 - h]}));
        run(&mut s, "sketch.line", json!({"points": [[192, 100], [8, 100]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [8, 100], "end": [0, 92], "through": [h, 100.0 - h]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 92], [0, 8]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 8], "end": [8, 0], "through": [h, h]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "S"}));
        run(&mut s, "sheet.flange", json!({"edges": [[100, 0, 2]], "height": 40, "angle": 90, "position": position}));
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let text = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
        let shapes = solidcraft_io::read_dxf(&text).unwrap();
        let lines = shapes.iter().filter(|g| matches!(g, solidcraft_io::Geom2::Line(..))).count();
        let radii: Vec<f64> =
            shapes.iter().filter_map(|g| if let solidcraft_io::Geom2::Arc { c, a, .. } = g { Some(c.dist(*a)) } else { None }).collect();
        // Six lines of outline (the plate's top, left and right; the flange's two sides and its
        // end) and the bend's centre line; the four corners.
        assert_eq!((lines, radii.len(), shapes.len()), (7, 4, 11), "{position}");
        assert!(radii.iter().all(|r| (r - 8.0).abs() < 1e-9), "{position}: {radii:?}");
        // The plate less what lies below the bend line, ∫ 184 + 2·√(64 − (8 − y)²) from 0 to the
        // setback, and the flange along the trimmed edge, which runs from arc to arc.
        let below = 184.0 * setback + 2.0 * (under(8.0) - under(8.0 - setback));
        let edge = 184.0 + 2.0 * (64.0 - (8.0 - setback) * (8.0 - setback)).sqrt();
        let want = 20_000.0 - (4.0 - PI) * 64.0 - below + edge * (PI + 37.0);
        let regions = s.model.state().surface_sheets[0].shown().regions;
        assert!(regions.len() == 1 && (regions[0].area() - want).abs() < 1e-6, "{position}: {} vs {want}", regions[0].area());
        let f = flat(&mut s);
        assert!((f["bends"][0]["length"].as_f64().unwrap_or(f64::NAN) - edge).abs() < 1e-9, "{position}: {}", f["bends"]);
        // Folded it holds the same (K 0.5), and so it does unfolded and folded again.
        for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
            if let Some(command) = command {
                run(&mut s, command, json!({}));
            }
            assert!(rel(volume(&mut s), want * 2.0) < 1e-3, "{position} {command:?}: {} vs {}", volume(&mut s), want * 2.0);
        }
    }
}

/// A rule or body name that starts as a spreadsheet formula does is written as text (#12728).
#[test]
fn bend_table_writes_a_formula_like_name_as_text() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "=A1+1", "thickness": 2, "bend_radius": 3, "k_factor": 0.4}));
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
    let text = run(&mut s, "sheet.export_bend_table", json!({}))["text"].as_str().unwrap_or_default().to_string();
    assert!(text.lines().nth(1).is_some_and(|row| row.contains(",\"'=A1+1\",2.000000000,")), "{text}");
}

/// #32315: one part, bends with different K-factors. Rule A is 2 mm thick with a 2 mm radius and
/// K 0.3. Of three edge flanges on a 100 x 50 base, one takes K 0.9 for its bend, one a bend
/// allowance of 2.5 mm at 30°, and one neither. The bend table gives each bend's allowance:
/// π/2 × (2 + 0.9 × 2) = 5.969 mm, 2.5 mm, and the rule's π/2 × (2 + 0.3 × 2) = 4.084 mm; a bend
/// with a K-factor of its own names it (the 30° bend's is (2.5 / (π/6) − 2) / 2 = 1.387, outside
/// 0 to 1 as a measured allowance may be), and the CSV row of each bend carries the K it unfolds
/// by. The flat is longer by the difference of the allowances, π/2 × (0.9 − 0.3) × 2. Changing
/// the rule's K moves only the bend that follows the rule.
#[test]
fn an_edge_flanges_bends_unfold_by_a_k_factor_or_allowance_of_their_own() {
    let part = |own: Value| {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "A", "thickness": 2, "bend_radius": 2, "k_factor": 0.3, "active": true}));
        base(&mut s, 100.0, 50.0);
        let mut p = json!({"type": "edge", "edges": [[50, 50, 2]], "height": 30, "name": "Edge"});
        for (key, value) in own.as_object().into_iter().flatten() {
            p[key.as_str()] = value.clone();
        }
        run(&mut s, "sheet.flange", p);
        s
    };
    let table = |s: &mut Session| -> Value {
        let exported = run(s, "sheet.export_bend_table", json!({"format": "json"}));
        serde_json::from_str(exported["text"].as_str().unwrap_or_default()).unwrap_or_default()
    };
    let allowance = |k: f64| FRAC_PI_2 * (2.0 + k * 2.0);
    let near = |v: &Value, want: f64| (v.as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-9;

    let mut plain = part(json!({}));
    let mut own = part(json!({"k_factor": 0.9}));
    let (t0, t1) = (table(&mut plain), table(&mut own));
    assert!(near(&t0["bends"][0]["allowance"], allowance(0.3)) && t0["bends"][0].get("k_factor").is_none(), "{t0}");
    assert!(near(&t1["bends"][0]["allowance"], allowance(0.9)) && near(&t1["bends"][0]["k_factor"], 0.9), "{t1}");
    // The rule's K-factor is still the part's.
    assert!(near(&t1["k_factor"], 0.3), "{t1}");
    // The flat grows by the difference of the two allowances, across the bend.
    let across = |t: &Value| t["blank_size_mm"].as_array().into_iter().flatten().filter_map(Value::as_f64).fold(f64::INFINITY, f64::min);
    assert!((across(&t1) - across(&t0) - (allowance(0.9) - allowance(0.3))).abs() < 1e-6, "{} {}", across(&t0), across(&t1));

    // The folded part is the same: only its flat differs.
    let (v0, v1) = (volume(&mut plain), volume(&mut own));
    assert!(v0 > 1000.0 && (v1 - v0).abs() < 1e-9 * v0, "{v0} {v1}");
    // The K-factor is an input of the feature, listed in Parameters and changed there.
    let list = run(&mut own, "parameters.list", json!({"filter": "feature"}));
    let input = list["parameters"].as_array().into_iter().flatten().find(|p| p["value"].as_f64() == Some(0.9)).map(|p| p["name"].clone());
    let input = input.unwrap_or_else(|| panic!("the flange's K-factor among {list}"));
    run(&mut own, "parameters.change", json!({"name": input, "expression": "0.7"}));
    assert!(near(&table(&mut own)["bends"][0]["allowance"], allowance(0.7)));
    run(&mut own, "parameters.change", json!({"name": input, "expression": "0.9"}));

    // Two more flanges on the same part: an allowance at 30°, and one that follows the rule.
    run(
        &mut own,
        "sheet.flange",
        json!({"type": "edge", "edges": [[50, 0, 2]], "height": 20, "angle": 30, "bend_allowance": "2.5 mm", "name": "Door"}),
    );
    run(&mut own, "sheet.flange", json!({"type": "edge", "edges": [[0, 25, 2]], "height": 20, "name": "Side"}));
    let rows = |t: &Value| t["bends"].as_array().cloned().unwrap_or_default();
    let by_k = |t: &Value, k: Option<f64>| {
        rows(t).into_iter().find(|r| match k {
            Some(k) => near(&r["k_factor"], k),
            None => r.get("k_factor").is_none(),
        })
    };
    let t = table(&mut own);
    assert_eq!(rows(&t).len(), 3, "{t}");
    let door_k = (2.5 / (PI / 6.0) - 2.0) / 2.0;
    let door = by_k(&t, Some(door_k)).unwrap_or_else(|| panic!("the 30° bend's K {door_k}: {t}"));
    assert!(near(&door["allowance"], 2.5) && near(&door["angle_deg"], 30.0), "{door}");
    assert!(near(&by_k(&t, Some(0.9)).unwrap_or_default()["allowance"], allowance(0.9)), "{t}");
    assert!(near(&by_k(&t, None).unwrap_or_default()["allowance"], allowance(0.3)), "{t}");
    // The CSV's K-factor column is the K each bend unfolds by.
    let csv = run(&mut own, "sheet.export_bend_table", json!({}))["text"].as_str().unwrap_or_default().to_string();
    let ks: Vec<f64> = csv.lines().skip(1).filter_map(|l| l.split(',').nth(3)?.parse().ok()).collect();
    for want in [0.3, 0.9, door_k] {
        assert!(ks.iter().any(|k| (k - want).abs() < 1e-8), "{want} in {ks:?}");
    }
    // The rule's K changed: the bend that follows it moves, the two with their own stay.
    run(&mut own, "sheet.manage_rules", json!({"name": "A", "k_factor": 0.5}));
    let t = table(&mut own);
    assert!(near(&by_k(&t, None).unwrap_or_default()["allowance"], allowance(0.5)), "{t}");
    assert!(near(&by_k(&t, Some(0.9)).unwrap_or_default()["allowance"], allowance(0.9)), "{t}");
    assert!(near(&by_k(&t, Some(door_k)).unwrap_or_default()["allowance"], 2.5), "{t}");
}

/// What `sheet.flange` refuses of a bend's own K-factor (#32315): one outside 0 to 1 (an allowance
/// is how a bend gets such a K), an allowance of 0 or less, both at once, and either of them on a
/// base flange, whose bends are its rule's. Nothing is added by a refused call.
#[test]
fn a_flanges_own_k_factor_is_checked() {
    let mut s = Session::default();
    base(&mut s, 100.0, 50.0);
    let features = s.doc.features.len();
    let edge = |own: Value| {
        let mut p = json!({"type": "edge", "edges": [[50, 50, 2]], "height": 30});
        for (key, value) in own.as_object().into_iter().flatten() {
            p[key.as_str()] = value.clone();
        }
        p
    };
    for (p, why) in [
        (edge(json!({"k_factor": 1.5})), "the flange's K-factor must be between 0 and 1"),
        (edge(json!({"k_factor": -0.1})), "the flange's K-factor must be between 0 and 1"),
        (edge(json!({"bend_allowance": 0})), "the flange's bend allowance must be more than 0"),
        (edge(json!({"bend_allowance": "-1 mm"})), "the flange's bend allowance must be more than 0"),
        (edge(json!({"k_factor": 0.4, "bend_allowance": 3})), "give `k_factor` or `bend_allowance`, not both"),
        (json!({"sketch": "Base", "k_factor": 0.4, "name": "Again"}), "`k_factor` is not a sheet.flange parameter"),
        (json!({"sketch": "Base", "bend_allowance": 3, "name": "Again"}), "`bend_allowance` is only for edge flanges"),
    ] {
        let e = s.execute("sheet.flange", &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains(why), "{p}: {e}");
        assert_eq!(s.doc.features.len(), features, "{p}");
    }
}

#[test]
fn bend_table_exports_shop_dimensions_and_tracks_parameter_changes() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop, \"steel\"", "thickness": 2, "bend_radius": 3, "k_factor": 0.4}));
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
    let undo = s.undo.len();
    let csv = run(&mut s, "sheet.export_bend_table", json!({}));
    let text = csv["text"].as_str().unwrap();
    assert!(text.starts_with("body,rule,thickness_mm,k_factor,bend,angle_deg,direction,"));
    // The included angle comes last, so a reader that takes the columns by position is unaffected.
    assert!(text.lines().next().is_some_and(|h| h.ends_with(",end_y_mm,included_angle_deg")), "{text}");
    assert!(text.contains("\"Shop, \"\"steel\"\"\""), "{text}");
    assert_eq!(text.lines().count(), 2);
    assert_eq!(csv["bends"], 1);
    let exported = run(&mut s, "sheet.export_bend_table", json!({"format": "JSON"}));
    let table: Value = serde_json::from_str(exported["text"].as_str().unwrap()).unwrap();
    assert_eq!(table["thickness"], 2.0);
    assert_eq!(table["bends"][0]["direction"], "up");
    assert!((table["bends"][0]["allowance"].as_f64().unwrap() - FRAC_PI_2 * 3.8).abs() < 1e-9);
    assert_eq!(s.undo.len(), undo, "export does not create an undo step");
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop, \"steel\"", "k_factor": 0.5}));
    let updated = run(&mut s, "sheet.export_bend_table", json!({"format": "json"}));
    let table: Value = serde_json::from_str(updated["text"].as_str().unwrap()).unwrap();
    assert!((table["bends"][0]["allowance"].as_f64().unwrap() - FRAC_PI_2 * 4.0).abs() < 1e-9);
    assert!(s.execute("sheet.export_bend_table", &json!({"format": "xml"})).is_err());
    assert!(s.execute("sheet.export_bend_table", &json!({"body": "Missing"})).is_err());
    let mut empty = Session::default();
    assert!(empty.execute("sheet.export_bend_table", &json!({})).is_err());
}

/// A 100 x 60 base of the 2 mm rule `Shop` (R 1, K 0.5, its `angle_display` as given; none leaves
/// it out) with a 20 mm edge flange at `deg` on its y = 0 edge.
fn shop_bend(deg: f64, display: Option<&str>) -> Session {
    let mut s = Session::default();
    let mut rule = json!({"name": "Shop", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "active": true});
    if let Some(d) = display {
        rule["angle_display"] = json!(d);
    }
    run(&mut s, "sheet.manage_rules", rule);
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": format!("{deg} deg")}));
    s
}

/// The DXF bend notes of the last sheet body.
fn bend_notes(s: &mut Session) -> Vec<String> {
    let dxf = run(s, "sheet.export_dxf", json!({"bend_notes": true}))["dxf"].as_str().unwrap_or_default().to_string();
    let file = solidcraft_io::read_dxf_file(&dxf).unwrap();
    file.entities()
        .iter()
        .filter(|entity| matches!(entity.geometry(), DxfShape::Text { .. }) && file.layer(entity.layer()).unwrap().name() == "BEND_NOTES")
        .map(|entity| entity.source_text().unwrap().raw_group1().unwrap().trim().to_string())
        .collect()
}

#[test]
fn a_bend_folds_its_note_onto_the_middle_of_the_bend() {
    // A 90° flange on the base's 100 mm edge along y = 0: its one bend runs from x = 0 to 100, so
    // the middle of its line is at x = 50, and it lies on the sheet round the bend, the inside
    // radius (1 mm) or the outside one (1 + 2 mm thick) from the bend's axis. Its note is the
    // DXF's text.
    let s = shop_bend(90.0, None);
    let bends = s.model.state().surface_sheets[0].folded_bends().expect("the sheet folds");
    assert_eq!(bends.len(), 1, "{bends:?}");
    let b = &bends[0];
    assert_eq!(b.info.note(solidcraft_doc::sheet::AngleDisplay::Bend, 1.0, 3), "B1 UP 90° R1");
    let (on, way) = b.axis;
    let from_axis = (b.at - on).cross(way).len();
    assert!((from_axis - 1.0).abs() < 1e-6 || (from_axis - 3.0).abs() < 1e-6, "{from_axis} from the axis: {b:?}");
    assert!((b.at.x - 50.0).abs() < 1e-6 && way.x.abs() > 1.0 - 1e-9, "{b:?}");
}

#[test]
fn bend_notes_are_added_once_per_bend_and_read_their_text_from_the_bend() {
    // The one bend of `shop_bend` gets one note in one undo step; asking again adds none. Its text
    // is the bend's (the DXF's), its anchor the middle of the bend (x = 50) on the inner face,
    // 1 mm (the bend radius) from the axis, which runs along x.
    let mut s = shop_bend(90.0, None);
    let added = run(&mut s, "sheet.bend_notes.add", json!({}));
    let id = solidcraft_doc::ids::ObjectId::from_json(&added["notes"][0]).expect("a note");
    assert_eq!(added["notes"].as_array().map(Vec::len), Some(1), "{added}");
    assert_eq!(run(&mut s, "sheet.bend_notes.add", json!({}))["notes"], json!([]));
    let list = run(&mut s, "bend_note.list", json!({}));
    let note = &list["notes"][0];
    assert_eq!((note["status"].as_str(), note["text"].as_str()), (Some("ok"), Some("B1 UP 90° R1")), "{list}");
    let a: Vec<f64> = note["anchor"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
    let b = &s.model.state().surface_sheets[0].folded_bends().expect("the sheet folds")[0];
    let (on, way) = b.axis;
    let anchor = cad_values::Vec3::new(a[0], a[1], a[2]);
    assert!(((anchor - on).cross(way).len() - 1.0).abs() < 1e-6 && (anchor.x - 50.0).abs() < 1e-6, "{note}");
    // Undo takes the one step back.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.bend_notes.is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.bend_notes.iter().map(|n| n.id).collect::<Vec<_>>(), [id]);
    // The rule reading included angles reads the note so: a 58° bend is 122°.
    let mut included = shop_bend(58.0, Some("included"));
    run(&mut included, "sheet.bend_notes.add", json!({}));
    assert_eq!(run(&mut included, "bend_note.list", json!({}))["notes"][0]["text"], "B1 UP 122° R1");
}

#[test]
fn a_bend_note_moves_and_is_deleted_alone_and_is_kept_lost_when_its_bend_goes() {
    let mut s = shop_bend(90.0, None);
    let id = run(&mut s, "sheet.bend_notes.add", json!({}))["notes"][0].as_u64().expect("a note");
    assert_eq!(run(&mut s, "bend_note.place", json!({"id": id, "at": [0, 0, 12]}))["at"], json!([0.0, 0.0, 12.0]));
    assert_eq!(s.doc.bend_notes[0].at, Some(cad_values::Vec3::new(0.0, 0.0, 12.0)));
    assert!(s.execute("bend_note.place", &json!({"id": id, "at": [0, 1e300, 0]})).is_err(), "an offset out of range is refused");
    assert!(run(&mut s, "bend_note.place", json!({"id": id, "reset": true})).get("at").is_none());
    // With the flange gone the note stays, not shown, and says why.
    run(&mut s, "timeline.suppress", json!({"feature": "EdgeFlange1", "suppressed": true}));
    let list = run(&mut s, "bend_note.list", json!({}));
    let note = &list["notes"][0];
    assert!(note["status"] != "ok" && note.get("text").is_none() && note["id"] == id, "{list}");
    run(&mut s, "timeline.suppress", json!({"feature": "EdgeFlange1", "suppressed": false}));
    assert_eq!(run(&mut s, "bend_note.list", json!({}))["notes"][0]["status"], "ok");
    // Deleting the note leaves the bend as it was.
    let volume_before = volume(&mut s);
    assert_eq!(run(&mut s, "bend_note.delete", json!({"id": id}))["deleted"], id);
    assert!(s.doc.bend_notes.is_empty() && (volume(&mut s) - volume_before).abs() < 1e-9);
    assert!(s.execute("bend_note.delete", &json!({"id": id})).is_err());
}

/// A sheet in a part moved and turned in an assembly gets its bend notes on its bends: each bend's
/// inner face is found where the part is shown, and the note reads its bend with its anchor
/// there, the same note the part has where it was made, placed with the part.
#[test]
fn bend_notes_on_a_moved_and_turned_part_are_on_its_bends() {
    let mut home = shop_bend(90.0, None);
    run(&mut home, "sheet.bend_notes.add", json!({}));
    let unmoved = run(&mut home, "bend_note.list", json!({}))["notes"][0].clone();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "active": true}));
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": "90 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, -12, 5]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 2, 3], "angle": "30 deg", "origin": [3, 4, 5]}));
    let frame = s.active_component_frame();
    let added = run(&mut s, "sheet.bend_notes.add", json!({}));
    assert_eq!(added["notes"].as_array().map(Vec::len), Some(1), "{added}");
    let list = run(&mut s, "bend_note.list", json!({}));
    let note = &list["notes"][0];
    assert_eq!((note["status"].as_str(), note["text"].as_str()), (Some("ok"), Some("B1 UP 90° R1")), "{list}");
    assert!(note["face"].as_str().is_some_and(|face| face.contains("bend.inner")), "the bend's inner face: {list}");
    let point = |v: &Value| v.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<f64>>()).unwrap_or_default();
    let (home_anchor, anchor) = (point(&unmoved["anchor"]), point(&note["anchor"]));
    assert_eq!((home_anchor.len(), anchor.len()), (3, 3), "{unmoved} {note}");
    let shown = solidcraft_doc::apply_point(&frame, cad_values::Vec3::new(home_anchor[0], home_anchor[1], home_anchor[2]));
    assert!(shown.dist(cad_values::Vec3::new(anchor[0], anchor[1], anchor[2])) < 1e-6, "{note}: the bend is at {shown:?}");
}

#[test]
fn the_bend_table_gives_the_included_angle_beside_the_bend_angle() {
    // 180° less the bend angle whatever the rule shows: a 58° bend leaves 122°, a 90° one 90°.
    for (deg, included) in [(58.0, 122.0), (90.0, 90.0)] {
        for display in [None, Some("bend"), Some("included")] {
            let mut s = shop_bend(deg, display);
            let csv = run(&mut s, "sheet.export_bend_table", json!({}));
            let text = csv["text"].as_str().unwrap_or_default();
            let mut lines = text.lines();
            let header: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
            let row: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
            let column = |name: &str| header.iter().position(|h| *h == name);
            assert_eq!((column("angle_deg"), column("included_angle_deg")), (Some(5), Some(14)), "{text}");
            let (angle, inside) = (format!("{deg:.9}"), format!("{included:.9}"));
            assert_eq!((row.get(5).copied(), row.get(14).copied()), (Some(angle.as_str()), Some(inside.as_str())), "{display:?}: {text}");
            for format in ["json", "flat"] {
                let table = if format == "json" {
                    let text = run(&mut s, "sheet.export_bend_table", json!({"format": "json"}))["text"].as_str().unwrap_or_default().to_string();
                    serde_json::from_str(&text).unwrap_or_default()
                } else {
                    flat(&mut s)
                };
                let b = &table["bends"][0];
                let near = |k: &str, want: f64| (b[k].as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-9;
                assert!(near("angle_deg", deg) && near("included_angle_deg", included), "{format} {display:?}: {b}");
            }
        }
    }
}

#[test]
fn the_angle_display_is_a_rule_setting_checked_saved_and_undone() {
    let mut s = shop_bend(58.0, None);
    let display = |s: &mut Session| {
        let r = run(s, "sheet.rules", json!({}));
        (r["rules"][0]["rule"]["angle_display"].clone(), r["rules"][0]["values"]["angle_display"].clone())
    };
    assert_eq!(display(&mut s), (json!("bend"), json!("bend")));
    assert_eq!(bend_notes(&mut s), ["B1 UP 58%%d R1"]);
    // A design whose rules read bend angles saves as it did before the setting.
    let before = s.doc.to_json();
    assert!(!before.contains("angle_display"), "{before}");
    // Only the two words are displays; a refused one changes nothing and makes no rule.
    for wrong in [json!("deflection"), json!("press brake"), json!(""), json!(122), json!(true)] {
        for name in ["Shop", "Other"] {
            let e = s.execute("sheet.manage_rules", &json!({"name": name, "angle_display": wrong})).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains("`angle_display` must be bend or included"), "{e}");
            assert_eq!(s.doc.to_json(), before, "{name}: {wrong}");
        }
    }
    let undo = s.undo.len();
    let r = run(&mut s, "sheet.manage_rules", json!({"name": "Shop", "angle_display": " Included "}));
    assert_eq!((&r["rule"]["angle_display"], &r["values"]["angle_display"]), (&json!("included"), &json!("included")));
    assert_eq!(bend_notes(&mut s), ["B1 UP 122%%d R1"]);
    // Other settings leave it alone, and so does null.
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop", "hem_gap": "0.02 mm", "angle_display": null}));
    assert_eq!(display(&mut s), (json!("included"), json!("included")));
    // Saved with the design and read back; a design saved without it reads bend angles.
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(saved["sheet"]["rules"][0]["angle_display"], "included");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(display(&mut reopened).0, "included");
    assert_eq!(bend_notes(&mut reopened), ["B1 UP 122%%d R1"]);
    if let Some(rule) = saved["sheet"]["rules"][0].as_object_mut() {
        rule.remove("angle_display");
    }
    let mut older = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(display(&mut older), (json!("bend"), json!("bend")));
    assert_eq!(bend_notes(&mut older), ["B1 UP 58%%d R1"]);
    // Undone like the rule's other changes.
    assert_eq!(s.undo.len(), undo + 2);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(display(&mut s).0, "bend");
    assert_eq!(bend_notes(&mut s), ["B1 UP 58%%d R1"]);
}

/// The bend table's allowance and the flat size of the last sheet body.
fn allowance_and_flat_size(s: &mut Session) -> (f64, Value) {
    let f = flat(s);
    (f["bends"][0]["allowance"].as_f64().unwrap_or(f64::NAN), f["flat_size_mm"].clone())
}

#[test]
fn a_rule_unfolds_from_a_press_brake_charts_90_degree_deduction_or_allowance() {
    // The 2 mm rule `Shop` (R 1) with a chart's BD90 3.2 mm: BA90 = 2·(R + T) − BD90 = 6 − 3.2 =
    // 2.8 mm, so K = (2.8/(π/2) − 1)/2 = 0.39126768131461387. A bend allowance is proportional to
    // the bend angle, so a 58° bend allows 2.8 · 58/90 = 1.8044444444444445 mm.
    const K: f64 = 0.39126768131461387;
    for (deg, ba) in [(90.0, 2.8), (58.0, 1.8044444444444445)] {
        let mut by_k = shop_bend(deg, None);
        run(&mut by_k, "sheet.manage_rules", json!({"name": "Shop", "k_factor": K}));
        let mut by_chart = shop_bend(deg, None);
        let r = run(&mut by_chart, "sheet.manage_rules", json!({"name": "Shop", "unfold_method": "deduction", "unfold_value": "3.2 mm"}));
        assert_eq!((&r["rule"]["unfold_method"], &r["rule"]["unfold_value"]), (&json!("deduction"), &json!("3.2 mm")));
        assert!((r["values"]["k_factor"].as_f64().unwrap_or(f64::NAN) - K).abs() < 1e-12, "{r}");
        let (chart_ba, chart_size) = allowance_and_flat_size(&mut by_chart);
        let (k_ba, k_size) = allowance_and_flat_size(&mut by_k);
        assert!((chart_ba - ba).abs() < 1e-9 && (k_ba - ba).abs() < 1e-9, "{deg}°: {chart_ba} and {k_ba}, want {ba}");
        // The same part as the K-factor rule it works out to: the flat sizes agree to the rounding.
        let sizes = |v: &Value| v.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>()).unwrap_or_default();
        let (a, b) = (sizes(&chart_size), sizes(&k_size));
        assert!(a.len() == b.len() && !a.is_empty() && a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9), "{chart_size} vs {k_size}");
        // The same 90° value as an allowance: BA90 2.8 mm gives the same K.
        let r = run(&mut by_chart, "sheet.manage_rules", json!({"name": "Shop", "unfold_method": "Allowance", "unfold_value": "2.8 mm"}));
        assert!((r["values"]["k_factor"].as_f64().unwrap_or(f64::NAN) - K).abs() < 1e-12, "{r}");
        assert!((allowance_and_flat_size(&mut by_chart).0 - ba).abs() < 1e-9);
    }
}

#[test]
fn the_unfold_method_is_a_rule_setting_checked_saved_and_undone() {
    let mut s = shop_bend(90.0, None);
    let listed = |s: &mut Session| {
        let r = run(s, "sheet.rules", json!({}));
        let rule = &r["rules"][0];
        (rule["rule"]["unfold_method"].clone(), rule["rule"]["unfold_value"].clone(), rule["values"]["k_factor"].as_f64().unwrap_or(f64::NAN))
    };
    assert_eq!(listed(&mut s), (json!("k_factor"), json!(""), 0.5));
    // A design whose rules unfold from their K-factor saves as it did before the setting.
    let before = s.doc.to_json();
    assert!(!before.contains("unfold_method") && !before.contains("unfold_value"), "{before}");
    // A refused method or value changes nothing and makes no rule.
    let refused = [
        (json!({"unfold_method": "neutral"}), "`unfold_method` must be k_factor, deduction or allowance"),
        (json!({"unfold_method": 3}), "`unfold_method` must be k_factor, deduction or allowance"),
        (json!({"unfold_method": "deduction"}), "needs its 90° bend deduction (`unfold_value`)"),
        (json!({"unfold_method": "allowance", "unfold_value": "9 mm"}), "outside 0 to 1"),
        (json!({"unfold_method": "deduction", "unfold_value": "3 deg"}), ""),
    ];
    for (params, says) in refused {
        for name in ["Shop", "Other"] {
            let mut p = params.clone();
            p["name"] = json!(name);
            let e = s.execute("sheet.manage_rules", &p).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains(says), "{p}: {e}");
            assert_eq!(s.doc.to_json(), before, "{p}");
        }
    }
    // A flange takes the rule's unfolding and never its own.
    let e = s.execute("sheet.flange", &json!({"edges": [[50, 60, 2]], "height": 20, "unfold_method": "deduction"})).unwrap_err().to_string();
    assert!(e.contains("`unfold_method` is not a sheet.flange parameter"), "{e}");
    let undo = s.undo.len();
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop", "unfold_method": " bend_deduction ", "unfold_value": "3.2 mm"}));
    let (_, _, k) = listed(&mut s);
    assert!((k - 0.39126768131461387).abs() < 1e-12, "{k}");
    assert!((allowance_and_flat_size(&mut s).0 - 2.8).abs() < 1e-9);
    // Other settings leave it alone, and so does null.
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop", "hem_gap": "0.02 mm", "unfold_method": null}));
    assert_eq!(listed(&mut s).0, "deduction");
    // Saved with the design and read back; a design saved without it unfolds from its K-factor.
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!((&saved["sheet"]["rules"][0]["unfold_method"], &saved["sheet"]["rules"][0]["unfold_value"]), (&json!("deduction"), &json!("3.2 mm")));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert!((allowance_and_flat_size(&mut reopened).0 - 2.8).abs() < 1e-9);
    if let Some(rule) = saved["sheet"]["rules"][0].as_object_mut() {
        rule.remove("unfold_method");
        rule.remove("unfold_value");
    }
    let mut older = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(listed(&mut older), (json!("k_factor"), json!(""), 0.5));
    // Back to the K-factor: the rule keeps no 90° value, and saves as it did before the setting.
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop", "unfold_method": "k_factor"}));
    assert_eq!(listed(&mut s), (json!("k_factor"), json!(""), 0.5));
    let back = s.doc.to_json();
    assert!(!back.contains("unfold_method") && !back.contains("unfold_value"), "{back}");
    // Undone like the rule's other changes.
    assert_eq!(s.undo.len(), undo + 3);
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(listed(&mut s), (json!("k_factor"), json!(""), 0.5));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn malformed_fold_points_are_rejected_atomically() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let before = serde_json::to_value(&s.doc).unwrap();
    for points in [
        json!([[40, 0, 2.5], null, [40, 60, 2.5]]),
        json!([[40, 0, 2.5], [40, 60, 2.5], "junk"]),
        json!([[40, 0, 2.5], [40, 60]]),
        json!([[40, 0, 2.5]]),
        json!("not points"),
    ] {
        assert!(s.execute("sheet.fold", &json!({"points": points})).is_err());
        assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
    }
}

#[test]
fn flat_dxf_preserves_exact_cutout_entities() {
    use cad_values::{Loop2, Seg2, Vec2};
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    // The base panel's chart runs y the other way from the flat as it is read (see `shown`).
    let with_hole = |s: &Session, hole: Loop2| {
        let mut sk = s.model.state().surface_sheets[0].clone();
        sk.sheet.panels[0].region.holes = vec![hole];
        sk.build().unwrap();
        super::surface_dxf(s, &sk, &super::DxfOptions::default(), None).unwrap()
    };
    let dxf =
        with_hole(&s, Loop2 { segs: vec![Seg2::Arc { center: Vec2::new(40.0, -30.0), radius: 5.0, start: PI, sweep: 2.0 * PI }] }.ccw().reversed());
    assert_eq!(dxf.matches("0\nCIRCLE\n").count(), 1, "{dxf}");
    assert!(!dxf.contains("0\nARC\n"), "a full circle must not become a zero-length ARC");
    let read = solidcraft_io::read_dxf(&dxf).unwrap();
    assert_eq!(read.len(), 5);
    assert!(read.iter().any(|g| matches!(g, solidcraft_io::Geom2::Circle(c, r) if c.dist(Vec2::new(40.0, 30.0)) < 1e-9 && (*r - 5.0).abs() < 1e-9)));
    let d = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(10.0, -10.0), b: Vec2::new(30.0, -10.0) },
            Seg2::Arc { center: Vec2::new(20.0, -10.0), radius: 10.0, start: 0.0, sweep: -PI },
        ],
    };
    let dxf = with_hole(&s, d.ccw().reversed());
    assert_eq!(dxf_count(&dxf, |shape| matches!(shape, DxfShape::Line(..))), 5, "four outline lines and one exact cutout line");
    assert_eq!(dxf_count(&dxf, |shape| matches!(shape, DxfShape::Arc { .. })), 1);
    // The D's arc as the flat is read (y mirrored from the chart): about (20, 10), radius 10, over
    // the top from (30, 10) to (10, 10), through (20, 20). A DXF arc runs counter-clockwise from
    // its start angle (code 50) to its end angle (51): from 0° to 180°.
    let half =
        |shape: &DxfShape| matches!(shape, DxfShape::Arc { c, r, a0, a1 } if *c == Vec2::new(20.0, 10.0) && *r == 10.0 && (*a0, *a1) == (0.0, 180.0));
    assert_eq!(dxf_count(&dxf, half), 1, "the half circle from 0° to 180°: {dxf}");
    let read = solidcraft_io::read_dxf(&dxf).unwrap();
    assert_eq!(read.len(), 6);
    let at = |p: Vec2, x: f64, y: f64| p.dist(Vec2::new(x, y)) < 1e-9;
    let arc = |c: Vec2, a: Vec2, b: Vec2| at(c, 20.0, 10.0) && at(a, 30.0, 10.0) && at(b, 10.0, 10.0);
    assert!(read.iter().any(|g| matches!(g, solidcraft_io::Geom2::Arc { c, a, b } if arc(*c, *a, *b))), "{read:?}");
}

#[test]
fn base_flange_default_profiles_keep_holes_and_explicit_picks() {
    // Picking the center produces a disk with two planar caps and one cylindrical rim.
    for (profiles, area, faces, cutouts) in
        [(None, 10000.0 - 100.0 * PI, 7, 1), (Some(json!("all")), 10000.0, 6, 0), (Some(json!([{"point": [50, 50]}])), 100.0 * PI, 3, 0)]
    {
        for flip in [false, true] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 100]}));
            run(&mut s, "sketch.circle.center", json!({"center": [50, 50], "diameter": 20}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = json!({"sketch": "Blank", "flip": flip});
            if let Some(profiles) = &profiles {
                params["profiles"] = profiles.clone();
            }
            run(&mut s, "sheet.flange", params.clone());
            let expected = area * 2.5;
            let measured = run(&mut s, "inspect.measure", json!({}));
            let actual = measured["total"]["volume_mm3"].as_f64().unwrap();
            assert!((actual - expected).abs() < 1e-6, "{params}: expected {expected}, got {actual}");
            assert_eq!(measured["total"]["faces"], faces);
            assert_eq!(flat(&mut s)["cutouts"].as_array().unwrap().len(), cutouts);
            run(&mut s, "edit.undo", json!({}));
            assert!(s.model.state().bodies.is_empty());
            run(&mut s, "edit.redo", json!({}));
            assert!((volume(&mut s) - expected).abs() < 1e-6);
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert!((volume(&mut reopened) - expected).abs() < 1e-6);
        }
    }
}

#[test]
fn base_flange_default_profiles_keep_nested_islands_and_separate_outlines() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    for (p0, p1) in [([0, 0], [100, 100]), ([25, 25], [75, 75]), ([40, 40], [60, 60]), ([110, 0], [120, 10])] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
    // The middle loop is a hole; the innermost loop and separate outline are material.
    let expected = (10000.0 - 2500.0 + 400.0 + 100.0) * 2.5;
    let measured = run(&mut s, "inspect.measure", json!({}));
    let actual = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((actual - expected).abs() < 1e-6, "expected {expected}, got {actual}");
    assert_eq!(measured["body_count"], 3);
}

// A profile chosen by a point outside its inner loop must keep that inner loop through
// sheet construction, flattening and manufacturing export.
#[test]
fn inherited_base_profile_holes_survive_every_sheet_state() {
    for flip in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Perforated"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 20], "p1": [60, 40]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Perforated", "profiles": [{"point": [10, 10]}], "flip": flip}));
        assert!((volume(&mut s) - 14000.0).abs() < 1e-6);
        let f = flat(&mut s);
        assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1));
        let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
        assert_eq!(solidcraft_io::read_dxf(&dxf).unwrap().len(), 8);
        let mut reopened = Session::default();
        run(&mut reopened, "sketch.insert_dxf", json!({"text": dxf, "name": "Blank"}));
        run(&mut reopened, "sketch.finish", json!({}));
        let pick = if flip { [10, -10] } else { [10, 10] };
        run(&mut reopened, "solid.extrude", json!({"sketch": "Blank", "profiles": [{"point": pick}], "distance": 2.5}));
        assert!((volume(&mut reopened) - 14000.0).abs() < 1e-5);
        run(&mut s, "sheet.unfold", json!({}));
        assert!((volume(&mut s) - 14000.0).abs() < 1e-6);
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - 14000.0).abs() < 1e-6);
    }
}

#[test]
fn edge_notch_uses_the_same_material_boundary_in_solid_flat_and_dxf() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Notch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, 20], "p1": [10, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Notch", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    assert!((volume(&mut s) - 14500.0).abs() < 1e-6);
    let f = flat(&mut s);
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1));
    assert_eq!(f["outline"][0].as_array().map(Vec::len), Some(8));
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(0));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
    assert_eq!(solidcraft_io::read_dxf(&dxf).unwrap().len(), 8);
    let mut reopened = Session::default();
    run(&mut reopened, "sketch.insert_dxf", json!({"text": dxf, "name": "Blank"}));
    run(&mut reopened, "sketch.finish", json!({}));
    run(&mut reopened, "solid.extrude", json!({"sketch": "Blank", "distance": 2.5}));
    assert!((volume(&mut reopened) - 14500.0).abs() < 1e-5);
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - 14500.0).abs() < 1e-6);
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - 14500.0).abs() < 1e-6);
}

#[test]
fn inherited_round_hole_survives_flange_and_unfold_in_flipped_frames() {
    for flip in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Perforated"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.circle.center", json!({"center": [50, 30], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Perforated", "profiles": [{"point": [10, 10]}], "flip": flip}));
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, if flip { -2.5 } else { 2.5 }]], "height": 20}));
        let folded = volume(&mut s);
        assert!((folded - (18972.62196081845 - PI * 25.0 * 2.5)).abs() < 0.2, "{folded}");
        let f = flat(&mut s);
        assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1));
        let regions = s.model.state().surface_sheets[0].shown().regions;
        assert_eq!(regions[0].holes[0].segs.len(), 2);
        assert!(regions[0].holes[0].segs.iter().all(|s| matches!(s, cad_values::Seg2::Arc { radius, .. } if (*radius - 5.0).abs() < 1e-9)));
        let expected = regions.iter().map(cad_values::Region2::area).sum::<f64>() * 2.5;
        run(&mut s, "sheet.unfold", json!({}));
        assert!((volume(&mut s) - expected).abs() < 0.1);
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - folded).abs() < 0.1);
    }
}

#[test]
fn measure_counts_round_holes_through_unfold_and_refold() {
    // K-factor 0.33 gives different folded and flat volumes: compare each with its own blank.
    let mut blank_volumes = [0.0; 3];
    for holes in [0u64, 3, 19] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name":"R","thickness":"1","k_factor":"0.33","bend_radius":"0.74","active":true}));
        base(&mut s, 120.0, 75.4);
        run(&mut s, "sheet.flange", json!({"edges":[[60,0,1]],"height":10}));
        for i in 0..holes {
            run(&mut s, "solid.hole", json!({"position":[20 + 14 * (i % 7),20 + 15 * (i / 7),1],"diameter":4}));
        }
        for (stage_index, stage) in ["folded", "unfolded", "refolded"].into_iter().enumerate() {
            match stage {
                "unfolded" => {
                    run(&mut s, "sheet.unfold", json!({}));
                }
                "refolded" => {
                    run(&mut s, "sheet.refold", json!({}));
                }
                _ => {}
            }
            let measured = run(&mut s, "inspect.measure", json!({}));
            let body = &measured["bodies"][0];
            let counts = ["faces", "edges", "vertices"].map(|key| body[key].as_u64().expect("nonnegative topology count"));
            let measured_volume = body["volume_mm3"].as_f64().unwrap();
            if holes == 0 {
                blank_volumes[stage_index] = measured_volume;
            }
            // A hole adds one wall and two circular rims, with one vertex on each rim, folded or
            // flat: the flat body's hole walls are whole cylinders, with no seam edge.
            // The folded blank extrudes an eight-segment L-section: ten faces, 24 edges, 16 vertices.
            let blank = if stage == "unfolded" { [6, 12, 8] } else { [10, 24, 16] };
            assert_eq!(counts, [blank[0] + holes, blank[1] + 2 * holes, blank[2] + 2 * holes], "{holes} holes, {stage}: {body}");
            assert_eq!(body["face_types"].as_object().unwrap().values().map(|n| n.as_u64().unwrap()).sum::<u64>(), counts[0]);
            assert_eq!(body["sheet_metal"], true);
            for (key, count) in ["faces", "edges", "vertices"].into_iter().zip(counts) {
                assert_eq!(measured["total"][key], count, "{holes} holes, {stage}: total {key}");
            }
            assert!(rel(measured_volume, blank_volumes[stage_index] - holes as f64 * PI * 4.0) < 1e-5, "{body}");
        }
    }
}

fn faces(s: &mut Session) -> (u64, u64) {
    let body = run(s, "inspect.measure", json!({}))["bodies"][0].clone();
    (body["faces"].as_u64().unwrap(), body["face_types"]["cylinder"].as_u64().unwrap_or(0))
}

#[test]
fn elliptic_cut_out_stays_exact_in_the_flat_pattern_and_follows_arcs_when_folded() {
    use cad_values::Seg2;
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    let (uncut, blank) = (volume(&mut s), s.model.state().surface_sheets[0].shown().regions[0].area());
    let (plain_faces, plain_cylinders) = faces(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    run(&mut s, "sketch.ellipse", json!({"center": [40, 30], "major": [55, 30], "minor_radius": 8}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    // The ellipse takes π·15·8 of the 2.5 mm sheet (a body's volume is measured on its mesh).
    let cut = PI * 15.0 * 8.0;
    let folded = volume(&mut s);
    assert!((uncut - folded - cut * 2.5).abs() < 0.5, "{}", uncut - folded);
    // The flat pattern holds the ellipse itself, so its area is the blank less π·15·8.
    let regions = s.model.state().surface_sheets[0].shown().regions;
    let hole = &regions[0].holes[0];
    assert!(hole.segs.len() == 4 && hole.segs.iter().all(|x| matches!(x, Seg2::Conic { .. })), "{} segments", hole.segs.len());
    assert!((regions[0].area() - (blank - cut)).abs() < 1e-9, "{}", regions[0].area());
    // The flat pattern JSON lists it as those four curves, one `polyline` each, with every
    // point on the ellipse ((x − 40)/15)² + ((y − 30)/8)² = 1.
    let shapes = flat(&mut s)["cutout_shapes"].as_array().cloned().unwrap_or_default();
    let curves: Vec<Vec<Value>> = shapes[0]["segments"].as_array().into_iter().flatten().filter_map(|x| x["polyline"].as_array().cloned()).collect();
    assert!(shapes.len() == 1 && curves.len() == 4 && shapes[0]["segments"].as_array().is_some_and(|a| a.len() == 4), "{} curves", curves.len());
    let off =
        |p: &Value| ((p[0].as_f64().unwrap_or(0.0) - 40.0) / 15.0).det_powi(2) + ((p[1].as_f64().unwrap_or(0.0) - 30.0) / 8.0).det_powi(2) - 1.0;
    assert!(curves.iter().all(|c| c.len() > 2 && c.iter().all(|p| off(p).abs() < 1e-9)));
    // Folded, the cut-out's wall is cylinders over tangent arcs: fewer than half the 264
    // chords of 0.001 mm (four quarters of √(2·17/0.008) = 66 each).
    let (cut_faces, cut_cylinders) = faces(&mut s);
    let wall = cut_faces - plain_faces;
    assert!(wall < 132 && cut_cylinders - plain_cylinders + 4 >= wall, "{wall} wall faces, {} cylinders", cut_cylinders - plain_cylinders);
    // Unfolded, the body keeps the folded body's faces, each the face of the same part (#7990, the
    // flat in docs/design/sheet-metal-naming.md): not one face per conic of the flat's hole, as a
    // body built from the flat's regions had. Counted as `inspect.measure` merges faces on one
    // surface: the top and the bottom (2), the outline's sides (its 4 segments), and the cut's wall
    // in the two pieces its sketch ellipse makes (`side:<curve>#1`, `#2`): 2 + 4 + 2 = 8.
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - (blank - cut) * 2.5).abs() < 0.5);
    assert_eq!(faces(&mut s).0, regions[0].outer.segs.len() as u64 + 2 + 2);
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - folded).abs() < 0.1);
}

#[test]
fn flipped_base_flange_keeps_its_elliptic_outline() {
    for flip in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}));
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [25, 0], "minor_radius": 12}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Oval", "flip": flip}));
        let regions = s.model.state().surface_sheets[0].shown().regions;
        let outline = &regions[0].outer.segs;
        assert!(outline.len() == 4 && outline.iter().all(|x| matches!(x, cad_values::Seg2::Conic { .. })), "flip {flip}: {} segments", outline.len());
        // π·25·12 of the 2.5 mm sheet: exactly in the flat pattern; within 0.5 mm³ in the body,
        // which follows the outline by arcs and is measured on its mesh (a 64-sided outline
        // would be 3.8 mm³ short).
        assert!((regions[0].area() - PI * 300.0).abs() < 1e-9, "flip {flip}: {}", regions[0].area());
        assert!((volume(&mut s) - PI * 300.0 * 2.5).abs() < 0.5, "flip {flip}: {}", volume(&mut s));
    }
}

#[test]
fn crossing_only_disconnecting_cut_preserves_all_material_states() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Split"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [45, -5], "p1": [55, 65]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Split", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    assert!((volume(&mut s) - 13500.0).abs() < 1e-6);
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(2));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
    let mut reopened = Session::default();
    run(&mut reopened, "sketch.insert_dxf", json!({"text": dxf, "name": "SplitBlank"}));
    run(&mut reopened, "sketch.finish", json!({}));
    run(&mut reopened, "solid.extrude", json!({"sketch": "SplitBlank", "distance": 2.5}));
    assert!((volume(&mut reopened) - 13500.0).abs() < 1e-6);
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - 13500.0).abs() < 1e-6);
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - 13500.0).abs() < 1e-6);
}

#[test]
fn splitting_an_unfolded_flanged_sheet_preserves_both_bent_pieces() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50,0,2.5]], "height": 20}));
    let folded = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    let unfolded = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BlankSplit"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [45,-100], "p1": [55,100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "BlankSplit", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    assert!((volume(&mut s) - unfolded * 0.9).abs() < 0.1);
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(2));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - folded * 0.9).abs() < 0.2);
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - unfolded * 0.9).abs() < 0.1);
}

#[test]
fn repeated_and_nested_sheet_cuts_are_redundant() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    for (i, radius) in [3.0, 5.0, 5.0].into_iter().enumerate() {
        let name = format!("Hole{i}");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 30], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "through_all": true, "operation": "cut", "direction": "symmetric"}));
    }
    assert!((volume(&mut s) - (6000.0 - PI * 25.0) * 2.5).abs() < 0.1);
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1));
}

#[test]
fn overlapping_round_cuts_keep_exact_union_in_export_and_roundtrip() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    for (i, x) in [20.0, 22.0].into_iter().enumerate() {
        let name = format!("Overlap{i}");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [x, 30], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "through_all": true, "operation": "cut", "direction": "symmetric"}));
    }
    let intersection = 50.0 * (0.2f64).det_acos() - (96.0f64).sqrt();
    let expected = (6000.0 - (50.0 * PI - intersection)) * 2.5;
    assert!((volume(&mut s) - expected).abs() < 0.1);
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
    assert!(dxf_count(&dxf, |shape| matches!(shape, DxfShape::Arc { .. })) > 0);
    let mut reopened = Session::default();
    run(&mut reopened, "sketch.insert_dxf", json!({"text": dxf, "name": "Blank"}));
    run(&mut reopened, "sketch.finish", json!({}));
    run(&mut reopened, "solid.extrude", json!({"sketch": "Blank", "profiles": [{"point": [10, 10]}], "distance": 2.5}));
    assert!((volume(&mut reopened) - expected).abs() < 0.1);
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - expected).abs() < 0.1);
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - expected).abs() < 0.1);
}

#[test]
fn cut_across_a_concave_notch_uses_crossings_not_just_contained_corners() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": [[0,0],[100,0],[100,60],[70,60],[70,20],[30,20],[30,60],[0,60],[0,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "U"}));
    assert!((volume(&mut s) - 11000.0).abs() < 1e-6);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "ArmNotches"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20,30], "p1": [80,40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "ArmNotches", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    assert!((volume(&mut s) - 10500.0).abs() < 1e-6);
    let f = flat(&mut s);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(0));
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - 10500.0).abs() < 1e-6);
}

/// A round flange stays an exact circle through unfold, refold and DXF (never a polyline), and a
/// cut close to its rim stays a hole in the flat pattern.
#[test]
fn a_round_flange_stays_a_circle_and_keeps_a_cut_near_its_rim_through_unfold_refold_and_dxf() {
    for initially_flat in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0,0], "radius": 10}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Disc"}));
        if initially_flat {
            run(&mut s, "sheet.unfold", json!({}));
        }
        // A 1 mm square whose outer side is 0.5 mm inside the rim.
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [8.5,-0.5], "p1": [9.5,0.5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "operation": "cut", "direction": "symmetric"}));
        for stage in ["sheet.unfold", "sheet.refold"] {
            let regions = s.model.state().surface_sheets[0].shown().regions;
            let rim = &regions[0].outer.segs;
            assert!(
                !rim.is_empty() && rim.iter().all(|seg| matches!(seg, cad_values::Seg2::Arc { radius, .. } if (*radius - 10.0).abs() < 1e-12)),
                "{rim:?}"
            );
            assert_eq!(regions[0].holes.len(), 1);
            assert!((regions[0].holes[0].signed_area().abs() - 1.0).abs() < 1e-12);
            assert_eq!(s.model.state().bodies.len(), 1);
            let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
            let drawn = solidcraft_io::read_dxf(&dxf).unwrap();
            assert!(drawn.iter().any(|g| matches!(g, solidcraft_io::Geom2::Circle(_, r) if (*r - 10.0).abs() < 1e-12)), "{drawn:?}");
            assert_eq!(drawn.len(), 5, "the circle and the square's four sides: {drawn:?}");
            if stage == "sheet.unfold" && initially_flat {
                run(&mut s, "sheet.refold", json!({}));
            }
            run(&mut s, stage, json!({}));
        }
        assert_eq!(s.model.state().surface_sheets[0].shown().regions[0].holes.len(), 1);
    }
}

#[test]
fn unrelated_box_cut_preserves_logical_ring_sheet_compound() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let sheet_name = s.model.state().surface_sheets[0].body.clone();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    for radius in [10, 5] {
        run(&mut s, "sketch.circle.center", json!({"center": [50,30], "radius": radius}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Ring", "profiles": [{"point": [57,30]}], "through_all": true, "operation": "cut", "direction": "symmetric"}),
    );
    let material = s.model.state().surface_sheets[0].shown().regions;
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [200,0,0], "body_name": "SeparateBox"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BoxCut"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [205,5], "p1": [210,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "BoxCut", "participants": ["SeparateBox"], "through_all": true, "operation": "cut", "direction": "symmetric"}),
    );
    assert_eq!(s.model.state().bodies.len(), 2);
    assert_eq!(s.model.state().surface_sheets[0].shown().regions, material);
    for stage in ["sheet.unfold", "sheet.refold"] {
        run(&mut s, stage, json!({"body": sheet_name}));
        assert_eq!(s.model.state().bodies.len(), 2);
        let state = s.model.state();
        let body = &state.bodies.iter().find(|b| b.name == sheet_name).unwrap().body;
        assert_eq!(body.classify_point(cad_values::Vec3::new(50.0, 30.0, 1.25)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(57.0, 30.0, 1.25)).unwrap(), solidcraft_kernel::PointClass::Outside);
    }
}

#[test]
fn specialized_sheet_cuts_respect_component_and_explicit_participants() {
    for explicit in [false, true] {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        let name = s.model.state().surface_sheets[0].body.clone();
        run(&mut s, "component.create", json!({"name": "Other"}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "OtherBox"}));
        if explicit {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20,20], "p1": [30,30]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"sketch": "Cut", "through_all": true, "operation": "cut", "direction": "symmetric"});
        if explicit {
            params["participants"] = json!(["OtherBox"]);
        }
        run(&mut s, "solid.extrude", params);
        let m = run(&mut s, "inspect.measure", json!({"bodies": [name]}));
        assert!((m["total"]["volume_mm3"].as_f64().unwrap() - 15000.0).abs() < 1e-6);
        assert!(s.model.state().surface_sheets[0].regions.iter().all(|r| r.holes.is_empty()));
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["OtherBox"]}));
        assert!((m["total"]["volume_mm3"].as_f64().unwrap() - 59000.0).abs() < 1e-6);
    }
}

#[test]
fn ring_cut_preserves_retained_island_through_unfold_and_refold() {
    fn material_probes(s: &Session) {
        let body = &s.model.state().bodies[0].body;
        assert_eq!(body.classify_point(cad_values::Vec3::new(50.0, 30.0, 1.25)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(57.0, 30.0, 1.25)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(65.0, 30.0, 1.25)).unwrap(), solidcraft_kernel::PointClass::Inside);
    }
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50,30], "radius": 10}));
    run(&mut s, "sketch.circle.center", json!({"center": [50,30], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Ring", "profiles": [{"point": [57,30]}], "through_all": true, "operation": "cut", "direction": "symmetric"}),
    );
    let expected = (6000.0 - PI * 75.0) * 2.5;
    assert!((volume(&mut s) - expected).abs() < 0.2);
    material_probes(&s);
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(2));
    let regions = s.model.state().surface_sheets[0].shown().regions;
    assert!(regions.iter().any(|r| r.contains(cad_values::Vec2::new(50.0, 30.0))));
    assert!(!regions.iter().any(|r| r.contains(cad_values::Vec2::new(57.0, 30.0))));
    assert!(regions.iter().any(|r| r.contains(cad_values::Vec2::new(65.0, 30.0))));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
    let mut reopened = Session::default();
    run(&mut reopened, "sketch.insert_dxf", json!({"text": dxf, "name": "RingBlank"}));
    run(&mut reopened, "sketch.finish", json!({}));
    run(&mut reopened, "solid.extrude", json!({"sketch": "RingBlank", "profiles": [{"point": [10,10]}, {"point": [50,30]}], "distance": 2.5}));
    assert!((volume(&mut reopened) - expected).abs() < 0.2);
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - expected).abs() < 0.2);
    material_probes(&s);
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - expected).abs() < 0.2);
    material_probes(&s);
}

fn retained_depth_check(s: &mut Session, want: f64, z0: f64, z1: f64) {
    use cad_values::Vec3;
    assert!((volume(s) - want).abs() < 1e-6, "{} vs {want}", volume(s));
    let state = s.model.state();
    assert_eq!(state.surface_sheets.len(), 1);
    assert_eq!(state.surface_sheets[0].thickness, 2.5, "rule stock gauge is preserved");
    assert!(
        state.bodies.iter().any(|b| b.body.classify_point(Vec3::new(25.0, 25.0, (z0 + z1) * 0.5)).unwrap() == solidcraft_kernel::PointClass::Inside)
    );
    assert!(!state.bodies.iter().any(|b| b.body.classify_point(Vec3::new(25.0, 25.0, z0 - 0.1)).unwrap() == solidcraft_kernel::PointClass::Inside));
    assert!(!state.bodies.iter().any(|b| b.body.classify_point(Vec3::new(25.0, 25.0, z1 + 0.1)).unwrap() == solidcraft_kernel::PointClass::Inside));
    assert!(
        !state.bodies.iter().any(|b| b.body.classify_point(Vec3::new(10.0, 25.0, (z0 + z1) * 0.5)).unwrap() == solidcraft_kernel::PointClass::Inside)
    );
    let bounds = state.bodies[0].mesh().bounds();
    assert!((bounds.min.z - z0).abs() < 1e-8 && (bounds.max.z - z1).abs() < 1e-8, "{bounds:?}");
}

fn depth_step_reopen(s: &mut Session, suffix: &str, want: f64, inside: cad_values::Vec3, outside: cad_values::Vec3) {
    let path = std::env::temp_dir().join(format!("solidcraft-depth-intersect-{suffix}-{}.step", std::process::id()));
    run(s, "file.export", json!({"path":path.to_string_lossy()}));
    let mut imported = Session::default();
    run(&mut imported, "doc.open", json!({"path":path.to_string_lossy()}));
    assert!((volume(&mut imported) - want).abs() < 1e-6);
    assert!(imported.model.state().bodies.iter().any(|b| b.body.classify_point(inside).unwrap() == solidcraft_kernel::PointClass::Inside));
    assert!(!imported.model.state().bodies.iter().any(|b| b.body.classify_point(outside).unwrap() == solidcraft_kernel::PointClass::Inside));
    std::fs::remove_file(path).unwrap();
}

/// Reimport the actual material layers at a separately known depth. Selection
/// uses owned geometry and layer handles from the shared layered reader.
fn dxf_outline_only(text: &str) -> String {
    let source = solidcraft_io::read_dxf_file(text).unwrap();
    let mut selected = solidcraft_io::DxfFile::new().unwrap();
    let mut layers = std::collections::BTreeMap::new();
    for entity in source.entities() {
        let layer = source.layer(entity.layer()).unwrap();
        if !matches!(layer.name(), "OUTLINE" | "CUT")
            || !matches!(entity.geometry(), DxfShape::Line(..) | DxfShape::Arc { .. } | DxfShape::Circle { .. })
        {
            continue;
        }
        let handle = *layers
            .entry(layer.name().to_string())
            .or_insert_with(|| selected.declare_layer(layer.name(), layer.color(), layer.linetype(), layer.weight()).unwrap());
        selected.push(handle, entity.geometry().clone(), entity.weight()).unwrap();
    }
    solidcraft_io::write_dxf_file(&selected).unwrap()
}

#[test]
fn partial_depth_intersect_retains_bottom_top_and_middle_material_through_history_and_exports() {
    use cad_values::Vec3;
    for (offset, z0, z1, layers) in [
        (0.0, 0.0, 1.0, vec![("top", 1.0, 2.5)]),
        (1.5, 1.5, 2.5, vec![("bottom", 0.0, 1.5)]),
        (0.5, 0.5, 1.5, vec![("bottom", 0.0, 0.5), ("top", 1.5, 2.5)]),
    ] {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        rectangle_tool(&mut s, "RetainDepth", [20.0, 20.0], [30.0, 30.0]);
        run(&mut s, "solid.extrude", json!({"sketch":"RetainDepth","distance":1,"start_offset":offset,"operation":"intersect","name":"RetainSlab"}));
        retained_depth_check(&mut s, 100.0, z0, z1);
        let exported = flat(&mut s);
        assert_eq!(exported["thickness"], 2.5);
        assert_eq!(exported["pockets"].as_array().unwrap().len(), layers.len());
        let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
        for (side, a, b) in &layers {
            assert!(
                exported["pockets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| p["side"] == *side && p["z0_mm"] == *a && p["z1_mm"] == *b && p["depth_mm"] == b - a)
            );
            assert!(dxf_has_layer(&dxf, &format!("POCKET_{}_Z{a:.6}_TO_{b:.6}_MM", side.to_uppercase())));
        }
        let outline = dxf_outline_only(&dxf);
        assert_eq!(solidcraft_io::read_dxf(&outline).unwrap().len(), 4);
        let mut outline_import = Session::default();
        run(&mut outline_import, "sketch.insert_dxf", json!({"text":outline,"name":"Outline"}));
        run(&mut outline_import, "sketch.finish", json!({}));
        run(&mut outline_import, "solid.extrude", json!({"distance":1}));
        assert!((volume(&mut outline_import) - 100.0).abs() < 1e-6);
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - 15000.0).abs() < 1e-6);
        run(&mut s, "edit.redo", json!({}));
        for command in ["sheet.unfold", "sheet.refold"] {
            run(&mut s, command, json!({}));
            retained_depth_check(&mut s, 100.0, z0, z1);
            assert_eq!(flat(&mut s)["pockets"], exported["pockets"]);
        }
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        retained_depth_check(&mut reopened, 100.0, z0, z1);
        depth_step_reopen(&mut s, &format!("offset{offset}"), 100.0, Vec3::new(25.0, 25.0, (z0 + z1) * 0.5), Vec3::new(25.0, 25.0, z1 + 0.1));
    }
}

#[test]
fn partial_depth_intersect_preserves_prior_pockets_and_actual_interval_intersections() {
    use cad_values::Vec3;
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "OldPocket", [20.0, 20.0], [25.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"OldPocket","distance":1,"operation":"cut"}));
    rectangle_tool(&mut s, "RetainDepth", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"RetainDepth","distance":1,"start_offset":0.5,"operation":"intersect"}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({}));
        }
        assert!((volume(&mut s) - 75.0).abs() < 1e-6);
        let state = s.model.state();
        let body = &state.bodies[0].body;
        assert_eq!(body.classify_point(Vec3::new(22.0, 25.0, 0.75)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(Vec3::new(22.0, 25.0, 1.25)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(27.0, 25.0, 0.75)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(27.0, 25.0, 0.25)).unwrap(), solidcraft_kernel::PointClass::Outside);
    }
    let records = s.model.state().surface_sheets[0].pockets.clone();
    run(&mut s, "solid.extrude", json!({"sketch":"RetainDepth","distance":1.5,"start_offset":0.25,"operation":"intersect"}));
    assert!((volume(&mut s) - 75.0).abs() < 1e-6);
    assert_eq!(s.model.state().surface_sheets[0].pockets, records, "no-change leaves replay work unchanged");
    run(&mut s, "solid.extrude", json!({"sketch":"RetainDepth","distance":0.25,"start_offset":1.0,"operation":"intersect"}));
    assert!((volume(&mut s) - 25.0).abs() < 1e-6);
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - 25.0).abs() < 1e-6);
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&mut cold) - 25.0).abs() < 1e-6);
    depth_step_reopen(&mut s, "prior", 25.0, Vec3::new(22.0, 25.0, 1.125), Vec3::new(22.0, 25.0, 0.75));
}

#[test]
fn partial_depth_intersect_keeps_disconnected_tool_islands_and_annular_curves() {
    use cad_values::Vec3;
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Islands", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "sketch.edit", json!({"sketch":"Islands"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[60,20],"p1":[70,30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Islands","distance":1,"operation":"intersect"}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({}));
        }
        assert!((volume(&mut s) - 200.0).abs() < 1e-6);
        assert_eq!(s.model.state().surface_sheets[0].shown().regions.len(), 2);
        for x in [25.0, 65.0] {
            assert_eq!(s.model.state().bodies[0].body.classify_point(Vec3::new(x, 25.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
        }
        assert_eq!(s.model.state().bodies[0].body.classify_point(Vec3::new(45.0, 25.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
    }
    depth_step_reopen(&mut s, "islands", 200.0, Vec3::new(65.0, 25.0, 0.5), Vec3::new(45.0, 25.0, 0.5));
    let mut ring = Session::default();
    base(&mut ring, 100.0, 60.0);
    run(&mut ring, "sketch.create", json!({"plane":"XY","name":"Ring"}));
    for radius in [10.0, 5.0] {
        run(&mut ring, "sketch.circle.center", json!({"center":[50,30],"radius":radius}));
    }
    run(&mut ring, "sketch.finish", json!({}));
    run(&mut ring, "solid.extrude", json!({"sketch":"Ring","profiles":[{"point":[57,30]}],"distance":1,"operation":"intersect"}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut ring, command, json!({}));
        }
        let state = ring.model.state();
        let area: f64 = state.surface_sheets[0].shown().regions.iter().map(|r| r.area()).sum();
        assert!((area - 75.0 * PI).abs() < 1e-8);
        assert!((volume(&mut ring) - 75.0 * PI).abs() < 0.1);
        assert_eq!(state.bodies[0].body.classify_point(Vec3::new(57.0, 30.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(state.bodies[0].body.classify_point(Vec3::new(50.0, 30.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(state.bodies[0].body.classify_point(Vec3::new(57.0, 30.0, 1.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
    }
    let dxf = run(&mut ring, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
    assert!(dxf_has_layer(&dxf, "POCKET_TOP_Z1.000000_TO_2.500000_MM"));
    assert_eq!(solidcraft_io::read_dxf(&dxf_outline_only(&dxf)).unwrap().len(), 2);
}

#[test]
fn partial_depth_intersect_of_material_already_removed_by_a_pocket_is_refused() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Removed", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Removed","distance":1,"operation":"cut"}));
    let before = s.doc.to_json();
    let result = s.execute("solid.extrude", &json!({"sketch":"Removed","distance":1,"operation":"intersect"}));
    assert!(result.as_ref().err().is_some_and(|e| e.to_string().contains("the intersection is empty")), "{result:?}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.model.state().surface_sheets.len(), 1);
    assert!((volume(&mut s) - 14900.0).abs() < 1e-6);
}

#[test]
fn partial_depth_intersect_flipped_tool_and_transferred_sheet_keep_depth_side_and_world_pose() {
    use cad_values::Vec3;
    let mut flipped = Session::default();
    base(&mut flipped, 100.0, 60.0);
    run(&mut flipped, "sketch.create", json!({"name":"FlippedTool","plane":{"origin":[0,0,2.5],"x_dir":[1,0,0],"y_dir":[0,-1,0]}}));
    run(&mut flipped, "sketch.rectangle.two_point", json!({"p0":[20,-30],"p1":[30,-20]}));
    run(&mut flipped, "sketch.finish", json!({}));
    run(&mut flipped, "solid.extrude", json!({"sketch":"FlippedTool","distance":1,"operation":"intersect"}));
    retained_depth_check(&mut flipped, 100.0, 1.5, 2.5);
    assert_eq!(flat(&mut flipped)["pockets"][0]["side"], "bottom");
    assert_eq!(flat(&mut flipped)["pockets"][0]["depth_mm"], 1.5);
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "RetainDepth", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"RetainDepth","distance":1,"start_offset":0.5,"operation":"intersect","name":"RetainSlab"}));
    let before = s.world_state().unwrap().bodies[0].mesh().bounds();
    let name = s.model.state().surface_sheets[0].body.clone();
    let destination = run(&mut s, "component.create", json!({"name":"Destination","parent":0,"grounded":false}));
    let owner = destination["component"].as_u64().unwrap();
    let occurrence = destination["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,20,10],"axis":[1,0,0],"angle":"90 deg","capture":true}));
    run(&mut s, "component.move_bodies", json!({"component":owner,"bodies":[name]}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({}));
        }
        let state = s.model.state();
        let sh = &state.surface_sheets[0];
        assert_eq!(sh.thickness, 2.5);
        let (origin, x, y) = base_frame(sh);
        assert!(origin.dist(Vec3::new(-30.0, -10.0, 20.0)) < 1e-8, "{origin:?}");
        assert!(x.cross(y).dist(Vec3::Y) < 1e-8);
        assert_eq!(sh.pockets.len(), 2);
        assert_eq!(state.body(&name).unwrap().component, owner);
        assert!(state.body(&name).unwrap().transferred);
        let world = s.world_state().unwrap();
        let body = &world.body(&name).unwrap().body;
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 0.25)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 2.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
        let bounds = world.body(&name).unwrap().mesh().bounds();
        assert!(before.min.dist(bounds.min) < 1e-8 && before.max.dist(bounds.max) < 1e-8);
        assert!((solidcraft_kernel::measure(body).unwrap().volume - 100.0).abs() < 1e-6);
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let reopened_world = reopened.world_state().unwrap();
    let body = &reopened_world.body(&name).unwrap().body;
    assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
    assert!((solidcraft_kernel::measure(body).unwrap().volume - 100.0).abs() < 1e-6);
    run(&mut reopened, "timeline.edit", json!({"feature":"RetainSlab","set":{"extent":{"distance":"1.5"}}}));
    let world = reopened.world_state().unwrap();
    let body = &world.body(&name).unwrap().body;
    assert!((solidcraft_kernel::measure(body).unwrap().volume - 150.0).abs() < 1e-6);
    assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 1.75)).unwrap(), solidcraft_kernel::PointClass::Inside);
    assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 2.25)).unwrap(), solidcraft_kernel::PointClass::Outside);
}

#[test]
fn partial_depth_intersect_full_gauge_in_rotated_frames_does_not_invent_pockets() {
    use cad_values::Vec3;
    for (angle, translate) in [(37.0, [30.0, 20.0, 10.0]), (121.0, [12345.678, 98765.432, 4321.123])] {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        let name = s.model.state().surface_sheets[0].body.clone();
        let destination = run(&mut s, "component.create", json!({"name":"Destination","parent":0,"grounded":false}));
        let owner = destination["component"].as_u64().unwrap();
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence":destination["occurrence"],"translate":translate,"axis":[1,2,3],"angle":format!("{angle} deg"),"capture":true}),
        );
        run(&mut s, "component.move_bodies", json!({"component":owner,"bodies":[name]}));
        run(&mut s, "component.activate", json!({"component":owner}));
        run(&mut s, "sketch.create", json!({"name":"WorldTool","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,0]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[20,20],"p1":[30,30]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut tool_session = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        // The witness is built in the sketch's own component, so its caps lie in the sketch's frame.
        run(&mut tool_session, "component.activate", json!({"component":owner}));
        run(&mut tool_session, "solid.extrude", json!({"sketch":"WorldTool","distance":2.5,"body_name":"CapWitness"}));
        let witness_state = tool_session.model.state();
        let witness = &witness_state.body("CapWitness").unwrap().body;
        let tool_plane = witness_state.sketches.last().unwrap().plane;
        let sources = witness.face_sources().unwrap();
        assert_eq!(sources.len(), witness.face_count());
        let mut cap_count = 0;
        for (index, source) in sources.iter().enumerate() {
            if let Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap { high, plane, .. }) = source {
                cap_count += 1;
                let current = witness.planar_face(index).unwrap();
                assert!(current.normal().cross(tool_plane.normal()).len() < 1e-10);
                assert!((current.origin - plane.origin).dot(tool_plane.normal()).abs() < 1e-8);
                assert!(((plane.origin - tool_plane.origin).dot(tool_plane.normal()) - if *high { 2.5 } else { 0.0 }).abs() < 1e-8);
            }
        }
        assert_eq!(cap_count, 2);
        run(&mut s, "solid.extrude", json!({"sketch":"WorldTool","distance":2.5,"operation":"intersect","name":"PostTransferRetain"}));
        for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
            if let Some(command) = command {
                run(&mut s, command, json!({}));
            }
            assert!(s.model.state().surface_sheets[0].pockets.is_empty(), "full gauge must not acquire roundoff-depth pockets");
            let world = s.world_state().unwrap();
            let body = &world.body(&name).unwrap().body;
            assert!((solidcraft_kernel::measure(body).unwrap().volume - 250.0).abs() < 1e-5);
            assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 0.1)).unwrap(), solidcraft_kernel::PointClass::Inside);
            assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 2.4)).unwrap(), solidcraft_kernel::PointClass::Inside);
            assert_eq!(body.classify_point(Vec3::new(10.0, 25.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
        }
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(cold.model.state().surface_sheets[0].pockets.is_empty());
        assert!(flat(&mut cold)["pockets"].as_array().unwrap().is_empty());
        run(&mut s, "timeline.edit", json!({"feature":"PostTransferRetain","set":{"extent":{"distance":"1","start_offset":"0.5"}}}));
        for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
            if let Some(command) = command {
                run(&mut s, command, json!({}));
            }
            assert_eq!(s.model.state().surface_sheets[0].pockets.len(), 2);
            let world = s.world_state().unwrap();
            let body = &world.body(&name).unwrap().body;
            let measured = solidcraft_kernel::measure(body).unwrap().volume;
            assert!((measured - 100.0).abs() < 1e-5, "retained volume {measured}");
            assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
            assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 0.1)).unwrap(), solidcraft_kernel::PointClass::Outside);
            assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 2.4)).unwrap(), solidcraft_kernel::PointClass::Outside);
        }
        let cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let world = cold.world_state().unwrap();
        let body = &world.body(&name).unwrap().body;
        assert!((solidcraft_kernel::measure(body).unwrap().volume - 100.0).abs() < 1e-5);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 0.1)).unwrap(), solidcraft_kernel::PointClass::Outside);
    }
}

#[test]
fn partial_depth_intersect_planar_to_object_retains_current_target_depth() {
    use cad_values::Vec3;
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let name = s.model.state().surface_sheets[0].body.clone();
    run(&mut s, "solid.box", json!({"corner":[200,0,1.5],"length":10,"width":10,"height":1,"body_name":"Roof"}));
    rectangle_tool(&mut s, "Tool", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch":"Tool","to":[205,5,1.5],"start_offset":0.5,"operation":"intersect","participants":[name]}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({"body":name}));
        }
        let state = s.model.state();
        let body = &state.body(&name).unwrap().body;
        assert!((solidcraft_kernel::measure(body).unwrap().volume - 100.0).abs() < 1e-6);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 1.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 0.1)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 2.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(state.surface_sheets[0].pockets.len(), 2);
        assert!((solidcraft_kernel::measure(&state.body("Roof").unwrap().body).unwrap().volume - 100.0).abs() < 1e-6);
    }
    let cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((solidcraft_kernel::measure(&cold.model.state().body(&name).unwrap().body).unwrap().volume - 100.0).abs() < 1e-6);
}

#[test]
fn partial_depth_intersect_curved_to_object_refuses_unrepresentable_depth_atomically() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let name = s.model.state().surface_sheets[0].body.clone();
    run(&mut s, "solid.cylinder", json!({"base":[25,20,12],"axis":[0,1,0],"radius":11,"height":10,"body_name":"CurvedRoof"}));
    rectangle_tool(&mut s, "Tool", [24.0, 23.0], [26.0, 27.0]);
    let before = s.doc.to_json();
    let error =
        s.execute("solid.extrude", &json!({"sketch":"Tool","to":[36,25,12],"operation":"intersect","participants":[name]})).unwrap_err().to_string();
    assert!(error.contains("sheet machining"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({"body":name}));
        }
        let state = s.model.state();
        assert!((solidcraft_kernel::measure(&state.body(&name).unwrap().body).unwrap().volume - 15000.0).abs() < 1e-6);
        assert!(state.surface_sheets[0].pockets.is_empty());
    }
}

#[test]
fn partial_depth_intersect_curved_to_object_preserves_current_trimmed_cap_footprint() {
    use cad_values::Vec3;
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let name = s.model.state().surface_sheets[0].body.clone();
    run(&mut s, "solid.cylinder", json!({"base":[25,25,0],"axis":[0,0,1],"radius":2,"height":20,"body_name":"CurvedRoof"}));
    run(&mut s, "solid.box", json!({"corner":[19,19,1],"length":12,"width":12,"height":1,"body_name":"StopPlate"}));
    run(&mut s, "solid.combine", json!({"target":"CurvedRoof","tools":["StopPlate"],"operation":"join"}));
    rectangle_tool(&mut s, "Tool", [20.0, 20.0], [30.0, 30.0]);
    let mut tool_session = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut tool_session, "solid.extrude", json!({"sketch":"Tool","to":[27,25,10],"body_name":"TrimWitness"}));
    let ts = tool_session.model.state();
    let witness = &ts.body("TrimWitness").unwrap().body;
    assert!((solidcraft_kernel::measure(witness).unwrap().volume - (100.0 - 4.0 * std::f64::consts::PI)).abs() < 0.01);
    assert_eq!(witness.classify_point(Vec3::new(21.0, 21.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
    assert_eq!(witness.classify_point(Vec3::new(25.0, 25.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
    run(&mut s, "solid.extrude", json!({"sketch":"Tool","to":[27,25,10],"operation":"intersect","participants":[name]}));
    for command in [None, Some("sheet.unfold"), Some("sheet.refold")] {
        if let Some(command) = command {
            run(&mut s, command, json!({"body":name}));
        }
        let state = s.model.state();
        let body = &state.body(&name).unwrap().body;
        let measured = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((measured - (100.0 - 4.0 * std::f64::consts::PI)).abs() < 0.01);
        let area: f64 = state.surface_sheets[0].shown().regions.iter().map(|r| r.area()).sum();
        assert!((area - (100.0 - 4.0 * std::f64::consts::PI)).abs() < 1e-8);
        assert_eq!(body.classify_point(Vec3::new(21.0, 21.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(25.0, 25.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(Vec3::new(21.0, 21.0, 1.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
    }
    let cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(
        cold.model.state().body(&name).unwrap().body.classify_point(Vec3::new(25.0, 25.0, 0.5)).unwrap(),
        solidcraft_kernel::PointClass::Outside
    );
    let dxf = run(&mut s, "sheet.export_dxf", json!({"body":name}))["dxf"].as_str().unwrap().to_string();
    assert!(dxf_has_layer(&dxf, "POCKET_TOP_Z1.000000_TO_2.500000_MM"));
    let outline = dxf_outline_only(&dxf);
    assert_eq!(solidcraft_io::read_dxf(&outline).unwrap().len(), 5);
    let mut outline_import = Session::default();
    run(&mut outline_import, "sketch.insert_dxf", json!({"text":outline,"name":"Outline"}));
    run(&mut outline_import, "sketch.finish", json!({}));
    run(&mut outline_import, "solid.extrude", json!({"distance":1,"profiles":[{"point":[21,21]}]}));
    assert!((volume(&mut outline_import) - (100.0 - 4.0 * std::f64::consts::PI)).abs() < 0.01);
    assert_eq!(
        outline_import.model.state().bodies[0].body.classify_point(Vec3::new(25.0, 25.0, 0.5)).unwrap(),
        solidcraft_kernel::PointClass::Outside
    );
    let path = std::env::temp_dir().join(format!("solidcraft-current-trim-cap-{}.step", std::process::id()));
    run(&mut s, "file.export", json!({"path":path.to_string_lossy(),"bodies":[name]}));
    let mut imported = Session::default();
    run(&mut imported, "doc.open", json!({"path":path.to_string_lossy()}));
    assert!((volume(&mut imported) - (100.0 - 4.0 * std::f64::consts::PI)).abs() < 0.01);
    assert_eq!(imported.model.state().bodies[0].body.classify_point(Vec3::new(25.0, 25.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn partial_depth_intersect_sub_extrusion_resolution_layers_refuse_atomically() {
    for (distance, offset) in [(2.5 - 1e-8, 1e-8), (2.5 - 1e-8, 0.0), (1e-8, 0.0)] {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        let name = s.model.state().surface_sheets[0].body.clone();
        let destination = run(&mut s, "component.create", json!({"name":"Far","parent":0,"grounded":false}));
        let owner = destination["component"].as_u64().unwrap();
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence":destination["occurrence"],"translate":[12345.678,98765.432,4321.123],"axis":[1,2,3],"angle":"121 deg","capture":true}),
        );
        run(&mut s, "component.move_bodies", json!({"component":owner,"bodies":[name]}));
        run(&mut s, "component.activate", json!({"component":owner}));
        run(&mut s, "sketch.create", json!({"name":"Tool","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,0]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[20,20],"p1":[30,30]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = s.doc.to_json();
        let error = s
            .execute("solid.extrude", &json!({"sketch":"Tool","distance":distance,"start_offset":offset,"operation":"intersect"}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("resolution") || error.contains("distance is zero") || error.contains("sheet machining"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert!(s.model.state().surface_sheets[0].pockets.is_empty());
        assert!((solidcraft_kernel::measure(&s.world_state().unwrap().body(&name).unwrap().body).unwrap().volume - 15000.0).abs() < 1e-5);
    }
}

/// A 0.8 mm steel rule and a base flange from a closed outline on XY (the sheet spans z 0..0.8).
fn outline_blank(s: &mut Session, outline: Value) {
    run(s, "sheet.manage_rules", json!({"name": "Steel 0.8", "thickness": "0.8", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(s, "sketch.line", json!({"points": outline, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Blank"}));
}

/// A 100 x 40 blank with two 15 mm tabs on its right edge (y 5..12 and y 28..35), on one bend line.
fn two_tab_blank(s: &mut Session) {
    outline_blank(
        s,
        json!([[0, 0], [100, 0], [100, 5], [115, 5], [115, 12], [100, 12], [100, 28], [115, 28], [115, 35], [100, 35], [100, 40], [0, 40]]),
    );
}

/// Folding one tab must not be refused because another tab lies on the same line (#264).
#[test]
fn fold_one_of_two_collinear_tabs() {
    let mut s = Session::default();
    two_tab_blank(&mut s);
    let flat = volume(&mut s);
    run(&mut s, "sheet.fold", json!({"points": [[107, 5, 0.8], [107, 12, 0.8]], "fixed": [50, 20, 0.8]}));
    assert!(rel(volume(&mut s), flat) < 1e-3, "a fold keeps the material");
}

/// #685: a `fixed` point exactly on the sheet's top face is "on the sheet" (0.8.0 refused it, while a point 0.4 mm
/// above the sheet was accepted). A frame blank 507.4 .. 508.2 with two flange tabs, folded on one of them.
#[test]
fn fold_accepts_a_fixed_point_on_the_top_face() {
    for fixed_z in [508.2, 507.8, 507.4] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "SGCC 0.8", "thickness": "0.8", "k_factor": "0.44", "bend_radius": "0.8", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 507.4], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Blank"}));
        run(
            &mut s,
            "sketch.line",
            json!({"points": [[1.7, 10.75], [30, 10.75], [30, 0.64], [440, 0.64], [440, 10.75], [465.5, 10.75], [465.5, 229.25],
                              [440, 229.25], [440, 239.36], [30, 239.36], [30, 229.25], [1.7, 229.25]], "closed": true}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Blank", "rule": "SGCC 0.8"}));
        let flat = volume(&mut s);
        run(&mut s, "sheet.fold", json!({"points": [[30, 230.255, 508.2], [440, 230.255, 508.2]], "fixed": [420, 120, fixed_z], "flip": true}));
        assert!(rel(volume(&mut s), flat) < 1e-3, "fixed z {fixed_z}: a fold keeps the material");
    }
}

/// One fold line across both tabs bends both (#264).
#[test]
fn fold_across_two_collinear_tabs() {
    let mut s = Session::default();
    two_tab_blank(&mut s);
    let flat = volume(&mut s);
    run(&mut s, "sheet.fold", json!({"points": [[107, 5, 0.8], [107, 35, 0.8]], "fixed": [50, 20, 0.8]}));
    assert!(rel(volume(&mut s), flat) < 1e-3);
    let bb = &run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"];
    assert!(bb["max"][2].as_f64().unwrap() > 7.0, "both tabs stand up: {bb}");
}

/// One fold across two tabs with rounded corners keeps every arc one face: 0.40.1 cut the zone from the
/// outline's chords, so the base and both tabs came out with one flat face per chord (a bracket with eight r 3
/// corners had 276 faces, 262 of them flat). A 100 x 40 plate with a 15 mm tab hanging 30 below each end, the
/// tabs' tips rounded 2 and their inner roots 3, the fillets ending where the bend starts (y -3): six arcs (the
/// tabs' outer sides run on from the plate's ends). The same blank with sharp corners is the reference.
///
/// On a sheet made from surfaces (#6748) the folded solid has one face per plane: the fold's axis runs along x,
/// so a tab's side, its bend's side wall and the plate's end or the stretch of tab side short of the bend lie in
/// one plane (x 0, 15, 85, 100) and are one face. Sharp: 18 faces (the plate's top and bottom, 2; its far edge and
/// the edge between the tabs, 2; the four side planes, 4; each tab's two faces and tip, 6; each bend's inside and
/// outside, the 4 cylinders). Rounded: each of the six arcs (four tip corners, two root fillets) is one cylinder
/// face more, and nothing else changes: 6 faces and 6 cylinders more, one face for each arc. (The flat model kept
/// the three faces of each side plane apart: 26 sharp, and a root fillet took the place of one of them.)
#[test]
fn fold_across_two_rounded_tabs_keeps_one_face_per_arc() {
    let rounded = |s: &mut Session| {
        let (h2, h3) = (2.0 * (1.0 - 0.5f64.sqrt()), 3.0 * (1.0 - 0.5f64.sqrt()));
        run(s, "sheet.manage_rules", json!({"name": "Steel 0.8", "thickness": "0.8", "active": true}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        let line = |s: &mut Session, a: [f64; 2], b: [f64; 2]| run(s, "sketch.line", json!({"points": [a, b]}));
        let arc =
            |s: &mut Session, a: [f64; 2], b: [f64; 2], t: [f64; 2]| run(s, "sketch.arc.three_point", json!({"start": a, "end": b, "through": t}));
        line(s, [0.0, 40.0], [0.0, -28.0]);
        arc(s, [0.0, -28.0], [2.0, -30.0], [h2, -30.0 + h2]);
        line(s, [2.0, -30.0], [13.0, -30.0]);
        arc(s, [13.0, -30.0], [15.0, -28.0], [15.0 - h2, -30.0 + h2]);
        line(s, [15.0, -28.0], [15.0, -3.0]);
        arc(s, [15.0, -3.0], [18.0, 0.0], [15.0 + h3, -h3]);
        line(s, [18.0, 0.0], [82.0, 0.0]);
        arc(s, [82.0, 0.0], [85.0, -3.0], [85.0 - h3, -h3]);
        line(s, [85.0, -3.0], [85.0, -28.0]);
        arc(s, [85.0, -28.0], [87.0, -30.0], [85.0 + h2, -30.0 + h2]);
        line(s, [87.0, -30.0], [98.0, -30.0]);
        arc(s, [98.0, -30.0], [100.0, -28.0], [100.0 - h2, -30.0 + h2]);
        line(s, [100.0, -28.0], [100.0, 40.0]);
        line(s, [100.0, 40.0], [0.0, 40.0]);
        run(s, "sketch.finish", json!({}));
        run(s, "sheet.flange", json!({"sketch": "Blank"}));
    };
    let sharp = |s: &mut Session| outline_blank(s, json!([[0, -30], [15, -30], [15, 0], [85, 0], [85, -30], [100, -30], [100, 40], [0, 40]]));
    let folded = |blank: &dyn Fn(&mut Session)| {
        let mut s = Session::default();
        blank(&mut s);
        let flat = volume(&mut s);
        run(&mut s, "sheet.fold", json!({"points": [[-10, -3, 0.8], [110, -3, 0.8]], "fixed": [50, 20, 0.8], "position": "start"}));
        assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
        assert!(rel(volume(&mut s), flat) < 1e-3, "a fold keeps the material");
        let bb = &run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"];
        assert!(bb["max"][2].as_f64().unwrap() > 7.0, "both tabs stand up: {bb}");
        faces(&mut s)
    };
    let ((rounded_faces, rounded_cylinders), (sharp_faces, sharp_cylinders)) = (folded(&rounded), folded(&sharp));
    let counts = [(rounded_faces, rounded_cylinders), (sharp_faces, sharp_cylinders)];
    assert_eq!((sharp_faces, sharp_cylinders), (18, 4), "sharp: {counts:?}");
    assert_eq!((rounded_faces, rounded_cylinders), (sharp_faces + 6, sharp_cylinders + 6), "rounded, sharp: {counts:?}");
}

/// After one of two collinear tabs is folded, the other one folds in its own feature too (#638, follow-up to #264).
#[test]
fn fold_second_collinear_tab_after_the_first() {
    let mut s = Session::default();
    two_tab_blank(&mut s);
    let flat = volume(&mut s);
    run(&mut s, "sheet.fold", json!({"points": [[107, 5, 0.8], [107, 12, 0.8]], "fixed": [50, 20, 0.8]}));
    run(&mut s, "sheet.fold", json!({"points": [[107, 28, 0.8], [107, 35, 0.8]], "fixed": [50, 20, 0.8]}));
    assert!(rel(volume(&mut s), flat) < 1e-3, "folds keep the material");
    let bb = &run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"];
    assert!(bb["max"][2].as_f64().unwrap() > 7.0, "the tabs stand up: {bb}");
    // The tabs stand at the bend, x 106.1 .. 107.9 (centerline at x 107).
    assert!(bb["max"][0].as_f64().unwrap() < 110.0, "neither tab still lies flat out to x 115: {bb}");
}

/// #15519: a flared wall (90 wide at its root, 110 at its end, as on a mitred tray's flat) whose
/// rim is folded first, then the wall. The wall's fold line crosses the side walls too, so its
/// zone falls apart into pieces; the rim's bend is longer than the wall's, but lies wholly beyond
/// it and goes up with the wall. With side walls or without, the two folds change the volume
/// by the same amount and the front wall ends up in the same place.
#[test]
fn a_flared_wall_folds_with_the_rim_folded_on_its_end() {
    let front = json!([[-45, -50], [-45, -60], [-55, -90], [55, -90], [45, -60], [45, -50]]);
    let cross = json!([
        [50, -45],
        [60, -45],
        [90, -55],
        [90, 55],
        [60, 45],
        [50, 45],
        [45, 50],
        [45, 60],
        [55, 90],
        [-55, 90],
        [-45, 60],
        [-45, 50],
        [-50, 45],
        [-60, 45],
        [-90, 55],
        [-90, -55],
        [-60, -45],
        [-50, -45]
    ]);
    let mut got = Vec::new();
    for rest in [json!([[50, -50], [50, 50], [-50, 50], [-50, -50]]), cross] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Steel 2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.4", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        let outline: Vec<Value> = front.as_array().into_iter().chain(rest.as_array()).flatten().cloned().collect();
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
        let flat_volume = volume(&mut s);
        run(&mut s, "sheet.fold", json!({"points": [[-40, -80, 0], [40, -80, 0]], "angle": "90 deg", "fixed": [0, 0, 0]}));
        run(&mut s, "sheet.fold", json!({"points": [[-45, -50, 0], [45, -50, 0]], "angle": "90 deg", "position": "start", "fixed": [0, 0, 0]}));
        assert_eq!(flat(&mut s)["bends"].as_array().map(Vec::len), Some(2));
        let bb = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
        let (z, y) = (bb["max"][2].as_f64().unwrap(), bb["min"][1].as_f64().unwrap());
        got.push((volume(&mut s) - flat_volume, z, y));
    }
    let ((dv1, z1, _), (dv4, z4, y4)) = (got[0], got[1]);
    assert!((dv1 - dv4).abs() < 1e-3, "the folds change the volume by {dv1} on one wall, {dv4} on the cross");
    assert!((z1 - z4).abs() < 1e-6, "the wall and its rim stand as high on the cross as alone: z {z1} / {z4}");
    // The wall stands up from the floor's front edge (y = -50), no longer lying out to y = -90;
    // the side walls' corners reach y = -55.
    assert!(z4 > 25.0 && y4 > -56.0, "the wall stands up: z {z4}, y {y4}");
}

/// An L blank (100 x 50 bottom leg, 40 x 50 upright leg on the right) with a tab x 45..60, y 60..90 on the inside
/// edge x 60. The fold line x 59, extended, runs into the bottom leg.
fn l_blank_with_inside_tab(s: &mut Session) {
    outline_blank(s, json!([[0, 0], [100, 0], [100, 100], [60, 100], [60, 90], [45, 90], [45, 60], [60, 60], [60, 50], [0, 50]]));
}

/// The tab on the inside edge folds wherever on the L sheet `fixed` lies: also when it is on the leg the extended
/// fold line runs into (#639: "folding tabs that join again beyond the bend").
#[test]
fn fold_tab_on_inside_edge_of_l_blank_with_fixed_on_the_far_leg() {
    let mut near = Session::default();
    l_blank_with_inside_tab(&mut near);
    run(&mut near, "sheet.fold", json!({"points": [[59, 60, 0.8], [59, 90, 0.8]], "fixed": [80, 20, 0.8]}));
    let mut far = Session::default();
    l_blank_with_inside_tab(&mut far);
    let flat = volume(&mut far);
    run(&mut far, "sheet.fold", json!({"points": [[59, 60, 0.8], [59, 90, 0.8]], "fixed": [40, 30, 0.8]}));
    assert!(rel(volume(&mut far), flat) < 1e-3, "a fold keeps the material");
    let a = &run(&mut near, "inspect.measure", json!({}))["bodies"][0]["bbox"];
    let b = &run(&mut far, "inspect.measure", json!({}))["bodies"][0]["bbox"];
    assert!(b["max"][2].as_f64().unwrap() > 7.0, "the tab stands up: {b}");
    assert_eq!(a, b, "both fixed points are on the same L sheet, so the fold must give the same part");
}

/// A U whose legs run on past their bends beside relief notches (#6842): a 100 x 40 blank, the web
/// x 15..85 above y 20, each leg 19.5 wide reaching down to y 0, a 4.5 x 3 notch under each end of the
/// web (1 mm, R 1, K 0.5, so folding keeps the volume). Each leg's line runs x 20 from y 20 to 40,
/// its zone x 18.82..21.18; below the notch the leg reaches x 19.5, 0.68 into the zone, so the
/// line carried on would run into it. The fold bends the web's end between the notch and the top
/// edge and the whole leg turns with it, the strip beside the zone too: it stands 0.68 short of the
/// bend's tangent, from z 1.32 (R + T less 0.68). Both legs fold, in either order, to the same part,
/// and its flat is the blank as drawn.
#[test]
fn a_leg_running_on_past_its_bend_beside_a_relief_notch_folds_with_it() {
    let outline = json!([[0, 0], [19.5, 0], [19.5, 17], [15, 17], [15, 20], [85, 20], [85, 17], [80.5, 17], [80.5, 0], [100, 0], [100, 40], [0, 40]]);
    let ba = FRAC_PI_2 * 1.5;
    let left = json!({"points": [[20, 20, 1], [20, 40, 1]], "angle": 90, "fixed": [50, 30, 1]});
    let right = json!({"points": [[80, 20, 1], [80, 40, 1]], "angle": 90, "fixed": [50, 30, 1]});
    let (outer, strip) = (20.0 + ba / 2.0 - 2.0, 2.0 - (19.5 - (20.0 - ba / 2.0)));
    let mut parts = Vec::new();
    for order in [[&left, &right], [&right, &left]] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "S1", "thickness": "1 mm", "bend_radius": "1 mm", "k_factor": 0.5, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true, "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
        let blank = volume(&mut s);
        assert!(rel(blank, 4000.0 - 61.0 * 20.0 - 2.0 * 4.5 * 3.0) < 1e-9, "{blank}");
        for fold in order {
            run(&mut s, "sheet.fold", fold.clone());
        }
        assert!(rel(volume(&mut s), blank) < 1e-9, "a fold keeps the material: {}", volume(&mut s));
        for x in [outer + 0.5, 100.0 - outer - 0.5] {
            assert!(contains(&s, [x, 30.0, 15.0]), "the leg stands at x {x}");
            assert!(contains(&s, [x, 8.0, 15.0]), "the leg below the notch stands at x {x}");
            assert!(contains(&s, [x, 8.0, strip + 0.05]), "the leg's strip beside the zone turns with it at x {x}");
            assert!(!contains(&s, [x, 8.0, strip - 0.05]), "nothing below the strip at x {x}");
        }
        let f = flat(&mut s);
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
        assert_eq!(f["outline"][0].as_array().map(Vec::len), Some(12), "{f}");
        parts.push(bbox(&mut s));
        run(&mut s, "sheet.unfold", json!({}));
        assert!(rel(volume(&mut s), blank) < 1e-9, "unfolded {} vs {blank}", volume(&mut s));
    }
    assert_eq!(parts[0], parts[1], "either order gives the same part");
}

/// Edge flanges on both tab ends in one feature (two separate features already work) (#264).
#[test]
fn edge_flanges_on_two_collinear_tab_ends_in_one_feature() {
    let mut s = Session::default();
    two_tab_blank(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[115, 8, 0.8], [115, 31, 0.8]], "height": "10"}));
    let mut separate = Session::default();
    two_tab_blank(&mut separate);
    run(&mut separate, "sheet.flange", json!({"edges": [[115, 8, 0.8]], "height": "10"}));
    run(&mut separate, "sheet.flange", json!({"edges": [[115, 31, 0.8]], "height": "10"}));
    assert!(rel(volume(&mut s), volume(&mut separate)) < 1e-6);
}

/// A 160 x 30 bar with a 20 x 30 leg standing past its top edge at the left end (2 mm, R 1,
/// K 0.5, so folding keeps the volume): a base flange, or a plate converted to sheet metal.
fn bar_with_leg(s: &mut Session, converted: bool) {
    run(s, "sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Bar"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [160, 0], [160, 30], [20, 30], [20, 60], [0, 60]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    if converted {
        run(s, "solid.extrude", json!({"sketch": "Bar", "distance": 2, "body_name": "Plate"}));
        run(s, "sheet.convert", json!({"body": "Plate", "face": [80, 15, 2]}));
    } else {
        run(s, "sheet.flange", json!({"sketch": "Bar"}));
    }
}

/// An edge flange takes its setback off its own edge only: the leg standing past the edge's end
/// stays, and the rule's bend relief frees the bend and the flange from it.
#[test]
fn an_edge_flange_beside_a_leg_of_the_base_trims_its_own_edge_and_relieves_its_bend() {
    // Bend allowance (π/2)·(R + K·T) = π; the rule's relief is Thickness wide, half of it deep.
    let (ba, width, depth) = (PI, 2.0, 1.0);
    for (converted, position, setback) in [(false, "inside", 3.0), (false, "outside", 0.0), (true, "inside", 3.0)] {
        let what = format!("converted {converted}, {position}");
        let mut s = Session::default();
        bar_with_leg(&mut s, converted);
        // Where the sheet's bottom face lies.
        let z0 = bbox(&mut s)["min"][2].as_f64().unwrap_or(f64::NAN);
        // A 90° flange 15 high on the bar's top edge (x 20…160); the leg stands past its left end.
        run(&mut s, "sheet.flange", json!({"edges": [[90, 30, z0 + 2.0]], "height": 15, "angle": 90, "position": position}));
        assert!(no_errors_or_warnings(&s), "{what}: {:?}", s.model.results);
        // By hand: the base loses the setback under that edge alone, and the relief beside the
        // bend's end at x = 20, from `depth` before the bend line to `width` past the flange's
        // far edge in the flat (BA and the 12 mm panel past the line).
        let (line, panel) = (30.0 - setback, 12.0);
        let relief = width * (depth + ba + panel + width);
        let base = 160.0 * 30.0 + 20.0 * 30.0 - 140.0 * setback - relief;
        let want = 2.0 * (base + 140.0 * (ba + panel));
        assert!(rel(volume(&mut s), want) < 1e-5, "{what}: {} vs {want}", volume(&mut s));
        assert!(contains(&s, [10.0, 50.0, z0 + 1.0]), "{what}: the leg is kept");
        assert!(!contains(&s, [19.0, line + 0.5, z0 + 1.0]), "{what}: the relief is cut");
        assert!(contains(&s, [17.0, line + 0.5, z0 + 1.0]), "{what}: the leg beside the relief stays");
        assert!(contains(&s, [19.0, 50.0, z0 + 1.0]), "{what}: the leg past the relief's end stays");
        // The flange's mid plane is R + T/2 = 2 past the bend line; it ends at the leg.
        assert!(contains(&s, [90.0, line + 2.0, z0 + 10.0]), "{what}: the flange stands");
        assert!(!contains(&s, [10.0, line + 2.0, z0 + 10.0]), "{what}: the flange ends at the leg");
        let f = flat(&mut s);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{what}: {f}");
        assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(0), "{what}: {f}");
        assert!((f["bends"][0]["length"].as_f64().unwrap_or(f64::NAN) - 140.0).abs() < 1e-9, "{what}: {f}");
        run(&mut s, "sheet.unfold", json!({}));
        assert!(rel(volume(&mut s), want) < 1e-9, "{what}: flat {} vs {want}", volume(&mut s));
    }
}

/// A bend relief the rule makes too narrow to cut is left out, and the flange says where.
#[test]
fn a_bend_relief_left_out_is_reported_on_the_flange() {
    let mut s = Session::default();
    bar_with_leg(&mut s, false);
    run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "relief_width": "0 mm"}));
    run(&mut s, "sheet.flange", json!({"edges": [[90, 30, 2]], "height": 15, "angle": 90}));
    let w = s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(w.contains("no bend relief at (20.000, 27.000, 2.000)") && w.contains("relief width"), "{w}");
    assert!(contains(&s, [10.0, 50.0, 1.0]), "the leg is kept");
}

/// `fixed` inside a cut-out touches no material: the fold must refuse it or say which side it kept (#263).
#[test]
fn fold_fixed_point_off_the_sheet_is_not_silently_ignored() {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [100, 0], [100, 60], [0, 60]]));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "2", "name": "Window"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 15], "p1": [40, 45]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Window", "distance": "4", "direction": "negative", "operation": "cut"}));
    match s.execute("sheet.fold", &json!({"points": [[80, 0, 0.8], [80, 60, 0.8]], "fixed": [25, 30, 0.8]})) {
        Err(e) => assert!(e.to_string().contains("fixed"), "{e}"),
        Ok(r) => {
            let warned =
                ["warning", "warnings"].iter().any(|k| r.get(*k).is_some_and(|w| !w.is_null() && w != &json!([]) && w.to_string().contains("fixed")));
            assert!(warned, "fixed [25, 30] is inside the window, yet the fold succeeded silently: {r}");
        }
    }
}

/// A tab whose fold line sits exactly at its root: the bend zone reaches the blank outline beside
/// the tab and would take the base's material there, so the fold is refused, naming a corner at
/// the tab's root, and the sheet stays as it was. Every edge is straight, so the error must not
/// blame a slanted or curved edge (#262). The root's corners (40, 50) and (60, 50) are equally far
/// from the line's middle (50, 50); the line is drawn from (40, 50) toward (60, 50), so (40, 50)
/// comes first along it and is the one named. With its zone starting at the root, or 1 mm into
/// the tab, the same fold works.
#[test]
fn fold_at_a_tab_root_names_the_real_cause() {
    let blank = json!([[0, 0], [100, 0], [100, 50], [60, 50], [60, 70], [40, 70], [40, 50], [0, 50]]);
    let mut s = Session::default();
    outline_blank(&mut s, blank.clone());
    let before = s.doc.to_json();
    let e = s.execute("sheet.fold", &json!({"points": [[40, 50, 0.8], [60, 50, 0.8]], "fixed": [50, 25, 0.8]})).unwrap_err().to_string();
    assert!(!e.contains("slanted or curved"), "all edges are straight: {e}");
    assert!(e.contains("bend zone") && e.contains("reaches a corner of the sheet's outline"), "name the bend zone reaching the outline: {e}");
    assert!(e.contains("at (40.000, 50.000,"), "name the root's corner first along the line as drawn: {e}");
    assert_eq!(s.doc.to_json(), before);
    for (y, position) in [(50, "start"), (51, "centerline")] {
        let mut ok = Session::default();
        outline_blank(&mut ok, blank.clone());
        run(&mut ok, "sheet.fold", json!({"points": [[40, y, 0.8], [60, y, 0.8]], "fixed": [50, 25, 0.8], "position": position}));
    }
}

/// The U-shaped slot around a tongue: a 40 x 50 slot open toward -x, leaving a 35 x 40 tongue
/// (x -10 .. 25, y -20 .. 20) joined to the plate along x = -10.
const TONGUE_SLOT: [[f64; 2]; 8] =
    [[-10.0, -25.0], [30.0, -25.0], [30.0, 25.0], [-10.0, 25.0], [-10.0, 20.0], [25.0, 20.0], [25.0, -20.0], [-10.0, -20.0]];

/// The 120 x 80 plate of the folds below, centred on the origin, its top face z = 2.
const AL2_PLATE: [[f64; 2]; 4] = [[-60.0, -40.0], [60.0, -40.0], [60.0, 40.0], [-60.0, 40.0]];

/// A plate of 2 mm aluminium (T 2, R 2, K 0.43) on XY with the outline `outline`, less the
/// closed loops `slots` and the round holes `holes` (centre, diameter) drawn in its sketch.
fn al2_plate(s: &mut Session, outline: Value, slots: &[Value], holes: &[([f64; 2], f64)]) {
    run(s, "sheet.manage_rules", json!({"name": "AL2", "thickness": "2", "bend_radius": "2", "k_factor": "0.43", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.line", json!({"points": outline, "closed": true}));
    for slot in slots {
        run(s, "sketch.line", json!({"points": slot, "closed": true}));
    }
    for (center, d) in holes {
        run(s, "sketch.circle.center", json!({"center": center, "diameter": d}));
    }
    run(s, "sketch.finish", json!({}));
    // Profile 0 is the plate less its slots and holes: with no profile named, the flange would
    // take a slot's own region too and fill it.
    run(s, "sheet.flange", json!({"sketch": "Base", "profiles": [0]}));
}

/// [`AL2_PLATE`] with a tongue cut free on three sides by [`TONGUE_SLOT`]: as an inner loop of
/// the base sketch (`in_sketch`), or by an extrude cut after the base flange. `rivet` adds a
/// 3.3 mm hole in the tongue to the base sketch.
fn tongue_plate(s: &mut Session, in_sketch: bool, rivet: bool) {
    let slots = if in_sketch { vec![json!(TONGUE_SLOT)] } else { Vec::new() };
    let holes: &[([f64; 2], f64)] = if rivet { &[([15.0, 0.0], 3.3)] } else { &[] };
    al2_plate(s, json!(AL2_PLATE), &slots, holes);
    if !in_sketch {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Slot"}));
        run(s, "sketch.line", json!({"points": TONGUE_SLOT, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Slot", "distance": "2", "direction": "reverse", "operation": "cut"}));
    }
}

/// The tongue's root, 2 mm into the tongue: the 45° bend zone (2.246 mm wide at R 2, K 0.43)
/// stays clear of the slot's corners.
fn tongue_fold(flip: bool) -> Value {
    json!({"points": [[-8, -15, 2], [-8, 15, 2]], "angle": "45 deg", "flip": flip})
}

/// A tongue cut free by a U-shaped slot folds alone: the fold bends the tongue at its root and
/// leaves the plate around the slot flat, whichever way it turns and however the slot was cut.
#[test]
fn fold_a_tongue_cut_free_by_a_slot_folds_only_the_tongue() {
    for in_sketch in [true, false] {
        for flip in [false, true] {
            let name = format!("slot in the sketch {in_sketch}, flip {flip}");
            let mut s = Session::default();
            tongue_plate(&mut s, in_sketch, false);
            let (before, flat_before) = (volume(&mut s), flat(&mut s));
            run(&mut s, "sheet.fold", tongue_fold(flip));
            assert!(rel(volume(&mut s), before) < 1e-3, "{name}: a fold keeps the material");
            let bb = bbox(&mut s);
            let (lo, hi) = (&bb["min"], &bb["max"]);
            // The plate keeps its whole length: the strip beyond the line (x 25 .. 60) stays flat.
            assert!((hi[0].as_f64().unwrap() - 60.0).abs() < 1e-6, "{name}: the plate's far end stays: {bb}");
            assert!((lo[0].as_f64().unwrap() + 60.0).abs() < 1e-6, "{name}: {bb}");
            // The tongue (33 mm beyond the bend) rises or drops about 33 sin 45° = 23 mm.
            let (zlo, zhi) = (lo[2].as_f64().unwrap(), hi[2].as_f64().unwrap());
            if flip {
                assert!(zlo < -20.0 && (zhi - 2.0).abs() < 1e-6, "{name}: the tongue drops: {bb}");
            } else {
                assert!(zhi > 20.0 && zlo.abs() < 1e-6, "{name}: the tongue rises: {bb}");
            }
            let f = flat(&mut s);
            assert_eq!(f["bends"].as_array().map(Vec::len), Some(1), "{name}: {f}");
            assert_eq!(f["flat_size_mm"], flat_before["flat_size_mm"], "{name}: the flat keeps its size");
        }
    }
}

/// With an edge flange on the plate, the tongue's fold doesn't run into the flange's bend.
#[test]
fn fold_a_tongue_cut_free_by_a_slot_beside_an_edge_flange() {
    let mut s = Session::default();
    tongue_plate(&mut s, true, false);
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[0, 40, 2]], "height": "15", "angle": "90 deg"}));
    let before = volume(&mut s);
    run(&mut s, "sheet.fold", tongue_fold(false));
    assert!(rel(volume(&mut s), before) < 1e-3, "a fold keeps the material");
    let f = flat(&mut s);
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
}

/// A hole drawn inside the tongue stays a hole once the tongue is folded: the folded part has
/// exactly the hole's volume (pi 1.65² x 2 = 17.1 mm³) less than the same part without it, and
/// the flat pattern keeps it.
#[test]
fn fold_a_tongue_keeps_the_hole_in_it() {
    let mut with = Session::default();
    tongue_plate(&mut with, true, true);
    let flat_before = flat(&mut with);
    run(&mut with, "sheet.fold", tongue_fold(false));
    let mut without = Session::default();
    tongue_plate(&mut without, true, false);
    run(&mut without, "sheet.fold", tongue_fold(false));
    let hole = PI * 1.65 * 1.65 * 2.0;
    let gone = volume(&mut without) - volume(&mut with);
    assert!((gone - hole).abs() < 0.05, "the folded tongue has its hole: {gone} vs {hole}");
    let f = flat(&mut with);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), flat_before["cutouts"].as_array().map(Vec::len), "{f}");
}

/// The folded tongue unfolds to the flat plate and folds back to the same part.
#[test]
fn fold_a_tongue_unfolds_and_refolds() {
    let mut s = Session::default();
    tongue_plate(&mut s, true, false);
    let before = volume(&mut s);
    run(&mut s, "sheet.fold", tongue_fold(false));
    let (folded, folded_box) = (volume(&mut s), bbox(&mut s));
    run(&mut s, "sheet.unfold", json!({}));
    let flat_box = bbox(&mut s);
    assert!(rel(volume(&mut s), before) < 1e-3, "unfolded: {}", volume(&mut s));
    assert!((flat_box["max"][2].as_f64().unwrap() - 2.0).abs() < 1e-6, "unfolded flat: {flat_box}");
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), folded) < 1e-9, "refolded: {}", volume(&mut s));
    assert_eq!(bbox(&mut s), folded_box, "refolded");
}

/// Two tongues one past the other along x, the same width (#9245): folding the far one, then the
/// near one, gives the part folding them the other way round does. The far tongue's bend lies
/// past the near one's zone, inside its reach along the line, and stays on the plate.
#[test]
fn fold_two_tongues_one_past_the_other_in_either_order() {
    let near = json!([[-45, -15], [-20, -15], [-20, 15], [-45, 15], [-45, 10], [-25, 10], [-25, -10], [-45, -10]]);
    let far = json!([[0, -15], [25, -15], [25, 15], [0, 15], [0, 10], [20, 10], [20, -10], [0, -10]]);
    let (near_line, far_line) = (json!([[-43, -5, 2], [-43, 5, 2]]), json!([[2, -5, 2], [2, 5, 2]]));
    let fold_both = |lines: [&Value; 2]| {
        let mut s = Session::default();
        al2_plate(&mut s, json!(AL2_PLATE), &[near.clone(), far.clone()], &[]);
        let before = volume(&mut s);
        for points in lines {
            run(&mut s, "sheet.fold", json!({"points": points, "fixed": [-55, 30, 2], "angle": "45 deg"}));
        }
        assert!(rel(volume(&mut s), before) < 1e-3, "a fold keeps the material");
        let bends = flat(&mut s)["bends"].as_array().map_or(0, Vec::len);
        (bbox(&mut s), bends)
    };
    let (a, bends_a) = fold_both([&near_line, &far_line]);
    let (b, bends_b) = fold_both([&far_line, &near_line]);
    assert_eq!((bends_a, bends_b), (2, 2));
    // The plate stays flat to its far end, each tongue rising about 18 sin 45° above it.
    assert!(at(coord(&a, "max", 0), 60.0) && coord(&a, "max", 2) > 12.0, "{a}");
    assert!(same_box(&a, &b), "the order of the folds changes nothing: {a} vs {b}");
}

/// Two tongues facing each other (card guides in a tray): the first one's bend, on the plate at
/// the corner of its slot, lies within the second one's reach along its line, past its zone. It
/// stays with the plate, held by the plate's material there, and doesn't turn with the second.
#[test]
fn fold_two_tongues_facing_each_other_in_either_order() {
    // Sizes where the bend's anchor lies exactly on the plate's corner by the slot (the tongues
    // 24 wide on a plate 100 deep), so that no nudge along the line or across it lands in material.
    let near = json!([[-45, -17], [-20, -17], [-20, 17], [-45, 17], [-45, 12], [-25, 12], [-25, -12], [-45, -12]]);
    let far = json!([[45, -17], [20, -17], [20, 17], [45, 17], [45, 12], [25, 12], [25, -12], [45, -12]]);
    let (near_line, far_line) = (json!([[-43, -5, 2], [-43, 5, 2]]), json!([[43, -5, 2], [43, 5, 2]]));
    let fold_both = |lines: [&Value; 2]| {
        let mut s = Session::default();
        al2_plate(&mut s, json!([[-60, -50], [60, -50], [60, 50], [-60, 50]]), &[near.clone(), far.clone()], &[]);
        for points in lines {
            run(&mut s, "sheet.fold", json!({"points": points, "fixed": [0, 30, 2], "angle": "45 deg"}));
        }
        bbox(&mut s)
    };
    let (a, b) = (fold_both([&near_line, &far_line]), fold_both([&far_line, &near_line]));
    // The plate stays flat to both ends, each tongue rising about 18 sin 45° above it.
    for x in [&a, &b] {
        assert!(at(coord(x, "min", 0), -60.0) && at(coord(x, "max", 0), 60.0), "{x}");
        assert!(coord(x, "max", 2) > 12.0 && coord(x, "max", 2) < 18.0, "{x}");
    }
    assert!(same_box(&a, &b), "the order of the folds changes nothing: {a} vs {b}");
}

/// A fold line at the tongue slot's open end puts the slot's corners inside the bend zone: the
/// fold is refused, naming a corner and how far to move the line, and the sheet is unchanged.
#[test]
fn fold_at_a_tongue_slots_end_names_its_corner() {
    let mut s = Session::default();
    tongue_plate(&mut s, true, false);
    let before = s.doc.to_json();
    let e =
        s.execute("sheet.fold", &json!({"points": [[-10, -15, 2], [-10, 15, 2]], "fixed": [-40, 0, 2], "angle": "45 deg"})).unwrap_err().to_string();
    assert!(e.contains("reaches a corner") && e.contains("move the fold line"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A row of slots on the fold's line (a perforated bend line, 11 chords), the line drawn across
/// the first chord only: the plate runs round every slot, so no fewer chords part it, and the
/// plate's whole width folds.
#[test]
fn fold_drawn_partway_along_a_perforated_line_bends_it_all() {
    let slots: Vec<Value> = (0..10)
        .map(|k| {
            let c = -36.0 + 8.0 * k as f64;
            json!([[-3.0, c - 1.5], [3.0, c - 1.5], [3.0, c + 1.5], [-3.0, c + 1.5]])
        })
        .collect();
    let (bb, _) = al2_fold(json!(AL2_PLATE), &slots, &[], json!([[0, -40, 2], [0, -38, 2]]), json!([-30, 0, 2]));
    assert!(coord(&bb, "max", 0) < 59.0 && at(coord(&bb, "min", 1), -40.0) && at(coord(&bb, "max", 1), 40.0), "{bb}");
}

/// A hole cut by an extrude on the side that folds, clear of the bend, goes with the panel that
/// folds as a hole drawn in the base sketch does: the same part, and the flat keeps its cut-outs.
#[test]
fn fold_carries_a_hole_cut_after_the_base_flange() {
    let fold = json!({"points": [[0, -40, 2], [0, 40, 2]], "fixed": [-30, 0, 2], "angle": "45 deg"});
    let mut drawn = Session::default();
    al2_plate(&mut drawn, json!(AL2_PLATE), &[], &[([30.0, 0.0], 10.0)]);
    run(&mut drawn, "sheet.fold", fold.clone());
    let mut cut = Session::default();
    al2_plate(&mut cut, json!(AL2_PLATE), &[], &[]);
    run(&mut cut, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Hole"}));
    run(&mut cut, "sketch.circle.center", json!({"center": [30, 0], "diameter": 10}));
    run(&mut cut, "sketch.finish", json!({}));
    run(&mut cut, "solid.extrude", json!({"sketch": "Hole", "distance": "2", "direction": "reverse", "operation": "cut"}));
    let cutouts_before = flat(&mut cut)["cutouts"].as_array().map(Vec::len);
    run(&mut cut, "sheet.fold", fold);
    assert!(rel(volume(&mut cut), volume(&mut drawn)) < 1e-6, "{} vs {}", volume(&mut cut), volume(&mut drawn));
    assert!(same_box(&bbox(&mut cut), &bbox(&mut drawn)));
    assert_eq!(flat(&mut cut)["cutouts"].as_array().map(Vec::len), cutouts_before, "the flat keeps the hole");
}

/// A fold drawn wholly along a slit on its line (a relieved bend: the plate bends at the bridges
/// past the slit's ends) bends the whole line, as it did before chords (#9245), and a rectangular
/// hole ending inside the zone is cut from it rather than refused.
#[test]
fn fold_along_a_slit_or_past_a_square_holes_end_bends_the_whole_line() {
    let slit = [json!([[-1, -30], [1, -30], [1, 30], [-1, 30]])];
    let (bb, _) = al2_fold(json!(AL2_PLATE), &slit, &[], json!([[0, -20, 2], [0, 20, 2]]), json!([-30, 0, 2]));
    assert!(coord(&bb, "max", 0) < 59.0 && at(coord(&bb, "min", 1), -40.0) && at(coord(&bb, "max", 1), 40.0), "along the slit: {bb}");
    let hole = [json!([[-10, -5], [0.5, -5], [0.5, 5], [-10, 5]])];
    let (bb, _) = al2_fold(json!(AL2_PLATE), &hole, &[], json!([[0, -40, 2], [0, 40, 2]]), json!([-30, 0, 2]));
    assert!(coord(&bb, "max", 0) < 59.0, "past the hole's end: {bb}");
}

/// A fold drawn wholly inside a hole on its line takes the stretches either side of the hole: the
/// plate's whole width folds, as for the line drawn across it.
#[test]
fn fold_drawn_inside_a_hole_bends_either_side_of_it() {
    let hole: &[([f64; 2], f64)] = &[([0.0, 0.0], 20.0)];
    let (inside, _) = al2_fold(json!(AL2_PLATE), &[], hole, json!([[0, -5, 2], [0, 5, 2]]), json!([-30, 0, 2]));
    let (across, _) = al2_fold(json!(AL2_PLATE), &[], hole, json!([[0, -15, 2], [0, 15, 2]]), json!([-30, 0, 2]));
    assert!(same_box(&inside, &across), "{inside} vs {across}");
}

/// The fixed point on the tongue a fold frees: the tongue can't stay still while the plate round
/// it runs back across the line, so the fold is refused, naming the fixed point.
#[test]
fn fold_with_its_fixed_point_on_the_tongue_is_refused() {
    let mut s = Session::default();
    tongue_plate(&mut s, true, false);
    let e = s.execute("sheet.fold", &json!({"points": [[-8, -15, 2], [-8, 15, 2]], "fixed": [10, 0, 2], "angle": "45 deg"})).unwrap_err().to_string();
    assert!(e.contains("fixed point lies on a piece the fold frees"), "{e}");
    // The fixed point on the tongue just past the line, inside the tongue's bend zone (x -9.12 …
    // -6.88 at 45°): the bend would turn the material there, so it is refused the same way.
    let e =
        s.execute("sheet.fold", &json!({"points": [[-8, -15, 2], [-8, 15, 2]], "fixed": [-7.5, 0, 2], "angle": "45 deg"})).unwrap_err().to_string();
    assert!(e.contains("fixed point lies on a piece the fold frees"), "{e}");
}

/// A plate cut by a sketch drawn on its top face after the base flange: each closed loop of
/// `loops` is cut through.
fn al2_cut_after(s: &mut Session, loops: &[Value]) {
    for (k, l) in loops.iter().enumerate() {
        let name = format!("Cut{k}");
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(s, "sketch.line", json!({"points": l, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": name, "distance": "2", "direction": "reverse", "operation": "cut"}));
    }
}

/// Folds the chords of the line no longer refuse (#9245): a small tongue in the tab beside the one
/// folded, its tip inside the zone (material only one side of the zone holds, on a stretch the
/// line doesn't bend), and two diamond cut-outs meeting at a point on the line (slivers between
/// them that cross no stretch of it). Both folded before chords.
#[test]
fn fold_past_zone_material_one_side_holds() {
    let tabs =
        json!([[-60, -40], [60, -40], [60, 40], [40, 40], [40, 60], [20, 60], [20, 40], [-20, 40], [-20, 60], [-40, 60], [-40, 40], [-60, 40]]);
    let tip = json!([[26, 42], [26, 51], [34, 51], [34, 42], [33, 42], [33, 50], [27, 50], [27, 42]]);
    let (bb, bends) = al2_fold(tabs, &[tip], &[], json!([[-40, 50, 2], [-20, 50, 2]]), json!([0, 0, 2]));
    assert!(bends == 1 && at(coord(&bb, "max", 1), 60.0) && coord(&bb, "max", 2) > 5.0, "tab A alone: {bends}: {bb}");
    let mut s = Session::default();
    al2_plate(&mut s, json!(AL2_PLATE), &[], &[]);
    al2_cut_after(&mut s, &[json!([[0, -10], [5, -5], [0, 0], [-5, -5]]), json!([[0, 0], [5, 5], [0, 10], [-5, 5]])]);
    let before = volume(&mut s);
    run(&mut s, "sheet.fold", json!({"points": [[0, -40, 2], [0, 40, 2]], "angle": "45 deg", "fixed": [-30, 0, 2]}));
    assert!(rel(volume(&mut s), before) < 1e-3 && coord(&bbox(&mut s), "max", 0) < 59.0, "the diamonds' plate folds");
}

/// A fold line drawn off the plate (past its edge on the line's continuation, or in the gap
/// between two tabs) crosses no material: refused, as before chords, and the sheet unchanged.
#[test]
fn fold_drawn_off_the_panel_is_refused() {
    let tabs =
        json!([[-60, -40], [60, -40], [60, 40], [40, 40], [40, 60], [20, 60], [20, 40], [-20, 40], [-20, 60], [-40, 60], [-40, 40], [-60, 40]]);
    for (outline, points, fixed) in
        [(json!(AL2_PLATE), json!([[0, 50, 2], [0, 70, 2]]), json!([-30, 0, 2])), (tabs, json!([[-10, 50, 2], [10, 50, 2]]), json!([0, 0, 2]))]
    {
        let mut s = Session::default();
        al2_plate(&mut s, outline, &[], &[]);
        let before = s.doc.to_json();
        assert!(s.execute("sheet.fold", &json!({"points": points, "fixed": fixed, "angle": "45 deg"})).is_err(), "{points}");
        assert_eq!(s.doc.to_json(), before, "{points}");
    }
}

/// Two folds that would lose material are refused, and the sheet left as it was: three tabs on
/// the top edge, the middle one short so its tip ends inside the zone, the line across all three
/// (the tip lies between the outer tabs' bends, in neither's zone); and the plate folded across
/// the slot of a tongue folded before (the gap in the new zone is cut from the flat, where the
/// tongue lies in its slot).
#[test]
fn fold_that_would_lose_material_is_refused() {
    let tabs = json!([
        [-60, -40],
        [60, -40],
        [60, 40],
        [50, 40],
        [50, 60],
        [30, 60],
        [30, 40],
        [10, 40],
        [10, 50.5],
        [-10, 50.5],
        [-10, 40],
        [-30, 40],
        [-30, 60],
        [-50, 60],
        [-50, 40],
        [-60, 40]
    ]);
    let mut s = Session::default();
    al2_plate(&mut s, tabs, &[], &[]);
    let before = s.doc.to_json();
    let e = s.execute("sheet.fold", &json!({"points": [[-50, 50, 2], [50, 50, 2]], "fixed": [0, 0, 2], "angle": "45 deg"})).unwrap_err().to_string();
    assert!(e.contains("only one side of the bend holds"), "{e}");
    assert_eq!(s.doc.to_json(), before);

    let mut s = Session::default();
    tongue_plate(&mut s, true, false);
    run(&mut s, "sheet.fold", json!({"points": [[-8, -15, 2], [-8, 15, 2]], "fixed": [-40, 0, 2], "angle": "45 deg"}));
    let before = s.doc.to_json();
    let e =
        s.execute("sheet.fold", &json!({"points": [[10, -40, 2], [10, 40, 2]], "fixed": [-50, 0, 2], "angle": "45 deg"})).unwrap_err().to_string();
    assert!(e.contains("where a part folded before lies in the flat pattern"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A slit cut slanting in from the top edge to past the fold's line (it crosses the line at
/// x 10 .. 10.5): drawn from the left edge up to the slit, or short of it, the line takes the
/// flap left of it alone, by where the slit crosses the line itself; drawn across the plate, the
/// flap and the plate right of it would bend on zones lying beside each other along the line,
/// which is refused.
#[test]
fn fold_beside_a_slanted_slit() {
    let slit = json!([[-60, -40], [60, -40], [60, 40], [50.5, 40], [0.5, -10], [0, -10], [50, 40], [-60, 40]]);
    for to in [10.0, 9.3] {
        let (bb, bends) = al2_fold(slit.clone(), &[], &[], json!([[-60, 0, 2], [to, 0, 2]]), json!([0, -30, 2]));
        assert!(bends == 1 && at(coord(&bb, "max", 1), 40.0) && coord(&bb, "max", 2) > 20.0, "to {to}, the flap alone: {bends}: {bb}");
    }
    let mut s = Session::default();
    al2_plate(&mut s, slit, &[], &[]);
    let e = s.execute("sheet.fold", &json!({"points": [[-60, 0, 2], [60, 0, 2]], "fixed": [0, -30, 2], "angle": "45 deg"})).unwrap_err().to_string();
    assert!(e.contains("lie beside each other along it"), "{e}");
    // A fold at its `start` or `end` puts the line on an edge of the zone, where the slit is not
    // where it is in the zone's middle: drawn from the right edge to just right of the slit on
    // the line (x 10.5), it takes the plate right of the slit alone.
    for position in ["start", "end"] {
        let mut s = Session::default();
        al2_plate(&mut s, json!([[-60, -40], [60, -40], [60, 40], [50.5, 40], [0.5, -10], [0, -10], [50, 40], [-60, 40]]), &[], &[]);
        let before = volume(&mut s);
        run(&mut s, "sheet.fold", json!({"points": [[60, 0, 2], [10.6, 0, 2]], "fixed": [0, -30, 2], "angle": "45 deg", "position": position}));
        assert!(rel(volume(&mut s), before) < 1e-3, "{position}: a fold keeps the material");
        let bends = flat(&mut s)["bends"].as_array().map_or(0, Vec::len);
        let bb = bbox(&mut s);
        assert!(
            bends == 1 && at(coord(&bb, "min", 0), -60.0) && coord(&bb, "max", 2) > 20.0,
            "{position}: the plate right of the slit alone: {bends}: {bb}"
        );
    }
}

/// A bar held to the plate by two bridges across the fold's line, with 16 tabs off the plate
/// beside the drawn bridge, nearer it than the far bridge: more chords than are tried in every
/// combination. The line drawn on the near bridge bends the two bridges alone; the tabs, which
/// part nothing the bar needs, stay flat.
#[test]
fn fold_past_many_tabs_bends_only_the_chords_that_part_the_panel() {
    let mut outline =
        vec![json!([-110, -30]), json!([110, -30]), json!([110, 20]), json!([-110, 20]), json!([-110, 3]), json!([-38, 3]), json!([-38, -3])];
    for i in (0..16).rev() {
        let x = -104.0 + 4.0 * f64::from(i);
        outline.extend([json!([x + 2.0, -3]), json!([x + 2.0, 2]), json!([x, 2]), json!([x, -3])]);
    }
    outline.push(json!([-110, -3]));
    let slot = json!([[-32, -3], [96, -3], [96, 3], [-32, 3]]);
    let (bb, bends) = al2_fold(json!(outline), &[slot], &[], json!([[-37, 0, 2], [-33, 0, 2]]), json!([0, -20, 2]));
    assert!(bends == 2 && coord(&bb, "max", 2) > 10.0, "the two bridges alone: {bends}: {bb}");
}

/// A round hole reaching into a straight-ended bend's zone leaves the zone's ends on the plate's
/// edges: the bend runs the plate's width exactly, as before chords.
#[test]
fn fold_by_a_hole_in_its_zone_keeps_the_zones_ends() {
    let mut s = Session::default();
    al2_plate(&mut s, json!(AL2_PLATE), &[], &[([45.0, 0.0], 6.0)]);
    run(&mut s, "sheet.fold", json!({"points": [[40, -40, 2], [40, 40, 2]], "angle": "90 deg", "fixed": [-30, 0, 2]}));
    let f = flat(&mut s);
    let zone = f["bend_zones"][0].clone();
    let ys: Vec<f64> = zone.as_array().map(|v| v.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    assert!(ys.len() == 4 && at(ys[2], -40.0) && at(ys[3], 40.0), "{zone}");
}

/// The flat of #11903's collar: a 200 x 150 plate of 0.8 mm GI (T 0.8, R 0.5, K 0.44) with a
/// 70 x 50 opening and four 0.5 mm slits running diagonally from its corners to the corners of
/// the 100 x 80 bend-line rectangle, and `past` mm on beyond them. Its top face is z = 0.8.
fn collar_plate(s: &mut Session, past: f64) {
    run(s, "sheet.manage_rules", json!({"name": "GI_0.8T", "thickness": "0.8", "bend_radius": "0.5", "k_factor": "0.44", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.line", json!({"points": [[-100, -75], [100, -75], [100, 75], [-100, 75]], "closed": true}));
    // One loop: the opening, each corner running out along its slit and back.
    let mut opening = Vec::new();
    for (cx, cy) in [(-35.0_f64, -25.0_f64), (35.0, -25.0), (35.0, 25.0), (-35.0, 25.0)] {
        let (sx, sy) = (cx.signum(), cy.signum());
        let (dx, dy) = (sx / 2f64.sqrt(), sy / 2f64.sqrt());
        let (px, py) = (-dy * 0.25, dx * 0.25);
        let reach = 15.0 * 2f64.sqrt() + past;
        let (ex, ey) = (cx + dx * reach, cy + dy * reach);
        opening.extend([[cx - px, cy - py], [ex - px, ey - py], [ex + px, ey + py], [cx + px, cy + py]]);
    }
    run(s, "sketch.line", json!({"points": opening, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base", "profiles": [0]}));
}

/// The kernel's shells in the session's one body.
fn shells(s: &mut Session) -> u64 {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"][0]["kernel"]["shells"].as_u64().unwrap_or(0)
}

/// #11903's Fold route: with its slits running on past the bend lines, each of the four tabs
/// round the opening folds up alone on its own line, the fixed point on the plate beside it, and
/// the four make the collar while the plate stays flat, in one piece after every fold: the
/// corners of a bend's zone that lie past a slanted slit are the plate's own material, not
/// pieces riding up with the tab (#24259).
#[test]
fn fold_raises_a_collar_round_an_opening_tab_by_tab() {
    let mut s = Session::default();
    collar_plate(&mut s, 2.0);
    let before = volume(&mut s);
    for points in [
        json!([[-50, -40, 0.8], [50, -40, 0.8]]),
        json!([[-50, 40, 0.8], [50, 40, 0.8]]),
        json!([[-50, -40, 0.8], [-50, 40, 0.8]]),
        json!([[50, -40, 0.8], [50, 40, 0.8]]),
    ] {
        run(&mut s, "sheet.fold", json!({"points": points, "angle": "90 deg", "fixed": [-80, 0, 0.8]}));
        assert_eq!(shells(&mut s), 1, "after the fold on {points}");
    }
    // Each 90° bend holds π/4 ((R + T)² − R²) = 1.131 mm³ per mm of its length where the flat
    // strip it came from, (R + K T) π/2 long, held 1.071: 0.060 mm³ more per mm, over the four
    // lines' 2 x 100 + 2 x 80 mm (each a slit's width less, inside the 3 %).
    let (r, t, k) = (0.5, 0.8, 0.44);
    let quarter = std::f64::consts::FRAC_PI_2;
    let per_mm = quarter / 2.0 * ((r + t) * (r + t) - r * r) - (r + k * t) * quarter * t;
    let grown = volume(&mut s) - before;
    assert!(rel(grown, per_mm * 360.0) < 0.03, "the folds keep the material: {grown} mm³ more");
    let bb = bbox(&mut s);
    // The plate flat to its edges; each tab about 15 mm (its flat width) up.
    assert!(at(coord(&bb, "min", 0), -100.0) && at(coord(&bb, "max", 0), 100.0), "{bb}");
    assert!(at(coord(&bb, "min", 1), -75.0) && at(coord(&bb, "max", 1), 75.0), "{bb}");
    assert!(coord(&bb, "max", 2) > 14.0 && coord(&bb, "max", 2) < 17.0, "{bb}");
    assert_eq!(flat(&mut s)["bends"].as_array().map_or(0, Vec::len), 4);
    // Unfolded, the collar is the plate as drawn. Before, Unfold was refused ("sew: ambiguous
    // edge contact": the corners riding with the tabs lay over the plate in the flat), and where
    // two tabs' bends cross at a corner, past the slit, the second fold's cut took a corner of the
    // first one's bend, a notch beside each slit (#24259).
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s), before) < 1e-9, "unfolded {} vs {before}", volume(&mut s));
}

/// #32955: the first fold leaves a notch across its bend and up the standing flange.
/// Its top is 30 + 5 − (2.5 + 0.44 × 2.5) π/4 = 32.17257 mm above the base.
/// A return with inside radius 6.2 needs another (6.2 + 0.44 × 2.5) π/4 above it.
fn notched_flange(length: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    for points in [json!([[0, 0], [length, 0], [length, 60], [0, 60]]), json!([[30, 10], [70, 10], [70, 30], [30, 30]])] {
        run(&mut s, "sketch.line", json!({"points":points, "closed":true}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"base":true,"sketch":"Sketch1","profiles":[0]}));
    run(&mut s, "sheet.fold", json!({"points":[[40,0,2.5],[40,30,2.5]],"radius":"2.5 mm","fixed":[10,10,2.5]}));
    s
}

fn return_fold(z: f64) -> Value {
    // The face in #32955 is at x = 40 − (2.5 + 0.44 × 2.5) π/4 + 2.5.
    let x = 39.672_566_611_769;
    json!({"points":[[x,0,z],[x,30,z]],"radius":"6.2 mm"})
}

#[test]
fn fold_across_a_notched_flange_names_the_split_and_the_way_clear() {
    let mut s = notched_flange(100.0);
    let before = s.doc.to_json();
    for (z, distance) in [(34.0, "3.906"), (37.9, "0.006")] {
        let e = s.execute("sheet.fold", &return_fold(z)).unwrap_err().to_string();
        assert!(e.contains("separate pieces") && e.contains(&format!("{distance} mm toward the side that stays")), "{e}");
        assert!(!e.contains("toward the side that folds"), "{e}");
        assert_eq!(s.doc.to_json(), before);
    }
    let mut fixed_strips = return_fold(34.0);
    fixed_strips["stays"] = json!("left");
    let e = s.execute("sheet.fold", &fixed_strips).unwrap_err().to_string();
    assert!(e.contains("more than one piece on its fixed side"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    // Move by exactly the amount printed in the refusal.
    run(&mut s, "sheet.fold", return_fold(37.906));
    assert!(one_valid_shell(&s));
    // Flat volume plus 40 and 60 mm of quarter turns, each adding π/2 × 2.5² × (0.5 − 0.44) per mm.
    let want = 13_058.904_862_25;
    assert!((volume(&mut s) - want).abs() < 0.01);
}

#[test]
fn fold_does_not_suggest_moving_the_zone_past_the_end_of_a_notched_flange() {
    // Only 9 mm of material above the opening for an 11.467 mm bend.
    let mut s = notched_flange(79.0);
    let mut fold = return_fold(34.0);
    fold["stays"] = json!("right");
    let e = s.execute("sheet.fold", &fold).unwrap_err().to_string();
    assert!(e.contains("separate pieces") && e.contains("too little room"), "{e}");
    assert!(!e.contains("move the fold line"), "{e}");
}

#[test]
fn fold_across_the_two_strips_of_a_notched_flange() {
    let mut s = notched_flange(100.0);
    let top = bbox(&mut s)["max"][2].as_f64().unwrap();
    let fold = return_fold(26.4);
    let x = fold["points"][0][0].as_f64().unwrap();
    run(&mut s, "sheet.fold", fold);
    assert!(one_valid_shell(&s));
    // The base moved. Both ends of the top edge of the flange stayed in place.
    let state = s.model.state();
    let body = &state.bodies[0].body;
    for y in [0.0, 60.0] {
        assert!(
            (0..body.vertex_count())
                .filter_map(|v| body.vertex_point(v))
                .any(|p| { (p.x - x).abs() < 5e-7 && (p.y - y).abs() < 5e-7 && (p.z - top).abs() < 5e-7 }),
            "fixed corner missing at ({x}, {y}, {top})"
        );
    }
    // This time both quarter turns span 40 mm. The flat blank holds (100 × 60 − 40 × 20) × 2.5 mm³.
    let want = 13_047.123_889_80;
    let actual = volume(&mut s);
    assert!((actual - want).abs() < 0.01, "the two strips keep their material: {actual} vs {want}");
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - 13000.0).abs() < 0.01);
}

/// The collar as #11903 draws it, each slit ending on the bend line: the slit's end lies in the
/// bend zone, so the fold is refused naming that corner and how far to move the line, whichever
/// side the fixed point lies on (on the tab's side, the other side's own reason, not that the
/// fixed side falls apart), and the sheet is unchanged.
#[test]
fn fold_of_a_collar_tab_whose_slits_end_on_its_line_names_the_slits_end() {
    for fixed in [json!([-80, 0, 0.8]), json!([0, -60, 0.8])] {
        let mut s = Session::default();
        collar_plate(&mut s, 0.0);
        let before = s.doc.to_json();
        let e = s
            .execute("sheet.fold", &json!({"points": [[-50, -40, 0.8], [50, -40, 0.8]], "angle": "90 deg", "fixed": fixed}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("reaches a corner of a cut-out") && e.contains("move the fold line"), "{fixed}: {e}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// A 45° fold on an AL2 plate drawn as `al2_plate` takes it: the material is kept, and the
/// part's bounding box and its flat's bend count are returned.
fn al2_fold(outline: Value, slots: &[Value], holes: &[([f64; 2], f64)], points: Value, fixed: Value) -> (Value, usize) {
    let mut s = Session::default();
    al2_plate(&mut s, outline, slots, holes);
    let before = volume(&mut s);
    run(&mut s, "sheet.fold", json!({"points": points, "fixed": fixed, "angle": "45 deg"}));
    assert!(rel(volume(&mut s), before) < 1e-3, "a fold keeps the material: {points}");
    let bends = flat(&mut s)["bends"].as_array().map_or(0, Vec::len);
    (bbox(&mut s), bends)
}

fn coord(bb: &Value, end: &str, axis: usize) -> f64 {
    bb[end][axis].as_f64().unwrap_or(f64::NAN)
}

/// Whether `x` is `to`, to a rounding.
fn at(x: f64, to: f64) -> bool {
    (x - to).abs() < 1e-6
}

/// Whether two bounding boxes are the same, to a rounding.
fn same_box(a: &Value, b: &Value) -> bool {
    ["min", "max"].iter().all(|e| (0..3).all(|k| at(coord(a, e, k), coord(b, e, k))))
}

/// Which stretches of a fold's line bend, as the line meets the plate's cut-outs (#9245): the
/// line drawn partway across a plain plate, or across a hole on it, bends the plate's whole
/// width; drawn from the edge up to that hole it carries on across the hole, as the material
/// runs round it; drawn up to a slot from the plate's edge, it bends the flap beside the slot
/// alone.
#[test]
fn fold_bends_the_stretches_of_its_line_the_cut_outs_part() {
    let fixed = json!([-30, 0, 2]);
    // The +x half folds: the plate no longer reaches x = 60.
    let (bb, bends) = al2_fold(json!(AL2_PLATE), &[], &[], json!([[0, -10, 2], [0, 10, 2]]), fixed.clone());
    assert!(bends == 1 && coord(&bb, "max", 0) < 59.0 && at(coord(&bb, "min", 1), -40.0) && at(coord(&bb, "max", 1), 40.0), "{bends}: {bb}");
    let hole: &[([f64; 2], f64)] = &[([0.0, 0.0], 20.0)];
    let (across, bends) = al2_fold(json!(AL2_PLATE), &[], hole, json!([[0, -15, 2], [0, 15, 2]]), fixed.clone());
    // One bend, its zone in two stretches beside the hole: the flat lists each stretch's line.
    assert!(bends == 2 && coord(&across, "max", 0) < 59.0, "across the hole: {bends}: {across}");
    let (up_to, bends) = al2_fold(json!(AL2_PLATE), &[], hole, json!([[0, -40, 2], [0, -12, 2]]), fixed);
    assert!(bends == 2 && same_box(&up_to, &across), "from the edge up to the hole, the bend carries on across it: {bends}: {up_to} vs {across}");
    // A 4 mm slot in from the top edge down to y = -10; the line y = 0 from the left edge up to
    // it. The flap x -60 .. 10 folds, the plate right of the slot stays flat up to y = 40.
    let notched = json!([[-60, -40], [60, -40], [60, 40], [14, 40], [14, -10], [10, -10], [10, 40], [-60, 40]]);
    let (bb, bends) = al2_fold(notched, &[], &[], json!([[-60, 0, 2], [8, 0, 2]]), json!([0, -30, 2]));
    assert!(bends == 1 && at(coord(&bb, "max", 1), 40.0) && coord(&bb, "max", 2) > 20.0, "the flap beside the slot: {bends}: {bb}");
    // Two tabs on the top edge, the line across one: the other stays flat (#264).
    let tabs =
        json!([[-60, -40], [60, -40], [60, 40], [40, 40], [40, 60], [20, 60], [20, 40], [-20, 40], [-20, 60], [-40, 60], [-40, 40], [-60, 40]]);
    let (bb, bends) = al2_fold(tabs, &[], &[], json!([[-40, 50, 2], [-20, 50, 2]]), json!([0, 0, 2]));
    assert!(bends == 1 && at(coord(&bb, "max", 1), 60.0) && coord(&bb, "max", 2) > 5.0, "one of two tabs: {bends}: {bb}");
}

/// A fold line across the tongue's slot (#9245): drawn across the tongue's root only, the tongue
/// folds alone. Drawn the plate's full length, or across the tongue and the strip past one side of
/// the slot (that strip can't part from the plate, which runs round the slot, so the bend carries
/// on across the other strip), the tongue and the ring of plate round the slot should fold, each
/// on its own bend: not supported yet, so refused for now (see `FOLD_ROUND_MATERIAL`).
#[test]
fn fold_across_a_tongue_slot_folds_the_tongue_and_refuses_the_ring_round_it_for_now() {
    let slot = [json!(TONGUE_SLOT)];
    let fixed = json!([-40, 0, 2]);
    let (bb, bends) = al2_fold(json!(AL2_PLATE), &slot, &[], json!([[-8, -15, 2], [-8, 15, 2]]), fixed.clone());
    assert!(bends == 1 && at(coord(&bb, "max", 0), 60.0) && coord(&bb, "max", 2) > 20.0, "the tongue alone: {bends}: {bb}");
    // The ring hangs from the chords either side of the tongue's root, which bends on its own:
    // one bend over all three would lie over the tongue's, two would close a ring of bends.
    // Refused for now, the same for the full-length line and for the line the bend carries on
    // from, and the sheet left as it was.
    for (points, in_sketch) in [
        (json!([[-8, -40, 2], [-8, 40, 2]]), true),
        (json!([[-8, -15, 2], [-8, 40, 2]]), true),
        (json!([[-8, -40, 2], [-8, 40, 2]]), false),
        (json!([[-8, -15, 2], [-8, 40, 2]]), false),
    ] {
        let mut s = Session::default();
        tongue_plate(&mut s, in_sketch, false);
        let before = s.doc.to_json();
        let e = s.execute("sheet.fold", &json!({"points": points, "fixed": fixed, "angle": "45 deg"})).unwrap_err().to_string();
        assert!(e.contains("runs round another piece"), "{points}, slot in the sketch {in_sketch}: {e}");
        assert_eq!(s.doc.to_json(), before, "{points}");
    }
}

/// Two tabs on a 100 x 50 base's top edge, case 262's sheet (0.8 thick, R 0.8, K 0.44), the fold
/// line y = 60 drawn across tab A (x 10…30, y 50…70) only. Tab B beside it on the same line steps
/// in at y = 60 (x 60…90 below the step, 55…90 above), so the zone, y = 60 ± BA/2, holds two of
/// its corners, (55, 60) and (60, 60). Tab B does not fold: it stays whole, its zone too, and its
/// corners refuse nothing. Tab A folds.
#[test]
fn a_corner_on_a_tab_that_stays_does_not_refuse_the_fold_of_the_tab_beside_it() {
    let (t, k) = (0.8, 0.44);
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Steel 0.8", "thickness": "0.8 mm", "active": true, "bend_radius": "0.8 mm", "k_factor": 0.44}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[0, 0], [100, 0], [100, 50], [90, 50], [90, 70], [55, 70], [55, 60], [60, 60], [60, 50],
                          [30, 50], [30, 70], [10, 70], [10, 50], [0, 50]], "closed": true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Blank"}));
    // The base 100 x 50, tab A 20 x 20, tab B 30 x 20 and its step 5 x 10, 0.8 thick:
    // (5000 + 400 + 600 + 50) · 0.8 = 4840.
    let flat_volume = (100.0 * 50.0 + 20.0 * 20.0 + 30.0 * 20.0 + 5.0 * 10.0) * t;
    assert!(rel(volume(&mut s), flat_volume) < 1e-9, "{} vs {flat_volume}", volume(&mut s));
    run(&mut s, "sheet.fold", json!({"points": [[10, 60, 0.8], [30, 60, 0.8]], "fixed": [50, 25, 0.8]}));
    // A fold keeps the flat length: over its width w it takes a strip BA = θ(R + K·t) wide and puts
    // a bend of θ((R + t)² − R²)/2 = θ·t·(R + t/2) per mm in its place, so it adds θ·w·t²·(½ − K)
    // (case 262's formula), R dropping out. Tab A alone folds, w = 20, θ = π/2:
    // 4840 + 20 · (π/2) · 0.8² · (½ − 0.44) = 4840 + 1.206 = 4841.206.
    let want = flat_volume + 20.0 * FRAC_PI_2 * t * t * (0.5 - k);
    assert!(rel(volume(&mut s), want) < 1e-8, "{} vs {want}", volume(&mut s));
    // Tab A stands up, 70 − 60.905 = 9.095 past its zone; tab B lies flat and whole, its zone
    // (y 59.095…60.905) and the step's corner there too.
    let bb = bbox(&mut s);
    assert!(bb["max"][2].as_f64().unwrap_or(f64::NAN) > 7.0, "tab A stands up: {bb}");
    assert!(!contains(&s, [20.0, 65.0, 0.4]), "tab A no longer lies flat");
    for p in [[75.0, 55.0, 0.4], [75.0, 60.0, 0.4], [75.0, 65.0, 0.4], [57.5, 60.5, 0.4], [57.5, 65.0, 0.4]] {
        assert!(contains(&s, p), "tab B is whole at {p:?}");
    }
    // One bend, across tab A's 20 mm.
    let f = flat(&mut s);
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(1), "{f}");
    assert!((f["bends"][0]["length"].as_f64().unwrap_or(f64::NAN) - 20.0).abs() < 1e-9, "{f}");
}

/// An outline is its exact curves, so a corner of 5° in the bend zone is a corner like any other.
/// The right edge turns 5° outward where the fold line runs: the zone (BA = π/2·(0.8 + 0.44·0.8)
/// = 1.810, half of it on each side of the line) holds that corner, so the fold is refused with
/// main's words and the sheet stays as it was. Where the edge is an S of two arcs meeting tangent
/// at the same place, it is smooth, and the fold goes ahead. The S is symmetric about the point
/// where the arcs meet, so the zone's mean width is that point's x, 120 − 10√3, and the bend adds
/// θ·T²·(½ − K) per mm of it.
#[test]
fn a_corner_of_five_degrees_in_the_zone_is_refused_and_two_arcs_meeting_smoothly_there_fold() {
    let fold = json!({"points": [[0, 40, 0.8], [100, 40, 0.8]], "fixed": [50, 10, 0.8]});
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [100, 0], [100, 40], [100.0 + 20.0 * 5f64.to_radians().det_tan(), 60], [0, 60]]));
    let before = s.doc.to_json();
    let e = s.execute("sheet.fold", &fold).unwrap_err().to_string();
    assert!(
        e.contains(
            "the bend zone (1.810 mm wide) reaches a corner of the sheet's outline at (100.000, 40.000, 0.800): \
             move the fold line at least 0.905 mm toward the side that folds or 0.905 mm toward the side that stays"
        ),
        "{e}"
    );
    assert_eq!(s.doc.to_json(), before);
    // Arcs of radius 20 about (120, 30) and (120 − 20√3, 50), each turning 30° from upright, meet
    // at (120 − 10√3, 40).
    let (c, a) = (3f64.sqrt() / 2.0, 15f64.to_radians());
    let (p, q) = ([120.0 - 20.0 * c, 40.0], [140.0 - 40.0 * c, 50.0]);
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Steel 0.8", "thickness": "0.8", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.line", json!({"points": [q, [q[0], 60.0], [0.0, 60.0], [0.0, 0.0], [100.0, 0.0], [100.0, 30.0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [100, 30], "through": [120.0 - 20.0 * a.det_cos(), 30.0 + 20.0 * a.det_sin()], "end": p}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": p, "through": [120.0 - 40.0 * c + 20.0 * a.det_cos(), 50.0 - 20.0 * a.det_sin()], "end": q}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
    // 100 x 30, then 10 at x 120 less the first arc's bite, 10 at 120 − 20√3 plus the second
    // arc's, which is the same, and 10 at 140 − 20√3: 6800 − 400√3, 0.8 thick.
    let flat = (6800.0 - 400.0 * 3f64.sqrt()) * 0.8;
    // Exact geometry; the kernel's measured volume of it moves in the twelfth digit between
    // kernel versions.
    assert!(rel(volume(&mut s), flat) < 1e-11, "{} vs {flat}", volume(&mut s));
    run(&mut s, "sheet.fold", fold);
    let want = flat + FRAC_PI_2 * (120.0 - 10.0 * 3f64.sqrt()) * 0.8 * 0.8 * (0.5 - 0.44);
    assert!(rel(volume(&mut s), want) < 1e-8, "{} vs {want}", volume(&mut s));
}

/// The sheet of the folds across slanted edges below: 2 mm thick, R 1, K 0.4.
fn t2_blank(s: &mut Session, outline: Value) {
    run(s, "sheet.manage_rules", json!({"name": "T2", "thickness": "2 mm", "bend_radius": "1 mm", "k_factor": "0.4", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(s, "sketch.line", json!({"points": outline, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Blank"}));
}

/// 160 long, 50 wide at x = 0 and 100 wide at x = 160: 12000 mm², and 75 wide at its midline.
fn t2_trapezoid(s: &mut Session) {
    t2_blank(s, json!([[0, -25], [160, -50], [160, 50], [0, 25]]));
}

/// A point on `t2_trapezoid`'s lower slanted side, on the sheet's top.
fn t2_slant(x: f64) -> [f64; 3] {
    [x, -25.0 - 25.0 * x / 160.0, 2.0]
}

/// What the T2 sheet's flat pattern says it weighs. A bend of turn θ takes θ·(R + K·T) of the flat
/// and has θ·T·(R + T/2) of section, so it adds θ·T²·(½ − K) per mm across it; ruled ends keep the
/// zone's mean width at its centre line's length, however askew they are.
fn t2_volume_from_flat(f: &Value) -> f64 {
    let area = |loops: &Value| -> f64 {
        let ring = |l: &Value| {
            let p: Vec<(f64, f64)> =
                l.as_array().into_iter().flatten().map(|q| (q[0].as_f64().unwrap_or(f64::NAN), q[1].as_f64().unwrap_or(f64::NAN))).collect();
            (0..p.len()).map(|i| p[i].0 * p[(i + 1) % p.len()].1 - p[(i + 1) % p.len()].0 * p[i].1).sum::<f64>().abs() / 2.0
        };
        loops.as_array().into_iter().flatten().map(ring).sum()
    };
    let bends: f64 = f["bends"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| b["angle_deg"].as_f64().unwrap_or(f64::NAN).to_radians() * 0.4 * b["length"].as_f64().unwrap_or(f64::NAN))
        .sum();
    (area(&f["outline"]) - area(&f["cutouts"])) * 2.0 + bends
}

/// The midline of a trapezoid crosses its slanted sides: the bend zone isn't square across, and
/// the sheet keeps its real outline (#10621).
#[test]
fn a_fold_across_slanted_edges_keeps_the_sheets_outline() {
    let zone = FRAC_PI_2 * 1.8;
    let flat_volume = 12000.0 * 2.0;
    let want = flat_volume + 75.0 * FRAC_PI_2 * 0.4;
    // Both legs are as long, R + T + 80 - BA / 2 high when folded.
    let (wide, narrow) = ([80.0 + zone / 2.0 - 3.0, 160.0], [0.0, 80.0 - zone / 2.0 + 3.0]);
    for (name, fixed, x) in
        [("no side named: the larger stays", None, wide), ("the wide end", Some([150, 0, 0]), wide), ("the narrow end", Some([10, 0, 0]), narrow)]
    {
        let mut s = Session::default();
        t2_trapezoid(&mut s);
        let mut fold = json!({"points": [[80, -60, 2], [80, 60, 2]]});
        if let Some(p) = fixed {
            fold["fixed"] = json!(p);
        }
        run(&mut s, "sheet.fold", fold);
        let v = volume(&mut s);
        assert!(rel(v, want) < 1e-5, "{name}: volume {v} vs {want}");
        let b = bbox(&mut s);
        let at = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        assert!((at(&b["min"][0]) - x[0]).abs() < 1e-6 && (at(&b["max"][0]) - x[1]).abs() < 1e-6, "{name}: {b}");
        assert!((at(&b["max"][2]) - (3.0 + 80.0 - zone / 2.0)).abs() < 1e-6, "{name}: {b}");
        let f = flat(&mut s);
        assert!((at(&f["flat_size_mm"][0]) - 160.0).abs() < 1e-6 && (at(&f["flat_size_mm"][1]) - 100.0).abs() < 1e-6, "{name}: {f}");
        assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(0), "{name}: the outline is the sheet's, not a trimmed rectangle: {f}");
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(1), "{name}: {f}");
        assert!((at(&f["bends"][0]["length"]) - 75.0).abs() < 1e-6 && (at(&f["bends"][0]["allowance"]) - zone).abs() < 1e-9, "{name}: {f}");
        assert!(rel(t2_volume_from_flat(&f), want) < 1e-9, "{name}: {f}");
        // Flat again it weighs the sheet it was, and it folds back the same.
        run(&mut s, "sheet.unfold", json!({}));
        let unfolded = volume(&mut s);
        assert!(rel(unfolded, flat_volume) < 1e-9, "{name}: unfolded {unfolded}");
        run(&mut s, "sheet.refold", json!({}));
        let refolded = volume(&mut s);
        assert!(rel(refolded, v) < 1e-9, "{name}: refolded {refolded} vs {v}");
    }
}

/// A fold across slanted edges leaves panels with their real outlines, so flanges and other folds
/// go on it as on any fold, before or after it.
#[test]
fn flanges_and_folds_go_on_a_sheet_folded_across_slanted_edges() {
    let mid = json!({"points": [[80, -60, 2], [80, 60, 2]], "fixed": [150, 0, 0]});
    let wide = json!({"edges": [[160, 0, 2]], "height": 20});
    let slanted = json!({"edges": [t2_slant(120.0)], "height": 20});
    let flange = "sheet.flange";
    let fold = "sheet.fold";
    let cases: [(&str, Vec<(&str, &Value)>); 3] = [
        ("flange on the wide end after", vec![(fold, &mid), (flange, &wide)]),
        ("flange on the wide end before", vec![(flange, &wide), (fold, &mid)]),
        ("flange on the slanted side after", vec![(fold, &mid), (flange, &slanted)]),
    ];
    let mut volumes = Vec::new();
    for (name, steps) in cases {
        let mut s = Session::default();
        t2_trapezoid(&mut s);
        for (id, p) in steps {
            run(&mut s, id, p.clone());
        }
        let (v, f) = (volume(&mut s), flat(&mut s));
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{name}: {f}");
        assert!(rel(v, t2_volume_from_flat(&f)) < 2e-5, "{name}: volume {v} vs the flat's {}: {f}", t2_volume_from_flat(&f));
        volumes.push(v);
    }
    // A flange beside the fold: the order doesn't matter.
    assert!(rel(volumes[0], volumes[1]) < 1e-6, "{volumes:?}");

    // A flange along the whole slanted side has its bend where the fold would cross: refused,
    // for that reason, as on a rectangle.
    let mut s = Session::default();
    t2_trapezoid(&mut s);
    run(&mut s, flange, slanted.clone());
    match s.execute(fold, &mid) {
        Ok(v) => panic!("the fold goes through the flange's bend: {v}"),
        Err(e) => assert!(e.to_string().contains("a fold through a flange's bend"), "{e}"),
    }

    // A second fold, 87.5 wide at x = 120 and square to the first, or askew across the same sides.
    let mut s = Session::default();
    t2_trapezoid(&mut s);
    run(&mut s, fold, mid.clone());
    run(&mut s, fold, json!({"points": [[120, -60, 2], [120, 60, 2]], "fixed": [150, 0, 0]}));
    let want = 24000.0 + (75.0 + 87.5) * FRAC_PI_2 * 0.4;
    let v = volume(&mut s);
    assert!(rel(v, want) < 1e-5, "volume {v} vs {want}");
    let mut s = Session::default();
    t2_trapezoid(&mut s);
    run(&mut s, fold, mid.clone());
    run(&mut s, fold, json!({"points": [[100, 60, 2], [140, -60, 2]], "fixed": [155, 0, 0]}));
    let (v, f) = (volume(&mut s), flat(&mut s));
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
    assert!(rel(v, t2_volume_from_flat(&f)) < 2e-5, "volume {v} vs the flat's {}: {f}", t2_volume_from_flat(&f));

    // Askew on the blank itself.
    let mut s = Session::default();
    t2_trapezoid(&mut s);
    run(&mut s, fold, json!({"points": [[60, 60, 2], [100, -60, 2]], "fixed": [155, 0, 0]}));
    let (v, f) = (volume(&mut s), flat(&mut s));
    assert!(rel(v, t2_volume_from_flat(&f)) < 2e-5, "volume {v} vs the flat's {}: {f}", t2_volume_from_flat(&f));
}

/// Walls leaning at 70° close the trapezoid's corner on a slanted line, so a fold across the wide
/// end's wall crosses a slanted edge of a flange, and the rip that mitres the wall to the slanted
/// side's: the wall widens evenly up to its top, and the bend with it (#10621). Folded low, the
/// wall's top turns into the slanted wall, and the fold is refused.
#[test]
fn a_fold_across_a_flanges_slanted_end_folds() {
    // By hand (T 2, R 1, K 0.4, gap T): the 70° walls stand H 40 from their outer sharps, and
    // their inner faces meet on a line that runs 0.3996 mm out along the wide wall's base for each
    // mm up the wall. The mitre keeps each wall gap / 2 off the plane halving the corner: a cut of
    // 1 / 0.7002 = 1.428 mm square to that line. The 30° fold turns the wall's top inward, toward
    // its surface and the slanted wall. Folded at z = 14, the cut edge from s = 36.6 to 39.2 mm up
    // the wall (of the 40 from its outer sharp) lies 0 to 0.15 mm inside the slanted wall's 2 mm
    // slab, 11 to 12 mm in from the corner and below that wall's top: refused. Folded at z = 22
    // and 30, the nearest point, the top of the cut edge, stays 0.30 and 0.81 mm off the slanted
    // wall's inner face: the fold goes ahead.
    let lean = 70f64.to_radians();
    let walls = json!({"edges": [[160, 0, 2], t2_slant(120.0)], "height": 40, "angle": "70 deg"});
    // The wall's outer face, from where the wall alone reaches: its top's outer corner is the
    // farthest out, its inner corner the highest.
    let mut one = Session::default();
    t2_trapezoid(&mut one);
    run(&mut one, "sheet.flange", json!({"edges": [[160, 0, 2]], "height": 40, "angle": "70 deg"}));
    let b = bbox(&mut one);
    let (x_out, z_in) = (b["max"][0].as_f64().unwrap_or(f64::NAN), b["max"][2].as_f64().unwrap_or(f64::NAN));
    let z_out = z_in - 2.0 * lean.det_cos();
    let walled = || {
        let mut s = Session::default();
        t2_trapezoid(&mut s);
        run(&mut s, "sheet.flange", walls.clone());
        s
    };
    let fold_at = |z: f64| {
        let x = x_out - (z_out - z) / lean.det_tan();
        json!({"points": [[x, -90.0, z], [x, 90.0, z]], "angle": "30 deg"})
    };
    let mut s = walled();
    match s.execute("sheet.fold", &fold_at(14.0)) {
        Ok(v) => panic!("z 14: the wall's top turns into the slanted wall: {v}"),
        Err(e) => assert!(e.to_string().contains("mitred corner") && e.to_string().contains("rip"), "z 14: {e}"),
    }
    let mut lengths = Vec::new();
    for z in [22.0, 30.0] {
        let mut s = walled();
        run(&mut s, "sheet.fold", fold_at(z));
        let (v, f) = (volume(&mut s), flat(&mut s));
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(3), "z {z}: {f}");
        assert!(rel(v, t2_volume_from_flat(&f)) < 2e-5, "z {z}: volume {v} vs the flat's {}: {f}", t2_volume_from_flat(&f));
        lengths.push(f["bends"][2]["length"].as_f64().unwrap_or(f64::NAN));
    }
    // Each side of the wall runs straight in the flat: the free one on along the plate's slanted
    // side, 25 / 160 mm wider for each mm up the wall, the mitred one along the walls' meeting
    // line (its cut is the same all along), cos 70°·(√(25² + 160²) + 25) / 160 = 0.3996 mm. The
    // folds lie 8 / sin 70° = 8.513 mm apart up the wall, so the bend grows 8.513 × 0.5559 =
    // 4.732 mm between them.
    let apart = (30.0 - 22.0) / lean.det_sin();
    let widening = 25.0 / 160.0 + lean.det_cos() * ((25.0f64 * 25.0 + 160.0 * 160.0).sqrt() + 25.0) / 160.0;
    let rise = lengths[1] - lengths[0];
    assert!((rise - apart * widening).abs() < 1e-6, "{lengths:?}: the bend grows {rise} vs {}", apart * widening);
}

/// A blank whose outer outline is curved: `draw` makes it in a sketch, on the T2 sheet.
fn t2_curved_blank(s: &mut Session, draw: &[(&str, Value)], k: &str) {
    run(s, "sheet.manage_rules", json!({"name": "T2", "thickness": "2 mm", "bend_radius": "1 mm", "k_factor": k, "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    for (id, p) in draw {
        run(s, id, p.clone());
    }
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Blank"}));
}

/// A circle or an ellipse as the sheet's outer outline, folded at `x` off its centre. The bend
/// adds θ·T²·(½ − K) per mm of the zone's mean width, which is the material in the zone over BA:
/// for semi-axes a (across the fold) and b, the chord (b / a)·2√(a² − s²) over the zone. The bend
/// allowance sets how high the part that folds stands, so K shows there: compensation.
#[test]
fn a_fold_across_a_round_outer_outline_is_compensated() {
    let circle = ("sketch.circle.center", json!({"center": [0, 0], "radius": 50}));
    let ellipse = ("sketch.ellipse", json!({"center": [0, 0], "major": [80, 0], "minor_radius": 40}));
    for (name, draw, a, b) in [("circle", circle, 50.0_f64, 50.0_f64), ("ellipse", ellipse, 80.0_f64, 40.0_f64)] {
        for (x, k) in [(10.0_f64, 0.4_f64), (-20.0, 0.3), (10.0, 0.5)] {
            let zone = FRAC_PI_2 * (1.0 + k * 2.0);
            let integral = |s: f64| s * (a * a - s * s).sqrt() + a * a * (s / a).det_asin();
            let in_zone = (b / a) * (integral(x + zone / 2.0) - integral(x - zone / 2.0));
            let want = PI * a * b * 2.0 + FRAC_PI_2 * 4.0 * (0.5 - k) * in_zone / zone;
            let mut s = Session::default();
            t2_curved_blank(&mut s, std::slice::from_ref(&draw), &k.to_string());
            run(&mut s, "sheet.fold", json!({"points": [[x, -200, 2], [x, 200, 2]], "fixed": [-(a - 1.0) * x.signum(), 0, 2]}));
            let name = format!("{name} at x = {x}, K {k}");
            // The volume measure works on facets: a flat ellipse reads about 1e-4 low on its own.
            let v = volume(&mut s);
            assert!(rel(v, want) < 3e-4, "{name}: volume {v} vs {want}");
            // The part past the bend stands R + T + its flat length past the zone.
            let leg = a - x.abs() - zone / 2.0;
            let high = bbox(&mut s)["max"][2].as_f64().unwrap_or(f64::NAN);
            assert!((high - (3.0 + leg)).abs() < 1e-3, "{name}: {high} high vs {}", 3.0 + leg);
            // The flat pattern is the blank as drawn, the bend line on the zone's centre line.
            let f = flat(&mut s);
            let at = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
            // (The size is measured on 0.001 mm chords, so up to that short on each side.)
            assert!((at(&f["flat_size_mm"][0]) - 2.0 * a).abs() < 2.5e-3 && (at(&f["flat_size_mm"][1]) - 2.0 * b).abs() < 2.5e-3, "{name}: {f}");
            let chord = 2.0 * b * (1.0 - (x / a).det_powi(2)).sqrt();
            assert!((at(&f["bends"][0]["length"]) - chord).abs() < 1e-3 && (at(&f["bends"][0]["allowance"]) - zone).abs() < 1e-9, "{name}: {f}");
            assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(0), "{name}: {f}");
            run(&mut s, "sheet.unfold", json!({}));
            let unfolded = volume(&mut s);
            assert!(rel(unfolded, PI * a * b * 2.0) < 3e-4, "{name}: unfolded {unfolded}");
            run(&mut s, "sheet.refold", json!({}));
            let refolded = volume(&mut s);
            assert!(rel(refolded, v) < 1e-9, "{name}: refolded {refolded} vs {v}");
        }
    }
}

/// Any curve, not only conics: a closed spline, an open spline closed by a line, an arc with lines,
/// each folded where its curves cross the zone, then folded again.
#[test]
fn a_fold_crosses_any_curve_of_the_outer_outline() {
    let spline = vec![(
        "sketch.spline.fit_point",
        json!({"points": [[70, -5], [40, 40], [0, 40], [-50, 35], [-85, 0], [-40, -50], [0, -35], [35, -25]], "periodic": true}),
    )];
    let open = vec![
        ("sketch.spline.fit_point", json!({"points": [[-60, 0], [-30, 45], [10, 30], [60, 50]]})),
        ("sketch.line", json!({"points": [[60, 50], [60, -30], [-60, -30], [-60, 0]]})),
    ];
    let d_shape = vec![
        ("sketch.line", json!({"points": [[0, 50], [-60, 50], [-60, -50], [0, -50]]})),
        ("sketch.arc.three_point", json!({"start": [0, -50], "through": [50, 0], "end": [0, 50]})),
    ];
    for (name, draw, line_at) in [("closed spline", spline, 5.0), ("open spline and lines", open, 7.0), ("arc and lines", d_shape, 20.0)] {
        let mut s = Session::default();
        t2_curved_blank(&mut s, &draw, "0.4");
        let flat_volume = volume(&mut s);
        run(&mut s, "sheet.fold", json!({"points": [[line_at, -200, 2], [line_at, 200, 2]]}));
        let (v, f) = (volume(&mut s), flat(&mut s));
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(1), "{name}: {f}");
        // The bend adds what it adds to the flat sheet, here on a centre line that varies little.
        let gain = v - flat_volume;
        let want = f["bends"][0]["length"].as_f64().unwrap_or(f64::NAN) * FRAC_PI_2 * 0.4;
        assert!((gain - want).abs() < 0.03 * want + 1.5, "{name}: gained {gain} vs {want}");
        // Flat again it weighs what it did, and it folds back the same.
        run(&mut s, "sheet.unfold", json!({}));
        let unfolded = volume(&mut s);
        assert!(rel(unfolded, flat_volume) < 3e-4, "{name}: unfolded {unfolded} vs {flat_volume}");
        run(&mut s, "sheet.refold", json!({}));
        let refolded = volume(&mut s);
        assert!(rel(refolded, v) < 1e-9, "{name}: refolded {refolded} vs {v}");
        // A second fold across the part that stayed, where the curves cross it too.
        run(&mut s, "sheet.fold", json!({"points": [[line_at - 30.0, -200, 2], [line_at - 30.0, 200, 2]], "fixed": [line_at - 50.0, 0, 2]}));
        let f = flat(&mut s);
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{name}: second fold: {f}");
    }
}

/// A curved outline with a hole across the zone: the bend adds what the material in the zone
/// holds, between the outline's chord and the hole's.
#[test]
fn a_cut_out_crosses_a_fold_across_a_round_outer_outline() {
    let (r, hole, x, k) = (50.0_f64, 15.0_f64, 10.0_f64, 0.4_f64);
    let zone = FRAC_PI_2 * (1.0 + k * 2.0);
    let integral = |a: f64, s: f64| {
        let s = s.clamp(-a, a);
        s * (a * a - s * s).sqrt() + a * a * (s / a).det_asin()
    };
    let in_zone = integral(r, x + zone / 2.0) - integral(r, x - zone / 2.0) - (integral(hole, zone / 2.0) - integral(hole, -zone / 2.0));
    let want = PI * (r * r - hole * hole) * 2.0 + FRAC_PI_2 * 4.0 * (0.5 - k) * in_zone / zone;
    let mut s = Session::default();
    t2_curved_blank(&mut s, &[("sketch.circle.center", json!({"center": [0, 0], "radius": r}))], "0.4");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [x, 0], "radius": hole}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 20, "direction": "symmetric", "operation": "cut", "targets": ["Body1"]}));
    run(&mut s, "sheet.fold", json!({"points": [[x, -200, 2], [x, 200, 2]], "fixed": [-49, 0, 2]}));
    let v = volume(&mut s);
    assert!(rel(v, want) < 3e-4, "volume {v} vs {want}");
    let f = flat(&mut s);
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "the hole parts the bend line: {f}");
}

/// Curves away from the zone stay curves too, and a flange still goes on either side of a fold
/// across the straight part of a curved outline (the side with the arc gives way to chords).
#[test]
fn flanges_go_on_a_curved_outline_folded_across_its_straight_part() {
    let d_shape = vec![
        ("sketch.line", json!({"points": [[0, 50], [-60, 50], [-60, -50], [0, -50]]})),
        ("sketch.arc.three_point", json!({"start": [0, -50], "through": [50, 0], "end": [0, 50]})),
    ];
    let fold = json!({"points": [[-20, -200, 2], [-20, 200, 2]], "fixed": [-50, 0, 2]});
    // The side that stays is square; the arc goes up with the side that folds.
    let mut s = Session::default();
    t2_curved_blank(&mut s, &d_shape, "0.4");
    run(&mut s, "sheet.fold", fold.clone());
    run(&mut s, "sheet.flange", json!({"edges": [[-60, 0, 2]], "height": 20}));
    let (v, f) = (volume(&mut s), flat(&mut s));
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
    assert!(rel(v, t2_volume_from_flat(&f)) < 3e-4, "volume {v} vs the flat's {}: {f}", t2_volume_from_flat(&f));
    // The side with the arc stays; the flange goes on the square side that folded.
    let mut s = Session::default();
    t2_curved_blank(&mut s, &d_shape, "0.4");
    run(&mut s, "sheet.fold", json!({"points": [[-20, -200, 2], [-20, 200, 2]], "fixed": [40, 0, 2]}));
    let high = bbox(&mut s)["max"][2].as_f64().unwrap_or(f64::NAN);
    run(&mut s, "sheet.flange", json!({"edges": [[-20.0 + FRAC_PI_2 * 0.9 - 3.0, 0, high]], "height": 20}));
    let (v, f) = (volume(&mut s), flat(&mut s));
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(2), "{f}");
    assert!(rel(v, t2_volume_from_flat(&f)) < 3e-4, "volume {v} vs the flat's {}: {f}", t2_volume_from_flat(&f));
}

/// A cut through a free-form rim leaves the rest of the rim as drawn, and the cut's own curves
/// too: the outline holds the sketch's cubics and conics, not splines fitted to them, and the
/// wall is a face per curve, far from the cut as well as beside it. It folds the same, and a
/// piece the cut parts stays, a loose piece, as the cut says.
#[test]
fn a_cut_across_a_free_form_rim_keeps_its_curves() {
    use cad_values::Seg2;
    let spline = (
        "sketch.spline.fit_point",
        json!({"points": [[-37.22, 26.29], [-2.29, -8.73], [34, 17], [58.5, -6], [32.19, -37.73], [-2.1, -17.06], [-45.64, -35.44]], "periodic": true}),
    );
    let cut = |s: &mut Session, draw: (&str, Value)| -> Value {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(s, draw.0, draw.1);
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Cut", "distance": 20, "direction": "symmetric", "operation": "cut", "targets": ["Body1"]}))
    };
    // The lines, conics, cubics and anything else (a fitted arc) in the outlines of the sheet's
    // panels and loose pieces.
    let kinds = |s: &Session| -> [usize; 4] {
        let st = s.model.state();
        let sk = &st.surface_sheets[0];
        let regions = sk.sheet.panels.iter().map(|p| &p.region).chain(sk.loose.iter().map(|l| &l.region));
        let mut n = [0; 4];
        for g in regions.flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).flat_map(|l| &l.segs) {
            n[match g {
                Seg2::Line { .. } => 0,
                Seg2::Conic { .. } => 1,
                Seg2::Cubic { .. } => 2,
                _ => 3,
            }] += 1;
        }
        n
    };
    let rectangle = ("sketch.rectangle.two_point", json!({"p0": [50.18, -45], "p1": [70.68, 27]}));
    let ellipse = ("sketch.ellipse", json!({"center": [-2, -13], "major": [18, -13], "minor_radius": 8}));
    // Top, bottom, the 7 cubics and one straight edge of the cut.
    let mut s = Session::default();
    t2_curved_blank(&mut s, std::slice::from_ref(&spline), "0.4");
    cut(&mut s, rectangle);
    assert_eq!(kinds(&s), [1, 0, 7, 0], "lines, conics, cubics, other");
    assert!(faces(&mut s).0 <= 2 + 7 + 1, "{} faces", faces(&mut s).0);
    let (v, f) = (volume(&mut s), flat(&mut s));
    assert!(rel(v, t2_volume_from_flat(&f)) < 3e-4, "volume {v} vs the flat's {}", t2_volume_from_flat(&f));
    assert!((bbox(&mut s)["max"][0].as_f64().unwrap_or(f64::NAN) - 50.18).abs() < 1e-6, "the cut's edge");
    // Folded after, where the fold's lines cut two curves.
    run(&mut s, "sheet.fold", json!({"points": [[-20, -300, 2], [-20, 300, 2]], "fixed": [40, 0, 2]}));
    assert!(faces(&mut s).0 <= 2 + 7 + 1 + 12, "folded: {} faces", faces(&mut s).0);
    let (v, f) = (volume(&mut s), flat(&mut s));
    assert!(rel(v, t2_volume_from_flat(&f)) < 3e-4, "folded: volume {v} vs the flat's {}", t2_volume_from_flat(&f));
    // An ellipse through the rim's narrow waist: its 4 conics as drawn, two on each side, and the
    // lobe it parts from the rest stays.
    let mut s = Session::default();
    t2_curved_blank(&mut s, std::slice::from_ref(&spline), "0.4");
    cut(&mut s, ellipse);
    assert_eq!(kinds(&s), [0, 4, 7, 0], "lines, conics, cubics, other");
    assert!(faces(&mut s).0 <= 2 + 7 + 4 + 2, "{} faces", faces(&mut s).0);
    assert_eq!(s.model.state().surface_sheets[0].loose.len(), 1);
    let (v, f) = (volume(&mut s), flat(&mut s));
    assert!(rel(v, t2_volume_from_flat(&f)) < 3e-4, "volume {v} vs the flat's {}", t2_volume_from_flat(&f));
}

/// A stepped end, the fold line drawn across all of it, wraps its corners onto the bend, at the
/// step and clear of it; the remote arc stays exact in the flat.
#[test]
fn a_corner_of_a_curved_outline_in_the_zone_folds() {
    let stepped = vec![
        ("sketch.line", json!({"points": [[0, 50], [-20, 50], [-20, 30], [-60, 30], [-60, -30], [-20, -30], [-20, -50], [0, -50]]})),
        ("sketch.arc.three_point", json!({"start": [0, -50], "through": [50, 0], "end": [0, 50]})),
    ];
    for x in [-20, 0] {
        let mut s = Session::default();
        t2_curved_blank(&mut s, &stepped, "0.5");
        let flat_volume = volume(&mut s);
        run(&mut s, "sheet.fold", json!({"points": [[x, -200, 2], [x, 200, 2]], "fixed": [40, 0, 2]}));
        let body = &s.model.state().bodies[0].body;
        assert!(body.validity().is_empty() && body.shell_count() == 1, "x = {x}: {:?}", body.validity());
        assert!(rel(volume(&mut s), flat_volume) < 3e-4);
        run(&mut s, "sheet.unfold", json!({}));
        assert!(rel(volume(&mut s), flat_volume) < 3e-4);
    }
}

/// A fold through a small notch on its line: the zone takes in the notch's corners, which the
/// line is drawn across, and wraps them onto the bend. A 40 x 20 plate with a 2 x 4 notch, folded
/// through the notch at 72, 90 and 108 degrees both ways, keeps its volume and flat area.
#[test]
fn a_fold_wraps_an_outline_notch_inside_its_bend_zone() {
    for deg in [72.0_f64, 90.0, 108.0] {
        for flip in [false, true] {
            let mut s = Session::default();
            run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "thickness": 2, "k_factor": 0.5, "bend_radius": 1, "active": true}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
            run(
                &mut s,
                "sketch.line",
                json!({"points": [[0, 0], [40, 0], [40, 20], [21, 20], [21, 16], [19, 16], [19, 20], [0, 20]], "closed": true}),
            );
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
            run(&mut s, "sheet.fold", json!({"points": [[20, -1, 2], [20, 21, 2]], "angle": deg, "radius": 1, "flip": flip, "fixed": [0, 10, 2]}));
            let body = &s.model.state().bodies[0].body;
            assert!(body.validity().is_empty() && body.shell_count() == 1, "{deg} deg, flip {flip}: {:?}", body.validity());
            let (v, a) = (volume(&mut s), flat_area(&flat(&mut s)));
            assert!((v / (792.0 * 2.0) - 1.0).abs() < 1e-4, "{deg} deg, flip {flip}: volume {v}");
            assert!((a - 792.0).abs() < 1e-6, "{deg} deg, flip {flip}: flat area {a}");
        }
    }
}

/// A circle or an ellipse cut out across a fold that crosses slanted edges, before the fold or in
/// the flat after it: the outline's edges and the cut-out's both cross the bend.
#[test]
fn round_cut_outs_cross_a_fold_across_slanted_edges() {
    round_cut_out_crosses_a_fold_across_slanted_edges("circle", ("sketch.circle.center", json!({"center": [80, 0], "radius": 15})), 15.0, 15.0);
}

/// The same with an ellipse, whose cut is an extruded B-spline. The cut once failed (#19107), last
/// with the sew refusing a wall of the cut-out ("no exact pcurve of a NURBS on a spline surface");
/// it builds since #23007.
#[test]
fn an_elliptical_cut_out_crosses_a_fold_across_slanted_edges() {
    round_cut_out_crosses_a_fold_across_slanted_edges(
        "ellipse",
        ("sketch.ellipse", json!({"center": [80, 0], "major": [100, 0], "minor_radius": 10})),
        20.0,
        10.0,
    );
}

/// One round cut-out across the fold, `a` by `b` (its semi-axes), drawn by `draw`.
fn round_cut_out_crosses_a_fold_across_slanted_edges(name: &str, draw: (&str, Value), a: f64, b: f64) {
    let zone = FRAC_PI_2 * 1.8;
    let fold = json!({"points": [[80, -60, 2], [80, 60, 2]], "fixed": [150, 0, 0]});
    let cut = |s: &mut Session, draw: &(&str, Value)| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
        run(s, draw.0, draw.1.clone());
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Hole", "distance": 20, "direction": "symmetric", "operation": "cut", "targets": ["Body1"]}));
    };
    {
        // What it takes out of the zone: its chord (b / a)·2√(a² − s²) across s in ±BA / 2.
        let h = zone / 2.0;
        let in_zone = 2.0 * (b / a) * (h * (a * a - h * h).sqrt() + a * a * (h / a).det_asin());
        let flat_volume = (12000.0 - PI * a * b) * 2.0;
        let want = flat_volume + (75.0 - in_zone / zone) * FRAC_PI_2 * 0.4;

        let mut before = Session::default();
        t2_trapezoid(&mut before);
        cut(&mut before, &draw);
        run(&mut before, "sheet.fold", fold.clone());
        let v = volume(&mut before);
        assert!(rel(v, want) < 1e-5, "{name}: volume {v} vs {want}");
        // One cut-out, and the centre line in two pieces either side of it.
        let f = flat(&mut before);
        assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1), "{name}: {f}");
        let bends = f["bends"].as_array().cloned().unwrap_or_default();
        let length: f64 = bends.iter().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).sum();
        assert!(bends.len() == 2 && (length - (75.0 - 2.0 * b)).abs() < 1e-3, "{name}: {f}");
        run(&mut before, "sheet.unfold", json!({}));
        // A round hole's volume is measured on its facets: 0.235 mm³ over for this circle, as on
        // a plain rectangle.
        let unfolded = volume(&mut before);
        assert!(rel(unfolded, flat_volume) < 2e-5, "{name}: unfolded {unfolded} vs {flat_volume}");

        let mut after = Session::default();
        t2_trapezoid(&mut after);
        run(&mut after, "sheet.fold", fold.clone());
        run(&mut after, "sheet.unfold", json!({}));
        cut(&mut after, &draw);
        run(&mut after, "sheet.refold", json!({}));
        let refolded = volume(&mut after);
        assert!(rel(refolded, want) < 1e-5, "{name}: refolded {refolded} vs {want}");
    }
}

/// #296: two bends meeting at an open corner relief touch only along an edge, so the folded
/// material the machining guard checks must not be sewn into one solid. A hole beside them cuts.
/// A hole whose circle runs across the second flange's bend and out past the sheet's edge is
/// closed along the flat's outline (#21032) and takes its shadow from the bend and the flange.
#[test]
fn hole_beside_two_adjacent_edge_flanges_cuts_and_one_across_a_bend_to_the_edge_closes() {
    let build = |s: &mut Session| {
        base(s, 80.0, 40.0);
        run(s, "sheet.flange", json!({"edges":[[40.0, 0.0, 2.5]],"height":30,"angle":90}));
        run(s, "sheet.flange", json!({"edges":[[80.0, 22.5, 2.5]],"height":15,"angle":90}));
    };
    let hole = |s: &mut Session, name: &str, centre: [f64; 2]| {
        run(s, "sketch.create", json!({"plane":"XY","name":name}));
        run(s, "sketch.circle.center", json!({"center":centre,"radius":3}));
        run(s, "sketch.finish", json!({}));
        s.execute("solid.extrude", &json!({"sketch":name,"through_all":true,"operation":"cut"}))
    };
    let mut s = Session::default();
    build(&mut s);
    let before = volume(&mut s);
    // Folded, the sheet (2.5 mm, R 2.5, K 0.44) holds its flat area times the thickness, less
    // each bend's flat strip (its length times the allowance (R + K·t)·π/2) and plus its sector
    // (R + t/2)·π/2: t·A + t²·(½ − K)·(π/2)·L for the bends' length L.
    let flat_area: f64 = s.model.state().surface_sheets[0].shown().regions.iter().map(|r| r.area()).sum();
    let bends: f64 = flat(&mut s)["bends"].as_array().unwrap().iter().map(|b| b["length"].as_f64().unwrap()).sum();
    let want = 2.5 * flat_area + 2.5 * 2.5 * (0.5 - 0.44) * FRAC_PI_2 * bends;
    assert!(rel(before, want) < 1e-9, "{before} vs {want}");
    if let Err(e) = hole(&mut s, "Hole", [25.0, 20.0]) {
        panic!("hole beside two flanges: {e}");
    }
    let after = volume(&mut s);
    assert!((before - after - 9.0 * PI * 2.5).abs() < 0.05, "{before} -> {after}");
    // The hole of R 3 at (78.5, 20) runs across the second flange's bend (tangent line x = 75, the
    // flange's metal x 77.5 to 80, its leg 15 - (R + T) = 10 long) and out past the sheet's edge
    // x = 80 (the circle reaches x = 81.5), so it takes its shadow, as the drill of
    // `a_hole_cut_down_through_a_base_flange_into_its_bend_and_flange_is_cut_from_each`:
    // - the plate: nothing, the circle starts at x = 75.5, past the tangent line;
    // - the flange: the centre lies 3.5 from the tangent line, within the metal (2.5 to 5), so the
    //   chord is the whole diameter 6, over the leg: 6 x 10 x 2.5 = 150 mm³;
    // - the bend: the fibre turned phi from the flange lies 2.5 to 5 from the axis, x - 75 = rho cos(phi),
    //   and the hole meets it with its chord at the fibre's nearest point to the centre: 6 up to
    //   cos(phi) = 0.7, then 2 sqrt(9 - (3.5 - 5 cos(phi))^2) down to cos(phi) = 0.1, none past it,
    //   times (5^2 - 2.5^2) / 2 per radian: 75.206 mm³ (by Simpson, the sqrt ends the only roughness).
    // Together 225.206 mm³, 1e-5 of it as in that test: the curves in the bend are put through points.
    let mut across = Session::default();
    build(&mut across);
    let v0 = exact_volume(&across);
    if let Err(e) = hole(&mut across, "Bend", [78.5, 20.0]) {
        panic!("hole across the bend to the sheet's edge: {e}");
    }
    let (r, centre, t): (f64, f64, f64) = (3.0, 3.5, 2.5);
    let chord = |phi: f64| {
        let (near, far) = (2.5 * phi.det_cos() - centre, 5.0 * phi.det_cos() - centre);
        let gap = if near <= 0.0 && far >= 0.0 { 0.0 } else { near.abs().min(far.abs()) };
        2.0 * (r * r - gap * gap).max(0.0).sqrt()
    };
    let bend_removed = simpson(chord, 0.0, FRAC_PI_2, 200_000) * (5.0 * 5.0 - 2.5 * 2.5) / 2.0;
    let removed = 2.0 * r * 10.0 * t + bend_removed;
    assert!(((v0 - exact_volume(&across)) - removed).abs() < 1e-5 * removed, "removed {} vs {removed}", v0 - exact_volume(&across));
    let m = run(&mut across, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
    run(&mut across, "sheet.unfold", json!({}));
    run(&mut across, "sheet.refold", json!({}));
    let refolded = exact_volume(&across);
    assert!((refolded - (v0 - removed)).abs() < 1e-4 * v0, "after refold: {refolded} vs {}", v0 - removed);
}

/// The guard of #296 sews every bend on its own. A bend that carries a folded round cut-out
/// (curved edges on both of its cylinders, a ruled wall between them) sews like any other: a hole
/// beside it cuts, and a hole in the bend is still refused.
#[test]
fn hole_beside_a_bend_with_a_round_cut_out_cuts_and_the_bend_stays_guarded() {
    let build = |s: &mut Session| {
        base(s, 80.0, 40.0);
        run(s, "sheet.flange", json!({"edges":[[40.0, 0.0, 2.5]],"height":30,"angle":90}));
        run(s, "sheet.unfold", json!({}));
        run(s, "sketch.create", json!({"plane":"XY","name":"Across"}));
        run(s, "sketch.circle.center", json!({"center":[60.0, 0.0],"radius":4}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch":"Across","through_all":true,"operation":"cut","direction":"symmetric"}));
        run(s, "sheet.refold", json!({}));
    };
    let hole = |s: &mut Session, name: &str, centre: [f64; 2]| {
        run(s, "sketch.create", json!({"plane":"XY","name":name}));
        run(s, "sketch.circle.center", json!({"center":centre,"radius":3}));
        run(s, "sketch.finish", json!({}));
        s.execute("solid.extrude", &json!({"sketch":name,"through_all":true,"operation":"cut"}))
    };
    let mut s = Session::default();
    build(&mut s);
    let before = volume(&mut s);
    if let Err(e) = hole(&mut s, "Hole", [25.0, 20.0]) {
        panic!("hole beside a bend with a round cut-out: {e}");
    }
    let after = volume(&mut s);
    assert!((before - after - 9.0 * PI * 2.5).abs() < 0.05, "{before} -> {after}");
    let mut bend = Session::default();
    build(&mut bend);
    let error = hole(&mut bend, "Bend", [25.0, 1.5]).unwrap_err().to_string();
    assert!(error.contains("bend"), "{error}");
}

/// Whether the flat pattern has a cut-out whose points all lie on the circle of radius `r` about `c`.
fn has_round_cutout(f: &Value, c: [f64; 2], r: f64) -> bool {
    f["cutouts"].as_array().into_iter().flatten().any(|cut| {
        let on_circle = |p: &Value| ((p[0].as_f64().unwrap_or(f64::NAN) - c[0]).det_hypot(p[1].as_f64().unwrap_or(f64::NAN) - c[1]) - r).abs() < 1e-3;
        cut.as_array().is_some_and(|points| !points.is_empty() && points.iter().all(on_circle))
    })
}

/// Whether the flat DXF holds the circle of radius `r` about `c` as a `CIRCLE`.
fn dxf_has_circle(s: &mut Session, c: [f64; 2], r: f64) -> bool {
    let dxf = run(s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    let centre = cad_values::Vec2::new(c[0], c[1]);
    solidcraft_io::read_dxf_file(&dxf)
        .unwrap()
        .entities()
        .iter()
        .any(|entity| matches!(entity.geometry(), DxfShape::Circle { c: at, r: radius } if at.dist(centre) < 1e-5 && (radius - r).abs() < 1e-5))
}

/// A hole on a flange lands in the flat pattern where the bend allowance puts its panel.
#[test]
fn a_hole_on_a_flange_panel_unfolds_with_the_flange() {
    // The flange's panel begins 5 mm (R + T) above the base's underside, and at y = 5 − BA in
    // the flat pattern: a hole 7 mm up the panel is at y = 5 − BA − 7 there, one 10 mm up at
    // y = 5 − BA − 10.
    let ba = FRAC_PI_2 * (2.5 + 0.44 * 2.5);
    let mut s = Session::default();
    plate_with_flange(&mut s);
    let v0 = volume(&mut s);
    // Ø4 from the flange's inner face (y = 2.5), Ø3 from its outer face (y = 0), Ø6 on the base.
    run(&mut s, "solid.hole", json!({"position": [30, 2.5, 12], "diameter": 4}));
    run(&mut s, "solid.hole", json!({"position": [70, 0, 15], "diameter": 3}));
    run(&mut s, "solid.hole", json!({"position": [50, 30, 2.5], "diameter": 6}));
    let removed = PI * 2.5 * (4.0 + 2.25 + 9.0);
    assert!((v0 - volume(&mut s) - removed).abs() < 0.05, "{}", v0 - volume(&mut s));
    assert!(!contains(&s, [30.0, 1.25, 12.0]) && contains(&s, [33.0, 1.25, 12.0]));
    assert!(!contains(&s, [70.0, 1.25, 15.0]) && !contains(&s, [50.0, 30.0, 1.25]));
    let holes = [([30.0, 5.0 - ba - 7.0], 2.0), ([70.0, 5.0 - ba - 10.0], 1.5), ([50.0, 30.0], 3.0)];
    let f = flat(&mut s);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(3));
    for (centre, radius) in holes {
        assert!(has_round_cutout(&f, centre, radius), "{centre:?}: {}", f["cutouts"]);
        assert!(dxf_has_circle(&mut s, centre, radius), "{centre:?}");
    }
    // Unfolded, the sheet is its flat pattern 2.5 thick: (55 + BA + 15) x 100, less the holes.
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - ((70.0 + ba) * 250.0 - removed)).abs() < 0.05, "{}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert!((v0 - volume(&mut s) - removed).abs() < 0.05, "{}", v0 - volume(&mut s));
    // A hole made on the unfolded sheet where the flange lies is on the flange once refolded.
    let mut flat_first = Session::default();
    plate_with_flange(&mut flat_first);
    run(&mut flat_first, "sheet.unfold", json!({}));
    run(&mut flat_first, "solid.hole", json!({"position": [30, 5.0 - ba - 7.0, 2.5], "diameter": 4}));
    run(&mut flat_first, "sheet.refold", json!({}));
    assert!((v0 - volume(&mut flat_first) - PI * 4.0 * 2.5).abs() < 0.05, "{}", v0 - volume(&mut flat_first));
    assert!(!contains(&flat_first, [30.0, 1.25, 12.0]) && contains(&flat_first, [33.0, 1.25, 12.0]));
}

/// #15271: a drilled hole (Ø5, 10 deep, 118° point) on a sheet with a flange was refused, "this
/// sheet machining cannot be preserved in its flat material". The sheet is 2.5 thick, so the
/// drill passes through it before its point and each hole takes π · 2.5² · 2.5 out of the panel
/// it is on, base or flange. Both holes are cut-outs of radius 2.5 in the flat pattern, the base
/// one where it was drilled, the flange one 7 mm up the panel at y = 5 − BA − 7, and the unfolded
/// sheet is its flat pattern (70 + BA) x 100 x 2.5 less the two holes.
#[test]
fn a_drilled_hole_with_a_point_cuts_a_folded_sheet_and_unfolds() {
    let ba = FRAC_PI_2 * (2.5 + 0.44 * 2.5);
    let mut s = Session::default();
    plate_with_flange(&mut s);
    let v0 = volume(&mut s);
    let drill = |position: [f64; 3]| json!({"type": "drilled", "depth": "10 mm", "diameter": "5 mm", "tip_angle": "118 deg", "position": position});
    run(&mut s, "solid.hole", drill([50.0, 30.0, 2.5]));
    let one = PI * 2.5 * 2.5 * 2.5;
    assert!((v0 - volume(&mut s) - one).abs() < 0.05, "{}", v0 - volume(&mut s));
    run(&mut s, "solid.hole", drill([30.0, 2.5, 12.0]));
    assert!((v0 - volume(&mut s) - 2.0 * one).abs() < 0.05, "{}", v0 - volume(&mut s));
    assert!(!contains(&s, [50.0, 30.0, 1.25]) && !contains(&s, [30.0, 1.25, 12.0]) && contains(&s, [34.0, 1.25, 12.0]));
    let f = flat(&mut s);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(2));
    for centre in [[50.0, 30.0], [30.0, 5.0 - ba - 7.0]] {
        assert!(has_round_cutout(&f, centre, 2.5), "{centre:?}: {}", f["cutouts"]);
    }
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - ((70.0 + ba) * 250.0 - 2.0 * one)).abs() < 0.05, "{}", volume(&mut s));
}

/// A hole drilled into a block under a sheet's panel 0.1 above it leaves the panel whole: the
/// panel is material over the hole's entry face nearer than 0.2, left out of the hole's tool
/// (#10695), so the tool holds its cylinder whole only up to the panel, and sheet metal reads no
/// hole through it. A 100 x 60 x 10 block, a 0.5 thick panel over it at z 10.1 … 10.6, and a Ø5
/// hole 5 deep at (50, 30) on the block's top; the run-on reaches 1.17 above the face (a
/// hundredth of the block's 117.0 across, √(100² + 60² + 10²)), past the panel. By hand: the block
/// loses π · 2.5² · 5 = 98.1748 mm³, 60000 → 59901.8252; the panel keeps its
/// 100 · 60 · 0.5 = 3000 mm³ and no hole.
#[test]
fn a_hole_under_a_sheet_panel_leaves_the_panel_whole() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Thin", "thickness": "0.5 mm", "bend_radius": "0.5 mm", "active": true}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10.1, "name": "Plate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Plate"}));
    let plate = s.model.state().surface_sheets[0].body.clone();
    run(&mut s, "solid.hole", json!({"position": [50, 30, 10], "diameter": 5, "depth": 5}));
    let block = body_volume(&mut s, "Block");
    assert!((block - (60000.0 - PI * 6.25 * 5.0)).abs() < 0.05, "{block}");
    let panel = body_volume(&mut s, &plate);
    assert!(rel(panel, 3000.0) < 1e-9, "{panel}");
    let state = s.model.state();
    assert!(state.surface_sheets[0].sheet.panels.iter().all(|p| p.region.holes.is_empty()), "the panel is drilled");
}

/// A hat bent from one contour (#11728), 40 deep, of 1.5 mm sheet (R 1.5, K 0.44): feet from x ±21.55
/// out to ±29 at z 0…1.5, walls 56 high, the top at z 56…57.5. The flat lays the five panels and four
/// bends end to end: the feet 4.45 long, the walls 51.5, the top 40.1, each bend (π/2)(R + K·T).
fn hat(s: &mut Session) {
    run(s, "sheet.manage_rules", json!({"name": "Al 1.5", "thickness": "1.5 mm", "bend_radius": "1.5 mm", "k_factor": "0.44", "active": true}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
    run(s, "sketch.line", json!({"points": [[-29, 0], [-21.55, 0], [-21.55, 56], [21.55, 56], [21.55, 0], [29, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(
        s,
        "sheet.flange",
        json!({"type": "contour", "sketch": "Profile", "curves": ["l1", "l2", "l3", "l4", "l5"], "distance": "40 mm", "flip": true, "body_name": "Hat"}),
    );
}

/// The hat's holes: a Ø22.4 bore and four M3 clearance holes (Ø3.4) in the top, and one M3 hole in
/// each foot at x ±`foot`, y 5.
fn hat_holes(s: &mut Session, foot: f64) {
    run(s, "solid.hole", json!({"position": [0, 0, 57.5], "diameter": 22.4, "targets": ["Hat"]}));
    for (x, y, z) in [(15.5, 15.5, 57.5), (-15.5, 15.5, 57.5), (15.5, -15.5, 57.5), (-15.5, -15.5, 57.5), (foot, 5.0, 1.5), (-foot, 5.0, 1.5)] {
        run(s, "solid.hole", json!({"position": [x, y, z], "clearance": "M3", "fit": "normal", "targets": ["Hat"]}));
    }
}

/// Unfold keeps the flat panel at `fixed` where it is: the hat's top (40.1 of flat), not its
/// largest panel (a wall, 51.5), lies flat at z 56…57.5, centred on x 0 as it was, and the
/// sheet folds back to the same hat. A point on no flat panel is refused.
#[test]
fn unfold_keeps_the_panel_at_fixed_where_it_is() {
    let mut s = Session::default();
    hat(&mut s);
    let (v0, b0) = (volume(&mut s), bbox(&mut s));
    run(&mut s, "sheet.unfold", json!({"fixed": [0, 0, 57.5]}));
    let b = bbox(&mut s);
    let n = |v: &Value, k: &str, i: usize| v[k][i].as_f64().unwrap_or(f64::NAN);
    assert!((n(&b, "min", 2) - 56.0).abs() < 1e-6 && (n(&b, "max", 2) - 57.5).abs() < 1e-6, "{b}");
    assert!((n(&b, "min", 0) + n(&b, "max", 0)).abs() < 1e-6 && n(&b, "max", 0) > 70.0, "{b}");
    assert!((n(&b, "min", 1) - n(&b0, "min", 1)).abs() < 1e-6 && (n(&b, "max", 1) - n(&b0, "max", 1)).abs() < 1e-6, "{b} vs {b0}");
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), v0) < 1e-9, "{} vs {v0}", volume(&mut s));
    let b1 = bbox(&mut s);
    assert!((0..3).all(|i| (n(&b1, "min", i) - n(&b0, "min", i)).abs() < 1e-6 && (n(&b1, "max", i) - n(&b0, "max", i)).abs() < 1e-6), "{b1} vs {b0}");
    let off = s.execute("sheet.unfold", &json!({"fixed": [0, 0, 80]}));
    assert!(off.is_err_and(|e| e.to_string().contains("no flat panel")), "a point off the sheet unfolds");
}

/// Holes in the end panels of a contour flange (#11728) land in its flat pattern like the holes in
/// the panels between. Inside a foot, an M3 clearance hole is a cut-out and a DXF CIRCLE. At x ±27.5
/// it is 1.5 from the foot's free edge at ±29, and its radius is 1.7: it breaks out 0.2 past the
/// edge, so the flat has it as a notch in its outline (DXF ARCs), not as a cut-out. Places are read
/// from the flat's corner: u along the unrolled profile from the left foot's end, v across from the
/// sketch plane at y 20 the way the flange was pushed (#6748: the flat is seen from the sheet's
/// surface), v = 20 - y. The feet holes, at y 5, lie at v 15.
#[test]
fn holes_in_a_contour_flanges_end_panels_are_cut_outs_or_notches_of_its_flat_pattern() {
    let (t, k, r) = (1.5, 0.44, 1.7);
    let ba = FRAC_PI_2 * (1.5 + k * t);
    let length = 2.0 * 4.45 + 2.0 * 51.5 + 40.1 + 4.0 * ba;
    // Where x = 0 of the top lies: past a foot, a wall and two bends, and the top's 20.05 to its middle.
    let mid = 4.45 + 51.5 + 2.0 * ba + 20.05;
    // What the flat's corner is, and a place (u, v) from it.
    let corner = |f: &Value| {
        let points = f["outline"].as_array().into_iter().flatten().flat_map(|l| l.as_array().into_iter().flatten());
        points.fold([f64::MAX, f64::MAX], |m, p| [m[0].min(p[0].as_f64().unwrap_or(f64::MAX)), m[1].min(p[1].as_f64().unwrap_or(f64::MAX))])
    };
    let at = |c: [f64; 2], u: f64, v: f64| [c[0] + u, c[1] + v];
    let top_holes = |c: [f64; 2]| {
        let mut holes = vec![(at(c, mid, 20.0), 11.2)];
        holes.extend([(15.5, 15.5), (-15.5, 15.5), (15.5, -15.5), (-15.5, -15.5)].map(|(x, y)| (at(c, mid + x, 20.0 + y), r)));
        holes
    };
    let circles = |s: &mut Session| -> Vec<(cad_values::Vec2, f64)> {
        let dxf = run(s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
        let geoms = solidcraft_io::read_dxf(&dxf).unwrap_or_default();
        geoms.into_iter().filter_map(|g| if let solidcraft_io::Geom2::Circle(c, radius) = g { Some((c, radius)) } else { None }).collect()
    };

    // The part alone: the flat's area times the thickness, plus (π/2)·T²·(½ − K) for each 40 of bend.
    let mut s = Session::default();
    hat(&mut s);
    let v0 = volume(&mut s);
    let want = t * length * 40.0 + 4.0 * FRAC_PI_2 * t * t * (0.5 - k) * 40.0;
    assert!(rel(v0, want) < 1e-9, "{v0} vs {want}");

    // Inside the feet (x ±26.8: 0.55 from the bends, 0.5 from the edges): seven cut-outs, seven circles.
    let mut inside = Session::default();
    hat(&mut inside);
    hat_holes(&mut inside, 26.8);
    let removed = t * PI * (11.2 * 11.2 + 6.0 * r * r);
    assert!((v0 - volume(&mut inside) - removed).abs() < 0.05, "{}", v0 - volume(&mut inside));
    let f = flat(&mut inside);
    let c = corner(&f);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(7), "{}", f["cutouts"]);
    let mut holes = top_holes(c);
    holes.extend([(at(c, 2.2, 15.0), r), (at(c, length - 2.2, 15.0), r)]);
    let drawn = circles(&mut inside);
    assert_eq!(drawn.len(), 7, "{drawn:?}");
    for (centre, radius) in holes {
        assert!(has_round_cutout(&f, centre, radius), "{centre:?}: {}", f["cutouts"]);
        assert!(drawn.iter().any(|(p, rr)| p.dist(cad_values::Vec2::new(centre[0], centre[1])) < 1e-5 && (rr - radius).abs() < 1e-5), "{centre:?}");
    }

    // The issue's feet holes, at x ±27.5: each cuts all of its circle but the segment past the edge.
    hat_holes(&mut s, 27.5);
    let past = r * r * (1.5 / r).det_acos() - 1.5 * (r * r - 1.5 * 1.5).sqrt();
    let removed = t * (PI * 11.2 * 11.2 + 4.0 * PI * r * r + 2.0 * (PI * r * r - past));
    let v1 = volume(&mut s);
    assert!((v0 - v1 - removed).abs() < 0.05, "{} vs {removed}", v0 - v1);
    let f = flat(&mut s);
    let size = &f["flat_size_mm"];
    assert!((size[0].as_f64().unwrap_or(f64::NAN) - length).abs() < 1e-6 && (size[1].as_f64().unwrap_or(f64::NAN) - 40.0).abs() < 1e-6, "{size}");
    let c = corner(&f);
    // Five cut-outs and five circles: the top's.
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(5), "{}", f["cutouts"]);
    let drawn = circles(&mut s);
    assert_eq!(drawn.len(), 5, "{drawn:?}");
    for (centre, radius) in top_holes(c) {
        assert!(has_round_cutout(&f, centre, radius), "{centre:?}: {}", f["cutouts"]);
        assert!(drawn.iter().any(|(p, rr)| p.dist(cad_values::Vec2::new(centre[0], centre[1])) < 1e-5 && (rr - radius).abs() < 1e-5), "{centre:?}");
    }
    // The feet holes are notches: the outline runs round their circles, and the DXF draws them as
    // arcs ending on the end edge, ±0.8 (√(1.7² − 1.5²)) either side of v 15.
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    let arcs: Vec<_> = solidcraft_io::read_dxf(&dxf)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|g| if let solidcraft_io::Geom2::Arc { c, a, b } = g { Some((c, a, b)) } else { None })
        .collect();
    let outline: Vec<[f64; 2]> = f["outline"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|l| l.as_array().into_iter().flatten())
        .map(|p| [p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN)])
        .collect();
    for (u, edge) in [(1.5, 0.0), (length - 1.5, length)] {
        let centre = at(c, u, 15.0);
        let centre = cad_values::Vec2::new(centre[0], centre[1]);
        let on_circle = outline.iter().filter(|p| (cad_values::Vec2::new(p[0], p[1]).dist(centre) - r).abs() < 1e-3).count();
        assert!(on_circle >= 3, "the outline does not run round the notch at u {u}: {on_circle} points");
        let notch: Vec<_> = arcs.iter().filter(|(ac, a, _)| ac.dist(centre) < 1e-5 && (a.dist(centre) - r).abs() < 1e-5).collect();
        let ends: Vec<cad_values::Vec2> = notch.iter().flat_map(|(_, a, b)| [*a, *b]).collect();
        for v in [15.0 - 0.8, 15.0 + 0.8] {
            let p = at(c, edge, v);
            assert!(ends.iter().any(|e| e.dist(cad_values::Vec2::new(p[0], p[1])) < 1e-5), "no notch arc ends at {p:?}: {notch:?}");
        }
    }

    // Unfolded, the sheet is its flat less the holes and the notches; refolded, the part again.
    run(&mut s, "sheet.unfold", json!({}));
    let unfolded = t * (length * 40.0 - PI * 11.2 * 11.2 - 4.0 * PI * r * r - 2.0 * (PI * r * r - past));
    assert!((volume(&mut s) - unfolded).abs() < 0.05, "{} vs {unfolded}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - v1).abs() < 0.05, "{} vs {v1}", volume(&mut s));

    // A cut that reaches a foot's bend (x 23.3…26.7, the bend ending at 24.55) runs on into the
    // bend (#6748: a sheet made from surfaces cuts across a bend, as
    // `a_hole_through_a_plate_that_runs_into_its_bend_is_cut_from_both` has it; the flat model
    // refused it). Its centre lies d = 0.45 into the foot from the tangent line: the foot loses its
    // circle less the cap past the tangent line, and the bend (inside radius R 1.5, the wall clear
    // of the drill at x 21.55…23.05) every fiber the drill meets: the fiber turned phi where
    // R sin phi <= s - d, s the drill's half chord.
    let mut bend = Session::default();
    hat(&mut bend);
    let hat_volume = |s: &Session| {
        let b = s.model.state().bodies.iter().find(|b| b.name == "Hat").map(|b| b.body.clone());
        b.and_then(|b| solidcraft_kernel::measure_mass(&b).ok()).map_or(f64::NAN, |m| m.volume)
    };
    let before = hat_volume(&bend);
    let size = bend.model.state().bodies.iter().find(|b| b.name == "Hat").map_or(f64::NAN, |b| b.body.size());
    run(&mut bend, "sketch.create", json!({"plane": "XY", "name": "Bend"}));
    run(&mut bend, "sketch.circle.center", json!({"center": [25, 5], "radius": r}));
    run(&mut bend, "sketch.finish", json!({}));
    run(&mut bend, "solid.extrude", json!({"sketch": "Bend", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    let (d, inside) = (25.0 - 24.55, 1.5);
    let cap = r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    let reach = (r * r - d * d).sqrt();
    let n = 20_000;
    let h = 2.0 * reach / f64::from(n);
    let fiber = |x: f64| (((r * r - x * x).max(0.0).sqrt() - d) / inside).clamp(0.0, 1.0).det_asin();
    let simpson = (1..n).map(|i| fiber(-reach + h * f64::from(i)) * if i % 2 == 1 { 4.0 } else { 2.0 }).sum::<f64>() + fiber(-reach) + fiber(reach);
    let in_bend = simpson * h / 3.0 * t * (2.0 * inside + t) / 2.0;
    let removed = (PI * r * r - cap) * t + in_bend;
    let got = before - hat_volume(&bend);
    // The bend's outline of the cut, the fibers' ends, has no exact form in the flat (an arcsine
    // of a root): it is a curve put through points of the cut's edges read within the shadow's sag
    // of their chords, max(size·10⁻⁴, 10⁻⁴) of the body before the cut. The metal it can be off
    // by is at most T × its length × that sag; its length is under 2·reach across plus twice
    // its reach along the zone, (R + K·T)·φmax.
    let sag = (size * 1e-4).max(1e-4);
    let along = (inside + k * t) * ((r - d) / inside).det_asin();
    let bound = t * (2.0 * reach + 2.0 * along) * sag;
    assert!((got - removed).abs() <= bound, "{got} vs {removed}, within {bound}");
}

/// On a folded sheet a counterbore is the same pocket around the same hole, on the base and on a
/// flange, and stays through unfold and refold.
#[test]
fn a_counterbore_on_a_folded_sheet_is_a_pocket_around_its_cut_out() {
    let ba = FRAC_PI_2 * (2.5 + 0.44 * 2.5);
    let mut s = Session::default();
    plate_with_flange(&mut s);
    let v0 = volume(&mut s);
    // Ø4 with Ø8 x 1 on the base: 22π mm³. Ø3 with Ø6 x 1 from the flange's inner face, 7 mm up
    // its panel: π · (1.5² · 2.5 + (3² − 1.5²) · 1) = 12.375π mm³.
    run(&mut s, "solid.hole", json!({"position": [80, 40, 2.5], "diameter": 4, "type": "counterbore", "cb_diameter": 8, "cb_depth": 1}));
    run(&mut s, "solid.hole", json!({"position": [30, 2.5, 12], "diameter": 3, "type": "counterbore", "cb_diameter": 6, "cb_depth": 1}));
    let removed = (22.0 + 12.375) * PI;
    assert!((v0 - volume(&mut s) - removed).abs() < 0.05, "{}", v0 - volume(&mut s));
    assert!(!contains(&s, [83.0, 40.0, 2.0]) && contains(&s, [83.0, 40.0, 1.0]) && !contains(&s, [80.0, 40.0, 1.0]));
    // The flange's pocket is in its inner face (y from 1.5 to 2.5), around the hole.
    assert!(!contains(&s, [32.0, 2.0, 12.0]) && contains(&s, [32.0, 1.0, 12.0]) && !contains(&s, [30.0, 1.0, 12.0]));
    let f = flat(&mut s);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(2));
    assert!(has_round_cutout(&f, [80.0, 40.0], 2.0) && has_round_cutout(&f, [30.0, 5.0 - ba - 7.0], 1.5), "{}", f["cutouts"]);
    assert_eq!(f["pockets"].as_array().map(Vec::len), Some(2));
    run(&mut s, "sheet.unfold", json!({}));
    assert!((volume(&mut s) - ((70.0 + ba) * 250.0 - removed)).abs() < 0.05, "{}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert!((v0 - volume(&mut s) - removed).abs() < 0.05, "{}", v0 - volume(&mut s));
}

/// The pocket's tool spans a cut-out inside it: extrude cuts of a pocket and of a hole in its
/// floor, in either order, rebuild on the base of a folded sheet, where the pocket's own wall
/// along the hole's used to make the cut fail.
#[test]
fn a_pocket_around_a_cut_out_rebuilds_on_a_folded_sheet() {
    for pocket_first in [true, false] {
        let mut s = Session::default();
        plate_with_flange(&mut s);
        let v0 = volume(&mut s);
        let cuts = [("Pocket", 6.0, 1.0), ("Bore", 3.0, 2.5)];
        for (name, diameter, depth) in if pocket_first { cuts } else { [cuts[1], cuts[0]] } {
            circle_sketch(&mut s, name, json!({"face": [50, 30, 2.5]}), [40.0, 30.0], diameter);
            run(&mut s, "solid.extrude", json!({"sketch": name, "distance": depth, "direction": "negative", "operation": "cut"}));
        }
        // π · (1.5² · 2.5 + (3² − 1.5²) · 1) = 12.375π mm³.
        assert!((v0 - volume(&mut s) - 12.375 * PI).abs() < 0.05, "{pocket_first}: {}", v0 - volume(&mut s));
        let f = flat(&mut s);
        assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1));
        assert_eq!(f["pockets"].as_array().map(Vec::len), Some(1));
        for command in ["sheet.unfold", "sheet.refold"] {
            run(&mut s, command, json!({}));
        }
        assert!((v0 - volume(&mut s) - 12.375 * PI).abs() < 0.05, "{pocket_first}: {}", v0 - volume(&mut s));
    }
}

/// Engraving a long channel leaves its corner rounds round. The channel (1200 long, 1 thick) has
/// 2 mm rounds where its legs end, and two 5.95 x 5 pockets 0.1 apart are cut 0.1 deep into a leg
/// halfway along. Their walls in one plane leave the second pocket to the exact planar fallback,
/// whose mesh (a thousandth of the body, 1.2 mm) is flat across a 2 mm round: taken for a plane,
/// the rounds came back flat chamfers beside a round hole, and without one the cut failed.
#[test]
fn engraving_a_long_channel_keeps_its_corner_rounds() {
    for hole in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Thin", "active": true, "thickness": "1 mm", "bend_radius": "1 mm", "k_factor": "0.44"}));
        // Along z, 20 wide, its legs 65 and 25 high from the web at y = 65.
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -600], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Profile"}));
        run(&mut s, "sketch.line", json!({"points": [[-10, 0], [-10, 65], [10, 65], [10, 40]], "ids": ["l1", "l2", "l3"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Profile", "curves": ["l1", "l2", "l3"], "distance": 1200}));
        // Each leg's free edge rounded at both ends: the corner outside a quarter circle, cut through.
        let legs = [(-10.0_f64, 0.0_f64), (10.0, 40.0)];
        for (k, (x, y)) in legs.iter().enumerate() {
            let name = format!("Rounds{k}");
            run(&mut s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 0, 1], "y_dir": [0, 1, 0]}, "name": name}));
            for end in [-600.0, 600.0_f64] {
                let c = end - 2.0 * end.signum();
                let far = end + 2.0 * end.signum();
                run(&mut s, "sketch.line", json!({"points": [[c, y], [c, y - 2.0], [far, y - 2.0], [far, y + 2.0], [end, y + 2.0]]}));
                run(&mut s, "sketch.arc.center_point", json!({"center": [c, y + 2.0], "start": [end, y + 2.0], "sweep": -90.0 * end.signum()}));
            }
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": name, "distance": 4, "direction": "symmetric", "operation": "cut"}));
        }
        if hole {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [-10, 0, 0], "x_dir": [0, 0, 1], "y_dir": [0, 1, 0]}, "name": "Hole"}));
            run(&mut s, "sketch.circle.center", json!({"center": [360, 57], "diameter": 4}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 4, "direction": "symmetric", "operation": "cut"}));
        }
        let v0 = volume(&mut s);
        // Into the outer face of the leg at x = -10 (its material from -10 to -9).
        run(&mut s, "sketch.create", json!({"plane": {"origin": [-10, 0, 0], "x_dir": [0, 0, 1], "y_dir": [0, 1, 0]}, "name": "Label"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-6, 30], "p1": [-0.05, 35]}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0.05, 30], "p1": [6, 35]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Label", "distance": 0.1, "direction": "negative", "operation": "cut"}));
        // 2 x 5.95 x 5 x 0.1.
        let removed = v0 - volume(&mut s);
        assert!((removed - 5.95).abs() < 1e-3, "hole {hole}: removed {removed}");
        // A point on each round, halfway through the leg: 2 - 2 cos 45 deg in from both edges.
        let d = 2.0 - std::f64::consts::SQRT_2;
        let faces: Vec<[f64; 3]> =
            legs.iter().flat_map(|(x, y)| [-600.0, 600.0_f64].map(|end| [x + 0.5 * -x.signum(), y + d, end - d * end.signum()])).collect();
        let radii = run(&mut s, "inspect.minimum_radius", json!({"faces": faces}));
        let items = radii["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        for item in items {
            assert!(item["min_radius"].as_f64().is_some_and(|r| (r - 2.0).abs() < 1e-6), "hole {hole}: {item}");
        }
    }
}

/// A fold whose stored `fixed` point ends up off the sheet after a parameter change keeps working:
/// the point still says which side stays (#370). Only a new pick off the sheet is refused (#263).
#[test]
fn fold_keeps_working_when_a_parameter_moves_the_sheet_off_its_fixed_point() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "100 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
    run(&mut s, "sheet.fold", json!({"points": [[40, 0, 2.5], [40, 60, 2.5]], "fixed": [90, 30, 2.5], "name": "Fold1"}));
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "80 mm"}));
    let fold = run(&mut s, "timeline.inspect", json!({"feature": "Fold1"}));
    assert!(fold["error"].is_null(), "the fold fails after the width change: {}", fold["error"]);
    // The +x side (where the point is) stays flat out to the new width; the -x side stands up.
    let bb = &run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"];
    assert!((bb["max"][0].as_f64().unwrap_or(0.0) - 80.0).abs() < 1e-6, "{bb}");
    assert!(bb["max"][2].as_f64().unwrap_or(0.0) > 30.0, "{bb}");
}

/// `fixed` 20 mm above a 2.5 mm sheet touches no material: refuse it or say so, like a point in a
/// cut-out (#371).
#[test]
fn fold_fixed_point_above_the_sheet_is_not_silently_accepted() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    match s.execute("sheet.fold", &json!({"points": [[40, 0, 2.5], [40, 60, 2.5]], "fixed": [90, 30, 20]})) {
        Err(e) => assert!(e.to_string().contains("fixed"), "{e}"),
        Ok(r) => {
            let warned = ["warning", "warnings"].iter().any(|k| r.get(*k).is_some_and(|w| w.to_string().contains("fixed")));
            assert!(warned, "fixed [90, 30, 20] is 17.5 mm above the sheet, yet the fold succeeded silently: {r}");
        }
    }
}

/// A 120 x 90 tray in 2 mm aluminium (R 1, K 0.5): four 38.6 mm flanges at `deg` in one feature.
fn alu_tray(s: &mut Session, deg: f64, rule: Value) {
    let mut r = json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    if let (Some(r), Some(extra)) = (r.as_object_mut(), rule.as_object()) {
        r.extend(extra.clone());
    }
    run(s, "sheet.manage_rules", r);
    base(s, 120.0, 90.0);
    run(s, "sheet.flange", json!({"edges": [[60, 0, 2], [120, 45, 2], [60, 90, 2], [0, 45, 2]], "height": 38.6, "angle": format!("{deg} deg")}));
}

#[test]
fn closed_corners_reach_the_flat_pattern_and_the_dxf() {
    use std::f64::consts::SQRT_2;
    // 60° and 105° are angles whose flat pattern was lost to a rounding slip in the planar arrangement.
    for deg in [60.0f64, 72.0, 90.0, 105.0] {
        let mut s = Session::default();
        alu_tray(&mut s, deg, json!({}));
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{deg}: {:?}", s.model.results);
        // The end of the flange on y = 0 at the corner at the origin, by hand (see the doc tests):
        // x(w) = g/√2 + T·sinθ − w·cosθ at flat y = s0 − BA − (w − s0), for w = s0 and w = 38.6.
        let th = deg.to_radians();
        let (s0, ba) = (3.0 * (th / 2.0).det_tan(), th * 2.0);
        let x_end = |w: f64| 0.5 / SQRT_2 + 2.0 * th.det_sin() - w * th.det_cos();
        let f = flat(&mut s);
        let outline: Vec<(f64, f64)> = f["outline"][0]
            .as_array()
            .map(|l| l.iter().map(|p| (p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN))).collect())
            .unwrap_or_default();
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{deg}: {f}");
        for (x, y) in [(x_end(s0), s0 - ba), (x_end(38.6), s0 - ba - (38.6 - s0))] {
            assert!(outline.iter().any(|p| (p.0 - x).abs() < 1e-6 && (p.1 - y).abs() < 1e-6), "{deg}: ({x}, {y}) not in {outline:?}");
        }
        // The folded part holds the flat pattern's material (K = 0.5 keeps the volume).
        let n = outline.len();
        let area = (0..n).map(|i| outline[i].0 * outline[(i + 1) % n].1 - outline[(i + 1) % n].0 * outline[i].1).sum::<f64>().abs() / 2.0;
        let v = volume(&mut s);
        assert!((v - area * 2.0).abs() < 1e-3 * v, "{deg}: {v} vs {}", area * 2.0);
        // The DXF: the closed outline in straight lines, four bend lines.
        let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
        assert_eq!(dxf_count(&dxf, |shape| matches!(shape, DxfShape::Line(..))), n + 4, "{deg}: {n} outline points");
        // Unfold and refold keep it.
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - v).abs() < 1e-6 * v, "{deg}");
        // A cut made folded still goes through with the corners closed: a Ø20 hole in the base.
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center": [60, 45], "diameter": 20}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 10, "operation": "cut", "through_all": true}));
        let want = PI * 100.0 * 2.0;
        assert!((v - volume(&mut s) - want).abs() < 1e-3 * want, "{deg}: {v} - {} vs {want}", volume(&mut s));
        assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1), "{deg}");
    }
}

#[test]
fn corner_reliefs_of_the_rule_reach_the_part_the_flat_pattern_and_the_dxf() {
    use cad_values::Vec2;
    // The tray at 72°: its bends' zones, BA = 2θ wide from the tangent lines s0 = 3·tan 36° in from
    // the sheet's edges, cross with their center lines c = s0 − BA/2 in, where each corner's relief
    // is centered. A relief 8 mm across takes what [`corner_relief_takes`] finds of the base, the two
    // zones and the two flanges there.
    let th = 72f64.to_radians();
    let (s0, ba) = (3.0 * (th / 2.0).det_tan(), th * 2.0);
    let c = s0 - ba / 2.0;
    let corners = [(c, c), (120.0 - c, c), (120.0 - c, 90.0 - c), (c, 90.0 - c)];
    let export = |s: &mut Session| run(s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    let mut notch = Session::default();
    alu_tray(&mut notch, 72.0, json!({"corner_relief": "8 mm"}));
    let v0 = volume(&mut notch);
    assert_eq!(dxf_count(&export(&mut notch), |shape| matches!(shape, DxfShape::Arc { .. })), 0);
    run(&mut notch, "sheet.unfold", json!({}));
    let flat0 = volume(&mut notch);
    for (shape, round) in [("round", true), ("rectangular", false)] {
        let mut s = Session::default();
        alu_tray(&mut s, 72.0, json!({"corner_relief_shape": shape, "corner_relief": "8 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{shape}: {:?}", s.model.results);
        let listed = run(&mut s, "sheet.rules", json!({}));
        assert_eq!(listed["rules"][0]["rule"]["corner_relief_shape"], shape);
        assert_eq!(listed["rules"][0]["values"]["corner_relief_shape"], shape);
        // The folded part loses what the flat pattern loses (K = 0.5 keeps the volume of a bend).
        let (v, want) = (volume(&mut s), 4.0 * corner_relief_takes(72.0, round, 8.0) * 2.0);
        assert!((v0 - v - want).abs() < 0.01, "{shape}: {v0} - {v} vs {want}");
        // The bend table: each bend's center line stops at the reliefs, 4 past the zones' crossings.
        let f = flat(&mut s);
        let lengths: Vec<f64> =
            f["bends"].as_array().map(|b| b.iter().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect()).unwrap_or_default();
        for (got, edge) in lengths.iter().zip([120.0, 90.0, 120.0, 90.0]) {
            assert!(lengths.len() == 4 && (got - (edge - 2.0 * c - 8.0)).abs() < 1e-6, "{shape}: {lengths:?}");
        }
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{shape}");
        // The DXF: the round reliefs are circles of radius 4 about the four crossings, the square ones
        // lines.
        let dxf = export(&mut s);
        let arcs = relief_drawing(&mut s).0;
        if round {
            assert_eq!(arcs.len(), 4, "{arcs:?}");
            for (x, y) in corners {
                assert!(arcs.iter().any(|(c, r)| c.dist(Vec2::new(x, y)) < 1e-6 && (r - 4.0).abs() < 1e-6), "({x}, {y}): {arcs:?}");
            }
        } else {
            let corner = Vec2::new(c + 4.0, c + 4.0);
            let read = solidcraft_io::read_dxf(&dxf).unwrap_or_default();
            let at_corner =
                |g: &solidcraft_io::Geom2| matches!(g, solidcraft_io::Geom2::Line(a, b) if a.dist(corner) < 1e-6 || b.dist(corner) < 1e-6);
            assert!(arcs.is_empty() && read.iter().any(at_corner), "{arcs:?}");
        }
        // Unfold and refold keep it, and a cut made folded still goes through: a Ø20 hole in the base.
        run(&mut s, "sheet.unfold", json!({}));
        assert!((flat0 - volume(&mut s) - want).abs() < 0.01, "{shape}: unfolded {flat0} - {} vs {want}", volume(&mut s));
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - v).abs() < 1e-6 * v, "{shape}");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center": [60, 45], "diameter": 20}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 10, "operation": "cut", "through_all": true}));
        assert!((v - volume(&mut s) - PI * 100.0 * 2.0).abs() < 0.5, "{shape}: {v} - {}", volume(&mut s));
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((volume(&mut reopened) - volume(&mut s)).abs() < 1e-6, "{shape}");
    }
}

/// The height of the rhombus of [`rhombus_sheet`]: 90 · sin 60°.
const RHOMBUS_Y: f64 = 77.9422863406;
/// Half of it, where the picks on the slanted sides lie.
const RHOMBUS_Y_HALF: f64 = 38.9711431703;

/// A base flange on a rhombus whose corners are 60° and 120°, with a flange on each of its
/// four edges: the two flanges of a corner meet there, and their bends stop short of it.
fn rhombus_sheet(s: &mut Session, rule: Value) {
    let mut r = json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    if let (Some(r), Some(extra)) = (r.as_object_mut(), rule.as_object()) {
        r.extend(extra.clone());
    }
    run(s, "sheet.manage_rules", r);
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [120, 0], [165, RHOMBUS_Y], [45, RHOMBUS_Y]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base"}));
    run(
        s,
        "sheet.flange",
        json!({"edges": [[60, 0, 2], [142.5, RHOMBUS_Y_HALF, 2], [105, RHOMBUS_Y, 2], [22.5, RHOMBUS_Y_HALF, 2]], "height": 38.6, "angle": "90 deg"}),
    );
}

/// The corner of the trimmed base at the corner `c` of the base, whose edges leave it in the
/// directions `dirs`: the two bend lines, each `s0` in from its edge, meet there.
fn trimmed_corner(c: (f64, f64), dirs: [(f64, f64); 2], s0: f64) -> (f64, f64) {
    let (d0, d1) = (dirs[0], dirs[1]);
    let alpha = (d0.0 * d1.1 - d0.1 * d1.0).det_atan2(d0.0 * d1.0 + d0.1 * d1.1).abs();
    let (bx, by) = (d0.0 + d1.0, d0.1 + d1.1);
    let k = s0 / (alpha / 2.0).det_sin() / (bx * bx + by * by).sqrt();
    (c.0 + bx * k, c.1 + by * k)
}

/// What a corner relief 8 mm across takes from the flat at a corner of [`rhombus_sheet`] whose
/// edges meet at `deg`, by hand, from the relief's definition (`solidcraft_feature_sheet_metal::Corner`): it
/// is centered where the two bends' zones' center lines cross, and cut from every piece of the
/// flat it reaches, none of them first. Measured in from each edge, and along each edge from the
/// corner (T 2, R 1, K 0.5, gap g 0.5, the flanges at 90°, α = `deg`), the flat round the corner
/// is: the base, past both bends' tangent lines, s0 = (R + T)·tan 45° = 3 in; each bend's zone,
/// BA = (π/2)·(R + K·T) = π wide outside its tangent line (3 − π to 3 in), from where the two
/// tangent lines cross, 3·cot(α/2) along, on (the notch ends it square there); and each flange,
/// past its zone, from where the mitre between the two walls lets its metal start on: its inner
/// face's corner g/2 off the plane halving the corner, T·cot(α/2) + (g/2) / sin(α/2) along. The
/// relief's center lies c = 3 − π/2 in from both edges, c·cot(α/2) along each, so the tangent
/// lines and the zones' outer edges lie q = π/2 either side of it across each bend, and each
/// flange starts e = (T − c)·cot(α/2) + (g/2) / sin(α/2) along past it.
///
/// Round, of radius ρ = 4, with F(x) = ∫₀ˣ √(ρ² − u²) du = (x·√(ρ² − x²) + ρ²·asin(x/ρ)) / 2, it
/// takes: of the base, the wedge at the tangent lines' crossing, p = q / sin(α/2) past the center
/// on the bisector, whose sides leave the circle x* = q·sin(α/2) + cos(α/2)·√(ρ² − q²) along the
/// bisector, (x* − p)²·tan(α/2) + 2·(F(ρ) − F(x*)); of each zone, across it from −q to q, from
/// q·cot(α/2) along to the circle, 2·F(q) − 2·q²·cot(α/2); of each flange, from q out to the
/// circle, from e along to the circle, F(y) − F(q) − e·(y − q), y = √(ρ² − e²). (At 60°, 90° and
/// 120° the wedge's tip and the zones' and flanges' corners all lie inside the circle.)
///
/// Rectangular, its sides run along the two bends ρ either side of its center. In offsets from
/// the two edges (o1, o2), taken from the center's, it is the square |o1|, |o2| ≤ ρ, and an area
/// there is sin α times its area in the flat. It takes: of the base, o1, o2 ≥ q, (ρ − q)²; of each
/// zone, −q ≤ o1 ≤ q and, past the notch's end, o2 ≥ q + (q − o1)·cos α, 2q·(ρ − q) − 2q²·cos α;
/// of each flange, o1 ≤ −q and, past its end, o2 ≥ e·sin α − o1·cos α,
/// (ρ − q)·(ρ − e·sin α) + cos α·(q² − ρ²) / 2. (At 60°, 90° and 120° each of those ends lies
/// inside the square all across its band.)
///
/// At 90° both are what [`corner_relief_takes`] sums of the same pieces in strips.
fn rhombus_relief_takes(deg: f64, round: bool) -> f64 {
    let (h, t, g, rho) = ((deg / 2.0).to_radians(), 2.0, 0.5, 4.0);
    let (c, q) = (3.0 - PI / 2.0, PI / 2.0);
    let e = (t - c) / h.det_tan() + g / 2.0 / h.det_sin();
    if round {
        let f = |x: f64| (x * (rho * rho - x * x).sqrt() + rho * rho * (x / rho).det_asin()) / 2.0;
        let (p, x) = (q / h.det_sin(), q * h.det_sin() + h.det_cos() * (rho * rho - q * q).sqrt());
        let base = (x - p).det_powi(2) * h.det_tan() + 2.0 * (f(rho) - f(x));
        let zone = 2.0 * f(q) - 2.0 * q * q / h.det_tan();
        let y = (rho * rho - e * e).sqrt();
        let flange = f(y) - f(q) - e * (y - q);
        base + 2.0 * (zone + flange)
    } else {
        let (sin, cos) = (2.0 * h).det_sin_cos();
        let base = (rho - q).det_powi(2);
        let zone = 2.0 * q * (rho - q) - 2.0 * q * q * cos;
        let flange = (rho - q) * (rho - e * sin) + cos * (q * q - rho * rho) / 2.0;
        (base + 2.0 * (zone + flange)) / sin
    }
}

/// The corner reliefs at corners that are not square: a 60° and a 120° one, each of the four
/// shapes. A round or a rectangular relief is centered where the corner's zones' center lines
/// cross and cut from every piece of the flat it reaches, the bends end where their tangent lines
/// cross (the notch), and the flat pattern and the DXF keep one clean loop.
#[test]
fn corner_reliefs_at_non_orthogonal_corners_reach_the_flat_pattern_and_the_dxf() {
    // Where each corner's bend zones' center lines cross, c = 3 − π/2 in from both its edges (the
    // tangent lines 3 in, the zones π wide outside them), where its relief is centered: on the
    // bisector, c / sin 30° from the corners at 60° and c / sin 60° from those at 120°. With the
    // directions their edges leave in.
    let c = 3.0 - PI / 2.0;
    let u = (0.5, RHOMBUS_Y / 90.0);
    let corners = [
        (trimmed_corner((0.0, 0.0), [(1.0, 0.0), u], c), [(1.0, 0.0), u]),
        (trimmed_corner((120.0, 0.0), [(-1.0, 0.0), u], c), [(-1.0, 0.0), u]),
        (trimmed_corner((165.0, RHOMBUS_Y), [(-u.0, -u.1), (-1.0, 0.0)], c), [(-u.0, -u.1), (-1.0, 0.0)]),
        (trimmed_corner((45.0, RHOMBUS_Y), [(1.0, 0.0), (-u.0, -u.1)], c), [(1.0, 0.0), (-u.0, -u.1)]),
    ];
    // The flat's area exactly, its arcs as arcs (the outline `sheet.flat_pattern` lists is chords
    // 1e-3 off them).
    let exact_area = |s: &Session| -> f64 { s.model.state().surface_sheets.iter().flat_map(|k| k.shown().regions).map(|r| r.area()).sum() };
    let mut notch = Session::default();
    rhombus_sheet(&mut notch, json!({}));
    assert!(no_errors_or_warnings(&notch), "{:?}", notch.model.results);
    let (area0, exact0) = (flat_area(&flat(&mut notch)), exact_area(&notch));
    for shape in ["notch", "round", "rectangular", "tear"] {
        let mut s = Session::default();
        rhombus_sheet(&mut s, json!({"corner_relief_shape": shape, "corner_relief": "8 mm"}));
        assert!(no_errors_or_warnings(&s), "{shape}: {:?}", s.model.results);
        // The flat pattern is one loop with no cut-outs.
        let f = flat(&mut s);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{shape}: {f}");
        assert_eq!(f["cutouts"], json!([]), "{shape}: {f}");
        // No hairline edges in it: no degenerate face.
        let shortest = f["outline"][0].as_array().map(|l| {
            l.windows(2)
                .map(|w| {
                    let (x, y) = (
                        w[1][0].as_f64().unwrap_or(f64::NAN) - w[0][0].as_f64().unwrap_or(f64::NAN),
                        w[1][1].as_f64().unwrap_or(f64::NAN) - w[0][1].as_f64().unwrap_or(f64::NAN),
                    );
                    (x * x + y * y).sqrt()
                })
                .fold(f64::MAX, f64::min)
        });
        assert!(shortest.is_some_and(|d| d > 1e-3), "{shape}: the shortest edge of the flat pattern is {shortest:?}");
        // The folded part holds the flat pattern's material (K = 0.5 keeps the volume).
        let (v, area) = (volume(&mut s), flat_area(&f));
        assert!((v - area * 2.0).abs() < 1e-3 * v, "{shape}: {v} vs {}", area * 2.0);
        // The DXF: the relief at each of the four corners.
        let (arcs, ends) = relief_drawing(&mut s);
        match shape {
            "round" => {
                // A round about each corner, of radius 4.
                assert_eq!(arcs.len(), 4, "{shape}: {arcs:?}");
                for (c, _) in corners {
                    assert!(
                        arcs.iter().any(|(a, r)| (a.x - c.0).abs() < 1e-6 && (a.y - c.1).abs() < 1e-6 && (r - 4.0).abs() < 1e-6),
                        "{shape}: {arcs:?}"
                    );
                }
                // What the four take of the flat, by hand (see [`rhombus_relief_takes`]): two
                // corners at 60° and two at 120°, 2 x 13.7377974357 + 2 x 34.6304129929 =
                // 96.7364208573. (Main's relief was centered on the corner of the trimmed base, π/2
                // further in, and took a sector of the base and 4 of each bend's zone, never a
                // flange: 48π = 150.796. This one is the develop crate's, centered on the zones'
                // center lines and cut from every piece it reaches.) At a square corner it is what
                // [`corner_relief_takes`] sums in strips 8/200000 wide, to their width times the
                // three steps the sum takes there, each at most 8 across: 1e-3.
                assert!((rhombus_relief_takes(90.0, true) - corner_relief_takes(90.0, true, 8.0)).abs() < 1e-3);
                let want = 2.0 * rhombus_relief_takes(60.0, true) + 2.0 * rhombus_relief_takes(120.0, true);
                assert!((want - 96.7364208573).abs() < 1e-9, "{want}");
                let took = exact0 - exact_area(&s);
                assert!((took - want).abs() < 1e-6 * want, "{shape}: {took} vs {want}");
            }
            "rectangular" => {
                // A parallelogram at each crossing, its sides along the two bends 4 from it: its
                // corner toward the base lies (d1 + d2)·4 / sin α from the crossing, α the corner's
                // angle.
                assert!(arcs.is_empty(), "{shape}: {arcs:?}");
                for (c, [d1, d2]) in corners {
                    let sin = (d1.0 * d2.1 - d1.1 * d2.0).abs();
                    let x = (c.0 + (d1.0 + d2.0) * 4.0 / sin, c.1 + (d1.1 + d2.1) * 4.0 / sin);
                    assert!(ends.iter().any(|p| (p.x - x.0).abs() < 1e-6 && (p.y - x.1).abs() < 1e-6), "{shape}: no relief at {c:?}: {ends:?}");
                }
                // What the four take of the flat, by hand (see [`rhombus_relief_takes`]): 2 x
                // 26.1345697907 + 2 x 57.3859793975 = 167.0410983764. (Main's was a kite square to
                // the edges at the corner of the trimmed base, and 4 of each bend's zone:
                // 32·(tan 30° + tan 60°) + 32π = 174.4318.) At a square corner it is what
                // [`corner_relief_takes`] sums in strips, as for the round one.
                assert!((rhombus_relief_takes(90.0, false) - corner_relief_takes(90.0, false, 8.0)).abs() < 1e-3);
                let want = 2.0 * rhombus_relief_takes(60.0, false) + 2.0 * rhombus_relief_takes(120.0, false);
                assert!((want - 167.0410983764).abs() < 1e-9, "{want}");
                let took = exact0 - exact_area(&s);
                assert!((took - want).abs() < 1e-6 * want, "{shape}: {took} vs {want}");
            }
            "tear" => {
                // The tear cuts the bend ends, not the base: no arc, and the base keeps its corners.
                assert!(arcs.is_empty(), "{shape}: {arcs:?}");
                assert!(area > area0, "{shape}: the tear takes nothing out of the base");
            }
            _ => {
                // The notch cuts nothing.
                assert!(arcs.is_empty(), "{shape}: {arcs:?}");
                assert!((area - area0).abs() < 1e-6, "{shape}: {area} vs {area0}");
            }
        }
        // Unfolding and refolding keep it.
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - v).abs() < 1e-6 * v, "{shape}");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((volume(&mut reopened) - v).abs() < 1e-6 * v, "{shape}");
    }
}

#[test]
fn a_tear_of_the_rule_reaches_the_part_the_flat_pattern_and_the_dxf() {
    use std::f64::consts::SQRT_2;
    // The tray at 90° and 72° (see the doc tests): its bends meet at (s0, s0), s0 = 3·tan(θ/2), and
    // are BA = 2θ wide in the flat. The flange on y = 0 is closed to x_end(w) = g/√2 + T·sinθ − w·cosθ.
    // Torn, its bend's end runs from (s0, s0) to (x_end(s0), s0 − BA), where the flange's end starts,
    // grow = s0 − x_end(s0) = sinθ − 0.5/√2 back past the corner, tight against the walls' mitre
    // (see [`tear_gives`]), instead of square across the bend and back along the flange's edge (the
    // notch's step).
    for deg in [90.0f64, 72.0] {
        let th = deg.to_radians();
        let (s0, ba) = (3.0 * (th / 2.0).det_tan(), th * 2.0);
        let x_end = |w: f64| 0.5 / SQRT_2 + 2.0 * th.det_sin() - w * th.det_cos();
        let grow = s0 - x_end(s0);
        assert!((grow - (th.det_sin() - 0.5 / SQRT_2)).abs() < 1e-12);
        let points = |f: &Value| -> Vec<(f64, f64)> {
            let line = f["outline"][0].as_array();
            line.map(|l| l.iter().map(|p| (p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN))).collect()).unwrap_or_default()
        };
        let mut notch = Session::default();
        alu_tray(&mut notch, deg, json!({}));
        let (v0, stepped) = (volume(&mut notch), points(&flat(&mut notch)));
        run(&mut notch, "sheet.unfold", json!({}));
        let flat0 = volume(&mut notch);
        let mut s = Session::default();
        alu_tray(&mut s, deg, json!({"corner_relief_shape": "tear"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{deg}: {:?}", s.model.results);
        let listed = run(&mut s, "sheet.rules", json!({}));
        assert_eq!(listed["rules"][0]["rule"]["corner_relief_shape"], "tear");
        assert_eq!(listed["rules"][0]["values"]["corner_relief_shape"], "tear");
        // The flat pattern, at the corner at the origin: the flange's end, the cut, the corner of the
        // bends, and the same on the flange on x = 0. The step is gone.
        let f = flat(&mut s);
        let outline = points(&f);
        let at = |pts: &[(f64, f64)], x: f64, y: f64| pts.iter().any(|p| (p.0 - x).abs() < 1e-6 && (p.1 - y).abs() < 1e-6);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{deg}: {f}");
        for (x, y) in [(x_end(38.6), s0 - ba - (38.6 - s0)), (x_end(s0), s0 - ba), (s0, s0)] {
            assert!(at(&outline, x, y) && at(&outline, y, x), "{deg}: ({x}, {y}) not in {outline:?}");
        }
        assert!(at(&stepped, s0, s0 - ba) && !at(&outline, s0, s0 - ba) && !at(&outline, s0 - ba, s0), "{deg}");
        // The bend table: every centre line runs between the middles of its bend's two ends.
        let lengths: Vec<f64> =
            f["bends"].as_array().map(|b| b.iter().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect()).unwrap_or_default();
        for (got, edge) in lengths.iter().zip([120.0, 90.0, 120.0, 90.0]) {
            assert!(lengths.len() == 4 && (got - (edge - 2.0 * s0 + grow)).abs() < 1e-6, "{deg}: {lengths:?}");
        }
        // The folded part gains what the flat pattern gains at each of the eight bend ends (K = 0.5
        // keeps the volume of a bend).
        let (v, want) = (volume(&mut s), 8.0 * tear_gives(deg) * 2.0);
        assert!((v - v0 - want).abs() < 0.02, "{deg}: {v} - {v0} vs {want}");
        // The DXF: the outline's twelve lines (each flange's far edge and two sides), the eight tears
        // in splines, and four bend lines.
        let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
        assert_eq!(dxf.matches("0\nLINE\n").count(), 12 + 4, "{deg}");
        assert!(dxf.matches("0\nSPLINE\n").count() >= 8, "{deg}");
        let cut_end = cad_values::Vec2::new(x_end(s0), s0 - ba);
        let read = solidcraft_io::read_dxf(&dxf).unwrap_or_default();
        let at_cut_end = |g: &solidcraft_io::Geom2| matches!(g, solidcraft_io::Geom2::Line(a, b) if a.dist(cut_end) < 1e-6 || b.dist(cut_end) < 1e-6);
        assert!(read.iter().any(at_cut_end), "{deg}");
        // Unfold and refold keep it, and a cut made folded still goes through: a Ø20 hole in the base.
        run(&mut s, "sheet.unfold", json!({}));
        assert!((volume(&mut s) - flat0 - want).abs() < 0.02, "{deg}: unfolded {} - {flat0} vs {want}", volume(&mut s));
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - v).abs() < 1e-6 * v, "{deg}");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center": [60, 45], "diameter": 20}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 10, "operation": "cut", "through_all": true}));
        assert!((v - volume(&mut s) - PI * 100.0 * 2.0).abs() < 0.5, "{deg}: {v} - {}", volume(&mut s));
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((volume(&mut reopened) - volume(&mut s)).abs() < 1e-6, "{deg}");
    }
}

#[test]
fn the_corner_relief_shape_is_a_rule_setting_checked_and_undone() {
    let mut s = Session::default();
    alu_tray(&mut s, 72.0, json!({}));
    let shape = |s: &mut Session| run(s, "sheet.rules", json!({}))["rules"][0]["rule"]["corner_relief_shape"].clone();
    let v0 = volume(&mut s);
    assert_eq!(shape(&mut s), "notch");
    // Only the four names are shapes; a refused one changes nothing.
    for wrong in [json!("star"), json!("square"), json!(""), json!(2)] {
        let e = s.execute("sheet.manage_rules", &json!({"name": "AL2", "corner_relief_shape": wrong})).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains("`corner_relief_shape` must be notch, round, rectangular or tear"), "{e}");
    }
    assert!(shape(&mut s) == "notch" && volume(&mut s) == v0);
    // Changing the rule changes the parts made with it; other settings leave the shape alone.
    let r = run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "corner_relief_shape": "Round"}));
    assert_eq!((&r["rule"]["corner_relief_shape"], &r["values"]["corner_relief_shape"]), (&json!("round"), &json!("round")));
    let round = volume(&mut s);
    assert!(round < v0 - 200.0, "{v0} -> {round}");
    run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "hem_gap": "0.02 mm"}));
    assert!(shape(&mut s) == "round" && volume(&mut s) == round);
    run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "corner_relief_shape": null, "corner_relief": "6 mm"}));
    assert!(shape(&mut s) == "round" && volume(&mut s) > round);
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(shape(&mut s) == "notch" && volume(&mut s) == v0);
    // A relief longer than the bends is left out and reported on the flange; the part is the notched one.
    run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "corner_relief_shape": "rectangular", "corner_relief": "200 mm"}));
    let w = s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();
    assert_eq!(w.matches("no corner relief at (").count(), 4, "{w}");
    assert!(w.contains("would take a whole bend away") && volume(&mut s) == v0, "{w}");
}

/// A 120 x 90 base in 2 mm aluminium (R 1, K 0.5, gap 0.5; `rule` adds to its settings) with two edge
/// flange features, 20 high at 90°: `near` on the bottom and left edges, which meet at the corner at
/// the origin, and `far` on the top and right edges, which meet at the corner at (120, 90). The two
/// objects hold what each feature is given besides its edges.
fn two_flange_groups(rule: Value, near: Value, far: Value) -> Session {
    let mut s = Session::default();
    let mut r = json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    if let (Some(r), Some(extra)) = (r.as_object_mut(), rule.as_object()) {
        r.extend(extra.clone());
    }
    run(&mut s, "sheet.manage_rules", r);
    base(&mut s, 120.0, 90.0);
    for (edges, own) in [(json!([[60, 0, 2], [0, 45, 2]]), near), (json!([[60, 90, 2], [120, 45, 2]]), far)] {
        let mut p = json!({"edges": edges, "height": 20, "angle": "90 deg"});
        if let (Some(p), Some(own)) = (p.as_object_mut(), own.as_object()) {
            p.extend(own.clone());
        }
        run(&mut s, "sheet.flange", p);
    }
    s
}

/// What the DXF of the flat pattern draws of the corner reliefs: the arcs (centre, radius) and the
/// lines' end points.
fn relief_drawing(s: &mut Session) -> (Vec<(cad_values::Vec2, f64)>, Vec<cad_values::Vec2>) {
    let dxf = run(s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    let read = solidcraft_io::read_dxf(&dxf).unwrap_or_default();
    // Each circle once, however many arcs the pieces it cuts across leave of it (an edge of the
    // flat is an edge of the folded sheet).
    let mut arcs: Vec<(cad_values::Vec2, f64)> = Vec::new();
    for g in &read {
        if let solidcraft_io::Geom2::Arc { c, a, .. } = g {
            let r = a.dist(*c);
            if !arcs.iter().any(|(k, q)| k.dist(*c) < 1e-6 && (q - r).abs() < 1e-6) {
                arcs.push((*c, r));
            }
        }
    }
    let ends = read.iter().flat_map(|g| if let solidcraft_io::Geom2::Line(a, b) = g { vec![*a, *b] } else { Vec::new() }).collect();
    (arcs, ends)
}

/// What a corner relief `d` across takes from the flat at a corner of a 120 x 90 base whose two
/// flanges stand at `deg` (2 mm, R 1, K 0.5, gap g 0.5; taller than the relief reaches), by hand
/// (see [`corner_relief_takes_with`]).
fn corner_relief_takes(deg: f64, round: bool, d: f64) -> f64 {
    corner_relief_takes_with((2.0, 1.0, 0.5, 0.5), deg, round, d)
}

/// What a corner relief `d` across takes from the flat at a square corner of a base whose two
/// flanges stand at `deg`, inside, under a rule of thickness T, inside radius R, K-factor K and
/// gap g, taller than the relief reaches, by hand.
/// In the flat there the base lies past both bends' tangent lines, s0 = (R + T)·tan(θ/2) in from
/// the sheet's edges; each bend's zone, BA = θ·(R + K·T) wide, lies beside it and ends where the
/// other's tangent line crosses it (the notch); each flange lies past its zone, its side the line
/// through its ends x(w) (see [`hand_panels`], with φ = θ). The relief is centered where the zones'
/// center lines cross, s0 − BA/2 in from the edges: a disc of radius d/2, or a square of side d
/// along the bends. Its area over that material, summed in strips across it.
pub(super) fn corner_relief_takes_with((t, r, k, g): (f64, f64, f64, f64), deg: f64, round: bool, d: f64) -> f64 {
    let th = deg.to_radians();
    let (s0, ba) = ((r + t) * (th / 2.0).det_tan(), th * (r + k * t));
    let cc = th.det_cos() * th.det_cos();
    // A flange's side: x = a + b·y in the flat, from x(w) at y = s0 − BA − (w − s0).
    let b = th.det_cos();
    let a = (g / 2.0 * (2.0 - 2.0 * cc).sqrt() + t * (1.0 - cc)) / th.det_sin() - b * (2.0 * s0 - ba);
    let (zone, center, r) = (s0 - ba, s0 - ba / 2.0, d / 2.0);
    let n = 200_000;
    let h = d / n as f64;
    (0..n)
        .map(|i| {
            let x = center - r + (i as f64 + 0.5) * h;
            let half = if round { (r * r - (x - center).det_powi(2)).max(0.0).sqrt() } else { r };
            let (lo, hi) = (center - half, center + half);
            // Across the strip: the base with each zone, and each flange.
            let mut spans = Vec::new();
            if x >= s0 {
                spans.push((zone, f64::INFINITY));
            }
            if x >= zone {
                spans.push((s0, f64::INFINITY));
            }
            if b.abs() > 1e-12 {
                spans.push((f64::NEG_INFINITY, zone.min((x - a) / b)));
            } else if x >= a {
                spans.push((f64::NEG_INFINITY, zone));
            }
            if x <= zone {
                spans.push((a + b * x, f64::INFINITY));
            }
            let mut cut: Vec<(f64, f64)> = spans.into_iter().map(|(p, q): (f64, f64)| (p.max(lo), q.min(hi))).filter(|(p, q)| q > p).collect();
            cut.sort_by(|p, q| p.0.total_cmp(&q.0));
            let (mut covered, mut reach) = (0.0, f64::NEG_INFINITY);
            for (p, q) in cut {
                let p = p.max(reach);
                if q > p {
                    covered += q - p;
                    reach = q;
                }
            }
            covered * h
        })
        .sum()
}

/// What a tear gives back at one bend end of a corner of such a tray, by hand: torn, the bend's
/// end runs from the corner of the bends (where the notch ends it) to where its flange's end
/// starts, tight against the mitre between the two walls. At each turn φ of the bend its metal
/// keeps (g/2)·φ/θ off the mitre (none on the base, half the gap on the wall); its nearest point,
/// on the inside radius R, lies R·sin φ back from the tangent line, so the end lies
/// R·sin φ − √2·(g/2)·φ/θ past the notch, φ·(R + K·T) across the zone in the flat:
/// (R + K·T)·(R·(1 − cos θ) − √2·(g/2)·θ/2) in all.
fn tear_gives(deg: f64) -> f64 {
    let th = deg.to_radians();
    2.0 * ((1.0 - th.det_cos()) - std::f64::consts::SQRT_2 * 0.25 * th / 2.0)
}

#[test]
fn each_edge_flange_feature_chooses_the_corner_relief_of_its_own_corners() {
    use cad_values::Vec2;
    // At 90° the bends' zones (BA = π wide from the tangent lines 3 in from the sheet's edges) cross
    // with their center lines c = 3 − π/2 in from the edges, where a corner's relief is centered. A
    // corner takes the relief of the later of its bends that asks for one, else the rule's: the
    // near feature's corner at the origin its own, and the far feature's the other three (those at
    // (120, 0) and (0, 90) are between a near flange and a far one).
    let c = 3.0 - PI / 2.0;
    let at = |ends: &[Vec2], x: f64, y: f64| ends.iter().any(|p| p.dist(Vec2::new(x, y)) < 1e-6);
    // The rule says notch, as it does by default: the corners are not relieved.
    let mut plain = two_flange_groups(json!({}), json!({}), json!({}));
    assert!(no_errors_or_warnings(&plain), "{:?}", plain.model.results);
    let v0 = volume(&mut plain);
    assert!(relief_drawing(&mut plain).0.is_empty());
    // The near flanges ask for a round 6 mm across, the far ones for a rectangular 8 mm (one 3 mm
    // across would lie wholly in the corner the notched zones leave open, and take nothing).
    assert!(corner_relief_takes(90.0, false, 3.0).abs() < 1e-12);
    let near = json!({"corner_relief_shape": "round", "corner_relief": "6 mm"});
    let far = json!({"corner_relief_shape": "Rectangular", "corner_relief": "8 mm"});
    let mut s = two_flange_groups(json!({}), near, far);
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let listed = run(&mut s, "sheet.rules", json!({}));
    let rule = &listed["rules"][0];
    assert_eq!((&rule["rule"]["corner_relief_shape"], &rule["values"]["corner_relief_shape"]), (&json!("notch"), &json!("notch")));
    // The folded part loses what the four reliefs take, 2 mm thick (K = 0.5 keeps a bend's volume).
    let want = (corner_relief_takes(90.0, true, 6.0) + 3.0 * corner_relief_takes(90.0, false, 8.0)) * 2.0;
    let v = volume(&mut s);
    assert!((v0 - v - want).abs() < 0.01, "{v0} - {v} vs {want}");
    // The DXF: one circle of radius 3 about the origin's crossing; the square reliefs in lines, each
    // with its inner corner 4 in from its crossing.
    let (arcs, ends) = relief_drawing(&mut s);
    assert!(arcs.len() == 1 && arcs[0].0.dist(Vec2::new(c, c)) < 1e-6 && (arcs[0].1 - 3.0).abs() < 1e-6, "{arcs:?}");
    for (x, y) in [(120.0 - c - 4.0, 90.0 - c - 4.0), (120.0 - c - 4.0, c + 4.0), (c + 4.0, 90.0 - c - 4.0)] {
        assert!(at(&ends, x, y), "a square relief's corner at ({x}, {y})");
    }
    assert!(!at(&ends, c + 4.0, c + 4.0), "the corner at the origin is round");
    // Unfolding, refolding and reopening the design keep them.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - v).abs() < 1e-6 * v);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&mut reopened) - v).abs() < 1e-6 * v);
    assert_eq!(relief_drawing(&mut reopened).0.len(), 1);
    // The size is an input of the feature like its height: another size moves the relief.
    let near_feature = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SheetFlange { .. }));
    let names = near_feature.map(|f| f.param_names.clone()).unwrap_or_default();
    assert_eq!(names.len(), 3, "height, angle and the relief: {names:?}");
    run(&mut s, "parameters.change", json!({"name": names[2], "expression": "4 mm"}));
    let arcs = relief_drawing(&mut s).0;
    assert!(arcs.len() == 1 && (arcs[0].1 - 2.0).abs() < 1e-6, "{arcs:?}");
}

#[test]
fn an_edge_flange_feature_follows_the_rule_for_the_relief_it_leaves_out() {
    use cad_values::Vec2;
    // Each corner's relief is centered where its zones' center lines cross, c = 3 − π/2 in from the
    // sheet's edges, and is the later of its bends' that asks for one, else the rule's (see
    // each_edge_flange_feature_chooses_the_corner_relief_of_its_own_corners).
    let c = 3.0 - PI / 2.0;
    let at = |ends: &[Vec2], x: f64, y: f64| ends.iter().any(|p| p.dist(Vec2::new(x, y)) < 1e-6);
    let round8 = json!({"corner_relief_shape": "round", "corner_relief": "8 mm"});
    // The rule says a round 8 mm across. A feature that asks for a size alone keeps the rule's
    // shape: the near feature's round 6 mm takes its corner and the two it shares with the far
    // feature, which asks for nothing; the far feature's own corner takes the rule's.
    let mut s = two_flange_groups(round8.clone(), json!({"corner_relief": "6 mm"}), json!({}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let arcs = relief_drawing(&mut s).0;
    assert_eq!(arcs.len(), 4, "{arcs:?}");
    for (x, y, r) in [(c, c, 3.0), (120.0 - c, c, 3.0), (c, 90.0 - c, 3.0), (120.0 - c, 90.0 - c, 4.0)] {
        assert!(arcs.iter().any(|(k, q)| k.dist(Vec2::new(x, y)) < 1e-6 && (q - r).abs() < 1e-6), "({x}, {y}) r {r}: {arcs:?}");
    }
    // A shape alone keeps the rule's size: the near feature's three corners are squares 8 mm across.
    let mut s = two_flange_groups(round8, json!({"corner_relief_shape": "rectangular"}), json!({}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let (arcs, ends) = relief_drawing(&mut s);
    assert!(arcs.len() == 1 && arcs[0].0.dist(Vec2::new(120.0 - c, 90.0 - c)) < 1e-6 && (arcs[0].1 - 4.0).abs() < 1e-6, "{arcs:?}");
    assert!(at(&ends, c + 4.0, c + 4.0), "a square 8 mm across at the origin");
    // A change of the rule still reaches the corner whose bends ask for nothing.
    run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "corner_relief": "6 mm"}));
    let arcs = relief_drawing(&mut s).0;
    assert!(arcs.len() == 1 && (arcs[0].1 - 3.0).abs() < 1e-6, "{arcs:?}");
}

#[test]
fn an_edge_flange_feature_can_tear_its_corners_under_a_notch_rule() {
    // The far feature asks for a tear under a notch rule: its own corner and the two it shares with
    // the near feature, which asks for nothing, are torn; the near feature's corner keeps the notch.
    // Each torn corner gives back what a tear does at its two bend ends (see [`tear_gives`]).
    let mut notch = two_flange_groups(json!({}), json!({}), json!({}));
    let v0 = volume(&mut notch);
    let mut s = two_flange_groups(json!({}), json!({}), json!({"corner_relief_shape": "tear"}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let torn = s
        .model
        .state()
        .surface_sheets
        .last()
        .map_or(0, |k| k.sheet.corners.iter().filter(|c| c.relief == solidcraft_feature_sheet_metal::CornerRelief::Tear).count());
    // By hand: the base's four corners and the bends that meet at each, (0, 0) two of the near
    // feature's, (120, 90) two of the far one's, (120, 0) and (0, 90) one of each. A corner takes
    // the relief of the later of its bends' features that asks for one, else the rule's (`chosen`
    // in `SurfaceSheet::settle`): the three corners a far bend reaches are torn, and (0, 0) keeps
    // the rule's notch, 3 corners. (Main counted torn flanges, and a feature's relief reached only
    // the corners between two of its own flanges, the rest taking the rule's: the near feature
    // asked there, so (0, 0) alone was torn, at its two flanges, 2. With the near feature asking
    // here, (0, 0) and the two corners it shares with the far feature are torn: 3 as well.)
    assert_eq!(torn, 3, "{torn:?}");
    let want = 3.0 * 2.0 * tear_gives(90.0) * 2.0;
    assert!((volume(&mut s) - v0 - want).abs() < 0.02, "{} - {v0} vs {want}", volume(&mut s));
}

/// A 120 x 90 tray, its walls 30 high (inside), under a rule of thickness `t`, radius `r`, K 0.5,
/// gap `g` and the corner relief `shape`: the long walls one edge flange and the short walls a
/// second (`two`), or all four one feature.
fn butt_tray(shape: &str, t: f64, r: f64, g: f64, two: bool) -> Session {
    let mut s = Session::default();
    let rule = json!({"name": "T", "thickness": format!("{t} mm"), "k_factor": 0.5, "bend_radius": format!("{r} mm"), "gap": format!("{g} mm"), "corner_relief_shape": shape, "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    base(&mut s, 120.0, 90.0);
    let (long, short) = ([[60.0, 0.0, t], [60.0, 90.0, t]], [[120.0, 45.0, t], [0.0, 45.0, t]]);
    let picks: Vec<Vec<[f64; 3]>> = if two { vec![long.to_vec(), short.to_vec()] } else { vec![[long, short].concat()] };
    for edges in picks {
        run(&mut s, "sheet.flange", json!({"edges": edges, "height": 30, "angle": "90 deg", "position": "inside"}));
    }
    s
}

/// The flat's area (see [`flat_area`]), its size and its bends' lengths, longest first.
fn flat_area_size_and_bends(s: &mut Session) -> (f64, [f64; 2], Vec<f64>) {
    let f = flat(s);
    let area = flat_area(&f);
    let size = [0, 1].map(|i| f["flat_size_mm"][i].as_f64().unwrap_or(f64::NAN));
    let mut bends: Vec<f64> = f["bends"].as_array().into_iter().flatten().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect();
    bends.sort_by(|x, y| y.total_cmp(x));
    (area, size, bends)
}

/// Ported from main's tests for #7126 (#7136, `a_butt_corner_tears_both_bends_to_their_panels_ends`
/// and `a_butt_corner_tears_in_every_thickness`, written for the flat model): a corner between the
/// flanges of two features, under a tear rule, was left open while a corner between the flanges
/// of one feature was torn. A corner belongs to its joints, not to the feature that made either
/// wall, so the long walls made first and the short walls second tear all four corners exactly as
/// the four walls made together do: the same solid, the same flat and the same bends, in sheets
/// from 0.9 to 3 mm (the thicknesses and radii of #7136). Each torn corner gives back, at each of
/// its two bend ends, (R + K·T)·(R·(1 − cos θ) − √2·(g/2)·θ/2), [`tear_gives`] for any T, R and
/// gap.
#[test]
fn a_corner_between_the_flanges_of_two_features_is_torn_as_one_features_corner_is() {
    let th = FRAC_PI_2;
    for (t, r, g) in
        [(1.0, 1.0, 0.6), (0.9, 0.9, 0.8), (1.0, 1.0, 0.8), (1.0, 1.18, 0.8), (1.5, 1.928, 0.8), (2.0, 2.0, 0.8), (3.0, 3.0, 0.8), (3.0, 4.5, 0.8)]
    {
        let what = format!("T {t} R {r} gap {g}");
        let mut two = butt_tray("tear", t, r, g, true);
        assert!(no_errors_or_warnings(&two), "{what}: {:?}", two.model.results);
        let torn = two
            .model
            .state()
            .surface_sheets
            .last()
            .map_or(0, |k| k.sheet.corners.iter().filter(|c| c.relief == solidcraft_feature_sheet_metal::CornerRelief::Tear).count());
        assert_eq!(torn, 4, "{what}");
        // The same tray as one feature makes.
        let mut one = butt_tray("tear", t, r, g, false);
        let v = volume(&mut one);
        assert!(rel(volume(&mut two), v) < 1e-9, "{what}: {} vs {v}", volume(&mut two));
        let (area, size, bends) = flat_area_size_and_bends(&mut one);
        let (got_area, got_size, got_bends) = flat_area_size_and_bends(&mut two);
        assert!(rel(got_area, area) < 1e-9, "{what}: {got_area} vs {area}");
        assert!((0..2).all(|i| (got_size[i] - size[i]).abs() < 1e-6), "{what}: {got_size:?} vs {size:?}");
        assert!(got_bends.len() == 4 && got_bends.iter().zip(&bends).all(|(x, y)| (x - y).abs() < 1e-6), "{what}: {got_bends:?} vs {bends:?}");
        // Torn, not left as the notch: each corner gives back its two bend ends' share, T thick
        // (K = 0.5 keeps a bend's volume).
        let notched = volume(&mut butt_tray("notch", t, r, g, true));
        let gives = (r + 0.5 * t) * (r * (1.0 - th.det_cos()) - std::f64::consts::SQRT_2 * (g / 2.0) * th / 2.0);
        let want = 4.0 * 2.0 * gives * t;
        let got = volume(&mut two) - notched;
        assert!((got - want).abs() < 0.005 + 3e-4 * want, "{what}: {got} vs {want}");
        // And it stays so through unfold and refold.
        run(&mut two, "sheet.unfold", json!({}));
        run(&mut two, "sheet.refold", json!({}));
        assert!(rel(volume(&mut two), v) < 1e-9, "{what}: refolded {} vs {v}", volume(&mut two));
    }
}

#[test]
fn only_an_edge_flange_takes_a_corner_relief_of_its_own() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 90]}));
    run(&mut s, "sketch.finish", json!({}));
    let features = s.doc.features.len();
    // A base flange and a contour flange take their relief from the rule, as before: refused, and
    // the message names the key.
    for (params, key) in [
        (json!({"sketch": "Base", "corner_relief_shape": "round"}), "corner_relief_shape"),
        (json!({"sketch": "Base", "corner_relief": "6 mm"}), "corner_relief"),
        (json!({"type": "base", "sketch": "Base", "corner_relief_shape": null}), "corner_relief_shape"),
        (json!({"sketch": "Base", "curves": ["l1"], "distance": 10, "corner_relief": "6 mm"}), "corner_relief"),
        (json!({"type": "contour", "sketch": "Base", "curves": ["l1"], "distance": 10, "corner_relief_shape": "tear"}), "corner_relief_shape"),
        (json!({"base": {"sketch": "Base", "corner_relief": "6 mm"}}), "corner_relief"),
    ] {
        let e = s.execute("sheet.flange", &params).map(|_| ()).unwrap_err().to_string();
        let today = format!(
            "`{key}` is not a sheet.flange parameter: the sheet metal rule sets it. Make a rule with sheet.manage_rules {{name, {key}, …}} and pass its name as `rule`"
        );
        assert!(e.contains(&today), "{params}: {e}");
    }
    assert_eq!(s.doc.features.len(), features, "a refused flange changes nothing");
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    // The rest of the rule stays with the rule for an edge flange as well, and a relief that is no shape
    // or no length is refused before anything changes.
    let features = s.doc.features.len();
    let edge = |extra: Value| {
        let mut p = json!({"edges": [[60, 0, 2], [0, 45, 2]], "height": 20});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        p
    };
    for (extra, want) in [
        (json!({"thickness": "3 mm"}), "`thickness` is not a sheet.flange parameter"),
        (json!({"relief_width": "1 mm"}), "`relief_width` is not a sheet.flange parameter"),
        (json!({"corner_relief_shape": "star"}), "`corner_relief_shape` must be notch, round, rectangular or tear"),
        (json!({"corner_relief_shape": 2}), "`corner_relief_shape` must be notch, round, rectangular or tear"),
        (json!({"corner_relief": "wide"}), "corner_relief"),
        (json!({"corner_relief": "30 deg"}), "corner_relief"),
    ] {
        let e = s.execute("sheet.flange", &edge(extra.clone())).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(want), "{extra}: {e}");
    }
    assert_eq!(s.doc.features.len(), features);
    // Null is not given: the corners follow the rule. A shape is stored by its name.
    run(&mut s, "sheet.flange", edge(json!({"corner_relief_shape": null})));
    let mut torn = edge(json!({"corner_relief_shape": " Tear ", "corner_relief": 5}));
    torn["edges"] = json!([[60, 90, 2], [120, 45, 2]]);
    run(&mut s, "sheet.flange", torn);
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap_or_default();
    let own: Vec<(Value, Value)> = saved["features"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|f| f["type"] == "sheet_flange")
        .map(|f| (f["corner_relief_shape"].clone(), f["corner_relief"].clone()))
        .collect();
    assert_eq!(own, [(Value::Null, Value::Null), (json!("tear"), json!("5"))]);
}

#[test]
fn a_corner_relief_of_an_edge_flange_is_saved_with_it_and_designs_without_one_save_as_before() {
    let flange_features = |s: &Session| -> Vec<Value> {
        let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap_or_default();
        saved["features"].as_array().cloned().unwrap_or_default().into_iter().filter(|f| f["type"] == "sheet_flange").collect()
    };
    // Without a relief of its own the feature saves what it always did: neither key.
    let plain = two_flange_groups(json!({}), json!({}), json!({}));
    let features = flange_features(&plain);
    assert_eq!(features.len(), 2);
    assert!(features.iter().all(|f| f.get("corner_relief_shape").is_none() && f.get("corner_relief").is_none()), "{features:?}");
    // With one, the file has it and a design read from it builds the same part.
    let near = json!({"corner_relief_shape": "round", "corner_relief": "6 mm"});
    let mut s = two_flange_groups(json!({}), near, json!({"corner_relief_shape": "tear"}));
    let features = flange_features(&s);
    assert_eq!((&features[0]["corner_relief_shape"], &features[0]["corner_relief"]), (&json!("round"), &json!("6 mm")));
    assert_eq!(features[1]["corner_relief_shape"], "tear");
    assert!(features[1].get("corner_relief").is_none(), "{}", features[1]);
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(reopened.doc.features, s.doc.features);
    assert!((volume(&mut reopened) - volume(&mut s)).abs() < 1e-6);
    assert_eq!(relief_drawing(&mut reopened), relief_drawing(&mut s));
    // timeline.edit changes the relief of a saved feature, and null takes it back to the rule's.
    let id = s.doc.features.iter().rev().nth(1).map_or(0, |f| f.id);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"corner_relief_shape": "rectangular"}}));
    // No arc of the 6 mm round relief is left (the torn ends where the two features' flanges meet
    // are drawn as arcs too).
    assert!(relief_drawing(&mut s).0.iter().all(|(_, r)| (r - 3.0).abs() > 1e-6));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"corner_relief_shape": null, "corner_relief": null}}));
    assert!(flange_features(&s)[0].get("corner_relief_shape").is_none());
    assert!(flange_features(&s)[0].get("corner_relief").is_none());
}

#[test]
fn a_design_whose_rule_has_no_gap_says_so_on_its_flanges() {
    // A rule saved with a gap of zero (as older designs could have it): the flanges it closes
    // would touch, so the base flange that reads the rule says why it can't (and the walls on it
    // have no sheet), until the gap is set.
    let mut s = Session::default();
    alu_tray(&mut s, 72.0, json!({}));
    if let Some(r) = s.doc_mut().sheet.rules.iter_mut().find(|r| r.name == "AL2") {
        r.gap = "0 mm".into();
    }
    s.refresh();
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.first().is_some_and(|e| e.contains("the gap must be at least 0.01 mm")), "{errors:?}");
    run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "gap": "0.5 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
}

/// 2 mm aluminium (R 1, K 0.5, gap 0.5) and a 120 x 90 base flange.
fn alu_base(s: &mut Session) {
    run(
        s,
        "sheet.manage_rules",
        json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true}),
    );
    base(s, 120.0, 90.0);
}

/// The base's four edges (bottom, right, top, left) in one feature: 75° and 38.6 high from the
/// feature, then 90°, 105° at 30 high and 120° at 25 high from the edges themselves.
fn four_angles_in_one_feature() -> Session {
    let mut s = Session::default();
    alu_base(&mut s);
    let edges = json!([
        [60, 0, 2],
        {"point": [120, 45, 2], "angle": "90 deg"},
        {"point": [60, 90, 2], "angle": 105, "height": "30 mm"},
        {"point": {"x": 0, "y": 45, "z": 2}, "angle": "120 deg", "height": 25}
    ]);
    run(&mut s, "sheet.flange", json!({"edges": edges, "height": 38.6, "angle": "75 deg"}));
    s
}

/// The flat outline's points.
fn outline_points(f: &Value) -> Vec<(f64, f64)> {
    let loops = f["outline"].as_array().cloned().unwrap_or_default();
    loops
        .iter()
        .flat_map(|l| l.as_array().cloned().unwrap_or_default())
        .map(|q| (q[0].as_f64().unwrap_or(f64::NAN), q[1].as_f64().unwrap_or(f64::NAN)))
        .collect()
}

/// Two point lists are the same set of points, to 1e-6.
fn same_points(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| (p.0 - q.0).abs() < 1e-6 && (p.1 - q.1).abs() < 1e-6))
}

fn bend_angles(s: &mut Session) -> Vec<f64> {
    flat(s)["bends"].as_array().cloned().unwrap_or_default().iter().map(|b| b["angle_deg"].as_f64().unwrap_or(f64::NAN).round()).collect()
}

fn no_errors_or_warnings(s: &Session) -> bool {
    s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none())
}

/// The flanges of [`four_angles_in_one_feature`] (bottom, right, top, left): angles in degrees
/// and heights.
const FOUR_ANGLES: [f64; 4] = [75.0, 90.0, 105.0, 120.0];
const FOUR_HEIGHTS: [f64; 4] = [38.6, 38.6, 30.0, 25.0];

/// That tray's panels in the flat pattern by hand (T 2, R 1, K 0.5, gap g 0.5; the derivation
/// is with the doc tests). Folded, a flange at θ whose neighbour at a corner is at φ ends
/// x(w) = ((g/2)·√(2 − 2·cosθ·cosφ) + T·(1 − cosθ·cosφ) − w·sinθ·cosφ) / sinφ along its edge from
/// that corner, w up its outer face from the virtual sharp. In the flat that point lies
/// s0 − BA − (w − s0) into the base from the edge, with s0 = (R + T)·tan(θ/2) the setback and
/// BA = θ·(R + K·T) the bend allowance; the panel spans w = s0 … the flange's height.
fn hand_panels() -> Vec<Vec<(f64, f64)>> {
    // Each edge's start corner, its direction, the direction into the base, and its length.
    let frames: [((f64, f64), (f64, f64), (f64, f64), f64); 4] = [
        ((0.0, 0.0), (1.0, 0.0), (0.0, 1.0), 120.0),
        ((120.0, 0.0), (0.0, 1.0), (-1.0, 0.0), 90.0),
        ((120.0, 90.0), (-1.0, 0.0), (0.0, -1.0), 120.0),
        ((0.0, 90.0), (0.0, -1.0), (1.0, 0.0), 90.0),
    ];
    (0..4)
        .map(|i| {
            let (o, d, v, len) = frames[i];
            let (th, h) = (FOUR_ANGLES[i].to_radians(), FOUR_HEIGHTS[i]);
            let (s0, ba) = (3.0 * (th / 2.0).det_tan(), th * 2.0);
            let x_end = |phi: f64, w: f64| {
                let c = th.det_cos() * phi.det_cos();
                (0.25 * (2.0 - 2.0 * c).sqrt() + 2.0 * (1.0 - c) - w * th.det_sin() * phi.det_cos()) / phi.det_sin()
            };
            let (prev, next) = (FOUR_ANGLES[(i + 3) % 4].to_radians(), FOUR_ANGLES[(i + 1) % 4].to_radians());
            let at = |u: f64, w: f64| {
                let into = s0 - ba - (w - s0);
                (o.0 + d.0 * u + v.0 * into, o.1 + d.1 * u + v.1 * into)
            };
            vec![at(x_end(prev, s0), s0), at(x_end(prev, h), h), at(len - x_end(next, h), h), at(len - x_end(next, s0), s0)]
        })
        .collect()
}

/// A polygon's area.
fn polygon_area(p: &[(f64, f64)]) -> f64 {
    let n = p.len();
    (0..n).map(|i| p[i].0 * p[(i + 1) % n].1 - p[(i + 1) % n].0 * p[i].1).sum::<f64>().abs() / 2.0
}

#[test]
fn edge_flanges_take_their_own_angle_and_height_per_edge() {
    let mut one = four_angles_in_one_feature();
    assert!(no_errors_or_warnings(&one), "{:?}", one.model.results);
    let f1 = flat(&mut one);
    // The bends: each edge's own angle, as long as the base's edge between its neighbours' bend
    // start lines (each s0 in from the original edge).
    assert_eq!(bend_angles(&mut one), FOUR_ANGLES);
    let s0 = FOUR_ANGLES.map(|a| 3.0 * (a.to_radians() / 2.0).det_tan());
    let ba = FOUR_ANGLES.map(|a| a.to_radians() * 2.0);
    let (w, h) = (120.0 - s0[3] - s0[1], 90.0 - s0[0] - s0[2]);
    let lengths: Vec<f64> = f1["bends"].as_array().cloned().unwrap_or_default().iter().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect();
    assert_eq!(lengths.len(), 4, "{f1}");
    for (got, want) in lengths.iter().zip([w, h, w, h]) {
        assert!((got - want).abs() < 1e-6, "{lengths:?} vs {w} and {h}");
    }
    // The flat pattern is one outline through every hand-derived panel corner.
    let (outline, panels) = (outline_points(&f1), hand_panels());
    assert_eq!(f1["outline"].as_array().map(Vec::len), Some(1), "{f1}");
    for (i, panel) in panels.iter().enumerate() {
        for &(x, y) in panel {
            assert!(outline.iter().any(|p| (p.0 - x).abs() < 1e-6 && (p.1 - y).abs() < 1e-6), "flange {i}: ({x}, {y}) not in {outline:?}");
        }
    }
    // It holds the base, the four bend zones and the four panels, nothing more or less, and its
    // size is the panels' extent.
    let area = w * h + (ba[0] + ba[2]) * w + (ba[1] + ba[3]) * h + panels.iter().map(|p| polygon_area(p)).sum::<f64>();
    assert!(rel(polygon_area(&outline), area) < 1e-9, "{} vs {area}", polygon_area(&outline));
    let all = panels.concat();
    let span = |k: fn(&(f64, f64)) -> f64| all.iter().map(k).fold(f64::MIN, f64::max) - all.iter().map(k).fold(f64::MAX, f64::min);
    for (k, want) in [span(|p| p.0), span(|p| p.1), 2.0].into_iter().enumerate() {
        assert!((f1["flat_size_mm"][k].as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-6, "{}: {want}", f1["flat_size_mm"]);
    }
    // Folded, the part holds that material (K = 0.5 keeps the volume).
    let v1 = volume(&mut one);
    assert!(rel(v1, area * 2.0) < 1e-3, "{v1} vs {}", area * 2.0);
    // The DXF: the outline in straight lines, and four bend lines.
    let dxf = run(&mut one, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert_eq!(dxf_count(&dxf, |shape| matches!(shape, DxfShape::Line(..))), outline.len() + 4, "{} outline points", outline.len());
    // Unfold and refold keep it.
    run(&mut one, "sheet.unfold", json!({}));
    assert!(same_points(&outline_points(&flat(&mut one)), &outline_points(&f1)));
    run(&mut one, "sheet.refold", json!({}));
    assert!(rel(volume(&mut one), v1) < 1e-9);
    // Saved, an edge with its own values is an object and one without is the point it always was.
    let text = one.doc.to_json();
    let saved: Value = serde_json::from_str(&text).unwrap();
    let flange = saved["features"]
        .as_array()
        .and_then(|f| f.iter().find(|f| f["type"] == "sheet_flange" && f["edges"].as_array().is_some_and(|e| e.len() == 4)));
    assert_eq!(
        flange.map(|f| f["edges"].clone()),
        Some(json!([
            [60.0, 0.0, 2.0],
            {"point": [120.0, 45.0, 2.0], "angle": "90 deg"},
            {"point": [60.0, 90.0, 2.0], "angle": "105", "height": "30 mm"},
            {"point": [0.0, 45.0, 2.0], "angle": "120 deg", "height": "25"}
        ])),
        "{saved}"
    );
    // Reopened, it is the same part.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&text).unwrap());
    assert!(no_errors_or_warnings(&again), "{:?}", again.model.results);
    assert!(rel(volume(&mut again), v1) < 1e-9);
}

#[test]
fn per_edge_values_are_expressions_and_feature_inputs() {
    let build = |angle: &str, height: &str| {
        let mut s = Session::default();
        alu_base(&mut s);
        run(&mut s, "parameters.add", json!({"name": "wall_angle", "expression": "105 deg"}));
        run(&mut s, "parameters.add", json!({"name": "wall_height", "expression": "30 mm"}));
        let edges = json!([[60, 0, 2], {"point": [120, 45, 2], "angle": "90 deg"}, {"point": [60, 90, 2], "angle": angle, "height": height}]);
        run(&mut s, "sheet.flange", json!({"edges": edges, "height": 38.6, "angle": "75 deg"}));
        assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
        s
    };
    let part = |s: &mut Session| (volume(s), outline_points(&flat(s)));
    let mut s = build("wall_angle", "wall_height");
    // The feature's inputs: its own, then each edge's, in the order of the edges.
    let labels: Vec<String> =
        s.doc.features.last().map(|f| f.kind.inputs().into_iter().map(|(l, e, _)| format!("{l}={e}")).collect()).unwrap_or_default();
    assert_eq!(labels, ["Height=38.6", "Angle=75 deg", "Edge angle=90 deg", "Edge angle=wall_angle", "Edge height=wall_height"]);
    // Changing the user parameters moves that flange.
    run(&mut s, "parameters.change", json!({"name": "wall_angle", "expression": "110 deg"}));
    run(&mut s, "parameters.change", json!({"name": "wall_height", "expression": "34 mm"}));
    let (v, outline) = part(&mut build("110 deg", "34 mm"));
    assert!(rel(volume(&mut s), v) < 1e-9, "{} vs {v}", volume(&mut s));
    assert!(same_points(&outline_points(&flat(&mut s)), &outline));
    // So does the feature's own input for an edge, by its parameter name (the last two).
    let names = s.doc.features.last().map(|f| f.param_names.clone()).unwrap_or_default();
    assert_eq!(names.len(), 5, "{names:?}");
    run(&mut s, "parameters.change", json!({"name": names[3], "expression": "100 deg"}));
    run(&mut s, "parameters.change", json!({"name": names[4], "expression": "36 mm"}));
    let (v, outline) = part(&mut build("100 deg", "36 mm"));
    assert!(rel(volume(&mut s), v) < 1e-9, "{} vs {v}", volume(&mut s));
    assert!(same_points(&outline_points(&flat(&mut s)), &outline));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
}

/// A 60 x 40 base of the default rule (T = R = 2.5, K 0.44, gap 2.5) with two walls 10 high,
/// inside, in one feature: on its front edge (y = 0) at `front` degrees and on its right edge
/// (x = 60) at `right`, the front one listed first or last.
fn two_angles_at_a_corner(front: f64, right: f64, front_first: bool) -> Session {
    let mut s = Session::default();
    base(&mut s, 60.0, 40.0);
    let wall = |at: [f64; 3], angle: f64| json!({"point": at, "angle": format!("{angle} deg")});
    let (f, r) = (wall([30.0, 0.0, 2.5], front), wall([60.0, 20.0, 2.5], right));
    let edges = if front_first { json!([f, r]) } else { json!([r, f]) };
    run(&mut s, "sheet.flange", json!({"edges": edges, "height": "10 mm", "position": "inside"}));
    s
}

// By hand, for `two_angles_at_a_corner` (T = R = g = 2.5, K = 0.44). A wall at θ starts its bend
// s0 = (R + T)·tan(θ/2) in from its edge: 5 at 90°, 2.886751 at 60°. The corner is notched: each
// bend ends where the two bends' tangent lines on the base cross, so the base keeps
// (60 − s0 of the right wall) × (40 − s0 of the front wall) and each bend runs along its side.
// Folded, a bend L long holds a ring sector from R to R + T, L·θ·(R + T/2)·T; in the flat its zone
// is BA = θ·(R + K·T) = 3.6·θ wide: 5.654867 at 90°, 3.769911 at 60°.
//
// The walls' surfaces (their inside faces) meet along a line, and the rip there keeps each wall's
// metal g/2 off the plane halving them. Here they meet square, whichever wall is at 60°: the 90°
// wall's face is square to the other wall's edge, which that wall's face holds. So each wall is
// cut back (g/2)·√2 from the line, square to it on its own face, and (as for the tray of
// `hand_panels`) a wall at θ beside one at φ ends
// x(w) = ((g/2)·√(2 − 2·cosθ·cosφ) + T·(1 − cosθ·cosφ) − w·sinθ·cosφ) / sinφ along its edge from
// the corner, w up its outer face from its outer sharp, over its panel's w = s0 … 10:
// - the 90° wall beside the 60° one: ((g/2)·√2 + T − w/2) / sin 60°, 2.041241 at w = 5 and
//   −0.845510 at w = 10 (there it reaches past the corner, under the 60° wall leaning out), 0.597866
//   on average. Along the line it reaches a little past the 60° wall's top, but its end stays the
//   one line of the rip's cut up to its own top;
// - the 60° wall beside the 90° one: (g/2)·√2 + T = 4.267767 all the way up.
// The panels are 10 − s0 high: 5 at 90°, 7.113249 at 60°.
//
// Front 90°, right 60° (the part of UI scenario s49):
//   base 57.113249 × 35 = 1998.963703;
//   bends folded 57.113249·(π/2)·3.75 + 35·(π/3)·3.75 = 336.424804 + 137.444679 = 473.869483,
//   flat 57.113249·5.654867 + 35·3.769911 = 322.967812 + 131.946891 = 454.914704;
//   panels 5·(60 − 0.597866) = 297.010671 and 7.113249·(40 − 4.267767) = 254.172259;
//   volume 2.5·(1998.963703 + 473.869483 + 297.010671 + 254.172259) = 2.5·3024.016116 = 7560.040289;
//   flat area 1998.963703 + 454.914704 + 297.010671 + 254.172259 = 3005.061336.
// Front 60°, right 90°:
//   base 55 × 37.113249 = 2041.228676;
//   bends folded 55·(π/3)·3.75 + 37.113249·(π/2)·3.75 = 215.984495 + 218.615080 = 434.599575,
//   flat 55·3.769911 + 37.113249·5.654867 = 207.345115 + 209.870477 = 417.215592;
//   panels 7.113249·(60 − 4.267767) = 396.437232 and 5·(40 − 0.597866) = 197.010671;
//   volume 2.5·(2041.228676 + 434.599575 + 396.437232 + 197.010671) = 2.5·3069.276154 = 7673.190384;
//   flat area 2041.228676 + 417.215592 + 396.437232 + 197.010671 = 3051.892171.
// In the flat a point w up a wall's outer face lies s0 − BA − (w − s0) into the base from its edge
// (−0.654867 at w = 5 and −5.654867 at w = 10 at 90°; −0.883160 at w = s0 and −7.996408 at
// w = 10 at 60°), x(w) along it from the corner. So each panel's end at the corner runs:
//   front 90° from (57.958759, −0.654867) to (60.845510, −5.654867), right 60° from
//   (60.883160, 4.267767) to (67.996408, 4.267767);
//   front 60° from (55.732233, −0.883160) to (55.732233, −7.996408), right 90° from
//   (60.654867, 2.041241) to (65.654867, −0.845510).

/// Walls at 90° and 60° in one feature close the corner they meet at, with either wall at 60° and
/// either listed first. Along the rip the 90° wall reaches a little past the 60° one, and the rip's
/// cut leaves it through its top: its end is one straight line up to there. Before, its side
/// stepped in past its top and ran back down the rip's cut, and the flat could not be made
/// ("trimming panel 1: ... SMLib failed").
#[test]
fn walls_at_90_and_60_degrees_close_their_corner_either_way_round() {
    let (t, r, k, g) = (2.5, 2.5, 0.44, 2.5);
    let s0 = |th: f64| (r + t) * (th / 2.0).det_tan();
    let ba = |th: f64| th * (r + k * t);
    let ring = |th: f64| th * (r + t / 2.0);
    let x_end = |th: f64, phi: f64, w: f64| {
        let c = th.det_cos() * phi.det_cos();
        ((g / 2.0) * (2.0 - 2.0 * c).sqrt() + t * (1.0 - c) - w * th.det_sin() * phi.det_cos()) / phi.det_sin()
    };
    let into = |th: f64, w: f64| s0(th) - ba(th) - (w - s0(th));
    // A wall at θ beside one at φ, on an edge `len` long: its panel, 10 − s0 high.
    let panel = |th: f64, phi: f64, len: f64| (10.0 - s0(th)) * (len - (x_end(th, phi, s0(th)) + x_end(th, phi, 10.0)) / 2.0);
    for (front, right, by_hand) in [(90.0_f64, 60.0_f64, (7560.040289, 3005.061336)), (60.0, 90.0, (7673.190384, 3051.892171))] {
        let (a, b) = (front.to_radians(), right.to_radians());
        let (front_len, right_len) = (60.0 - s0(b), 40.0 - s0(a));
        let base_area = front_len * right_len;
        let panels = panel(a, b, 60.0) + panel(b, a, 40.0);
        let want_volume = t * (base_area + front_len * ring(a) + right_len * ring(b) + panels);
        let want_area = base_area + front_len * ba(a) + right_len * ba(b) + panels;
        assert!((want_volume - by_hand.0).abs() < 1e-6 && (want_area - by_hand.1).abs() < 1e-6, "{want_volume} {want_area}");
        let ends = [
            (60.0 - x_end(a, b, s0(a)), into(a, s0(a))),
            (60.0 - x_end(a, b, 10.0), into(a, 10.0)),
            (60.0 - into(b, s0(b)), x_end(b, a, s0(b))),
            (60.0 - into(b, 10.0), x_end(b, a, 10.0)),
        ];
        let mut made = Vec::new();
        for front_first in [true, false] {
            let what = format!("front {front}°, right {right}°, front listed first: {front_first}");
            let mut s = two_angles_at_a_corner(front, right, front_first);
            assert!(no_errors_or_warnings(&s), "{what}: {:?}", s.model.results);
            // The measure follows the bends by facets.
            let v = volume(&mut s);
            assert!(rel(v, want_volume) < 1e-4, "{what}: {v} vs {want_volume}");
            let f = flat(&mut s);
            assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{what}: {f}");
            assert!(rel(flat_area(&f), want_area) < 1e-9, "{what}: {} vs {want_area}", flat_area(&f));
            let mut lengths = bend_lengths(&mut s);
            lengths.sort_by(f64::total_cmp);
            let mut want = [front_len, right_len];
            want.sort_by(f64::total_cmp);
            assert!(lengths.len() == 2 && lengths.iter().zip(want).all(|(l, w)| (l - w).abs() < 1e-6), "{what}: {lengths:?} vs {want:?}");
            let outline = outline_points(&f);
            for (x, y) in ends {
                assert!(outline.iter().any(|p| (p.0 - x).abs() < 1e-6 && (p.1 - y).abs() < 1e-6), "{what}: ({x}, {y}) not in {outline:?}");
            }
            made.push((v, flat_area(&f)));
        }
        // Which wall is listed first changes nothing at the corner.
        assert!(rel(made[0].0, made[1].0) < 1e-6 && rel(made[0].1, made[1].1) < 1e-9, "front {front}°, right {right}°: {made:?}");
    }
}

/// #23534: a 48 × 81 base standing at y = 92 (T = R = g = 2.5, K 0.325), a floor `floor` deep
/// on its bottom edge, a web 15 high on its left edge (on its right edge, `right`), and, unless
/// `wall` is false, a wall 33.5 high on the web's free edge, parallel to the base: all at 90°,
/// outside, flipped, their heights to the outer face. The part's volume, its faces, edges and
/// vertices, and the length of its last bend.
fn floor_web_and_wall(floor: f64, right: bool, wall: bool) -> (f64, [u64; 3], f64) {
    floor_web_and_set_back_wall(floor, right, wall, json!({}))
}

/// [`floor_web_and_wall`] with the wall's set-backs and extensions `ends`.
fn floor_web_and_set_back_wall(floor: f64, right: bool, wall: bool, ends: Value) -> (f64, [u64; 3], f64) {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"active": true, "bend_radius": "2.5 mm", "k_factor": 0.325, "name": "Blech", "thickness": "2.5 mm"}));
    run(&mut s, "sketch.create", json!({"name": "S", "offset": -92, "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-0.5, 5], [47.5, 5], [47.5, 86], [-0.5, 86]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"name": "Base", "rule": "Blech", "sketch": "S"}));
    // The right side mirrors the left about x = 23.5, the base's middle.
    let x = |x: f64| if right { 47.0 - x } else { x };
    let flange = |at: [f64; 3], height: f64| json!({"angle": "90 deg", "edges": [at], "flip": true, "height": height, "height_from": "outer", "position": "outside", "type": "edge"});
    run(&mut s, "sheet.flange", flange([23.75, 92.0, 5.0], floor));
    run(&mut s, "sheet.flange", flange([x(-0.5), 92.0, 45.75], 15.0));
    if wall {
        let mut p = flange([x(-5.5), 77.0, 45.75], 33.5);
        if let (Some(p), Some(ends)) = (p.as_object_mut(), ends.as_object()) {
            p.extend(ends.clone());
        }
        run(&mut s, "sheet.flange", p);
    }
    let what = format!("floor {floor}, right {right}, wall {wall}, {ends}");
    assert!(no_errors_or_warnings(&s), "{what}: {:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "{what}: {m}");
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1), "{what}");
    let count = |k: &str| m["total"][k].as_u64().unwrap_or(u64::MAX);
    let last_bend = bend_lengths(&mut s).last().copied().unwrap_or(f64::NAN);
    (m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN), [count("faces"), count("edges"), count("vertices")], last_bend)
}

/// #23534: a wall on the free edge of a web whose corner with a floor is mitred builds, however
/// deep the floor. The floor and the web close their corner with a rip that runs up the web's
/// whole side; the wall, set out by the thickness to its outer sharp, used to add a strip to the
/// web past that rip's end, which the rip's cut never reached. The strip lay under the wall's
/// bend, on the bend's end face, and the sew refused the two ("sew: ambiguous edge contact"). A
/// floor 14.9 deep (shorter than the web) left the web set back past the rip and built. The web
/// on the right edge has the rip at the other end of its free edge.
///
/// By hand: the corner's rip keeps each of the two walls (g/2)·√2 = 1.767767 off its mitre line,
/// whose corner lies T = 2.5 past the base's edge (the outer sharps), so the web runs on
/// T − (g/2)·√2 = 0.732233 below the base's bottom edge, and the wall's bend along its free edge
/// is L = 81.732233 long. The wall adds its bend, a ring sector L·(π/2)·(R + T/2)·T, and its leg,
/// 33.5 − (R + T) = 28.5 out from the bend, L·28.5·T: 85.976216·L = 7027.028087, whatever the
/// floor reaches under it. The part has the same faces, edges and vertices with either floor,
/// with the wall and without it, on either side.
#[test]
fn a_wall_on_a_web_mitred_to_a_floor_builds_whatever_the_floor_reaches_under_it() {
    let (t, r, g) = (2.5, 2.5, 2.5);
    let l = 81.0 + t - (g / 2.0) * 2.0_f64.sqrt();
    let want = l * t * (FRAC_PI_2 * (r + t / 2.0) + (33.5 - (r + t)));
    assert!((want - 7027.028087).abs() < 1e-5, "{want}");
    for right in [false, true] {
        let (deep, deep_counts, deep_bend) = floor_web_and_wall(92.0, right, true);
        let (deep_without, deep_without_counts, _) = floor_web_and_wall(92.0, right, false);
        let (shallow, shallow_counts, shallow_bend) = floor_web_and_wall(14.9, right, true);
        let (shallow_without, shallow_without_counts, _) = floor_web_and_wall(14.9, right, false);
        assert!((deep_bend - l).abs() < 1e-6 && (shallow_bend - l).abs() < 1e-6, "right {right}: {deep_bend} {shallow_bend} vs {l}");
        // The measure follows the bends by facets.
        let (added, added_shallow) = (deep - deep_without, shallow - shallow_without);
        assert!(rel(added, want) < 1e-4, "right {right}: {added} vs {want}");
        assert!(rel(added, added_shallow) < 1e-9, "right {right}: {added} vs {added_shallow}");
        assert_eq!(deep_counts, shallow_counts, "right {right}");
        assert_eq!(deep_without_counts, shallow_without_counts, "right {right}");
    }
}

/// The same wall set back at the end where the corner's rip runs up the web: the rip's lap
/// already holds the wall's bend (g/2)·√2 = 1.767767 off the web's end there, so a set-back up to
/// that changes nothing, and a longer one shortens the bend by what it reaches past the lap. A
/// short set-back used to start the strip on the rip's edge, past the lap, and the sew refused it
/// as #23534 did ("sew: ambiguous edge contact").
#[test]
fn a_set_back_shorter_than_a_rips_lap_starts_the_wall_on_the_lap() {
    let lap = (2.5 / 2.0) * 2.0_f64.sqrt();
    for right in [false, true] {
        let key = if right { "start_setback" } else { "end_setback" };
        let (none, none_counts, none_bend) = floor_web_and_wall(92.0, right, true);
        for by in [0.1, 1.7] {
            let (v, counts, bend) = floor_web_and_set_back_wall(92.0, right, true, json!({ key: format!("{by} mm") }));
            assert!(rel(v, none) < 1e-9 && (bend - none_bend).abs() < 1e-6, "right {right}, {by}: {v} {bend} vs {none} {none_bend}");
            assert_eq!(counts, none_counts, "right {right}, {by}");
        }
        let (_, _, bend) = floor_web_and_set_back_wall(92.0, right, true, json!({ key: "3 mm" }));
        assert!((bend - (none_bend - (3.0 - lap))).abs() < 1e-6, "right {right}: {bend} vs {none_bend}");
    }
}

/// The bends' lengths in the flat pattern, in the order the bends were made.
fn bend_lengths(s: &mut Session) -> Vec<f64> {
    flat(s)["bends"].as_array().cloned().unwrap_or_default().iter().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect()
}

/// A tray on a 120 wide, 90 deep base whose top edge is `top` wide (120: a rectangle), in 2 mm
/// aluminium (R 1, K 0.5) with the flange gap `gap`: walls 20 high at `deg` in one feature and,
/// in the next feature, a return 12 high at 180° − `deg` on the far edge of each of the walls
/// `returns` (0…3: bottom, right, top, left; none: no feature), picked on the walls' inner faces,
/// so that the returns turn in over the base and lie level.
fn tray_with_returns(top: f64, deg: f64, gap: &str, returns: &[usize]) -> Session {
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": gap, "active": true}),
    );
    let inset = (120.0 - top) / 2.0;
    let pts = [(0.0, 0.0), (120.0, 0.0), (120.0 - inset, 90.0), (inset, 90.0)];
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": pts.map(|p| [p.0, p.1]), "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    // A wall's inner face 20 up its outer face from the base's edge: that far in from the edge
    // and that high (see the doc tests).
    let th = deg.to_radians();
    let (into, up) = (-20.0 * th.det_cos() + 2.0 * th.det_sin(), 20.0 * th.det_sin() + 2.0 * th.det_cos());
    let pick = |k: usize, into: f64, z: f64| {
        let (a, b) = (pts[k], pts[(k + 1) % 4]);
        let l = (b.0 - a.0).det_hypot(b.1 - a.1);
        json!([(a.0 + b.0) / 2.0 - (b.1 - a.1) / l * into, (a.1 + b.1) / 2.0 + (b.0 - a.0) / l * into, z])
    };
    let edges: Vec<Value> = (0..4).map(|k| pick(k, 0.0, 2.0)).collect();
    run(&mut s, "sheet.flange", json!({"edges": edges, "height": 20, "angle": format!("{deg} deg")}));
    if !returns.is_empty() {
        let edges: Vec<Value> = returns.iter().map(|&k| pick(k, into, up)).collect();
        run(&mut s, "sheet.flange", json!({"edges": edges, "height": 12, "angle": format!("{} deg", 180.0 - deg)}));
    }
    s
}

#[test]
fn returns_on_a_tray_close_at_its_corners() {
    use std::f64::consts::SQRT_2;
    // Walls at 90° with returns at 90°. The returns' feature used to fail here ("sew: nonmanifold
    // edge contact"): each return took its wall's bend length and ran through its neighbours.
    let mut s = tray_with_returns(120.0, 90.0, "0.5 mm", &[0, 1, 2, 3]);
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    // By hand (the derivation is with the doc tests; e = g/√2). The part fills 120 x 90 x 20.
    let e = 0.5 / SQRT_2;
    let b = bbox(&mut s);
    for (k, want) in [120.0, 90.0, 20.0].into_iter().enumerate() {
        let (lo, hi) = (b["min"][k].as_f64().unwrap_or(f64::NAN), b["max"][k].as_f64().unwrap_or(f64::NAN));
        assert!(lo.abs() < 1e-6 && (hi - want).abs() < 1e-6, "{b}");
    }
    // The walls' bends are the base's trimmed edges; the returns' bends stop g/√2 short of the
    // mitre x = y through (3, 3) at both ends.
    let f = flat(&mut s);
    let lengths = bend_lengths(&mut s);
    assert_eq!(lengths.len(), 8, "{f}");
    for (got, want) in lengths.iter().zip([114.0, 84.0, 114.0, 84.0, 114.0 - 2.0 * e, 84.0 - 2.0 * e, 114.0 - 2.0 * e, 84.0 - 2.0 * e]) {
        assert!((got - want).abs() < 1e-6, "{lengths:?}");
    }
    // The flat pattern is one outline through the corners of the return's panel on the wall on
    // y = 0: 9 high past two bend zones π wide and the wall's 14, mitred at 45° at both ends.
    let outline = outline_points(&f);
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{f}");
    let (y0, y1) = (-11.0 - 2.0 * PI, -20.0 - 2.0 * PI);
    for (x, y) in [(3.0 + e, y0), (117.0 - e, y0), (108.0 - e, y1), (12.0 + e, y1)] {
        assert!(outline.iter().any(|p| (p.0 - x).abs() < 1e-6 && (p.1 - y).abs() < 1e-6), "({x}, {y}) not in {outline:?}");
    }
    // It holds the base, the walls' bends and panels and the returns' bends and panels, nothing
    // more or less, and is 20 + 2π wider than the base on every side.
    let area = 114.0 * 84.0 + 396.0 * PI + 28.0 * (202.0 - 4.0 * e) + 2.0 * PI * (198.0 - 4.0 * e) + 18.0 * (180.0 - 4.0 * e);
    assert!(rel(polygon_area(&outline), area) < 1e-9, "{} vs {area}", polygon_area(&outline));
    for (k, want) in [160.0 + 4.0 * PI, 130.0 + 4.0 * PI, 2.0].into_iter().enumerate() {
        assert!((f["flat_size_mm"][k].as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-6, "{}: {want}", f["flat_size_mm"]);
    }
    // Folded, the part holds that material (K = 0.5 keeps the volume).
    let v = volume(&mut s);
    assert!(rel(v, area * 2.0) < 1e-3, "{v} vs {}", area * 2.0);
    // The DXF: the outline in straight lines, and eight bend lines.
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert_eq!(dxf_count(&dxf, |shape| matches!(shape, DxfShape::Line(..))), outline.len() + 8, "{} outline points", outline.len());
    // Unfold and refold keep it.
    run(&mut s, "sheet.unfold", json!({}));
    assert!(same_points(&outline_points(&flat(&mut s)), &outline));
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), v) < 1e-9);
    // Reopened, it is the same part.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(no_errors_or_warnings(&again), "{:?}", again.model.results);
    assert!(rel(volume(&mut again), v) < 1e-9);
    assert!(same_points(&outline_points(&flat(&mut again)), &outline));
}

#[test]
fn returns_on_leaning_walls_stay_inside_the_walls() {
    // A trapezoid (corners of 77.5° and 102.5°) with walls at 110° and level returns at 70°. Each
    // return used to run its wall's bend length from where the wall's far edge started, out
    // through the neighbouring wall: the part reached x = 120.588 where its walls end at 117.587.
    let mut s = tray_with_returns(80.0, 110.0, "0.5 mm", &[0, 1, 2, 3]);
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    // The returns lie inside the walls and no higher than their tips: the part's box is the
    // walls' own.
    let (with, without) = (bbox(&mut s), bbox(&mut tray_with_returns(80.0, 110.0, "0.5 mm", &[])));
    for end in ["min", "max"] {
        for k in 0..3 {
            let (a, b) = (with[end][k].as_f64().unwrap_or(f64::NAN), without[end][k].as_f64().unwrap_or(f64::NAN));
            assert!((a - b).abs() < 1e-6, "{with} vs {without}");
        }
    }
    // By hand (the doc tests): a return's panel starts v = 3·sin 110° + (20 − 3·tan 35°)·cos 70°
    // in from its wall's edge, and at a base corner of angle α its bend stops
    // x_b = (g/2 + v·cos(α/2)) / sin(α/2) along the edge from the corner.
    let th = 110f64.to_radians();
    let v = 3.0 * th.det_sin() - (20.0 - 3.0 * 35f64.to_radians().det_tan()) * th.det_cos();
    let x_b = |alpha: f64| (0.25 + v * (alpha / 2.0).det_cos()) / (alpha / 2.0).det_sin();
    let (acute, side) = ((90.0f64 / 20.0).det_atan(), 20f64.det_hypot(90.0));
    let want = [120.0 - 2.0 * x_b(acute), side - x_b(acute) - x_b(PI - acute), 80.0 - 2.0 * x_b(PI - acute), side - x_b(acute) - x_b(PI - acute)];
    let lengths = bend_lengths(&mut s);
    assert_eq!(lengths.len(), 8, "{lengths:?}");
    for (got, want) in lengths[4..].iter().zip(want) {
        assert!((got - want).abs() < 1e-6, "{lengths:?} vs {want:?}");
    }
    // One outline in the flat, and the folded part holds its material.
    let f = flat(&mut s);
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{f}");
    let (outline, vol) = (outline_points(&f), volume(&mut s));
    assert!(rel(vol, polygon_area(&outline) * 2.0) < 1e-3, "{vol} vs {}", polygon_area(&outline) * 2.0);
    run(&mut s, "sheet.unfold", json!({}));
    assert!(same_points(&outline_points(&flat(&mut s)), &outline));
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), vol) < 1e-9);
}

#[test]
fn a_return_alone_on_a_leaning_wall_keeps_out_of_the_walls_beside_it() {
    use std::f64::consts::SQRT_2;
    // The tray with walls at 110° and a level return on the wall on y = 0 only. It used to take
    // that wall's bend length (120 − 2·3·tan 55° = 111.431) from where the wall's far edge starts
    // and came out through the wall on x = 120: the part reached x = 120.504 where its walls end
    // at 118.716.
    let mut s = tray_with_returns(120.0, 110.0, "0.5 mm", &[0]);
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let (with, without) = (bbox(&mut s), bbox(&mut tray_with_returns(120.0, 110.0, "0.5 mm", &[])));
    for end in ["min", "max"] {
        for k in 0..3 {
            let (a, b) = (with[end][k].as_f64().unwrap_or(f64::NAN), without[end][k].as_f64().unwrap_or(f64::NAN));
            assert!((a - b).abs() < 1e-6, "{with} vs {without}");
        }
    }
    // By hand (the doc tests): the walls beside it lean in over it and come nearest at its top,
    // 20·sin 110° up, where their inner faces are 2/sin 110° + 20·cos 70° in from the base's edges.
    // The return stops square g/√2 short of them at both ends: 120 − 2·9.322312 = 101.355376.
    let th = 110f64.to_radians();
    let want = 120.0 - 2.0 * (0.5 / SQRT_2 + 2.0 / th.det_sin() - 20.0 * th.det_cos());
    let lengths = bend_lengths(&mut s);
    assert!(lengths.len() == 5 && (lengths[4] - want).abs() < 1e-6 && (want - 101.355376).abs() < 1e-6, "{lengths:?} vs {want}");
    // One outline in the flat, and the folded part holds its material.
    let f = flat(&mut s);
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{f}");
    let (outline, vol) = (outline_points(&f), volume(&mut s));
    assert!(rel(vol, polygon_area(&outline) * 2.0) < 1e-3, "{vol} vs {}", polygon_area(&outline) * 2.0);
}

/// A return turned outward on a wall's far edge ends with the wall, the rule's gap off the wall
/// beside, as one turned inward does (#31196). 100 x 80 base, 2 mm sheet, walls 25 high, the
/// return on the front wall turned outward and the one on the back wall inward: at a gap of 3 mm
/// the wall and the inward return start after x = 4, the outward one used to start at 2.
#[test]
fn an_outward_return_keeps_the_rules_gap_from_the_wall_beside() {
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "S2", "thickness": "2 mm", "k_factor": 0.44, "bend_radius": "2 mm", "gap": "3 mm", "active": true}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 80]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Sketch1"}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "height": 25, "angle": "90 deg", "edges": [[50, 0, 2], [100, 40, 2], [50, 80, 2], [0, 40, 2]]}),
    );
    run(&mut s, "sheet.flange", json!({"type": "edge", "height": 10, "angle": "90 deg", "edges": [[50, 0, 25]]}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "height": 10, "angle": "90 deg", "edges": [[50, 78, 25]]}));
    // 0.2 mm past the neighbouring wall's inner face (x = 2): in the front wall, the outward
    // return and the inward return; then in the inward return past its start.
    let points = json!([[2.2, 1, 12], [2.2, -5, 24], [2.2, 75, 24], [4.5, 75, 24]]);
    let got = s.execute("inspect.classify_points", &json!({"body": "Body1", "points": points})).unwrap_or_default();
    let classes: Vec<&str> = got["results"].as_array().into_iter().flatten().filter_map(|r| r["class"].as_str()).collect();
    assert_eq!(classes, ["outside", "outside", "outside", "inside"], "{got}");
}

/// An equilateral triangle tray, 120 on a side, made as [`tray_with_returns`] makes its tray (2 mm
/// aluminium, R 1, K 0.5, gap 0.5, walls 20 high at 90° on its three edges in one feature) and,
/// when `with_return`, a level return 12 high on the wall on y = 0 alone, picked on that wall's
/// inner face.
fn triangle_tray(with_return: bool) -> Session {
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true}),
    );
    // The triangle's height, 60·√3.
    let h = 103.923_048_454_132_63;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [120.0, 0.0], [60.0, h]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"edges": [[60.0, 0.0, 2.0], [90.0, h / 2.0, 2.0], [30.0, h / 2.0, 2.0]], "height": 20, "angle": "90 deg"}));
    if with_return {
        run(&mut s, "sheet.flange", json!({"edges": [[60.0, 2.0, 20.0]], "height": 12, "angle": "90 deg"}));
    }
    s
}

/// A return alone on a wall whose corners are acute (#19832): on an equilateral triangle tray
/// (60°) and on the trapezoid of [`tray_with_returns`] (77.5°), walls 20 high at 90° and a level
/// return on the wall on y = 0. The walls beside it run in across the return, so its sides are
/// cut back on a slant, parallel to them, and its bend stops square where the slant starts. The
/// return's side used to run on along that slant down to the return's anchor, past the bend's
/// end, and left a sliver of the return lying in the bend's corner against the bend's end face;
/// the sew refused the two ("sew: ambiguous edge contact"). Within the bend's strip the side now
/// follows the bend's end.
#[test]
fn a_return_alone_on_a_wall_between_acute_corners_keeps_clear_of_the_walls_beside_it() {
    // By hand: at a corner of angle α the wall beside has its inner face T = 2 in from the base's
    // edge, and the return keeps g·cos(α/2) clear of it (half the gap g = 0.5 off the mitre
    // between the two). The return's start, R + T = 3 in from its wall's outer face, comes
    // nearest that face, so its bend stops (T + g·cos(α/2) + (R + T)·cos α) / sin α along the edge
    // from each corner, and the bend is 120 less twice that long: 110.917 096 at α = 60° (the
    // triangle) and 113.770 021 at α = atan(90 / 20) (the trapezoid, 77.47°).
    let cases = [
        ("triangle", triangle_tray(true), triangle_tray(false), 110.917_096_231_345_24),
        ("trapezoid", tray_with_returns(80.0, 90.0, "0.5 mm", &[0]), tray_with_returns(80.0, 90.0, "0.5 mm", &[]), 113.770_021_333_771_17),
    ];
    for (name, mut s, mut without, want) in cases {
        assert!(no_errors_or_warnings(&s), "{name}: {:?}", s.model.results);
        let lengths = bend_lengths(&mut s);
        assert!(lengths.last().is_some_and(|got| (got - want).abs() < 1e-6), "{name}: {lengths:?} vs {want}");
        // The return lies inside the walls: the part's box is the walls' own.
        let (with, without) = (bbox(&mut s), bbox(&mut without));
        for end in ["min", "max"] {
            for k in 0..3 {
                let (a, b) = (with[end][k].as_f64().unwrap_or(f64::NAN), without[end][k].as_f64().unwrap_or(f64::NAN));
                assert!((a - b).abs() < 1e-6, "{name}: {with} vs {without}");
            }
        }
        // One outline in the flat, and the folded part holds its material (K 0.5).
        let f = flat(&mut s);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{name}: {f}");
        let (outline, vol) = (outline_points(&f), volume(&mut s));
        assert!(rel(vol, polygon_area(&outline) * 2.0) < 1e-6, "{name}: {vol} vs {}", polygon_area(&outline) * 2.0);
        run(&mut s, "sheet.unfold", json!({}));
        assert!(same_points(&outline_points(&flat(&mut s)), &outline), "{name}");
        run(&mut s, "sheet.refold", json!({}));
        assert!(rel(volume(&mut s), vol) < 1e-9, "{name}");
    }
}

#[test]
fn returns_follow_the_rules_gap_and_a_gap_of_zero_is_refused() {
    use std::f64::consts::SQRT_2;
    // The mitre keeps the rule's gap: at 90° the returns' bends are 114 − 2·g/√2 and 84 − 2·g/√2.
    let mut s = tray_with_returns(120.0, 90.0, "0.5 mm", &[0, 1, 2, 3]);
    for g in [0.5, 1.0, 0.2] {
        run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "gap": format!("{g} mm")}));
        assert!(no_errors_or_warnings(&s), "{g}: {:?}", s.model.results);
        let lengths = bend_lengths(&mut s);
        assert_eq!(lengths.len(), 8, "{g}: {lengths:?}");
        for (got, want) in lengths[4..].iter().zip([114.0, 84.0, 114.0, 84.0]) {
            assert!((got - (want - 2.0 * g / SQRT_2)).abs() < 1e-6, "{g}: {lengths:?}");
        }
    }
    // A gap of zero can't be kept: closed with none, two flanges would touch. The rule refuses
    // it and keeps the gap it had.
    let e = s.execute("sheet.manage_rules", &json!({"name": "AL2", "gap": "0 mm"})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("the gap must be at least 0.01 mm"), "{e}");
    let lengths = bend_lengths(&mut s);
    for (got, want) in lengths[4..].iter().zip([114.0, 84.0, 114.0, 84.0]) {
        assert!((got - (want - 2.0 * 0.2 / SQRT_2)).abs() < 1e-6, "{lengths:?}");
    }
}

#[test]
fn returns_on_a_notched_tray_close_at_the_corner_away_from_the_notch() {
    // A 500 x 400 tray (#8823) with a 100 x 100 notch out of one corner: walls 20 high on its six
    // edges, then returns 15 high turned in on all but the notch's side on x = 400. In the flat,
    // the walls on either side of the notch's inner corner both unfold into the notch, so the
    // return on y = 300 lies over the wall on x = 400 there whatever happens at its other end.
    // That overlap used to keep the return's corner at (500, 300) open ("closed, the flanges
    // would overlap in the flat pattern"), and the two returns ran through each other there.
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true}),
    );
    let pts: [(f64, f64); 6] = [(0.0, 0.0), (500.0, 0.0), (500.0, 300.0), (400.0, 300.0), (400.0, 400.0), (0.0, 400.0)];
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": pts.map(|p| [p.0, p.1]), "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    // The middle of edge k, `into` in from it (toward the base) and `z` up.
    let pick = |k: usize, into: f64, z: f64| {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        let l = (b.0 - a.0).det_hypot(b.1 - a.1);
        json!([(a.0 + b.0) / 2.0 - (b.1 - a.1) / l * into, (a.1 + b.1) / 2.0 + (b.0 - a.0) / l * into, z])
    };
    let walls: Vec<Value> = (0..6).map(|k| pick(k, 0.0, 2.0)).collect();
    run(&mut s, "sheet.flange", json!({"edges": walls, "height": 20, "angle": "90 deg"}));
    let returns: Vec<Value> = [0, 1, 2, 4, 5].iter().map(|&k| pick(k, 2.0, 20.0)).collect();
    run(&mut s, "sheet.flange", json!({"edges": returns, "height": 15, "angle": "90 deg"}));
    let warnings: Vec<String> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    assert!(s.model.results.iter().all(|r| r.error.is_none()) && warnings.is_empty(), "{warnings:?}");
    // The returns on x = 500 and y = 300 (z 18 … 20) are mitred on the diagonal through their
    // corner, the rule's gap apart: open on it, material on either side of it.
    assert!(!contains(&s, [490.0, 290.0, 19.0]), "the returns run through each other at (500, 300)");
    assert!(contains(&s, [490.0, 285.0, 19.0]) && contains(&s, [485.0, 290.0, 19.0]));
    // The other corners close as before, and the part is one valid solid.
    assert!(!contains(&s, [10.0, 10.0, 19.0]) && !contains(&s, [490.0, 10.0, 19.0]) && !contains(&s, [10.0, 390.0, 19.0]));
    let state = s.model.state();
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1);
}

#[test]
fn bad_per_edge_input_is_refused_and_plain_edges_stay_plain() {
    let mut s = Session::default();
    alu_base(&mut s);
    let err = |s: &mut Session, edges: Value| {
        s.execute("sheet.flange", &json!({"edges": edges, "height": 38.6, "angle": "90 deg"})).err().map(|e| e.to_string()).unwrap_or_default()
    };
    // The wrong kind of value, or no expression at all: the edge and the key are named.
    let e = err(&mut s, json!([[60, 0, 2], {"point": [120, 45, 2], "angle": "10 mm"}]));
    assert!(e.contains("edges[1].angle"), "{e}");
    let e = err(&mut s, json!([{"point": [60, 0, 2], "height": "30 deg"}]));
    assert!(e.contains("edges[0].height"), "{e}");
    let e = err(&mut s, json!([{"point": [60, 0, 2], "angle": "nope"}]));
    assert!(e.contains("edges[0].angle"), "{e}");
    let e = err(&mut s, json!([{"point": [60, 0, 2], "angle": [1, 2]}]));
    assert!(e.contains("edges[0]") && e.contains("`angle` must be a number or an expression"), "{e}");
    // An unknown key, a point that is none, an angle without `point`, something that is no edge.
    let e = err(&mut s, json!([{"point": [60, 0, 2], "twist": 3}]));
    assert!(e.contains("edges[0]") && e.contains("unknown key `twist`"), "{e}");
    let e = err(&mut s, json!([{"point": [60, 0], "angle": "60 deg"}]));
    assert!(e.contains("edges[0]") && e.contains("`point` must be [x, y, z]"), "{e}");
    let e = err(&mut s, json!([{"x": 60, "y": 0, "z": 2, "angle": "60 deg"}]));
    assert!(e.contains("edges[0]") && e.contains("unknown key"), "{e}");
    let e = err(&mut s, json!([{"angle": "60 deg"}]));
    assert!(e.contains("edges[0]") && e.contains("`point` must be [x, y, z]"), "{e}");
    let e = err(&mut s, json!(["edge"]));
    assert!(e.contains("edges[0]"), "{e}");
    let e = err(&mut s, json!([]));
    assert!(e.contains("1…1000"), "{e}");
    // Evaluated: an angle outside 0…180° and a height under the bend's, each naming its edge.
    let e = err(&mut s, json!([[60, 0, 2], {"point": [120, 45, 2], "angle": "200 deg"}]));
    assert!(e.contains("edge 2") && e.contains("angle must be between 0 and 180"), "{e}");
    let e = err(&mut s, json!([{"point": [60, 0, 2], "height": "2 mm"}, [120, 45, 2]]));
    assert!(e.contains("edge 1") && e.contains("height must be at least"), "{e}");
    // None of it added a feature.
    assert_eq!(s.doc.features.len(), 2, "{:?}", s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
    // Plain points, `{x, y, z}` points and `{point}` without values are saved as the points they were.
    run(&mut s, "sheet.flange", json!({"edges": [[60, 0, 2], {"x": 120, "y": 45, "z": 2}, {"point": [60, 90, 2]}], "height": 20, "angle": "90 deg"}));
    let edges = serde_json::to_value(s.doc.features.last().map(|f| f.kind.clone())).unwrap()["edges"].clone();
    assert_eq!(edges, json!([[60.0, 0.0, 2.0], [120.0, 45.0, 2.0], [60.0, 90.0, 2.0]]));
}

#[test]
fn editing_a_flange_keeps_each_edges_own_values_with_its_edge() {
    let mut s = four_angles_in_one_feature();
    let id = s.doc.features.last().map(|f| f.id).unwrap_or(0);
    // Give the first edge 80° and take the 90° off the second.
    let edges = json!([
        {"point": [60, 0, 2], "angle": "80 deg"},
        [120, 45, 2],
        {"point": [60, 90, 2], "angle": "105 deg", "height": "30 mm"},
        {"point": [0, 45, 2], "angle": "120 deg", "height": "25 mm"}
    ]);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"edges": edges}}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    assert_eq!(bend_angles(&mut s), [80.0, 75.0, 105.0, 120.0]);
    let kind = |s: &Session| serde_json::to_value(s.doc.features.last().map(|f| f.kind.clone())).unwrap();
    assert_eq!(kind(&s)["edges"][1], json!([120.0, 45.0, 2.0]), "no value of its own: a plain point again");
    let (v, outline) = (volume(&mut s), outline_points(&flat(&mut s)));
    // The same edges in another order are the same part: each value follows its edge.
    let edges = json!([
        {"point": [0, 45, 2], "angle": "120 deg", "height": "25 mm"},
        {"point": [60, 90, 2], "angle": "105 deg", "height": "30 mm"},
        {"point": [60, 0, 2], "angle": "80 deg"},
        [120, 45, 2]
    ]);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"edges": edges}}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    assert_eq!(bend_angles(&mut s), [120.0, 105.0, 80.0, 75.0]);
    assert!(rel(volume(&mut s), v) < 1e-9, "{} vs {v}", volume(&mut s));
    assert!(same_points(&outline_points(&flat(&mut s)), &outline));
    // A bad edit is refused and leaves the feature as it was.
    let before = kind(&s);
    assert!(s.execute("timeline.edit", &json!({"feature": id, "set": {"edges": [{"point": [60, 0, 2], "angle": "80 deg", "colour": 1}]}})).is_err());
    assert!(s.execute("timeline.edit", &json!({"feature": id, "set": {"edges": [{"point": [60, 0, 2], "angle": "250 deg"}]}})).is_err());
    assert_eq!(kind(&s), before);
    assert_eq!(bend_angles(&mut s), [120.0, 105.0, 80.0, 75.0]);
}

#[test]
fn designs_without_per_edge_values_are_read_and_written_as_before() {
    let mut s = Session::default();
    alu_base(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[60, 0, 2], [120, 45, 2], [60, 90, 2], [0, 45, 2]], "height": 38.6, "angle": "72 deg"}));
    let v = volume(&mut s);
    let text = s.doc.to_json();
    let mut design: Value = serde_json::from_str(&text).unwrap();
    let flange = design["features"].as_array().and_then(|f| f.iter().position(|f| f["type"] == "sheet_flange")).unwrap();
    assert_eq!(design["features"][flange]["edges"], json!([[60.0, 0.0, 2.0], [120.0, 45.0, 2.0], [60.0, 90.0, 2.0], [0.0, 45.0, 2.0]]));
    let mut same = Session::new(solidcraft_doc::Document::from_json(&text).unwrap());
    assert!(rel(volume(&mut same), v) < 1e-12);
    // A design file whose last edge carries its own angle is the part the command makes.
    design["features"][flange]["edges"][3] = json!({"point": [0.0, 45.0, 2.0], "angle": "100 deg"});
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap());
    assert!(no_errors_or_warnings(&opened), "{:?}", opened.model.results);
    let mut made = Session::default();
    alu_base(&mut made);
    let edges = json!([[60, 0, 2], [120, 45, 2], [60, 90, 2], {"point": [0, 45, 2], "angle": "100 deg"}]);
    run(&mut made, "sheet.flange", json!({"edges": edges, "height": 38.6, "angle": "72 deg"}));
    let (vo, vm) = (volume(&mut opened), volume(&mut made));
    assert!(rel(vo, vm) < 1e-9 && rel(vo, v) > 1e-4, "{vo} vs {vm} vs {v}");
    // A key this build doesn't know is refused, not dropped.
    design["features"][flange]["edges"][3] = json!({"point": [0.0, 45.0, 2.0], "twist": "3 deg"});
    assert!(solidcraft_doc::Document::from_json(&design.to_string()).is_err());
}

/// Names of the hole's side faces (curved, smaller than the bend faces) in `Body1`.
fn hole_face_names(s: &mut Session) -> Vec<String> {
    let faces = run(s, "model.faces", json!({"body": "Body1"}));
    let faces = faces["faces"].as_array().cloned().unwrap_or_default();
    faces
        .iter()
        .filter(|f| f["plane_normal"].is_null() && f["area"].as_f64().is_some_and(|a| a < 100.0))
        .map(|f| f["name"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn a_hole_on_a_folded_panel_keeps_the_name_of_its_sketch_circle() {
    // A Ø10 hole at x = 20 on a 100 x 60 plate; the fold at x = 40 stands that (smaller) side up.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    let circle = run(&mut s, "sketch.circle.center", json!({"center": [20, 30], "radius": 5}));
    let curve = circle["curves"][0].as_str().unwrap_or("c1").to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    let side = format!(":side:{curve}#");
    let flat = hole_face_names(&mut s);
    assert_eq!(flat.len(), 2, "{flat:?}");
    assert!(flat.iter().all(|n| n.contains(&side)), "before the fold: {flat:?}");
    fold_line(&mut s);
    run(&mut s, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl"}));
    assert!(bbox(&mut s)["max"][2].as_f64().unwrap_or(0.0) > 20.0, "the hole's panel stands up");
    let folded = hole_face_names(&mut s);
    assert_eq!(folded.len(), 2, "{folded:?}");
    assert!(folded.iter().all(|n| n.contains(&side)), "after the fold the hole is still circle {curve}: {folded:?} (before: {flat:?})");
}

#[test]
fn a_box_cut_straight_through_a_flat_sheet_is_a_cutout_like_the_extrude_cut() {
    // A 10 x 10 box perpendicular to the sheet and through its whole thickness removes exactly
    // what a sketch rectangle extruded through all removes, which is accepted today.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "solid.box", json!({"corner": [20, 20, -1], "length": 10, "width": 10, "height": 5, "operation": "cut"}));
    let mut extruded = Session::default();
    base(&mut extruded, 100.0, 60.0);
    rectangle_tool(&mut extruded, "Hole", [20.0, 20.0], [30.0, 30.0]);
    run(&mut extruded, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    for session in [&mut s, &mut extruded] {
        assert!((volume(session) - 14750.0).abs() < 1e-6);
        assert_eq!(flat(session)["cutouts"].as_array().map(Vec::len), Some(1));
    }
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - 14750.0).abs() < 1e-6);
    // A cylinder along the sheet normal is a round hole, exact in the flat pattern and DXF.
    run(&mut s, "solid.cylinder", json!({"base": [70, 30, -1], "radius": 5, "height": 5, "operation": "cut"}));
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(2));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert!(dxf_count(&dxf, |shape| matches!(shape, DxfShape::Circle { .. })) > 0, "the hole stays a circle");
    assert!((volume(&mut s) - (14750.0 - PI * 25.0 * 2.5)).abs() < 0.5);
    // A box that only dents the top face is a pocket of constant depth.
    run(&mut s, "solid.box", json!({"corner": [50, 10, 1.5], "length": 10, "width": 10, "height": 5, "operation": "cut"}));
    let f = flat(&mut s);
    assert_eq!(f["pockets"].as_array().map(Vec::len), Some(1));
    assert_eq!(f["pockets"][0]["depth_mm"], 1.0);
    // A box across a folded bend that reaches the sheet's edge is a notch, closed along the flat's
    // outline (#21032). The flange runs the whole edge y = 0, so the sheet's section is the same all
    // along x: the plate from y = 5 (the tangent line, R + T in from the edge) to 60, a quarter
    // annulus of radii 2.5 and 5 for the bend, and a leg 20 - (R + T) = 15 long, all 2.5 thick.
    let mut tilted = Session::default();
    base(&mut tilted, 100.0, 60.0);
    run(&mut tilted, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    let (bend, leg) = (PI / 4.0 * (5.0 * 5.0 - 2.5 * 2.5), 15.0 * 2.5);
    let v0 = exact_volume(&tilted);
    assert!((v0 - 100.0 * (55.0 * 2.5 + bend + leg)).abs() < 1e-6 * v0, "the sheet: {v0}");
    // The box x 40 to 60, y -10 to 10, z -5 to 35 takes 20 mm of the section for y < 10: the bend,
    // the whole leg, and the plate from y = 5 to 10: 20 x (14.726 + 37.5 + 12.5) = 1294.524 mm³.
    run(&mut tilted, "solid.box", json!({"corner": [40, -10, -5], "length": 20, "width": 20, "height": 40, "operation": "cut"}));
    let removed = 20.0 * (bend + leg + 5.0 * 2.5);
    let v1 = exact_volume(&tilted);
    assert!(((v0 - v1) - removed).abs() < 1e-6 * v0, "removed {} vs {removed}", v0 - v1);
    let m = run(&mut tilted, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
    run(&mut tilted, "sheet.unfold", json!({}));
    run(&mut tilted, "sheet.refold", json!({}));
    assert!((exact_volume(&tilted) - v1).abs() < 1e-4 * v1, "after refold: {} vs {v1}", exact_volume(&tilted));
    // A cylinder lying in the sheet is still 3D machining, refused atomically.
    let error = s
        .execute("solid.cylinder", &json!({"base": [10, 50, 1.25], "axis": "X", "radius": 1, "height": 20, "operation": "cut"}))
        .unwrap_err()
        .to_string();
    // R 1 about z 1.25 reaches z 0.25 to 2.25, neither face: a hollow in the metal, whose walls
    // don't run through the sheet.
    assert!(error.contains("don't run through"), "{error}");
}

#[test]
fn flat_pattern_reports_a_round_hole_as_a_circle() {
    // The DXF export already writes this hole as a CIRCLE; the JSON flat pattern should say
    // "circle, centre (50, 30), radius 1.6" too, not only a sampled polyline: any object in the
    // cut-out's shape that has a `center` and a `radius` counts.
    fn circles(v: &Value, out: &mut Vec<([f64; 2], f64)>) {
        match v {
            Value::Object(m) => {
                let center = m.get("center").and_then(Value::as_array).and_then(|c| Some([c.first()?.as_f64()?, c.get(1)?.as_f64()?]));
                if let (Some(center), Some(radius)) = (center, m.get("radius").and_then(Value::as_f64)) {
                    out.push((center, radius));
                }
                m.values().for_each(|v| circles(v, out));
            }
            Value::Array(a) => a.iter().for_each(|v| circles(v, out)),
            _ => {}
        }
    }
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 30], "radius": 1.6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert!(dxf_count(&dxf, |shape| matches!(shape, DxfShape::Circle { .. })) > 0, "the DXF keeps the circle");
    let f = flat(&mut s);
    let cutouts = f["cutouts"].as_array().cloned().unwrap_or_default();
    assert_eq!(cutouts.len(), 1);
    // The point list stays for existing readers; `cutout_shapes` carries the exact shape.
    assert!(cutouts[0].as_array().is_some_and(|p| p.len() > 8));
    let shapes = f["cutout_shapes"].as_array().cloned().unwrap_or_default();
    assert_eq!(shapes.len(), 1);
    let mut found = Vec::new();
    circles(&shapes[0], &mut found);
    let shown: String = shapes[0].to_string().chars().take(120).collect();
    assert!(
        found.iter().any(|(c, r)| (c[0] - 50.0).abs() < 1e-9 && (c[1] - 30.0).abs() < 1e-9 && (r - 1.6).abs() < 1e-9),
        "the round hole is not reported as a circle: {shown} ..."
    );
    // A slot is its two lines and two half-circle arcs, exactly.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.slot.overall", json!({"p0": [10, 10], "p1": [30, 10], "width": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    let f = flat(&mut s);
    let shapes = f["cutout_shapes"].as_array().cloned().unwrap_or_default();
    assert_eq!(shapes.len(), f["cutouts"].as_array().map_or(0, Vec::len));
    let slot = shapes.iter().find(|s| s.get("segments").is_some()).cloned().unwrap_or_default();
    let segments = slot["segments"].as_array().cloned().unwrap_or_default();
    assert_eq!(segments.iter().filter(|s| s.get("line").is_some()).count(), 2, "{slot}");
    let arcs: Vec<&Value> = segments.iter().filter_map(|s| s.get("arc")).collect();
    assert_eq!(arcs.len(), 2, "{slot}");
    assert!(
        arcs.iter()
            .all(|a| (a["radius"].as_f64().unwrap_or(0.0) - 2.0).abs() < 1e-9 && (a["sweep_deg"].as_f64().unwrap_or(0.0).abs() - 180.0).abs() < 1e-6)
    );
}

#[test]
fn a_flange_asked_for_0_8_mm_is_0_8_mm_or_refused_never_silently_2_5_mm() {
    // `thickness` on sheet.flange may become an inline override of the rule, or be refused as
    // an unknown parameter; either is fine. Building the default 2.5 mm sheet silently is not.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    match s.execute("sheet.flange", &json!({"sketch": "Base", "thickness": 0.8})) {
        Ok(_) => {
            assert!((flat(&mut s)["thickness"].as_f64().unwrap_or(f64::NAN) - 0.8).abs() < 1e-9);
            assert!((volume(&mut s) - 100.0 * 60.0 * 0.8).abs() < 1e-6, "built at {} mm3", volume(&mut s));
        }
        Err(e) => assert!(e.to_string().contains("thickness"), "{e}"),
    }
}

/// A 100 x 60 base on XY under a rule 2 mm thick, R 2, K 0.4.
fn r2_base(s: &mut Session) {
    run(s, "sheet.manage_rules", json!({"name": "R2", "thickness": "2 mm", "k_factor": 0.4, "bend_radius": "2 mm", "active": true}));
    base(s, 100.0, 60.0);
}

/// The top (z) of the sheet and its flat length across the flanged edge.
fn top_and_flat(s: &mut Session) -> (f64, f64) {
    let top = bbox(s)["max"][2].as_f64().unwrap_or(f64::NAN);
    (top, flat(s)["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN))
}

#[test]
fn an_edge_flange_height_is_measured_from_the_outer_sharp_the_inner_sharp_or_the_bend_tangent() {
    // T = 2, R = 2, K = 0.4, height 20 on the edge y = 0, inside position (setback (R + T)·tan(θ/2)).
    // Before the leg: outer (R + T)·tan(θ/2), inner R·tan(θ/2), tangent the outer's up to 90° and
    // R + T past it.
    // The bend's axis is at z = T + R = 4; its far edge is the leg along the flange from the bend's
    // end, so the top of the part is 4 − min((R + T)·cos θ, R·cos θ) + leg·sin θ, and the flat is
    // 60 − setback + θ·(R + K·T) + leg.
    let (t, r, k) = (2.0, 2.0, 0.4);
    for deg in [90.0f64, 60.0, 120.0] {
        let th = deg.to_radians();
        let half = (th / 2.0).det_tan();
        for (from, before) in [("outer", (r + t) * half), ("inner", r * half), ("tangent", if deg <= 90.0 { (r + t) * half } else { r + t })] {
            let what = format!("{deg}° from {from}");
            let mut s = Session::default();
            r2_base(&mut s);
            run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": format!("{deg} deg"), "height_from": from}));
            let leg = 20.0 - before;
            let top = r + t - ((r + t) * th.det_cos()).min(r * th.det_cos()) + leg * th.det_sin();
            let length = 60.0 - (r + t) * half + th * (r + k * t) + leg;
            let (got_top, got_flat) = top_and_flat(&mut s);
            assert!((got_top - top).abs() < 1e-6, "{what}: top {got_top}, want {top}");
            assert!((got_flat - length).abs() < 1e-6, "{what}: flat {got_flat}, want {length}");
        }
    }
    // At 90°: legs 16, 18 and 16, so the far edge is at z = 20, 22 and 20.
    let tops: Vec<f64> = ["outer", "inner", "tangent"]
        .iter()
        .map(|from| {
            let mut s = Session::default();
            r2_base(&mut s);
            run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "height_from": from}));
            top_and_flat(&mut s).0
        })
        .collect();
    for (got, want) in tops.iter().zip([20.0, 22.0, 20.0]) {
        assert!((got - want).abs() < 1e-6, "{tops:?}");
    }
}

#[test]
fn an_edge_flange_measured_from_the_outer_sharp_saves_and_builds_as_before() {
    let build = |extra: Option<&str>| {
        let mut s = Session::default();
        r2_base(&mut s);
        let mut p = json!({"edges": [[50, 0, 2]], "height": 20, "angle": "75 deg"});
        if let Some(from) = extra {
            p["height_from"] = json!(from);
        }
        run(&mut s, "sheet.flange", p);
        let kind = serde_json::to_value(s.doc.features.last().map(|f| f.kind.clone())).unwrap_or_default();
        let (top, length) = top_and_flat(&mut s);
        (kind, top, length, volume(&mut s))
    };
    let (plain, top, length, v) = build(None);
    assert!(plain.get("height_from").is_none(), "{plain}");
    let (outer, top_o, length_o, v_o) = build(Some("OUTER"));
    assert_eq!(plain, outer);
    assert_eq!((top, length, v), (top_o, length_o, v_o));
    let (inner, ..) = build(Some("inner"));
    assert_eq!(inner["height_from"], "inner", "{inner}");
}

#[test]
fn an_edge_flange_too_short_for_its_height_datum_or_with_an_unknown_one_is_refused() {
    let mut s = Session::default();
    r2_base(&mut s);
    let (features, v) = (s.doc.features.len(), volume(&mut s));
    let err = |s: &mut Session, p: Value| match s.execute("sheet.flange", &p) {
        Ok(v) => panic!("{p} was accepted: {v}"),
        Err(e) => e.to_string(),
    };
    // From the inner sharp at 90° the bend takes R·tan 45° = 2; from the tangent past 90°, R + T = 4.
    let e = err(&mut s, json!({"edges": [[50, 0, 2]], "height": 1.5, "height_from": "inner"}));
    assert!(e.contains("from the inner sharp must be at least 2.000 mm"), "{e}");
    let e = err(&mut s, json!({"edges": [[50, 0, 2]], "height": 3, "angle": "120 deg", "height_from": "tangent"}));
    assert!(e.contains("from the bend's tangent must be at least 4.000 mm"), "{e}");
    // From the outer sharp the message is the one it always was.
    let e = err(&mut s, json!({"edges": [[50, 0, 2]], "height": 3.9, "height_from": "outer"}));
    assert!(e.contains("height must be at least 4.000 mm"), "{e}");
    let e = err(&mut s, json!({"edges": [[50, 0, 2]], "height": 20, "height_from": "middle"}));
    assert!(e.contains("`height_from` must be outer, inner or tangent"), "{e}");
    let e = err(&mut s, json!({"edges": [[50, 0, 2]], "height": 20, "height_from": 3}));
    assert!(e.contains("`height_from`"), "{e}");
    assert_eq!(s.doc.features.len(), features);
    assert!(rel(volume(&mut s), v) < 1e-12);
    // Up to 90° the tangent is the outer sharp: at 90° the bend takes R + T = 4, at 60° 4·tan 30°.
    let e = err(&mut s, json!({"edges": [[50, 0, 2]], "height": 3.9, "height_from": "tangent"}));
    assert!(e.contains("from the bend's tangent must be at least 4.000 mm"), "{e}");
    let e = err(&mut s, json!({"edges": [[50, 0, 2]], "height": 2.3, "angle": "60 deg", "height_from": "tangent"}));
    assert!(e.contains("from the bend's tangent must be at least 2.309 mm"), "{e}");
    assert_eq!(s.doc.features.len(), features);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 4, "height_from": "tangent"}));
    assert_eq!(s.doc.features.len(), features + 1);
}

#[test]
fn an_edge_flange_on_a_base_shallower_than_its_bends_setback_is_refused() {
    // #34690. T = 2, R = 3, K = 0.5; a 100 × L base and a 90° flange 20 high from the outer
    // sharp, inside position, on the edge y = L. The bend starts (R + T)·tan 45° = 5 in from the
    // edge, at y = L − 5: a base under 5 deep has no flat for it to start on.
    // Where it fits, the volume is the flat base 2·100·(L − 5), the bend 100·π/4·(5² − 3²) = 400π
    // and the flange's leg 100·2·(20 − 5) = 3000.
    let build = |l: f64| {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "R3", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "3 mm", "active": true}));
        base(&mut s, 100.0, l);
        let (features, v) = (s.doc.features.len(), volume(&mut s));
        let p = json!({"edges": [[50.0, l, 2.0]], "height": 20, "angle": "90 deg", "position": "inside", "height_from": "outer"});
        let got = s.execute("sheet.flange", &p).map(|_| ()).map_err(|e| e.to_string());
        (s, features, v, got)
    };
    for l in [2.0, 4.0, 4.9] {
        let (mut s, features, v, got) = build(l);
        let e = match got {
            Ok(()) => panic!("a flange on a base {l} deep was accepted: {}", volume(&mut s)),
            Err(e) => e,
        };
        assert!(e.contains("must reach at least 5.000 mm in from the edge"), "{l}: {e}");
        assert_eq!(s.doc.features.len(), features, "{l}");
        assert!(rel(volume(&mut s), v) < 1e-12, "{l}");
    }
    for l in [5.0, 6.0] {
        let (mut s, features, _, got) = build(l);
        assert_eq!(got, Ok(()), "{l}");
        assert_eq!(s.doc.features.len(), features + 1, "{l}");
        let want = 200.0 * (l - 5.0) + 400.0 * PI + 3000.0;
        let v = volume(&mut s);
        assert!(rel(v, want) < 1e-9, "{l}: {v} vs {want}");
    }
}

/// The same base, 4 mm deep, in a design saved by 0.69.0 (#34690). T = 2, R = 3: the bend starts 5 mm in from the edge. 0.69.0 built
/// the flange without its base, reaching to y = -1. Opened, it is shown as saved, the rebuild says
/// it came out differently and keeps it, and Undo shows the base alone with the flange's reason.
#[test]
fn a_flange_on_a_base_too_shallow_for_its_bend_saved_by_0_69_0_is_kept_when_opened() {
    let holds = |s: &mut Session, when: &str, want: f64, faces: u64| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{when}: {m}");
        let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
        assert!(rel(v, want) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/flange-on-shallow-base-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // The bend 100·π/4·(5² − 3²) and the leg 100·2·15, without the base.
    let saved = 400.0 * PI + 3000.0;
    holds(&mut s, "when opened", saved, 8);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    holds(&mut s, "kept as saved", saved, 8);
    run(&mut s, "edit.undo", json!({}));
    // The base alone: 100 × 4 × 2.
    holds(&mut s, "rebuilt", 800.0, 6);
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect();
    assert!(errors.len() == 1 && errors[0].contains("must reach at least 5.000 mm in from the edge"), "{errors:?}");
}

#[test]
fn an_edge_flange_measured_from_the_tangent_does_not_jump_as_its_angle_passes_90_degrees() {
    // T = 2, R = 2, K = 0.4, height 20 from the tangent, inside position. Before the leg:
    // (R + T)·tan(θ/2) up to 90° (the outer sharp), R + T past it; at 90° both are 4, so the leg,
    // the top and the flat change smoothly through 90°.
    let (t, r, k) = (2.0, 2.0, 0.4);
    let build = |deg: f64| {
        let th = deg.to_radians();
        let half = (th / 2.0).det_tan();
        let before = if deg <= 90.0 { (r + t) * half } else { r + t };
        let leg = 20.0 - before;
        let top = r + t - ((r + t) * th.det_cos()).min(r * th.det_cos()) + leg * th.det_sin();
        let length = 60.0 - (r + t) * half + th * (r + k * t) + leg;
        let mut s = Session::default();
        r2_base(&mut s);
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": format!("{deg} deg"), "height_from": "tangent"}));
        let (got_top, got_flat) = top_and_flat(&mut s);
        assert!((got_top - top).abs() < 1e-6, "{deg}°: top {got_top}, want {top}");
        assert!((got_flat - length).abs() < 1e-6, "{deg}°: flat {got_flat}, want {length}");
        (got_top, got_flat)
    };
    // 60°: leg 20 − 4·tan 30° = 17.691, as from the outer sharp; the inner face's end is highest
    // at the bend, 4 − R·cos 60° = 3.
    let (top60, _) = build(60.0);
    let want = 4.0 - 2.0 * 0.5 + (20.0 - 4.0 * (30f64.to_radians()).det_tan()) * (60f64.to_radians()).det_sin();
    assert!((top60 - want).abs() < 1e-6, "60°: top {top60}, want {want}");
    // 90°: leg 16, top 20.
    let (top90, flat90) = build(90.0);
    assert!((top90 - 20.0).abs() < 1e-6, "90°: top {top90}");
    // A thousandth of a degree either side moves the top and the flat by hundredths at most.
    for deg in [90.0 - 1e-3, 90.0 + 1e-3] {
        let (top, flat) = build(deg);
        assert!((top - top90).abs() < 1e-2 && (flat - flat90).abs() < 1e-2, "{deg}°: top {top} flat {flat}, at 90° {top90} {flat90}");
    }
}

#[test]
fn edge_flange_material_outside_and_tangent_positions_start_the_bend_where_they_say() {
    // T = 2, R = 2, K = 0.4, height 20 from the outer sharp on the edge y = 0. Setback (where the
    // bend starts, inside the edge): material_outside R·tan(θ/2), tangent R + T, outside 0, and
    // bend_outside the same as outside. The flange's outermost point (least y) is the setback less
    // what reaches furthest out: R + T past 90° (the bend's outside a quarter turn in), at 90°
    // the outer face, R + T. The flat is 60 − setback + θ·(R + K·T) + 20 − (R + T)·tan(θ/2).
    let (t, r, k) = (2.0, 2.0, 0.4);
    for deg in [90.0f64, 120.0] {
        let th = deg.to_radians();
        let half = (th / 2.0).det_tan();
        for (position, setback) in [("material_outside", r * half), ("tangent", r + t), ("outside", 0.0), ("bend_outside", 0.0)] {
            let what = format!("{deg}° {position}");
            let mut s = Session::default();
            r2_base(&mut s);
            run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": format!("{deg} deg"), "position": position}));
            let least_y = bbox(&mut s)["min"][1].as_f64().unwrap_or(f64::NAN);
            assert!((least_y - (setback - (r + t))).abs() < 1e-6, "{what}: least y {least_y}");
            let length = flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN);
            let want = 60.0 - setback + th * (r + k * t) + 20.0 - (r + t) * half;
            assert!((length - want).abs() < 1e-6, "{what}: flat {length}, want {want}");
            let saved = serde_json::to_value(s.doc.features.last().map(|f| f.kind.clone())).unwrap_or_default();
            assert_eq!(saved["position"], if position == "bend_outside" { "outside" } else { position }, "{what}");
        }
    }
    // Below 90° the tangent position puts the bend's end on the edge's face: at 60° the setback
    // is (R + T)·sin 60° = 3.464, the leg 20 − (R + T)·tan 30° = 17.691 leans on out past the
    // face, so the least y is −leg·cos 60° = −8.845. Through 90° the setback does not jump.
    let th = 60f64.to_radians();
    let (setback, leg) = ((r + t) * th.det_sin(), 20.0 - (r + t) * (th / 2.0).det_tan());
    let mut s = Session::default();
    r2_base(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": "60 deg", "position": "tangent"}));
    let least_y = bbox(&mut s)["min"][1].as_f64().unwrap_or(f64::NAN);
    assert!((least_y + leg * th.det_cos()).abs() < 1e-6, "60° tangent: least y {least_y}, want {}", -leg * th.det_cos());
    let length = flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN);
    let want = 60.0 - setback + th * (r + k * t) + leg;
    assert!((length - want).abs() < 1e-6, "60° tangent: flat {length}, want {want}");
    let flat_at = |deg: f64| {
        let mut s = Session::default();
        r2_base(&mut s);
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": format!("{deg} deg"), "position": "tangent"}));
        flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN)
    };
    let (below, at, above) = (flat_at(90.0 - 1e-3), flat_at(90.0), flat_at(90.0 + 1e-3));
    assert!((below - at).abs() < 1e-2 && (above - at).abs() < 1e-2, "flats {below} {at} {above}");
    // The default is still inside, and an unknown position is refused without a feature.
    let mut s = Session::default();
    r2_base(&mut s);
    let features = s.doc.features.len();
    let e = s.execute("sheet.flange", &json!({"edges": [[50, 0, 2]], "height": 20, "position": "flush"})).unwrap_err().to_string();
    assert!(e.contains("`position` must be inside, outside, middle, material_outside or tangent"), "{e}");
    assert_eq!(s.doc.features.len(), features);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
    let saved = serde_json::to_value(s.doc.features.last().map(|f| f.kind.clone())).unwrap_or_default();
    assert_eq!(saved["position"], "inside");
    assert!((bbox(&mut s)["min"][1].as_f64().unwrap_or(f64::NAN)).abs() < 1e-6);
}

#[test]
fn edge_flange_offset_moves_the_bend_out_past_its_position() {
    // T = 2, R = 2, K = 0.4, height 20 from the outer sharp on the edge y = 0, as above. An
    // offset d moves the bend d further out than the position starts it, and the base grows by
    // that strip: the least y and the flat both move by d, and the volume by 100·d·T.
    let (t, r, k) = (2.0, 2.0, 0.4);
    for deg in [90.0f64, 120.0] {
        let th = deg.to_radians();
        let half = (th / 2.0).det_tan();
        for (position, setback) in [("inside", (r + t) * half), ("outside", 0.0), ("material_outside", r * half), ("tangent", r + t)] {
            let mut s = Session::default();
            r2_base(&mut s);
            run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": format!("{deg} deg"), "position": position}));
            let plain = volume(&mut s);
            for d in [3.0, -0.5] {
                let what = format!("{deg}° {position} offset {d}");
                let mut s = Session::default();
                r2_base(&mut s);
                run(
                    &mut s,
                    "sheet.flange",
                    json!({"edges": [[50, 0, 2]], "height": 20, "angle": format!("{deg} deg"), "position": position, "offset": format!("{d} mm")}),
                );
                let least_y = bbox(&mut s)["min"][1].as_f64().unwrap_or(f64::NAN);
                let reach = setback - d - (r + t);
                assert!((least_y - reach).abs() < 1e-6, "{what}: least y {least_y}, want {reach}");
                let length = flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN);
                let want = 60.0 - setback + d + th * (r + k * t) + 20.0 - (r + t) * half;
                assert!((length - want).abs() < 1e-6, "{what}: flat {length}, want {want}");
                assert!(rel(volume(&mut s), plain + 100.0 * d * t) < 1e-6, "{what}: volume {}, want {}", volume(&mut s), plain + 100.0 * d * t);
                let saved = serde_json::to_value(s.doc.features.last().map(|f| f.kind.clone())).unwrap_or_default();
                assert_eq!(saved["offset"], format!("{d} mm"), "{what}");
            }
        }
    }
}

#[test]
fn edge_flange_offset_past_the_bend_band_keeps_the_rim_names() {
    let names = |offset: Option<&str>| {
        let mut s = Session::default();
        r2_base(&mut s);
        let mut p = json!({"edges": [[50, 0, 2]], "height": 20, "position": "outside"});
        if let Some(d) = offset {
            p["offset"] = json!(d);
        }
        run(&mut s, "sheet.flange", p);
        let state = s.model.state();
        let mut names = solidcraft_doc::naming::face_names(&state.bodies[0]).as_ref().clone();
        names.sort_unstable();
        names
    };
    let plain = names(None);
    assert!(plain.iter().all(|n| !n.contains("/?")), "{plain:?}");
    for d in ["3 mm", "20 mm", "-6.5 mm"] {
        assert_eq!(names(Some(d)), plain, "offset {d}");
    }
}

#[test]
fn edge_flange_offset_is_a_parameter_carries_down_a_chain_and_is_saved_only_when_given() {
    let (t, r, k) = (2.0, 2.0, 0.4);
    let ba = FRAC_PI_2 * (r + k * t);
    // No offset: nothing saved, and the flat is the outside position's.
    let mut s = Session::default();
    r2_base(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "position": "outside"}));
    let saved = serde_json::to_value(s.doc.features.last().map(|f| f.kind.clone())).unwrap_or_default();
    assert!(saved.get("offset").is_none(), "{saved}");
    let plain = flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN);
    assert!((plain - (60.0 + ba + 16.0)).abs() < 1e-6, "{plain}");
    // The offset is the feature's last input: changing it rebuilds the flange.
    let mut s = Session::default();
    r2_base(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "position": "outside", "offset": "3 mm"}));
    let names = s.doc.features.last().map(|f| f.param_names.clone()).unwrap_or_default();
    let last = names.last().cloned().unwrap_or_default();
    run(&mut s, "parameters.change", json!({"name": last, "expression": "5 mm"}));
    let moved = flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN);
    assert!((moved - (plain + 5.0)).abs() < 1e-6, "{moved}");
    // A chain: each further bend takes the first one's offset, on the far edge of the one before.
    let mut s = Session::default();
    r2_base(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "position": "outside", "offset": "1 mm", "then": [{"height": 15}]}));
    let kinds: Vec<Value> = s.doc.features.iter().rev().take(2).map(|f| serde_json::to_value(&f.kind).unwrap_or_default()).collect();
    assert!(kinds.iter().all(|v| v["offset"] == "1 mm"), "{kinds:?}");
    // Refusals leave the design as it was: a base flange takes no offset, and an offset is a length.
    let mut s = Session::default();
    r2_base(&mut s);
    let features = s.doc.features.len();
    let e = s.execute("sheet.flange", &json!({"sketch": "Base", "offset": "3 mm"})).unwrap_err().to_string();
    assert!(e.contains("`offset` is only for edge flanges"), "{e}");
    assert!(s.execute("sheet.flange", &json!({"edges": [[50, 0, 2]], "height": 20, "offset": "30 deg"})).is_err());
    assert_eq!(s.doc.features.len(), features);
}

/// A new fold refuses a `fixed` point in a cut-out or past the outline, leaving the design
/// untouched (#263). A point on the sheet decides the side that stays as the fold is made: the
/// fold keeps that side and not the point, so a recompute that takes the material from under
/// where the point was keeps the side and says nothing about the point (#370).
#[test]
fn fold_refuses_a_new_fixed_point_off_the_sheet_and_keeps_only_its_side() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "100 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
    rectangle_tool(&mut s, "Window", [10.0, 15.0], [30.0, 45.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Window", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for fixed in [json!([20, 30, 2.5]), json!([150, 30, 2.5])] {
        let e = s.execute("sheet.fold", &json!({"points": [[40, 0, 2.5], [40, 60, 2.5]], "fixed": fixed})).unwrap_err().to_string();
        assert!(e.contains("fixed") && e.contains("not on the sheet"), "{fixed}: {e}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    run(&mut s, "sheet.fold", json!({"points": [[40, 0, 2.5], [40, 60, 2.5]], "fixed": [90, 30, 2.5], "name": "Fold1"}));
    assert!(run(&mut s, "timeline.inspect", json!({"feature": "Fold1"}))["warning"].is_null());
    let kept = s.doc.features.last().map(|f| f.kind.clone());
    assert!(
        matches!(kept, Some(solidcraft_doc::FeatureKind::SheetFold { fixed: None, stays: Some(solidcraft_doc::FoldSide::Right), .. })),
        "{kept:?}"
    );
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "80 mm"}));
    let fold = run(&mut s, "timeline.inspect", json!({"feature": "Fold1"}));
    assert!(fold["error"].is_null(), "{fold}");
    assert!(fold["warning"].as_str().is_none_or(|w| !w.contains("fixed point")), "{fold}");
}

/// A side given (`stays`) says which side of the fold stays, and `fixed` is then ignored: neither
/// checked against the sheet nor kept. On the 100 x 60 plate (T 2.5, R 2.5, K 0.44) folded at
/// x = 40 with `stays: right` and a fixed point at x = 150, past the plate's end (refused alone,
/// see `fold_refuses_a_new_fixed_point_off_the_sheet_and_keeps_only_its_side`), the fold is made
/// with its right side (x > 40, right of the line drawn along +y seen from the top) put, and no
/// warning. By hand, as in `fold_takes_the_bend_out_of_the_flat_sheet`: BA = (π/2)(2.5 + 0.44 ·
/// 2.5) = 5.6549; the left side stands up, its outer face at 40 + BA/2 − R − T = 37.8274 and its
/// top at T + R + 40 − BA/2 = 42.1726; the plate lies flat out to x = 100.
#[test]
fn a_fold_given_its_side_ignores_its_fixed_point() {
    let (t, r, k) = (2.5, 2.5, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    fold_line(&mut s);
    let out = run(&mut s, "sheet.fold", json!({"sketch": "FoldLine", "curve": "fl", "stays": "right", "fixed": [150, 30, 2.5]}));
    assert!(out["warning"].is_null(), "{out}");
    assert_eq!(fold_stays(&s), Some(solidcraft_doc::FoldSide::Right));
    let kept = s.doc.features.last().map(|f| f.kind.clone());
    assert!(matches!(kept, Some(solidcraft_doc::FeatureKind::SheetFold { fixed: None, .. })), "{kept:?}");
    let b = bbox(&mut s);
    assert!((b["min"][0].as_f64().unwrap_or(0.0) - (40.0 + ba / 2.0 - r - t)).abs() < 1e-6, "{b}");
    assert!((b["max"][2].as_f64().unwrap_or(0.0) - (t + r + 40.0 - ba / 2.0)).abs() < 1e-6, "{b}");
    assert!((b["max"][0].as_f64().unwrap_or(0.0) - 100.0).abs() < 1e-6, "{b}");
}

/// Points away from the sheet are refused atomically; points on any face of it, on a flange's
/// leg, or a hair off a face still pick the side that stays (#371).
#[test]
fn fold_fixed_point_must_touch_the_sheet_but_any_face_will_do() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for fixed in [json!([90, 30, 20]), json!([90, 30, -10])] {
        let e = s.execute("sheet.fold", &json!({"points": [[40, 0, 2.5], [40, 60, 2.5]], "fixed": fixed})).unwrap_err().to_string();
        assert!(e.contains("fixed") && e.contains("not on the sheet"), "{fixed}: {e}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    // The left (smaller) side stays: the right part stands up.
    for fixed in [json!([10, 30, 2.5]), json!([10, 30, 0]), json!([0, 30, 1.25]), json!([10, 30, 2.500001])] {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        run(&mut s, "sheet.fold", json!({"points": [[40, 0, 2.5], [40, 60, 2.5]], "fixed": fixed, "name": "Fold1"}));
        let bb = bbox(&mut s);
        assert!(bb["min"][0].as_f64().unwrap_or(f64::NAN).abs() < 1e-6 && bb["max"][0].as_f64().unwrap_or(f64::NAN) < 50.0, "{fixed}: {bb}");
        assert!(run(&mut s, "timeline.inspect", json!({"feature": "Fold1"}))["warning"].is_null(), "{fixed}");
    }
    // A point on an edge flange's leg (far above the base panel's slab) is on the sheet.
    let mut f = Session::default();
    run(&mut f, "parameters.change", json!({"name": "h", "expression": "20 mm"}));
    base(&mut f, 100.0, 60.0);
    run(&mut f, "sheet.flange", json!({"edges": [[100, 30, 2.5]], "height": "h"}));
    let bb = bbox(&mut f);
    let x = bb["max"][0].as_f64().unwrap_or(f64::NAN);
    run(&mut f, "sheet.fold", json!({"points": [[40, 0, 2.5], [40, 60, 2.5]], "fixed": [x, 30, 15], "name": "Fold1"}));
    assert!(run(&mut f, "timeline.inspect", json!({"feature": "Fold1"}))["warning"].is_null());
    // A shorter leg leaves where the point was in the air: the fold kept its side, not the point,
    // so it recomputes, keeps that side and says nothing about the point.
    run(&mut f, "parameters.change", json!({"name": "h", "expression": "10 mm"}));
    let fold = run(&mut f, "timeline.inspect", json!({"feature": "Fold1"}));
    assert!(fold["error"].is_null(), "{fold}");
    assert!(fold["warning"].as_str().is_none_or(|w| !w.contains("fixed point")), "{fold}");
    assert!((bbox(&mut f)["max"][0].as_f64().unwrap_or(f64::NAN) - x).abs() < 1e-6, "the right side stays");
}

/// The middle of the largest triangle of each flat face of the first body: well inside it.
fn flat_face_points(s: &Session) -> Vec<(usize, cad_values::Vec3, cad_values::Vec3)> {
    let state = s.model.state();
    let body = &state.bodies[0].body;
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    (0..body.face_count())
        .filter_map(|index| {
            let normal = body.planar_face(index)?.normal();
            let point = mesh
                .triangles
                .iter()
                .zip(&mesh.tri_face)
                .filter(|(_, f)| **f as usize == index)
                .filter_map(|(t, _)| mesh.tri(t))
                .max_by(|[a, b, c], [d, e, f]| (*b - *a).cross(*c - *a).len().total_cmp(&(*e - *d).cross(*f - *d).len()))
                .map(|[a, b, c]| (a + b + c) * (1.0 / 3.0))?;
            Some((index, point, normal))
        })
        .collect()
}

/// Every flat face of a sheet takes an attached sketch (#495): its panels, the rims along the
/// panels' straight edges (named after the base sketch line or the flange's far edge and ends) and
/// the flat ends of a bend, each by the model's name for it (#7990). Each lies on its face, facing out of the sheet, and a rim's sketch
/// follows the rim when the base grows. A press-pull on a rim pushes it out, and a plain hole into
/// a panel is kept as a cut-out of the flat pattern (#560).
#[test]
fn every_flat_face_of_a_sheet_takes_an_attached_sketch() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "100 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["p1"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "W"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    let faces = flat_face_points(&s);
    // The base: its two faces and three rims (the fourth edge bends); the flange: its two faces,
    // its far rim and two sides; the two ends of the bend.
    assert_eq!(faces.len(), 12);
    let mut on_side = None;
    for (index, point, normal) in faces {
        let made = run(&mut s, "sketch.create", json!({"plane": {"face": point, "body": "Body1", "index": index}}));
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(made["attachment"], "exact_face", "face {index} at {point:?}");
        let id = made["sketch"].as_u64().unwrap();
        let solidcraft_doc::FaceAttachmentStatus::Healthy { plane, .. } = s.placed_document().sketch_face_attachment(id, &s.model) else {
            panic!("face {index} at {point:?}")
        };
        assert!(plane.normal().dot(normal) > 1.0 - 1e-9 && (point - plane.origin).dot(normal).abs() < 1e-6, "face {index}: {plane:?}");
        if (point.x - 100.0).abs() < 1e-6 && point.y > 10.0 {
            on_side = Some(id);
        }
    }
    // The base's rim along x = W (the sketch's l2) moves with W.
    let side = on_side.expect("the base rim on x = 100");
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "120 mm"}));
    let solidcraft_doc::FaceAttachmentStatus::Healthy { plane, .. } = s.placed_document().sketch_face_attachment(side, &s.model) else {
        panic!("the rim sketch after the edit")
    };
    assert!((plane.origin.x - 120.0).abs() < 1e-9 && (plane.normal().x - 1.0).abs() < 1e-9, "{plane:?}");
    // Press-pull the rim 5 mm out: the base grows by 5 x 60 x 2.5 less what the flange covers.
    let v0 = volume(&mut s);
    run(&mut s, "solid.press_pull", json!({"face": [120, 30, 1.25], "distance": 5}));
    assert!(volume(&mut s) > v0 + 5.0 * 50.0 * 2.5, "{} {v0}", volume(&mut s));
    // A plain hole into the base is a cut-out of the flat pattern.
    let mut t = Session::default();
    plate_with_flange(&mut t);
    let v0 = volume(&mut t);
    run(&mut t, "solid.hole", json!({"position": [50, 30, 2.5], "direction": [0, 0, -1], "diameter": 6}));
    assert!((v0 - volume(&mut t) - PI * 9.0 * 2.5).abs() < 0.1, "{}", v0 - volume(&mut t));
    let f = flat(&mut t);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1), "{f}");
}

/// #21300: a base flange from a circle of radius 40, folded 90° along a construction line 20 mm off
/// its centre. Each flat face of both pieces takes an attached sketch, as every flat face of a
/// sheet does: the round rim's pieces are named after the circle that made them (`side:c1`), as a
/// straight rim is after its line, so they tell the panel's pieces apart.
#[test]
fn every_flat_face_of_a_folded_round_sheet_takes_an_attached_sketch() {
    let mut s = Session::default();
    let features = [
        json!({"id": 1, "name": "Sketch1", "plane": {"name": "XY", "type": "origin"}, "type": "sketch", "sketch": {
            "constraints": [], "counters": {"c": 2, "k": 0, "l": 3},
            "curves": [{"c": 1, "construction": false, "id": "c1", "r": 40.0, "type": "circle"}, {"a": 2, "b": 3, "construction": true, "id": "l1", "type": "line"}],
            "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}, {"fixed": false, "id": "c1.center", "pos": [0.0, 0.0]},
                       {"fixed": false, "id": "f0a", "pos": [-45.0, -20.0]}, {"fixed": false, "id": "f0b", "pos": [45.0, -20.0]}]}}),
        json!({"body_names": ["Body1"], "id": 2, "name": "BaseFlange1", "profiles": {"loops": [["c1"]], "type": "curves"}, "sketch": 1, "type": "sheet_base"}),
        json!({"a": [-45.0, -20.0, 0.0], "b": [45.0, -20.0, 0.0], "angle": "90 deg", "curve": "l1", "id": 30, "name": "Fold1",
               "position": "centerline", "stays": "left", "sketch": 1, "type": "sheet_fold"}),
    ];
    for feature in features {
        run(&mut s, "timeline.add", json!({ "feature": feature }));
    }
    let faces = flat_face_points(&s);
    // Each piece's two caps; the bend's two ends.
    assert!(faces.len() >= 4, "{faces:?}");
    for (index, point, normal) in faces {
        let made = run(&mut s, "sketch.create", json!({"plane": {"face": point, "body": "Body1", "index": index}}));
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(made["attachment"], "exact_face", "face {index} at {point:?}");
        let id = made["sketch"].as_u64().unwrap();
        let solidcraft_doc::FaceAttachmentStatus::Healthy { plane, .. } = s.placed_document().sketch_face_attachment(id, &s.model) else {
            panic!("face {index} at {point:?}")
        };
        assert!(plane.normal().dot(normal) > 1.0 - 1e-9 && (point - plane.origin).dot(normal).abs() < 1e-6, "face {index}: {plane:?}");
    }
}

/// #21300: a design saved before the pieces of a folded panel's cap were named by the fold's role
/// of each held them by their numbers by place (`F2:top#1`, the piece Fold1 folded; `F2:top#2`, the
/// piece it left). Reopened, a reference saved under such a number finds that very piece, as each
/// piece keeps its number as its former name: by the name, even where the saved point now lies on
/// the other piece of the cap.
#[test]
fn a_reference_saved_under_a_numbered_piece_of_a_folded_round_cap_finds_that_piece() {
    let mut s = Session::default();
    let features = [
        json!({"id": 1, "name": "Sketch1", "plane": {"name": "XY", "type": "origin"}, "type": "sketch", "sketch": {
            "constraints": [], "counters": {"c": 2, "k": 0, "l": 3},
            "curves": [{"c": 1, "construction": false, "id": "c1", "r": 40.0, "type": "circle"}, {"a": 2, "b": 3, "construction": true, "id": "l1", "type": "line"}],
            "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}, {"fixed": false, "id": "c1.center", "pos": [0.0, 0.0]},
                       {"fixed": false, "id": "f0a", "pos": [-45.0, -20.0]}, {"fixed": false, "id": "f0b", "pos": [45.0, -20.0]}]}}),
        json!({"body_names": ["Body1"], "id": 2, "name": "BaseFlange1", "profiles": {"loops": [["c1"]], "type": "curves"}, "sketch": 1, "type": "sheet_base"}),
        json!({"a": [-45.0, -20.0, 0.0], "b": [45.0, -20.0, 0.0], "angle": "90 deg", "curve": "l1", "id": 30, "name": "Fold1",
               "position": "centerline", "stays": "left", "sketch": 1, "type": "sheet_fold"}),
    ];
    for feature in features {
        run(&mut s, "timeline.add", json!({ "feature": feature }));
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let state = reopened.model.state();
    let names = solidcraft_doc::naming::face_names(&state.bodies[0]);
    // Each cap piece: the number earlier builds gave it, and a point on it.
    let mut pieces = Vec::new();
    for (index, point, _) in flat_face_points(&reopened) {
        let Some((side, role)) = names[index].strip_suffix(']').and_then(|n| n.split_once("#[F30:fold:")) else { continue };
        pieces.push((index, format!("{side}#{}", if role == "stay" { 2 } else { 1 }), point));
    }
    let mut formers: Vec<&str> = pieces.iter().map(|(_, former, _)| former.as_str()).collect();
    formers.sort_unstable();
    assert_eq!(formers, ["F2:bottom#1", "F2:bottom#2", "F2:top#1", "F2:top#2"], "{names:?}");
    for (index, former, point) in &pieces {
        let side = former.split('#').next().unwrap_or_default();
        let other = pieces.iter().find(|(i, f, _)| i != index && f.starts_with(side)).map(|(_, _, p)| *p).unwrap();
        for at in [*point, other] {
            let hit = solidcraft_doc::naming::locate_face(&state, former, at).unwrap_or_else(|| panic!("{former} at {at:?}"));
            assert_eq!(hit.face, *index, "{former} ({}) at {at:?}", names[*index]);
        }
    }
}

/// A 60 x 40 base with a 30 mm flange up its far long edge (y = 40); its thickness.
fn l_bracket(s: &mut Session) -> f64 {
    base(s, 60.0, 40.0);
    run(s, "sheet.flange", json!({"type": "edge", "edges": [[30, 40, 0]], "height": 30}));
    flat(s)["thickness"].as_f64().unwrap()
}

#[test]
fn a_hole_drilled_into_a_rim_is_a_bore_the_sheet_keeps_when_it_unfolds() {
    let mut s = Session::default();
    let t = l_bracket(&mut s);
    let before = volume(&mut s);
    let flat_before = unfolded_volume(&mut s);
    let (d, y) = (t * 0.6, 20.0);
    // Into the base's end rim (x = 60) along the base, through all: out at x = 0.
    run(&mut s, "solid.hole", json!({"position": [60, y, t / 2.0], "direction": [-1, 0, 0], "diameter": d}));
    let removed = PI * (d / 2.0).det_powi(2) * 60.0;
    let folded = volume(&mut s);
    assert!(rel(before - folded, removed) < 0.02, "removed {} of {removed}", before - folded);
    let f = flat(&mut s);
    assert_eq!(f["bores"].as_array().map(Vec::len), Some(1), "{f}");
    assert_eq!(f["cutouts"], json!([]));
    let inside = |s: &Session, p: [f64; 3]| {
        s.model.state().bodies[0].body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside
    };
    // The flat pattern loses the same bore (the bends unroll to their own length).
    let flat_after = unfolded_volume(&mut s);
    assert!(rel(flat_before - flat_after, removed) < 0.02, "flat: removed {} of {removed}", flat_before - flat_after);
    assert!(rel(volume(&mut s), folded) < 1e-6);
    // Folded again: the bore is where it was drilled, the material beside it stays.
    assert!(!inside(&s, [30.0, y, t / 2.0]));
    assert!(inside(&s, [30.0, y + d, t / 2.0]));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(rel(volume(&mut reopened), folded) < 1e-3);
    assert!(rel(unfolded_volume(&mut reopened), flat_after) < 1e-6);
}

/// A blind hole drilled into a rim is as deep as drilled (#6748, as
/// `kc/955-hole-drilled-into-a-sheet-metal-rim`): the bore the sheet keeps runs a hair past the
/// rim, where the material ends, and stops at the drill's floor inside it. 10 deep into the base's
/// front rim (y = 0) mid-thickness, 0.6 T across: π (0.3 T)² · 10, folded and flat.
#[test]
fn a_blind_hole_into_a_rim_is_as_deep_as_drilled() {
    let mut s = Session::default();
    let t = l_bracket(&mut s);
    let before = volume(&mut s);
    let flat_before = unfolded_volume(&mut s);
    let d = t * 0.6;
    run(&mut s, "solid.hole", json!({"position": [30, 0, t / 2.0], "direction": [0, 1, 0], "diameter": d, "depth": 10}));
    let removed = PI * (d / 2.0).det_powi(2) * 10.0;
    assert!(rel(before - volume(&mut s), removed) < 1e-6, "removed {} of {removed}", before - volume(&mut s));
    assert_eq!(flat(&mut s)["bores"].as_array().map(Vec::len), Some(1));
    let flat_after = unfolded_volume(&mut s);
    assert!(rel(flat_before - flat_after, removed) < 1e-6, "flat: removed {} of {removed}", flat_before - flat_after);
}

/// The volume of the sheet unfolded; it is folded back after.
fn unfolded_volume(s: &mut Session) -> f64 {
    run(s, "sheet.unfold", json!({}));
    let v = volume(s);
    run(s, "sheet.refold", json!({}));
    v
}

#[test]
fn a_rim_hole_in_a_flange_follows_it_into_the_flat_pattern() {
    let mut s = Session::default();
    let t = l_bracket(&mut s);
    let before = volume(&mut s);
    let flat_before = unfolded_volume(&mut s);
    let inside = |s: &Session, p: [f64; 3]| {
        s.model.state().bodies[0].body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside
    };
    // Halfway up the flange, in the middle of its thickness (whichever way the rule put it).
    let mid = [[40.0 - t / 2.0, 15.0], [40.0 - t / 2.0, -15.0], [40.0 + t / 2.0, 15.0], [40.0 + t / 2.0, -15.0]]
        .into_iter()
        .find(|[y, z]| inside(&s, [30.0, *y, *z]))
        .expect("the flange's material");
    let d = t * 0.5;
    // Into the flange's end rim (x = 60), through all.
    run(&mut s, "solid.hole", json!({"position": [60.0, mid[0], mid[1]], "direction": [-1, 0, 0], "diameter": d}));
    let folded = volume(&mut s);
    assert!(rel(before - folded, PI * (d / 2.0).det_powi(2) * 60.0) < 0.02, "{before} -> {folded}");
    assert!(!inside(&s, [30.0, mid[0], mid[1]]));
    let flat_after = unfolded_volume(&mut s);
    assert!(rel(flat_before - flat_after, before - folded) < 0.02, "flat: {flat_before} -> {flat_after}");
    assert!(rel(volume(&mut s), folded) < 1e-6);
    assert!(!inside(&s, [30.0, mid[0], mid[1]]));
}

#[test]
fn a_rim_hole_that_would_run_into_a_bend_is_refused_and_changes_nothing() {
    let mut s = Session::default();
    let t = l_bracket(&mut s);
    let before = volume(&mut s);
    // Into the near rim (y = 0) toward the bend at y = 40.
    let r = s.execute("solid.hole", &json!({"position": [30, 0, t / 2.0], "direction": [0, 1, 0], "diameter": t * 0.6}));
    assert!(r.is_err(), "{r:?}");
    assert!(rel(volume(&mut s), before) < 1e-9);
    assert!(flat(&mut s).get("bores").is_none());
}

/// #732: a perforated panel. A 400 x 470 x 0.8 sheet with Ø1 holes on a 1.5 mm 60° staggered grid (DIN 24041
/// Rv 1.0-1.5), cut in two sketches of 500 holes; 0.8.0 refuses the second cut ("sheet metal flat geometry exceeds
/// the bounded processing budget"). A real mesh panel needs ~94 000 such holes; 1000 is the first step.
#[test]
fn perforated_sheet_takes_a_thousand_round_holes() {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [400, 0], [400, 470], [0, 470]]));
    let flat = volume(&mut s);
    let (p, dy) = (1.5_f64, 1.5_f64 * 3f64.sqrt() / 2.0);
    let mut holes = Vec::new();
    'grid: for r in 0..(450.0 / dy) as usize {
        for k in 0..(380.0 / p) as usize {
            let x = 10.0 + k as f64 * p + if r % 2 == 1 { p / 2.0 } else { 0.0 };
            holes.push([x, 10.0 + r as f64 * dy]);
            if holes.len() == 1000 {
                break 'grid;
            }
        }
    }
    for (g, chunk) in holes.chunks(500).enumerate() {
        let name = format!("Perforation {g}");
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        for c in chunk {
            run(&mut s, "sketch.circle.center", json!({"center": c, "radius": 0.5}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "distance": "4", "direction": "negative", "operation": "cut"}));
    }
    let removed = flat - volume(&mut s);
    let expected = 1000.0 * std::f64::consts::PI * 0.5 * 0.5 * 0.8;
    assert!((removed - expected).abs() / expected < 0.05, "removed {removed:.1} mm³, 1000 holes are {expected:.1} mm³");
}

/// #10356 (#8707): a 1200 x 600 x 1.5 channel with two 40 mm inside walls (R 1.5, K 0.5) and 800
/// round holes of 3 mm cut through its base in one cut, a 40 x 20 grid at a 28 mm pitch from
/// (40, 30). The cut builds instead of running out of the flat budget. Every hole is in the base,
/// clear of the bends, which start R + T = 3 in from the long edges (the outer rows reach
/// 30 − 1.5 and 562 + 1.5). Flat: the base 1200 x (600 − 2(R + T)), the bends 2 x 1200 x BA with
/// BA = (π/2)(R + K T) = 1.125π, the walls 2 x 1200 x (40 − (R + T)), less 800 x π 1.5²:
/// 804427.433388 mm², 1200 by 594 + 2(BA + 37) across. With K = 0.5 the folded volume is the
/// flat area times T.
#[test]
fn eight_hundred_round_holes_cut_through_a_channels_base_in_one_cut() {
    let (t, r) = (1.5, 1.5);
    let (ba, leg) = (FRAC_PI_2 * (r + 0.5 * t), 40.0 - (r + t));
    let area = 1200.0 * (600.0 - 2.0 * (r + t)) + 2.0 * 1200.0 * (ba + leg) - 800.0 * PI * 1.5 * 1.5;
    let across = 600.0 - 2.0 * (r + t) + 2.0 * (ba + leg);
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Steel", "thickness": "1.5 mm", "active": true, "bend_radius": "1.5 mm", "k_factor": 0.5}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1200, 600]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "height": 40, "angle": 90, "position": "inside", "edges": [[600, 0, 1.5], [600, 600, 1.5]]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
    for i in 0..40 {
        for j in 0..20 {
            run(&mut s, "sketch.circle.center", json!({"center": [40.0 + 28.0 * f64::from(i), 30.0 + 28.0 * f64::from(j)], "diameter": 3}));
        }
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Holes", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let v = volume(&mut s);
    assert!(rel(v, area * t) < 1e-6, "the channel holds {v} mm³, not {}", area * t);
    let f = flat(&mut s);
    let size = [0, 1].map(|i| f["flat_size_mm"][i].as_f64().unwrap_or(f64::NAN));
    assert!((size[0] - 1200.0).abs() < 1e-6 && (size[1] - across).abs() < 1e-6, "{size:?} vs 1200 x {across}");
    let shapes = f["cutout_shapes"].as_array().cloned().unwrap_or_default();
    let round = shapes.iter().filter(|c| c["circle"]["radius"].as_f64().is_some_and(|d| (d - 1.5).abs() < 1e-9)).count();
    assert!(shapes.len() == 800 && round == 800, "{} cut-outs, {round} of them circles of R 1.5", shapes.len());
}

// ---- #732 sheet.perforate: a perforation field stored on the sheet, not cut into the B-rep ----------------------

/// Hole centres of a staggered (60 deg) perforation over a w x h rectangle at z 0, as `sheet.perforate` places them:
/// rows along x every pitch * sqrt(3) / 2, odd rows shifted half a pitch, starting at margin + radius from the
/// lower-left corner; a hole is kept when it stays margin away from the outline.
fn staggered_count(w: f64, h: f64, d: f64, pitch: f64, margin: f64) -> usize {
    let (r, dy) = (d / 2.0, pitch * 3f64.sqrt() / 2.0);
    let (lo, hix, hiy) = (margin + r, w - margin - r, h - margin - r);
    let mut n = 0;
    let mut row = 0;
    while lo + row as f64 * dy <= hiy + 1e-9 {
        let mut x = lo + if row % 2 == 1 { pitch / 2.0 } else { 0.0 };
        while x <= hix + 1e-9 {
            n += 1;
            x += pitch;
        }
        row += 1;
    }
    n
}

fn perforation_circles(dxf: &str) -> Vec<(f64, f64, f64)> {
    let file = solidcraft_io::read_dxf_file(dxf).unwrap();
    file.entities()
        .iter()
        .filter_map(|entity| {
            if file.layer(entity.layer()).unwrap().name() != "PERFORATION" {
                return None;
            }
            match entity.geometry() {
                DxfShape::Circle { c, r } => Some((c.x, c.y, *r)),
                _ => None,
            }
        })
        .collect()
}

/// #732: Rv 1.0-1.5 over a 100 x 60 x 0.8 sheet: every hole is in the flat pattern and in the DXF (layer
/// PERFORATION), placed on the documented grid, and the B-rep is not cut (the field is stored like a cosmetic thread).
#[test]
fn perforation_field_exports_every_hole_to_the_flat_pattern_and_dxf() {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [100, 0], [100, 60], [0, 60]]));
    let faces = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["faces"].clone();
    run(&mut s, "sheet.perforate", json!({"diameter": "1", "pitch": "1.5", "margin": "1"}));
    let expected = staggered_count(100.0, 60.0, 1.0, 1.5, 1.0);
    let f = flat(&mut s);
    assert_eq!(f["perforations"][0]["count"].as_u64(), Some(expected as u64), "{}", f["perforations"]);
    assert_eq!(f["perforations"][0]["pattern"], "staggered");
    let open = f["perforations"][0]["open_area_mm2"].as_f64().unwrap();
    assert!(rel(open, expected as f64 * PI * 0.25) < 1e-9);
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    let holes = perforation_circles(&dxf);
    assert_eq!(holes.len(), expected);
    assert!(holes.iter().all(|&(x, y, r)| (r - 0.5).abs() < 1e-9 && (1.5..=98.5).contains(&x) && (1.5..=58.5).contains(&y)));
    assert!((holes[0].0 - 1.5).abs() < 1e-9 && (holes[0].1 - 1.5).abs() < 1e-9, "first hole at margin + radius: {:?}", holes[0]);
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["bodies"][0]["faces"], faces, "the B-rep is not cut");
}

/// #732: the measured volume and mass drop by the open area times the thickness.
#[test]
fn perforation_reduces_volume_and_mass_by_the_open_area() {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [100, 0], [100, 60], [0, 60]]));
    let before = run(&mut s, "inspect.measure", json!({}));
    run(&mut s, "sheet.perforate", json!({"diameter": "1", "pitch": "1.5", "margin": "1"}));
    let after = run(&mut s, "inspect.measure", json!({}));
    let n = staggered_count(100.0, 60.0, 1.0, 1.5, 1.0) as f64;
    let removed = before["total"]["volume_mm3"].as_f64().unwrap() - after["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(removed, n * PI * 0.25 * 0.8) < 1e-9, "removed {removed}");
    let (m0, m1) = (before["bodies"][0]["mass_g"].as_f64().unwrap(), after["bodies"][0]["mass_g"].as_f64().unwrap());
    let ratio = after["total"]["volume_mm3"].as_f64().unwrap() / before["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(m1 / m0, ratio) < 1e-9);
}

/// #732: holes stay out of bend zones, also when the fold comes after the perforation; the field follows the sheet
/// through unfold / refold and through save and reopen.
#[test]
fn perforation_runs_through_bends_and_survives_fold_unfold_and_reopen() {
    // A perforation field is perforated stock (#6748): its grid runs on through a bend made after
    // it, continuous on the developed flat, as stock perforated before it was bent.
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [100, 0], [100, 60], [0, 60]]));
    run(&mut s, "sheet.perforate", json!({"diameter": "1", "pitch": "1.5", "margin": "1"}));
    let flat_count = flat(&mut s)["perforations"][0]["count"].as_u64().unwrap();
    run(&mut s, "sheet.fold", json!({"points": [[80, 0, 0.8], [80, 60, 0.8]], "fixed": [40, 30, 0.4]}));
    let folded = flat(&mut s);
    let count = folded["perforations"][0]["count"].as_u64().unwrap();
    assert_eq!(count, flat_count, "the fold keeps the flat, and the holes in it");
    let zone = &folded["bend_zones"][0]; // [min x, max x, min y, max y] of the bend zone, flat coordinates
    let (z0, z1) = (zone[0].as_f64().unwrap_or(f64::NAN), zone[1].as_f64().unwrap_or(f64::NAN));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert!(perforation_circles(&dxf).iter().any(|&(x, _, _)| x > z0 && x < z1), "holes in the bend zone x {z0}..{z1}");
    let volume_folded = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    assert_eq!(flat(&mut s)["perforations"][0]["count"].as_u64(), Some(count));
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), volume_folded) < 1e-9);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(flat(&mut reopened)["perforations"][0]["count"].as_u64(), Some(count));
    assert!(rel(volume(&mut reopened), volume_folded) < 1e-9);
}

/// A 100 x 60 x 0.8 sheet with a field of Ø4 holes on an 8 mm staggered grid, 2 from the edges, its holes in
/// the flat pattern only (`annotate`) or cut into the solid too (`model`): the session and the field's hole count.
fn perforated_plate(cut: &str) -> (Session, usize) {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [100, 0], [100, 60], [0, 60]]));
    run(&mut s, "sheet.perforate", json!({"diameter": "4", "pitch": "8", "margin": "2", "cut": cut}));
    let n = flat(&mut s)["perforations"][0]["count"].as_u64().unwrap_or(0) as usize;
    (s, n)
}

/// #732: a perforation cut into the solid (`cut: model`) has its holes in the B-rep: one cylinder face each
/// besides the plate's six, so interference and STEP see them. The flat pattern and its DXF keep every hole,
/// and the volume and mass are those of the field left in the flat pattern only, whose holes come off the
/// measure. Unfold, refold and a reopened design keep the holes.
#[test]
fn a_perforation_cut_into_the_solid_has_its_holes_in_the_b_rep() {
    let (mut annotated, n) = perforated_plate("annotate");
    let (mut s, cut_n) = perforated_plate("model");
    assert!(n > 50 && cut_n == n, "{n} holes, {cut_n} cut");
    let m = run(&mut s, "inspect.measure", json!({}));
    let faces = m["bodies"][0]["faces"].as_u64().unwrap_or(0) as usize;
    assert_eq!(faces, 6 + n, "the plate's six faces and one wall a hole");
    assert_eq!(m["bodies"][0]["face_types"]["cylinder"].as_u64(), Some(n as u64));
    let v = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    let expected = 100.0 * 60.0 * 0.8 - n as f64 * PI * 4.0 * 0.8;
    assert!(rel(v, expected) < 1e-9, "{v} mm³, not {expected}");
    assert!(rel(v, volume(&mut annotated)) < 1e-9, "the field's volume, cut or not");
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert_eq!(perforation_circles(&dxf).len(), n);
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s), expected) < 1e-9, "unfolded");
    run(&mut s, "sheet.refold", json!({}));
    let again = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(again["bodies"][0]["faces"].as_u64(), Some((6 + n) as u64));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(rel(volume(&mut reopened), expected) < 1e-9, "reopened");
    // The volume is the same with the holes in the flat pattern only: the B-rep says they are cut.
    let m = run(&mut reopened, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["faces"].as_u64(), Some((6 + n) as u64), "reopened");
    assert_eq!(m["bodies"][0]["face_types"]["cylinder"].as_u64(), Some(n as u64), "reopened");
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
}

/// #732: a bend made through a perforation cut into the solid bends the holes it runs through; those stay in
/// the flat pattern and the measure only, and the solid has the others. The volume is the same as with the
/// field left in the flat pattern only.
#[test]
fn a_bend_through_a_perforation_cut_into_the_solid_keeps_its_holes_out_of_the_b_rep() {
    let (mut annotated, n) = perforated_plate("annotate");
    let (mut s, _) = perforated_plate("model");
    let fold = json!({"points": [[50, 0, 0.8], [50, 60, 0.8]], "fixed": [20, 30, 0.4]});
    run(&mut annotated, "sheet.fold", fold.clone());
    run(&mut s, "sheet.fold", fold);
    let m = run(&mut s, "inspect.measure", json!({}));
    let walls = m["bodies"][0]["face_types"]["cylinder"].as_u64().unwrap_or(0) as usize;
    assert!(walls > 0 && walls < n, "{walls} of {n} holes in the solid: the bend's are not");
    let v = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    assert!(rel(v, volume(&mut annotated)) < 1e-9, "{v} against {}", volume(&mut annotated));
}

/// #732: a perforation cut into the solid needs a margin, so no hole touches an edge there, and two such fields
/// whose holes meet are refused; a field left in the flat pattern only may overlap one.
#[test]
fn a_perforation_cut_into_the_solid_needs_a_margin_and_room() {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [100, 0], [100, 60], [0, 60]]));
    let refused = |s: &mut Session, p: Value| s.execute("sheet.perforate", &p).err().map(|e| e.to_string()).unwrap_or_default();
    let e = refused(&mut s, json!({"diameter": "4", "pitch": "8", "margin": "0", "cut": "model"}));
    assert!(e.contains("margin of at least"), "{e}");
    assert!(refused(&mut s, json!({"diameter": "4", "pitch": "8", "cut": "punch"})).contains("`cut`"));
    run(&mut s, "sheet.perforate", json!({"diameter": "4", "pitch": "8", "margin": "2", "cut": "model"}));
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "5", "margin": "1"}));
    let e = refused(&mut s, json!({"diameter": "3", "pitch": "7", "margin": "2", "cut": "model"}));
    assert!(e.contains("their holes meet"), "{e}");
}

/// #732: a real mesh panel - 400 x 470 with Rv 1.0-1.5 is about 94 000 holes - is quick to perforate, measure and
/// export (the holes never enter the flat-geometry budget).
#[test]
fn perforating_a_mesh_panel_with_ninety_thousand_holes_is_fast() {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [400, 0], [400, 470], [0, 470]]));
    let t = std::time::Instant::now();
    run(&mut s, "sheet.perforate", json!({"diameter": "1", "pitch": "1.5", "margin": "1"}));
    let count = flat(&mut s)["perforations"][0]["count"].as_u64().unwrap();
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().len();
    volume(&mut s);
    assert!(count > 90_000, "{count}");
    assert!(dxf > 90_000 * 30, "every hole is in the DXF");
    assert!(t.elapsed().as_secs_f64() < 20.0, "took {:?}", t.elapsed());
}

/// #732: a square pattern, and values that cannot be punched are refused.
#[test]
fn perforate_supports_a_square_pattern_and_refuses_impossible_values() {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [30, 0], [30, 20], [0, 20]]));
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "4", "margin": "0", "pattern": "square"}));
    assert_eq!(flat(&mut s)["perforations"][0]["count"].as_u64(), Some(8 * 5));
    for bad in [
        json!({"diameter": "0", "pitch": "2"}),
        json!({"diameter": "2", "pitch": "2"}),
        json!({"diameter": "1", "pitch": "2", "pattern": "hexagon"}),
        json!({"diameter": "1", "pitch": "2", "margin": "-1"}),
    ] {
        assert!(s.execute("sheet.perforate", &bad).is_err(), "{bad} must be refused");
    }
}

/// The hole centres `staggered_count` counts, over the box (x0, y0)..(x1, y1).
fn staggered_centres(x0: f64, y0: f64, x1: f64, y1: f64, d: f64, pitch: f64, margin: f64) -> Vec<(f64, f64)> {
    let (clear, dy) = (d / 2.0 + margin, pitch * 3f64.sqrt() / 2.0);
    let mut out = Vec::new();
    let mut row = 0;
    while y0 + clear + row as f64 * dy <= y1 - clear + 1e-9 {
        let mut x = x0 + clear + if row % 2 == 1 { pitch / 2.0 } else { 0.0 };
        while x <= x1 - clear + 1e-9 {
            out.push((x, y0 + clear + row as f64 * dy));
            x += pitch;
        }
        row += 1;
    }
    out
}

/// A 100 x 60 x 0.8 sheet with a sketch on its face: a 50 x 30 rectangle at (10, 10) with a Ø10 circle at (35, 25).
fn sheet_with_a_field_outline(s: &mut Session) {
    outline_blank(s, json!([[0, 0], [100, 0], [100, 60], [0, 60]]));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [60, 40]}));
    run(s, "sketch.circle.center", json!({"center": [35, 25], "radius": 5}));
    run(s, "sketch.finish", json!({}));
}

/// #732: a sketch bounds the field. The ring of the rectangle less the circle takes Rv 1.0-1.5 only inside it, margin
/// clear of both its loops, on the grid from the outline's lower-left corner; an edit without a sketch keeps it.
#[test]
fn perforation_outline_bounds_the_field_and_keeps_out_its_inner_loops() {
    let mut s = Session::default();
    sheet_with_a_field_outline(&mut s);
    let made =
        run(&mut s, "sheet.perforate", json!({"diameter": "1", "pitch": "1.5", "margin": "1", "sketch": "Field", "profiles": [{"point": [15, 15]}]}));
    let expected: Vec<(f64, f64)> =
        staggered_centres(10.0, 10.0, 60.0, 40.0, 1.0, 1.5, 1.0).into_iter().filter(|&(x, y)| (x - 35.0).det_hypot(y - 25.0) >= 6.5).collect();
    assert_eq!(flat(&mut s)["perforations"][0]["count"].as_u64(), Some(expected.len() as u64));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    let holes = perforation_circles(&dxf);
    assert_eq!(holes.len(), expected.len());
    assert!((holes[0].0 - 11.5).abs() < 1e-9 && (holes[0].1 - 11.5).abs() < 1e-9, "first hole at the outline's corner: {:?}", holes[0]);
    assert!(holes.iter().all(|&(x, y, _)| (11.5 - 1e-9..=58.5 + 1e-9).contains(&x) && (11.5 - 1e-9..=38.5 + 1e-9).contains(&y)));
    assert!(holes.iter().all(|&(x, y, _)| (x - 35.0).det_hypot(y - 25.0) >= 6.5 - 1e-9), "no hole in or near the inner loop");
    let n = holes.len();
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": made["feature"], "command": "sheet.perforate", "params": {"diameter": "1", "pitch": "1.5", "margin": "1"}}),
    );
    assert_eq!(flat(&mut s)["perforations"][0]["count"].as_u64(), Some(n as u64), "the edit keeps the outline");
}

/// #732: on a folded sheet the outline goes through the panel its sketch lies on and stops there: an outline that
/// reaches past the bend puts no hole in the flange. A sketch on no face of the sheet is refused.
#[test]
fn perforation_outline_on_a_folded_sheet_stays_in_its_panel() {
    let mut s = Session::default();
    outline_blank(&mut s, json!([[0, 0], [100, 0], [100, 60], [0, 60]]));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 0.8]], "height": 20}));
    for (name, z) in [("Top", 0.8), ("Above", 10.0)] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [150, 110]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sheet.perforate", json!({"diameter": "1", "pitch": "1.5", "margin": "1", "sketch": "Top"}));
    let zone = &flat(&mut s)["bend_zones"][0]; // [min x, max x, min y, max y] of the bend zone, flat coordinates
    let top = zone[3].as_f64().unwrap_or(f64::NAN);
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    let holes = perforation_circles(&dxf);
    assert!(!holes.is_empty());
    assert!(holes.iter().all(|&(_, y, r)| y - r - 1.0 >= top - 1e-9), "every hole is in the base, beyond the bend zone's y {top}");
    let refused = s.execute("sheet.perforate", &json!({"diameter": "1", "pitch": "1.5", "sketch": "Above"}));
    assert!(refused.is_err_and(|e| e.to_string().contains("must lie on a face of the sheet")));
}

/// #19631: an outline that lies clear of the sheet holds no holes, and the perforation says so instead of making none
/// in silence: when it is made and when an edit moves the outline off the sheet. An outline on the sheet stays silent.
#[test]
fn perforation_outline_off_the_sheet_says_it_holds_no_holes() {
    let mut s = Session::default();
    sheet_with_a_field_outline(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Vent"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 10], "p1": [240, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    let params = |sketch: &str| json!({"diameter": "4", "pitch": "7", "sketch": sketch});
    let made = run(&mut s, "sheet.perforate", params("Vent"));
    assert!(made["warning"].as_str().is_some_and(|w| w.contains("outline") && w.contains("holds no holes")), "{made}");
    assert_eq!(flat(&mut s)["perforations"][0]["count"].as_u64(), Some(0), "an outline off the sheet holds no holes");
    // The same field on an outline over the sheet: holes, and nothing to say.
    let edit = |s: &mut Session, sketch: &str| {
        run(s, "timeline.redefine", json!({"feature": made["feature"], "command": "sheet.perforate", "params": params(sketch)}));
    };
    edit(&mut s, "Field");
    assert!(flat(&mut s)["perforations"][0]["count"].as_u64().is_some_and(|n| n > 0));
    assert!(last_warning(&s).is_empty(), "{}", last_warning(&s));
    // Moved off the sheet again by an edit, it warns again.
    edit(&mut s, "Vent");
    assert!(last_warning(&s).contains("holds no holes"), "{}", last_warning(&s));
}

/// #732: a mirrored copy's bounded field is the mirror image of its source's.
#[test]
fn a_mirrored_sheet_copy_mirrors_its_perforation_outline() {
    let mut s = Session::default();
    sheet_with_a_field_outline(&mut s);
    run(&mut s, "sheet.perforate", json!({"diameter": "1", "pitch": "1.5", "margin": "1", "sketch": "Field", "profiles": [{"point": [15, 15]}]}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": "YZ"}));
    let holes = |s: &mut Session, body: &str, sx: f64| -> Vec<(i64, i64)> {
        let dxf = run(s, "sheet.export_dxf", json!({"body": body}))["dxf"].as_str().unwrap_or_default().to_string();
        let c = perforation_circles(&dxf);
        // Relative to the field's own lower-left hole, x scaled by sx, rounded to 1e-6 mm.
        let x0 = c.iter().map(|h| h.0 * sx).fold(f64::INFINITY, f64::min);
        let y0 = c.iter().map(|h| h.1).fold(f64::INFINITY, f64::min);
        let mut v: Vec<(i64, i64)> = c.iter().map(|h| (((h.0 * sx - x0) * 1e6).round() as i64, ((h.1 - y0) * 1e6).round() as i64)).collect();
        v.sort_unstable();
        v
    };
    let original = holes(&mut s, "Body1", -1.0);
    assert!(!original.is_empty());
    assert_eq!(holes(&mut s, "Body1 (2)", 1.0), original);
}

/// A 100 x 60 tray with one 45° flange 40 high on its y = 0 edge (2.5 mm, R 2.5, K 0.44), and on
/// it a return 10 high when asked. Returns the far edge of the last panel in the flat pattern:
/// the base starts at the setback s = (t + R)·tan 22.5°, each bend's zone is (π/4)·(R + K·t) long,
/// and a panel h high is h − s long, or h − 2s with a return on its far edge.
fn tray_with_a_45_degree_flange(s: &mut Session, with_return: bool) -> f64 {
    base(s, 100.0, 60.0);
    run(s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 40, "angle": 45}));
    let (setback, ba) = (5.0 * (PI / 8.0).det_tan(), PI / 4.0 * (2.5 + 0.44 * 2.5));
    if with_return {
        run(s, "sheet.flange", json!({"edges": [[50, -27.5, 26.5]], "height": 10, "angle": 45}));
        return setback - ba - (40.0 - 2.0 * setback) - ba - (10.0 - setback);
    }
    setback - ba - (40.0 - setback)
}

/// A point on that flange's inside face, the plane y + z = 2.5·√2 (tangent to the bend's inside
/// radius, 2.5 about y = 5·tan 22.5°, z = 5).
const FLANGE_FACE: [f64; 3] = [50.0, 2.5 * std::f64::consts::SQRT_2 - 15.0, 15.0];

fn last_warning(s: &Session) -> String {
    s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default()
}

fn flat_pieces(s: &Session) -> Vec<f64> {
    s.model.state().surface_sheets[0].shown().regions.iter().map(cad_values::Region2::area).collect()
}

/// Whether `pieces` hold one of area `want` (mm²), to a millionth of it.
fn has_piece(pieces: &[f64], want: f64) -> bool {
    pieces.iter().any(|a| (a - want).abs() <= 1e-6 * want.max(1.0))
}

/// The feature whose panel has the face of the sheet `Body1` holding the point `p`: the feature
/// the face's name starts with (`F12`), the model's name for it (#7990). A panel's faces, its
/// bend's and its rims' are all named after the feature that made the panel.
fn panel_at(s: &Session, p: [f64; 3]) -> String {
    let st = s.model.state();
    let name = solidcraft_doc::naming::face_names_at(&st, &[cad_values::Vec3::new(p[0], p[1], p[2])]).into_iter().next().unwrap_or_default();
    maker(&name)
}

/// The feature a face's name starts with (`F12` of `F12:top:F3:side:l1`).
fn maker(name: &str) -> String {
    name.split(':').next().unwrap_or_default().to_string()
}

/// The names of the faces of the sheet body `Body1`, the model's.
fn sheet_faces(s: &mut Session) -> SheetFaces {
    let faces = run(s, "model.faces", json!({"body": "Body1"}))["faces"].as_array().cloned().unwrap_or_default();
    faces.iter().filter_map(|f| Some(f["name"].as_str().filter(|n| !n.is_empty())?.to_string())).collect()
}

/// The names of a sheet body's faces.
type SheetFaces = std::collections::BTreeSet<String>;

/// The faces of `before` on panels other than those the features `cut` made (see [`panel_at`])
/// that `after` no longer has under the same names: none where a cut renamed nothing it did not
/// reach.
fn renamed(before: &SheetFaces, after: &SheetFaces, cut: &[String]) -> Vec<String> {
    before.iter().filter(|name| !cut.contains(&maker(name))).filter(|name| !after.contains(*name)).cloned().collect()
}

#[test]
fn a_slot_across_a_flange_beside_its_bend_leaves_two_pieces_folded_or_flat() {
    // A slot across the flange beside its bend (flat y −3 to −1.5) parts the sheet in two: the
    // plate with its bend and a strip of the flange, and the flange past the slot with any return
    // on it, 100 × (−3 − far). Cut on the folded flange's face or in the unfolded sheet, both
    // pieces stay where they are, folded and flat, the cut says nothing, and every face it did not
    // reach (all but the flange's) keeps its name.
    for (with_return, unfolded) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("return {with_return}, unfolded {unfolded}");
        let mut s = Session::default();
        let far = tray_with_a_45_degree_flange(&mut s, with_return);
        let before = sheet_faces(&mut s);
        let flange = vec![panel_at(&s, FLANGE_FACE)];
        let out = if unfolded {
            run(&mut s, "sheet.unfold", json!({}));
            rectangle_tool(&mut s, "Slot", [-5.0, -3.0], [105.0, -1.5]);
            run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "direction": "symmetric", "operation": "cut"}))
        } else {
            run(&mut s, "sketch.create", json!({"plane": {"face": FLANGE_FACE}, "name": "Slot"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -3], "p1": [105, -1.5]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "direction": "negative", "operation": "cut"}))
        };
        assert!(out["warning"].is_null() && last_warning(&s).is_empty(), "{what}: {out}");
        // Both pieces stay, folded and flat, each its own flat.
        let pieces = flat_pieces(&s);
        assert!(pieces.len() == 2 && has_piece(&pieces, 100.0 * (-3.0 - far)), "{what}: {pieces:?}");
        if !unfolded {
            assert_eq!(renamed(&before, &sheet_faces(&mut s), &flange), Vec::<String>::new(), "{what}");
        }
        for command in if unfolded { ["sheet.refold", "sheet.unfold"] } else { ["sheet.unfold", "sheet.refold"] } {
            run(&mut s, command, json!({}));
            assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(2), "{what} {command}");
            assert_eq!(flat_pieces(&s), pieces, "{what} {command}");
            if command == "sheet.unfold" {
                assert!((volume(&mut s) - pieces.iter().sum::<f64>() * 2.5).abs() < 1e-3, "{what}: {}", volume(&mut s));
            } else {
                assert_eq!(renamed(&before, &sheet_faces(&mut s), &flange), Vec::<String>::new(), "{what} {command}");
            }
        }
    }
}

#[test]
fn a_ring_over_a_flange_keeps_the_piece_of_its_inside() {
    // A ring Ø16 / Ø10 cut on the folded flange's face, centred on its far edge: the half of its
    // inside on the flange, π·5²/2, is a piece of its own. Centred on the flange, its inside,
    // π·5², is an island in the flange's hole. Either way the cut says nothing, the flat has the
    // two pieces, and every face off the flange keeps its name.
    for (y, inside) in [(None, 12.5 * PI), (Some(-20.0), 25.0 * PI)] {
        let mut s = Session::default();
        let far = tray_with_a_45_degree_flange(&mut s, false);
        let y = y.unwrap_or(far);
        let before = sheet_faces(&mut s);
        let flange = vec![panel_at(&s, FLANGE_FACE)];
        run(&mut s, "sketch.create", json!({"plane": {"face": FLANGE_FACE}, "name": "Ring"}));
        run(&mut s, "sketch.circle.center", json!({"center": [50, y], "diameter": 16}));
        run(&mut s, "sketch.circle.center", json!({"center": [50, y], "diameter": 10}));
        run(&mut s, "sketch.finish", json!({}));
        let out = run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Ring", "profiles": [{"point": [56.5, y]}], "through_all": true, "direction": "negative", "operation": "cut"}),
        );
        assert!(out["warning"].is_null(), "{y}: {out}");
        let pieces = flat_pieces(&s);
        assert!(pieces.len() == 2 && has_piece(&pieces, inside), "{y}: {pieces:?}");
        assert_eq!(renamed(&before, &sheet_faces(&mut s), &flange), Vec::<String>::new(), "{y}");
    }
}

#[test]
fn cuts_that_split_a_sheet_leave_its_pieces_each_with_its_flat() {
    // Unfolded, a strip across tray and flange (x 70 to 74) leaves two pieces. A box over the
    // right one's plate and bend and the flange down to flat y = −3 then leaves that flange's end
    // a piece of its own, 26 × (−3 − far); a Ø8 hole in the plate after it leaves the two pieces,
    // the plate's 16π less. None of the cuts says anything, and the refold keeps both pieces.
    // The box takes the right piece's bend whole (its one wall lies on the flange), and the body
    // shows it: flat, it weighs its two pieces, 70 × (60 − far) and 26 × (−3 − far), times T;
    // refolded, the plate 70 × (60 − s) less the hole, the bend 70 long bent π/4 round R 2.5,
    // (π/4)·T·(R + T/2) a unit of it, and the flange 70 × (40 − s) and its end, flat, times T.
    let mut s = Session::default();
    let far = tray_with_a_45_degree_flange(&mut s, false);
    let (t, r, setback) = (2.5, 2.5, 5.0 * (PI / 8.0).det_tan());
    run(&mut s, "sheet.unfold", json!({}));
    rectangle_tool(&mut s, "Strip", [70.0, -60.0], [74.0, 70.0]);
    let out = run(&mut s, "solid.extrude", json!({"sketch": "Strip", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(out["warning"].is_null() && last_warning(&s).is_empty() && flat_pieces(&s).len() == 2, "{out}");
    rectangle_tool(&mut s, "Box", [72.0, -3.0], [101.0, 61.0]);
    let out = run(&mut s, "solid.extrude", json!({"sketch": "Box", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(out["warning"].is_null(), "{out}");
    let pieces = flat_pieces(&s);
    assert!(pieces.len() == 2 && has_piece(&pieces, 26.0 * (-3.0 - far)), "{pieces:?}");
    let flat_volume = (70.0 * (60.0 - far) + 26.0 * (-3.0 - far)) * t;
    assert!((volume(&mut s) - flat_volume).abs() < 1e-6 * flat_volume, "flat: {} vs {flat_volume}", volume(&mut s));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 30], "diameter": 8}));
    run(&mut s, "sketch.finish", json!({}));
    let out = run(&mut s, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(out["warning"].is_null(), "{out}");
    let holed = flat_pieces(&s);
    let left = pieces.iter().copied().fold(0.0, f64::max);
    assert!(holed.len() == 2 && has_piece(&holed, 26.0 * (-3.0 - far)) && has_piece(&holed, left - 16.0 * PI), "{holed:?}");
    run(&mut s, "sheet.refold", json!({}));
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(2));
    let bent = 70.0 * PI / 4.0 * t * (r + t / 2.0);
    let folded = (70.0 * (60.0 - setback) - 16.0 * PI + 70.0 * (40.0 - setback) + 26.0 * (-3.0 - far)) * t + bent;
    assert!((volume(&mut s) - folded).abs() < 1e-6 * folded, "folded: {} vs {folded}", volume(&mut s));
    // Folded, a slot across the plate beside the bend leaves the flange with a strip of the plate,
    // and the rest of the plate; a plain plate is cut in two halves. Neither says anything, and
    // the flange the slot did not reach keeps the names of its faces.
    let mut s = Session::default();
    tray_with_a_45_degree_flange(&mut s, false);
    let before = sheet_faces(&mut s);
    let plate = vec![panel_at(&s, [50.0, 30.0, 2.5])];
    rectangle_tool(&mut s, "Slot", [-5.0, 3.0], [105.0, 6.0]);
    let out = run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(out["warning"].is_null() && flat_pieces(&s).len() == 2, "{out}");
    assert_eq!(renamed(&before, &sheet_faces(&mut s), &plate), Vec::<String>::new());
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Strip", [45.0, -5.0], [55.0, 65.0]);
    let out = run(&mut s, "solid.extrude", json!({"sketch": "Strip", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(out["warning"].is_null() && flat_pieces(&s).len() == 2, "{out}");
}

#[test]
fn a_hole_across_a_flanges_width_leaves_two_pieces() {
    // A 10 x 60 plate with a 90° flange 40 high on its y = 0 edge: the flange's panel runs from
    // flat y = 5 − BA (world z = 5) for 35 mm. A Ø12 hole drilled into it at z = 15 (flat
    // y = 5 − BA − 10) takes its whole width, and leaves the 25 mm below the hole's centre less
    // the half disc there: 10 × 25 − ∫ √(36 − u²) du over |u| ≤ 5 = 250 − (5√11 + 36·asin(5/6)).
    let mut s = Session::default();
    base(&mut s, 10.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[5, 0, 2.5]], "height": 40}));
    let before = sheet_faces(&mut s);
    let flange = vec![panel_at(&s, [5.0, 0.0, 25.0])];
    let out = run(&mut s, "solid.hole", json!({"position": [5, 0, 15], "diameter": 12}));
    let area = 250.0 - (5.0 * 11f64.sqrt() + 36.0 * (5.0f64 / 6.0).det_asin());
    assert!(out["warning"].is_null() && last_warning(&s).is_empty(), "{out}");
    let pieces = flat_pieces(&s);
    assert!(pieces.len() == 2 && has_piece(&pieces, area), "{pieces:?}");
    assert_eq!(renamed(&before, &sheet_faces(&mut s), &flange), Vec::<String>::new());
}

#[test]
fn reordering_two_flanges_moves_neither_the_flat_nor_a_face_name() {
    // A 100 x 60 plate with a flange 20 high on its edge y = 0 (feature A) and one 15 high on its
    // edge y = 60 (feature B): they meet at no corner, so either may come first. Moved before A on
    // the timeline, B makes the same sheet: the flat pattern's outline lies where it did, point
    // for point, and every face keeps its name.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "name": "A"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 2.5]], "height": 15, "name": "B"}));
    let outline = |s: &mut Session| {
        let f = flat(s);
        let loops = f["outline"].as_array().cloned().unwrap_or_default();
        let mut pts: Vec<(i64, i64)> = loops
            .iter()
            .flat_map(|l| l.as_array().cloned().unwrap_or_default())
            .map(|p| ((p[0].as_f64().unwrap_or(f64::NAN) * 1e6).round() as i64, (p[1].as_f64().unwrap_or(f64::NAN) * 1e6).round() as i64))
            .collect();
        pts.sort_unstable();
        pts.dedup();
        pts
    };
    let (was, names) = (outline(&mut s), sheet_faces(&mut s));
    assert!(!was.is_empty() && !names.is_empty());
    let at = |s: &Session, name: &str| s.doc.features.iter().position(|f| f.name == name);
    let a = at(&s, "A").unwrap_or_default();
    run(&mut s, "timeline.reorder", json!({"feature": "B", "position": a}));
    assert!(at(&s, "B") < at(&s, "A"), "B comes first now");
    assert_eq!(outline(&mut s), was, "the flat moved");
    assert_eq!(sheet_faces(&mut s), names, "a face was renamed");
}

#[test]
fn cutting_away_a_trays_plate_leaves_its_two_flanges_as_pieces() {
    // A 100 x 60 tray (2.5 mm, R 2.5, K 0.44) with a 20 high flange on each of its edges y = 0
    // and y = 60. Unfolded, the plate lies between the bends' tangent lines, s = R + T = 5 in from
    // those edges; each bend's zone is BA = (π/2)(R + K·T) = 1.8π wide outside them, and each
    // flange 20 − s = 15 long past its zone. A cut over the whole plate and the half of each zone
    // beside it, from flat y = 5 − 0.9π to 55 + 0.9π, leaves the two flanges, each with the half
    // of its zone beside it lying flat with it: two pieces of 100 × (15 + 0.9π). The cut says
    // nothing, both flats develop, folded and flat, and every face of the flanges keeps its name.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5], [50, 60, 2.5]], "height": 20}));
    // Each flange's faces, by where they lie: in its slab (y 0 to 2.5, or 57.5 to 60), above its
    // bend (z past R + T = 5) while the plate is there; afterwards, anywhere in its slab, as the
    // half zone that lies flat with it only adds to its faces.
    let slab = |y0: f64, z0: f64| move |p: [f64; 3]| p[1] >= y0 - 1e-6 && p[1] <= y0 + 2.5 + 1e-6 && p[2] >= z0 - 1e-6;
    let before = [model_names_where(&mut s, slab(0.0, 5.0)), model_names_where(&mut s, slab(57.5, 5.0))];
    assert!(before.iter().all(|n| !n.is_empty()), "{before:?}");
    run(&mut s, "sheet.unfold", json!({}));
    let half = 0.9 * PI;
    rectangle_tool(&mut s, "Plate", [-5.0, 5.0 - half], [105.0, 55.0 + half]);
    let out = run(&mut s, "solid.extrude", json!({"sketch": "Plate", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(out["warning"].is_null() && last_warning(&s).is_empty(), "{out}");
    let piece = 100.0 * (15.0 + half);
    let pieces = flat_pieces(&s);
    assert!(pieces.len() == 2 && pieces.iter().all(|a| (a - piece).abs() <= 1e-6 * piece), "{pieces:?}");
    for command in ["sheet.refold", "sheet.unfold", "sheet.refold"] {
        run(&mut s, command, json!({}));
        assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(2), "{command}");
        assert_eq!(flat_pieces(&s), pieces, "{command}");
        if command == "sheet.unfold" {
            assert!((volume(&mut s) - 2.0 * piece * 2.5).abs() < 1e-3, "{}", volume(&mut s));
        } else {
            let after = [model_names_where(&mut s, slab(0.0, f64::NEG_INFINITY)), model_names_where(&mut s, slab(57.5, f64::NEG_INFINITY))];
            for (b, a) in before.iter().zip(&after) {
                assert!(b.is_subset(a), "{command}: {:?} lost, of {a:?}", b.difference(a).collect::<Vec<_>>());
            }
        }
    }
}

/// The model's names of the planar faces of `Body1` whose point (as `model.faces` gives one on
/// each face) lies where `at` says.
fn model_names_where(s: &mut Session, at: impl Fn([f64; 3]) -> bool) -> std::collections::BTreeSet<String> {
    let faces = run(s, "model.faces", json!({"body": "Body1"}))["faces"].as_array().cloned().unwrap_or_default();
    faces
        .iter()
        .filter(|f| f["cylinder"].is_null())
        .filter_map(|f| {
            let p = f["point"].as_array()?;
            let p = [p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?];
            at(p).then(|| f["name"].as_str().map(str::to_string)).flatten()
        })
        .collect()
}

/// The three exports of a sheet's flat pattern: its JSON, the DXF (of this body and of every
/// body) and the bend table, each as its error if it is refused.
fn flat_exports(s: &mut Session) -> Vec<std::result::Result<Value, String>> {
    let calls = [
        ("sheet.flat_pattern", json!({})),
        ("sheet.export_dxf", json!({})),
        ("sheet.export_dxf", json!({"per_body": true})),
        ("sheet.export_bend_table", json!({})),
    ];
    calls.iter().map(|(id, p)| s.execute(id, p).map_err(|e| e.to_string())).collect()
}

/// A sheet metal body mirrored, or patterned, into new bodies makes sheet metal bodies (#3353):
/// each copy has a flat pattern and a bend table, and a sheet metal feature on a copy rebuilds it
/// from its moved model where it is. A mirrored copy's model is its source's mirrored in the
/// flat (x → −x) with the same thickness side (`SurfaceSheet::copied`, as
/// `a_mirrored_sheet_copy_is_the_opposite_hand_with_the_mirror_image_flat_pattern` has it): the
/// opposite hand's blank, each bend turning the same way, its pocket on the same face.
#[test]
fn a_mirrored_or_patterned_sheet_body_is_sheet_metal_with_its_flat_pattern() {
    use cad_values::Vec3;
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "S", "thickness": "2 mm", "active": true, "bend_radius": "2 mm", "k_factor": 0.4}));
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
    rectangle_tool(&mut s, "Pocket", [20.0, 20.0], [30.0, 30.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Pocket", "distance": 1, "operation": "cut"}));
    let source = s.model.state().surface_sheets[0].body.clone();
    let before = volume(&mut s);
    let blank = run(&mut s, "sheet.flat_pattern", json!({"body": source}));

    run(&mut s, "solid.mirror", json!({"bodies": [source], "plane": "YZ"}));
    let copy = s.model.state().bodies[1].name.clone();
    assert!(rel(volume(&mut s), 2.0 * before) < 1e-9);
    let mirrored = run(&mut s, "sheet.flat_pattern", json!({"body": copy}));
    // The source's blank and pocket mirrored, the same size, bend and pocket side.
    assert_eq!(mirrored["flat_size_mm"], blank["flat_size_mm"], "{mirrored}");
    assert_eq!(flat_points(&mirrored["outline"], 1.0), flat_points(&blank["outline"], -1.0), "the mirrored blank: {mirrored}");
    let pocket = |f: &Value| json!([f["pockets"][0]["outline"]]);
    assert_eq!(flat_points(&pocket(&mirrored), 1.0), flat_points(&pocket(&blank), -1.0), "{mirrored}");
    assert_eq!((&blank["pockets"][0]["side"], &mirrored["pockets"][0]["side"]), (&json!("bottom"), &json!("bottom")), "{mirrored}");
    assert_eq!((&blank["bends"][0]["direction"], &mirrored["bends"][0]["direction"]), (&json!("up"), &json!("up")), "{mirrored}");
    run(&mut s, "sheet.export_bend_table", json!({"body": copy}));

    // The copy's model is where its body is: a flange on the copy rebuilds it in place, its
    // first flange still up on the y = 0 edge and its pocket still from below.
    run(&mut s, "sheet.flange", json!({"body": copy, "edges": [[-100, 30, 2]], "height": 10}));
    let state = s.model.state();
    let body = &state.body(&copy).expect("the copy").body;
    for (p, inside) in [
        (Vec3::new(-50.0, 1.0, 15.0), true),
        (Vec3::new(-50.0, 1.0, -15.0), false),
        (Vec3::new(-25.0, 25.0, 0.5), false),
        (Vec3::new(-25.0, 25.0, 1.5), true),
        (Vec3::new(-99.0, 30.0, 8.0), true),
        (Vec3::new(-99.0, 30.0, -8.0), false),
    ] {
        assert_eq!(body.classify_point(p).unwrap() == solidcraft_kernel::PointClass::Inside, inside, "{p:?}");
    }
    drop(state);

    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let source = s.model.state().surface_sheets[0].body.clone();
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": [source], "dir1": [1, 0, 0], "count1": 2, "spacing1": 150}));
    let state = s.model.state();
    assert_eq!(state.surface_sheets.len(), state.bodies.len(), "every copy is sheet metal");
    let names: Vec<String> = state.bodies.iter().map(|b| b.name.clone()).collect();
    drop(state);
    for n in names {
        run(&mut s, "sheet.flat_pattern", json!({"body": n}));
    }
}

/// A mirror combined into a sheet, or a block extruded onto it and joined, makes a part its
/// flat pattern does not have (the mirrored half, the block): the flat pattern, the DXF and the
/// bend table are refused with the feature's name instead of writing the sheet without it. (A
/// tab joined in the sheet's own plane becomes part of it: `a_join_in_the_flat_is_kept_like_a_cut`.)
#[test]
fn a_mirror_or_a_join_into_a_sheet_refuses_its_flat_pattern_naming_the_feature() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    let body = s.model.state().surface_sheets[0].body.clone();
    let out = run(&mut s, "solid.mirror", json!({"bodies": [body], "plane": "YZ", "combine": true}));
    assert!(out["warning"].as_str().unwrap_or_default().contains("is sheet metal: its flat pattern, DXF and bend table"), "{out}");
    for result in flat_exports(&mut s) {
        let error = result.expect_err("a mirrored half the flat pattern lacks");
        assert!(error.contains("not supported yet: the flat pattern of") && error.contains("can't include Mirror1"), "{error}");
    }

    // Renamed, the mirror is refused under its new name.
    run(&mut s, "timeline.rename", json!({"feature": "Mirror1", "name": "Twin"}));
    for result in flat_exports(&mut s) {
        let error = result.expect_err("a mirrored half the flat pattern lacks");
        assert!(error.contains("can't include Twin") && !error.contains("Mirror1"), "{error}");
    }

    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2.5, "name": "Block"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 20], "p1": [60, 35]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Block", "distance": 10, "operation": "join"}));
    for result in flat_exports(&mut s) {
        let error = result.expect_err("a joined block the flat pattern lacks");
        assert!(error.contains("can't include Extrude1"), "{error}");
    }
    // The tab beside the base's edge, joined in its plane, is in the flat pattern.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    rectangle_tool(&mut s, "Tab", [40.0, 60.0], [60.0, 75.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Tab", "distance": 2.5, "operation": "join"}));
    assert!(flat_exports(&mut s).into_iter().all(|r| r.is_ok()));
    assert!((flat(&mut s)["flat_size_mm"][1].as_f64().unwrap_or(0.0) - 75.0).abs() < 1e-9);
}

/// A fillet on a sheet's corner, a round through the thickness, is an arc of its outline, as
/// `a_corner_rounded_through_the_sheet_is_an_arc_of_its_outline` has it: the flat pattern draws
/// the round the body has, and a flange made after it keeps it.
#[test]
fn a_fillet_on_a_sheet_corner_is_an_arc_of_its_outline_kept_by_a_later_flange() {
    // The lines and arcs on the DXF's OUTLINE layer, and their length.
    let outline = |s: &mut Session| {
        let dxf = run(s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or("").replace("\r\n", "\n");
        let codes: Vec<&str> = dxf.lines().map(str::trim).collect();
        // Each entity's kind, layer and numbers by group code.
        let mut entities: Vec<(String, String, std::collections::HashMap<String, f64>)> = Vec::new();
        for pair in codes.chunks(2) {
            match (pair, entities.last_mut()) {
                (["0", kind], _) => entities.push((kind.to_string(), String::new(), Default::default())),
                (["8", layer], Some(e)) => e.1 = layer.to_string(),
                ([code, v], Some(e)) => {
                    if let Ok(v) = v.parse::<f64>() {
                        e.2.insert(code.to_string(), v);
                    }
                }
                _ => {}
            }
        }
        let (mut lines, mut arcs, mut length) = (0, 0, 0.0);
        for (kind, _, n) in entities.iter().filter(|e| e.1 == "OUTLINE") {
            let at = |code: &str| n.get(code).copied().unwrap_or(f64::NAN);
            match kind.as_str() {
                "LINE" => (lines, length) = (lines + 1, length + (at("11") - at("10")).det_hypot(at("21") - at("20"))),
                "ARC" => (arcs, length) = (arcs + 1, length + at("40") * (at("51") - at("50")).rem_euclid(360.0).to_radians()),
                _ => {}
            }
        }
        (lines, arcs, length)
    };
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let out = run(&mut s, "solid.fillet", json!({"edges": [[100, 60, 1.25]], "radius": 10}));
    assert!(out["warning"].as_str().is_none_or(str::is_empty), "{out}");
    // 2 (100 + 60) less the corner's two 10s, plus its quarter circle.
    let (lines, arcs, length) = outline(&mut s);
    assert!(lines == 4 && arcs == 1 && (length - (300.0 + 5.0 * PI)).abs() < 1e-6, "{lines} lines, {arcs} arcs, {length} long");
    // The plate less the corner's 10 x 10 square, but for its quarter circle, through 2.5.
    let want = (100.0 * 60.0 - (100.0 - 25.0 * PI)) * 2.5;
    assert!(rel(volume(&mut s), want) < 1e-9, "{} vs {want}", volume(&mut s));
    // A 20 mm flange along the front edge (R 2.5, K 0.44: BA = π/2·(2.5 + 0.44·2.5) = 1.8π). Its
    // outside is at the edge, so the plate's flat part ends R + T = 5 in, the zone is 1.8π wide and
    // the leg's flat part 20 − 5 = 15 long: the flat is 100 x (55 + 1.8π + 15), the round still on
    // its far corner. Each side runs straight on across the zone, so the join leaves the OUTLINE 4
    // lines and the arc, 2 (100 + 70 + 1.8π) − 20 + 5π long. The body is the plate's 55 less the
    // round, the bend's quarter ring between radii 2.5 and 5 and the 15 of leg, 100 long and 2.5
    // thick: 2.5 (5500 − 100 + 25π) + 100 π/4 (5² − 2.5²) + 2.5·1500 = 17250 + 531.25π, which is
    // the flat's 2.5 (6900 + 205π) and the bend's θ·T²·(½ − K) per mm, 18.75π.
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    let (lines, arcs, length) = outline(&mut s);
    assert!(lines == 4 && arcs == 1 && (length - (320.0 + 8.6 * PI)).abs() < 1e-6, "{lines} lines, {arcs} arcs, {length} long");
    let want = 17250.0 + 531.25 * PI;
    assert!(rel(volume(&mut s), want) < 1e-9, "{} vs {want}", volume(&mut s));
    assert!(flat_exports(&mut s).into_iter().all(|r| r.is_ok()));
}

/// A cosmetic thread in a sheet's hole leaves its flat pattern as it is; a modelled thread cuts
/// material the flat pattern lacks, so it is refused like a fillet, and so is a later sheet
/// feature that would rebuild the body without it (#18292).
#[test]
fn a_modelled_thread_in_a_sheet_hole_is_refused_but_a_cosmetic_one_is_not() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "solid.hole", json!({"position": [30, 30, 2.5], "diameter": 4.2}));
    let drilled = volume(&mut s);
    run(&mut s, "solid.thread", json!({"face": [32.1, 30, 1.25], "designation": "M5"}));
    assert_eq!(last_warning(&s), "");
    assert!(flat_exports(&mut s).into_iter().all(|r| r.is_ok()));
    run(&mut s, "solid.thread", json!({"face": [32.1, 30, 1.25], "designation": "M5", "modeled": true}));
    assert!(volume(&mut s) < drilled - 0.05, "the modelled thread cuts material");
    assert!(last_warning(&s).contains("is sheet metal"), "{}", last_warning(&s));
    for result in flat_exports(&mut s) {
        let error = result.expect_err("a modelled thread the flat pattern lacks");
        assert!(error.contains("can't include Thread2"), "{error}");
    }
    let error = s.execute("sheet.flange", &json!({"edges": [[50, 0, 2.5]], "height": 20})).unwrap_err().to_string();
    assert!(error.contains("would lose what Thread2 changed"), "{error}");
}

/// #34081: an extrude suppressed while a cut is added to the sheet would be lost by that cut
/// when it comes back (the cut rebuilds the body from its sheet). Unsuppressing it is refused,
/// as adding the cut with it active is, and the design stays as it was.
#[test]
fn unsuppressing_a_pad_that_a_later_sheet_cut_would_lose_is_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Sketch1"}));
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2.5]], "height": "20 mm"}));
    let flanged = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2.5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch2", "distance": 5, "operation": "join"}));
    assert!((volume(&mut s) - (flanged + 500.0)).abs() < 1e-6, "the pad is 10 x 10 x 5");
    run(&mut s, "timeline.suppress", json!({"feature": "Extrude1", "suppressed": true}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2.5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 30], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch3", "distance": -5, "operation": "cut"}));
    let cut = volume(&mut s);
    assert!(cut < flanged, "the hole is cut");

    let error = s.execute("timeline.suppress", &json!({"feature": "Extrude1", "suppressed": false})).unwrap_err().to_string();
    assert!(error.contains("would lose what Extrude1 changed"), "{error}");
    assert!(s.doc.features.iter().any(|f| f.name == "Extrude1" && f.suppressed), "Extrude1 stays suppressed");
    assert!((volume(&mut s) - cut).abs() < 1e-6, "the body is as it was");
}

/// A flanged 100 x 60 sheet with a joined 10 x 10 pad named `first` at (10, 10) and one named
/// `second` at (70, 10), both then suppressed, and a flange on the front edge after them.
fn sheet_with_two_suppressed_pads_and_a_later_flange(s: &mut Session, first: &str, second: &str) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Sketch1"}));
    for (name, x) in [(first, 10.0), (second, 70.0)] {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 2.5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": format!("{name} sketch")}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [x, 10], "p1": [x + 10.0, 20]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": format!("{name} sketch"), "distance": 5, "operation": "join", "name": name}));
        run(s, "timeline.suppress", json!({"feature": name, "suppressed": true}));
    }
    run(s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": "20 mm"}));
}

/// #34081: with the timeline rolled back to before the later sheet feature, unsuppressing a pad
/// that feature would lose is refused all the same, and the marker stays where it was.
#[test]
fn unsuppressing_a_pad_a_later_sheet_feature_would_lose_is_refused_with_the_timeline_rolled_back() {
    let mut s = Session::default();
    sheet_with_two_suppressed_pads_and_a_later_flange(&mut s, "Pad A", "Pad B");
    let before_flange = s.doc.features.len() - 1;
    run(&mut s, "timeline.rollback", json!({"position": before_flange}));
    let marker = s.doc.marker;
    assert!(marker.is_some(), "the timeline is rolled back");
    let error = s.execute("timeline.suppress", &json!({"feature": "Pad A", "suppressed": false})).unwrap_err().to_string();
    assert!(error.contains("would lose what Pad A changed"), "{error}");
    assert!(s.doc.features.iter().any(|f| f.name == "Pad A" && f.suppressed), "Pad A stays suppressed");
    assert_eq!(s.doc.marker, marker, "the marker stays");
}

/// #34081: a design that already loses one pad (an older one) still refuses a second pad that the
/// same later feature would lose, naming the second.
#[test]
fn unsuppressing_a_second_pad_a_later_sheet_feature_would_lose_is_refused() {
    let mut s = Session::default();
    sheet_with_two_suppressed_pads_and_a_later_flange(&mut s, "Pad A", "Pad B");
    // An older design: its first pad is active, and lost by the flange.
    if let Some(f) = s.doc_mut().features.iter_mut().find(|f| f.name == "Pad A") {
        f.suppressed = false;
    }
    s.refresh();
    let error = s.execute("timeline.suppress", &json!({"feature": "Pad B", "suppressed": false})).unwrap_err().to_string();
    assert!(error.contains("would lose what Pad B changed"), "{error}");
    assert!(s.doc.features.iter().any(|f| f.name == "Pad B" && f.suppressed), "Pad B stays suppressed");
}

/// A feature whose name is part of another's warning is not the one lost: a safe feature named `A`
/// comes back although an older design loses a pad named `B what A`.
#[test]
fn unsuppressing_a_feature_named_in_another_features_warning_is_not_refused() {
    let mut s = Session::default();
    sheet_with_two_suppressed_pads_and_a_later_flange(&mut s, "B what A", "Pad B");
    if let Some(f) = s.doc_mut().features.iter_mut().find(|f| f.name == "B what A") {
        f.suppressed = false;
    }
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Apart"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Apart", "distance": 5, "operation": "new_body", "name": "A"}));
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": true}));
    s.refresh();
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": false}));
    assert!(s.doc.features.iter().any(|f| f.name == "A" && !f.suppressed), "A is back");
}

/// #18292: a pad extruded onto a sheet and joined to it would be lost by a later flange, which
/// rebuilds the body from its sheet features. The flange is refused, naming the pad's extrude,
/// and the design keeps the pad (the issue's script).
#[test]
fn a_flange_that_would_lose_a_pad_extruded_onto_the_sheet_is_refused() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 1, "k_factor": 0.44, "bend_radius": 1, "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[-50, -20], [50, -20], [50, 20], [-50, 20]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Outline", "rule": "R", "body_name": "Main"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pad"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, -5], [5, -5], [5, 5], [-5, 5]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pad", "distance": 5, "operation": "join", "targets": ["Main"]}));
    assert!((volume(&mut s) - 4500.0).abs() < 1e-6, "sheet and pad");
    let features = s.doc.features.len();

    let error = s
        .execute("sheet.flange", &json!({"edges": [[50, 0, 1]], "height": 30, "angle": "90 deg", "radius": 1, "body": "Main"}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("`Main`") && error.contains("would lose what Extrude1 changed"), "{error}");
    assert_eq!(s.doc.features.len(), features, "the flange is not added");
    assert!((volume(&mut s) - 4500.0).abs() < 1e-6, "the pad stays");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// A sheet built and machined with sheet features (flanges, a hem, a hole and a cut across a
/// bend while unfolded, refolded, then moved) keeps its flat pattern and exports.
#[test]
fn a_sheet_made_of_sheet_features_and_flat_cuts_still_exports_its_flat_pattern() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5], [100, 30, 2.5]], "height": 20}));
    run(&mut s, "sheet.hem", json!({"edges": [[0, 30, 2.5]], "length": 8}));
    run(&mut s, "solid.hole", json!({"position": [30, 30, 2.5], "diameter": 6}));
    run(&mut s, "sheet.unfold", json!({}));
    rectangle_tool(&mut s, "Slot", [45.0, -10.0], [55.0, 10.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    let body = s.model.state().surface_sheets[0].body.clone();
    run(&mut s, "solid.move", json!({"bodies": [body], "translate": [10, 0, 0]}));
    let flagged = |w: &str| w.contains("flat pattern, DXF and bend table") || w.contains("is not kept");
    assert!(s.model.results.iter().all(|r| r.error.is_none() && !r.warning.as_deref().is_some_and(flagged)), "{:?}", s.model.results);
    for result in flat_exports(&mut s) {
        let value = result.expect("a sheet the flat pattern describes");
        assert!(value.is_object(), "{value}");
    }
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(2));
}

/// An L-bracket with a hole off its centre and two flanges, so that its mirror image is the
/// opposite hand: a 100 x 60 base on XY with a 10 mm hole at (25, 40), a 20 mm flange on the
/// front edge and a 15 mm one on the right edge.
fn asymmetric_bracket(s: &mut Session) {
    run(s, "sheet.manage_rules", json!({"name": "S", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": 0.4, "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"type": "base"}));
    run(s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "name": "F1"}));
    run(s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 15, "name": "F2"}));
    circle_sketch(s, "Hole", json!("XY"), [25.0, 40.0], 10.0);
    run(s, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "direction": "symmetric", "operation": "cut"}));
}

/// The points of a flat pattern's loops, `x` scaled by `sx`, sorted, rounded to 1e-6 mm.
fn flat_points(v: &Value, sx: f64) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = v
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|l| l.as_array().cloned().unwrap_or_default())
        .map(|p| ((p[0].as_f64().unwrap_or(f64::NAN) * sx * 1e6).round() as i64, (p[1].as_f64().unwrap_or(f64::NAN) * 1e6).round() as i64))
        .collect();
    out.sort_unstable();
    out
}

fn body_volume(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == name).and_then(|b| b["volume_mm3"].as_f64()).unwrap_or(f64::NAN)
}

#[test]
fn a_mirrored_sheet_copy_is_the_opposite_hand_with_the_mirror_image_flat_pattern() {
    let mut s = Session::default();
    asymmetric_bracket(&mut s);
    let original = run(&mut s, "sheet.flat_pattern", json!({"body": "Body1"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": "YZ"}));
    let mirrored = run(&mut s, "sheet.flat_pattern", json!({"body": "Body1 (2)"}));
    // The same blank, the other way round: K-factor flat length, bends and thickness are kept.
    assert_eq!(mirrored["flat_size_mm"], original["flat_size_mm"], "{mirrored}");
    assert_eq!(mirrored["thickness"], original["thickness"]);
    assert_eq!(flat_points(&mirrored["outline"], 1.0), flat_points(&original["outline"], -1.0));
    assert_eq!(original["cutouts"].as_array().map(Vec::len), Some(1), "{original}");
    assert_eq!(flat_points(&mirrored["cutouts"], 1.0), flat_points(&original["cutouts"], -1.0));
    let bends = |f: &Value| -> Vec<(String, i64, i64)> {
        let mut b: Vec<_> = f["bends"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                (
                    b["direction"].to_string(),
                    (b["allowance"].as_f64().unwrap_or(0.0) * 1e9).round() as i64,
                    (b["length"].as_f64().unwrap_or(0.0) * 1e9).round() as i64,
                )
            })
            .collect();
        b.sort();
        b
    };
    assert_eq!(bends(&mirrored), bends(&original));
    assert_eq!(bends(&mirrored).len(), 2);
    // The hole is where the mirror put it, on the copy and in its flat pattern.
    let in_copy = |p: [f64; 3]| {
        s.model
            .state()
            .bodies
            .iter()
            .find(|b| b.name == "Body1 (2)")
            .is_some_and(|b| b.body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside)
    };
    assert!(!in_copy([-25.0, 40.0, 1.0]) && in_copy([-35.0, 40.0, 1.0]));
    let hole = flat_points(&mirrored["cutouts"], 1.0);
    let cx = hole.iter().map(|p| p.0 as f64).sum::<f64>() / hole.len().max(1) as f64 * 1e-6;
    assert!((cx + 25.0).abs() < 1e-3, "hole centre x {cx}");
    // The sheet model is the mirrored body: a flange added to the copy grows it from its own
    // back edge, and its DXF is that of a sheet.
    let before = body_volume(&mut s, "Body1 (2)");
    assert!(rel(before, body_volume(&mut s, "Body1")) < 1e-9);
    run(&mut s, "sheet.flange", json!({"edges": [[-50, 60, 2]], "height": 10, "body": "Body1 (2)"}));
    let after = body_volume(&mut s, "Body1 (2)");
    assert!(after > before + 100.0, "{before} -> {after}");
    let dxf = run(&mut s, "sheet.export_dxf", json!({"body": "Body1 (2)"}));
    assert_eq!(dxf["bends"], 3);
}

/// A flange picked on a mirrored sheet copy's back edge stores the name the model gives that edge (the source's back edge's, as the copy's: `@` the mirror that made it),
/// lands on the copy's edge, and finds the edge by that name again when the base grows and the
/// edge moves off the pick. The copy keeps what its faces were made for as its own build reports
/// it, each bend's ends counted from where its turned anchors start: through that flange, the
/// faces at either end of the copy's front flange keep their names.
#[test]
fn a_flange_on_a_mirrored_sheet_copy_is_picked_by_its_rims_name_and_lands_on_the_copys_edge() {
    use cad_values::Vec3;
    let mut s = Session::default();
    // A 100 x H base (T = 2.5, the default rule) on XY with flanges up its front (y = 0) and
    // right (x = 100) edges, which meet at a corner; its sketch's back edge, y = H, is l3.
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "60 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["p1"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "H"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2.5]], "height": 15}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": "YZ"}));
    let copy = "Body1 (2)";

    // The faces at either end of the copy's front flange, by the names the model gives them, each
    // read on the copy alone (the source's faces at x = 0 lie on the copy's there). The front
    // flange stands on y = 0 to T = 2.5, its leg from R + T = 5 up to 20 (R = T, the default
    // rule's), and its bend turns round the axis y = z = 5 from radius R = 2.5 to R + T = 5. At
    // x = 0 the bend and the leg end square with the plate. At the corner the bend ends at the
    // tangent line of the copy's left flange (the source's right one), x = -(100 - 5) = -95, and
    // the leg runs on past it to where the mitre leaves the two legs' inner corners the rule's gap
    // (T) apart, cut square across: at x = -(97.5 - 2.5/√2) = -95.732 (as
    // `contour_flange_hem_and_tray` has it). So the leg's end rims hold (0, T/2, 12.5) and
    // (-95.732, T/2, 12.5), mid-leg, and the bend's ends, at x = 0 and x = -95, the middle of
    // their quarter ring, radius 3.75 at 45°: y = z = 5 - 3.75/√2 = 2.348.
    let e = 97.5 - 2.5 / std::f64::consts::SQRT_2;
    let ring = 5.0 - 3.75 / std::f64::consts::SQRT_2;
    let ends = [Vec3::new(0.0, 1.25, 12.5), Vec3::new(-e, 1.25, 12.5), Vec3::new(0.0, ring, ring), Vec3::new(-95.0, ring, ring)];
    let names_at = |s: &Session| {
        let state = s.model.state();
        let body = state.body(copy).expect("the copy");
        ends.map(|p| solidcraft_doc::naming::face_name_at_body(body, p).unwrap_or_default())
    };
    let before = names_at(&s);
    // Four faces, each its own: the leg's two end rims (`end0`, `end1`) and the bend's two ends
    // (`bend.end0`, `bend.end1`).
    let [rim_free, rim_corner, bend_free, bend_corner] = &before;
    assert!([rim_free, rim_corner].iter().all(|n| n.contains(":end") && !n.contains("bend.end")), "{before:?}");
    assert!([bend_free, bend_corner].iter().all(|n| n.contains("bend.end")), "{before:?}");
    assert!(rim_free != rim_corner && bend_free != bend_corner, "{before:?}");

    // A flange on the copy's back edge (y = 60, x from -100 to 0) is named by the edge's own name,
    // the source's back edge's as the copy's, and lands on the copy: a wall up from y = 60 - 2.5 to
    // 60.
    let state = s.model.state();
    let source_name = solidcraft_doc::sheet::sheet_edge_names(&state, &[Vec3::new(50.0, 60.0, 2.5)]);
    let copy_name = solidcraft_doc::sheet::sheet_edge_names(&state, &[Vec3::new(-50.0, 60.0, 2.5)]);
    drop(state);
    assert!(source_name.len() == 1 && source_name[0].contains("side:l3"), "{source_name:?}");
    assert!(copy_name.len() == 1 && copy_name[0].starts_with(source_name[0].split('|').next().unwrap()), "{copy_name:?} for {source_name:?}");
    run(&mut s, "sheet.flange", json!({"edges": [[-50, 60, 2.5]], "height": 10, "body": copy}));
    assert_eq!(s.doc.features.last().map(|f| f.edge_names.clone()), Some(copy_name));
    // The flange is the first sheet feature on the copy, its build matched to what the copy's
    // faces were made for: each face at the front flange's ends keeps its name. (Matched to the
    // source's parts unturned, the faces at each end took the names of those at the other:
    // `end0` with `end1`, `bend.end0` with `bend.end1`.)
    assert_eq!(names_at(&s), before);
    let inside = |s: &Session, name: &str, p: [f64; 3]| {
        s.model
            .state()
            .body(name)
            .is_some_and(|b| b.body.classify_point(Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside)
    };
    assert!(inside(&s, copy, [-50.0, 59.0, 8.0]) && !inside(&s, copy, [-50.0, 59.0, -8.0]));
    assert!(!inside(&s, "Body1", [50.0, 59.0, 8.0]), "the source has no flange on its back edge");

    // The base grows to 80 deep: the back edge moves 20 mm off the pick, and the flange finds it by
    // its name.
    let r = run(&mut s, "parameters.change", json!({"name": "H", "expression": "80 mm"}));
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(inside(&s, copy, [-50.0, 79.0, 8.0]) && !inside(&s, copy, [-50.0, 59.0, 8.0]));
}

#[test]
fn mirroring_or_copying_a_sheet_body_leaves_the_original_sheet_as_it_was() {
    let mut s = Session::default();
    asymmetric_bracket(&mut s);
    let original = run(&mut s, "sheet.flat_pattern", json!({"body": "Body1"}));
    let volume = body_volume(&mut s, "Body1");
    run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": "YZ"}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [0, 200, 0], "copy": true}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Body1"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 100}));
    assert_eq!(run(&mut s, "sheet.flat_pattern", json!({"body": "Body1"})), original);
    assert!(rel(body_volume(&mut s, "Body1"), volume) < 1e-9);
    // A moved or patterned copy is the same hand: the same flat pattern, as a sheet of its own.
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 4, "{names:?}");
    for name in names.iter().filter(|n| *n != "Body1" && *n != "Body1 (2)") {
        let mut copy = run(&mut s, "sheet.flat_pattern", json!({"body": name}));
        copy["body"] = original["body"].clone();
        assert_eq!(flat_points(&copy["outline"], 1.0), flat_points(&original["outline"], 1.0), "{name}");
        assert_eq!(copy["bends"], original["bends"], "{name}");
    }
}

/// The names of the faces of the first body in the state feature `id` left, sorted.
fn names_after(s: &Session, id: u64) -> Vec<String> {
    let body = s.model.state().bodies[0].name.clone();
    let st = s.model.results.iter().find(|r| r.id == id).map(|r| r.state.clone()).expect("the feature's state");
    let mut names = st.bodies.iter().find(|b| b.name == body).map(|b| solidcraft_doc::naming::face_names(b).as_ref().clone()).unwrap_or_default();
    names.sort();
    names
}

/// An unfold lays the folded sheet's faces out flat, each the face it was (#7990: the flat is built
/// of the same pieces, and merges no faces): every flat face keeps the name of the folded face
/// made for the same part of the sheet, at every size, none is named after the unfold, and the
/// refold gives every face its name back. Named after whatever faces of the flat a size change
/// happened to sample, a refolded part's faces were renamed by it, and joints and sketches on
/// them lost their faces.
#[test]
fn an_unfolded_flats_faces_keep_their_folded_names_and_refold_to_them_at_every_size() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","gap":"0.5 mm","active":true}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "5 mm"}));
    base(&mut s, 200.0, 150.0);
    run(&mut s, "sheet.flange", json!({"edges":[[100,0,2],[200,75,2],[100,150,2]],"height":"H","angle":"90 deg"}));
    let flanges = s.doc.features.last().map_or(0, |f| f.id);
    run(&mut s, "sheet.unfold", json!({}));
    let unfold = s.doc.features.last().map_or(0, |f| f.id);
    run(&mut s, "sheet.refold", json!({}));
    let refold = s.doc.features.last().map_or(0, |f| f.id);
    for h in ["5 mm", "60 mm", "5 mm"] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": h}));
        let folded = names_after(&s, flanges);
        let flat = names_after(&s, unfold);
        assert!(!folded.is_empty());
        assert_eq!(flat, folded, "H {h}: the flat's faces");
        assert!(!flat.iter().any(|n| n.starts_with(&format!("F{unfold}:"))), "H {h}: a flat face named after the unfold: {flat:?}");
        assert_eq!(names_after(&s, refold), folded, "H {h}: the refold's faces");
    }
}

/// A primitive cut passes over a sheet its exact box is clear of: that sheet comes back the very
/// same body, and the sheet the cut meets gets the hole.
#[test]
fn a_primitive_cut_passes_over_a_sheet_clear_of_it_by_its_exact_box() {
    let mut s = Session::default();
    for (name, x) in [("Left", 0.0), ("Right", 100.2)] {
        run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 100, "width": 60, "height": 2.5, "body_name": name}));
        run(&mut s, "sheet.convert", json!({"body": name, "face": [x + 50.0, 30, 2.5]}));
    }
    let body = |s: &Session, name: &str| s.model.state().bodies.iter().find(|b| b.name == name).map(|b| b.body.clone()).unwrap();
    let left = body(&s, "Left");
    let right_volume = body_volume(&mut s, "Right");
    // 0.2 mm from the Left sheet's end: within the display mesh's tolerance of it, clear of its exact box.
    run(&mut s, "solid.cylinder", json!({"base": [102.9, 30, -1], "radius": 2.5, "height": 5, "operation": "cut"}));
    assert!(body(&s, "Left").same(&left), "the sheet clear of the cut is passed over");
    let holes = |s: &Session, name: &str| {
        s.model.state().surface_sheets.iter().find(|sk| sk.body == name).map(|sk| sk.sheet.panels.iter().map(|p| p.region.holes.len()).sum::<usize>())
    };
    assert_eq!(holes(&s, "Left"), Some(0));
    assert_eq!(holes(&s, "Right"), Some(1));
    assert!((right_volume - body_volume(&mut s, "Right") - PI * 6.25 * 2.5).abs() < 1e-3);
}

/// A cut that grazes a bend near the edge where the bend meets the base is a boolean on the
/// folded body read back: as well as the base, it takes every fiber of the bend it meets, as
/// `a_hole_through_a_plate_that_runs_into_its_bend_is_cut_from_both` has it for a drill. One clear
/// of the bend's exact box cuts the base.
#[test]
fn a_cut_grazing_a_bend_near_its_edge_takes_every_fiber_it_meets_and_one_clear_of_it_cuts_the_base() {
    // `plate_with_flange`: the bend (R 2.5, T 2.5) runs from y = 0 to y = 5, where the base
    // panel starts; its axis runs along x over y = 5.
    for (y0, grazes) in [(4.9, true), (5.1, false)] {
        let mut s = Session::default();
        plate_with_flange(&mut s);
        let v0 = volume(&mut s);
        rectangle_tool(&mut s, "Slot", [40.0, y0], [60.0, 15.0]);
        let cut = json!({"sketch": "Slot", "through_all": true, "direction": "symmetric", "operation": "cut"});
        if grazes {
            run(&mut s, "solid.extrude", cut);
            // From the base, 20 x (15 - 5) x 2.5. In the bend, the fiber turned phi from the base
            // meets the slot where its inside end, on radius 2.5, comes within 5 - y0 of the plane
            // through the axis square to y: 2.5 sin phi <= 5 - y0. So 20 along the bend of the
            // sector up to that phi, between radii 2.5 and 5. That is what the sheet loses, not
            // what the tool meets: the tool itself takes 20 ∫₀^0.1 (√(25 - u²) - √(6.25 - u²)) du
            // = 5.001 of the bend, but the sheet keeps the cut square in its flat, so refolded it
            // loses the whole fibers, 7.502.
            let phi = ((5.0 - y0) / 2.5).det_asin();
            let want = 20.0 * 10.0 * 2.5 + 20.0 * phi / 2.0 * (5.0 * 5.0 - 2.5 * 2.5);
            assert!((v0 - volume(&mut s) - want).abs() < 1e-6, "{} vs {want}", v0 - volume(&mut s));
        } else {
            run(&mut s, "solid.extrude", cut);
            assert!((v0 - volume(&mut s) - 20.0 * (15.0 - y0) * 2.5).abs() < 1e-3, "{}", v0 - volume(&mut s));
            assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1));
        }
    }
}

/// A base flange 1 thick (R 1, K 0.44) from the closed outline `pts` on XY.
fn sheet_from_outline(s: &mut Session, pts: Value) {
    run(s, "sheet.manage_rules", json!({"name": "S1", "thickness": "1", "bend_radius": "1", "k_factor": 0.44, "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "B"}));
    run(s, "sketch.line", json!({"points": pts, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "B"}));
}

/// The bends of the flat pattern as (length, lower y, upper y), sorted by the lower y.
fn bend_spans(s: &mut Session) -> Vec<(f64, f64, f64)> {
    let f = flat(s);
    let mut v: Vec<(f64, f64, f64)> = f["bends"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            let (y0, y1) = (b["start"][1].as_f64().unwrap(), b["end"][1].as_f64().unwrap());
            (b["length"].as_f64().unwrap(), y0.min(y1), y0.max(y1))
        })
        .collect();
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    v
}

const STEPPED: [[f64; 2]; 8] =
    [[-106.9, 5.4], [108.9, 5.4], [108.9, 408.9], [-106.9, 408.9], [-106.9, 388.3], [-108.9, 388.3], [-108.9, 10.5], [-106.9, 10.5]];

/// A flange on part of a stepped outline spans that part: on the X −108.9 segment (Y 10.5…388.3)
/// of a base whose edge beyond it is already at the bend line (X −106.9), the bend is 377.8 long
/// and no relief is cut. Before, it ran the face's whole length (403.5).
#[test]
fn a_flange_on_part_of_a_stepped_outline_spans_that_part() {
    let mut s = Session::default();
    sheet_from_outline(&mut s, json!(STEPPED));
    run(&mut s, "sheet.flange", json!({"edges": [[-108.9, 200, 1]], "height": 20}));
    let spans = bend_spans(&mut s);
    assert_eq!(spans.len(), 1);
    let (len, y0, y1) = spans[0];
    assert!((len - 377.8).abs() < 1e-9 && (y0 - 10.5).abs() < 1e-9 && (y1 - 388.3).abs() < 1e-9, "{spans:?}");
    // The base trimmed back to X −106.9 (215.8 × 403.5), and the bend (allowance (π/2)(R + K·t)) and
    // the 18 leg along the 377.8: no relief.
    let allowance = PI / 2.0 * (1.0 + 0.44 * 1.0);
    let expected = 215.8 * 403.5 + 377.8 * (allowance + 18.0);
    assert!(rel(flat_area(&flat(&mut s)), expected) < 1e-9, "{} vs {expected}", flat_area(&flat(&mut s)));
}

/// #17541: a flange on a segment that stands proud of the rest of its side by less than bend
/// radius + thickness (T 2, R 1: 3) still spans only that segment. On a 54 x 135.6 base whose
/// left side steps out between Y 31.8 and Y 103.8, a flange picked on the step has one bend,
/// 72 long, from Y 31.8 to Y 103.8, for a step of 0.5, 1, 2 or 2.9 as for 3 (#11034's case). Before,
/// below 3 it ran the base's whole side (135.6). Two such steps, one on each long side, picked
/// in one flange, give a 72 bend on each; before, they were refused ("ambiguous edge contact").
#[test]
fn a_flange_on_a_segment_stepping_out_less_than_its_bend_needs_spans_that_segment() {
    let base = |s: &mut Session, left: f64, right: f64| {
        run(s, "sheet.manage_rules", json!({"name": "R", "thickness": "2", "k_factor": "0.33", "bend_radius": "1", "active": true}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
        // Each side steps out by its own amount between Y 31.8 and 103.8, or runs straight.
        let mut pts = vec![[0.0, 0.0], [54.0, 0.0]];
        if right > 0.0 {
            pts.extend([[54.0, 31.8], [54.0 + right, 31.8], [54.0 + right, 103.8], [54.0, 103.8]]);
        }
        pts.extend([[54.0, 135.6], [0.0, 135.6], [0.0, 103.8], [-left, 103.8], [-left, 31.8], [0.0, 31.8]]);
        run(s, "sketch.line", json!({"points": pts, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "sheet.flange", json!({"sketch": "Flat", "name": "Base"}));
    };
    let on_the_step = |spans: &[(f64, f64, f64)]| {
        spans.iter().all(|&(len, y0, y1)| (len - 72.0).abs() < 1e-9 && (y0 - 31.8).abs() < 1e-9 && (y1 - 103.8).abs() < 1e-9)
    };
    for step in [0.5, 1.0, 2.0, 2.9, 3.0] {
        let mut s = Session::default();
        base(&mut s, step, 0.0);
        run(&mut s, "sheet.flange", json!({"edges": [[-step, 68, 2]], "height": 22.7, "name": "Back"}));
        let spans = bend_spans(&mut s);
        assert!(spans.len() == 1 && on_the_step(&spans), "step {step}: {spans:?}");
    }
    let mut s = Session::default();
    base(&mut s, 1.0, 1.0);
    run(&mut s, "sheet.flange", json!({"edges": [[-1, 68, 2], [55, 68, 2]], "height": 22.7, "name": "Back"}));
    let spans = bend_spans(&mut s);
    assert!(spans.len() == 2 && on_the_step(&spans), "{spans:?}");
    // One on each side: the base is 54 wide, so one bend lies left of its middle and one right.
    let mut xs: Vec<f64> = flat(&mut s)["bends"].as_array().unwrap().iter().map(|b| b["start"][0].as_f64().unwrap()).collect();
    xs.sort_by(f64::total_cmp);
    assert!(xs.len() == 2 && xs[0] < 27.0 && xs[1] > 27.0, "{xs:?}");
}

/// The corner of a 130 x 90 base (T 1.2, R 1.2, K 0.4, gap 0.8) with 40 high walls on its front
/// (y = 0) and right (x = 130) edges, made by one flange so that they close the corner between
/// them; with `notch`, the front wall cut away from x 95 to the side wall's inside face (x 128.8),
/// from z 22 up through its top, which leaves the side wall's end edge free from z 22 up. Without
/// the front wall (`front` false) the side wall stands alone.
fn notched_corner(s: &mut Session, front: bool, notch: bool) {
    run(
        s,
        "sheet.manage_rules",
        json!({"name": "S", "thickness": "1.2 mm", "bend_radius": "1.2 mm", "k_factor": 0.4, "gap": "0.8 mm", "active": true}),
    );
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [130, 90]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"type": "base", "body_name": "Corner"}));
    let walls = if front { json!([[65, 0, 1.2], [130, 45, 1.2]]) } else { json!([[130, 45, 1.2]]) };
    run(s, "sheet.flange", json!({"edges": walls, "height": 40}));
    if notch {
        run(s, "sketch.create", json!({"name": "Notch", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [95, 22], "p1": [128.8, 45]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Notch", "distance": 8, "direction": "symmetric", "operation": "cut"}));
    }
}

/// The bends of the flat pattern as (start, end, length).
fn bend_rows(s: &mut Session) -> Vec<([f64; 2], [f64; 2], f64)> {
    let point = |v: &Value| [v[0].as_f64().unwrap_or(f64::NAN), v[1].as_f64().unwrap_or(f64::NAN)];
    flat(s)["bends"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| (point(&b["start"]), point(&b["end"]), b["length"].as_f64().unwrap_or(f64::NAN)))
        .collect()
}

// By hand, for the corner of `notched_corner` (T = R = 1.2, K = 0.4, gap g = 0.8). The base's
// surface is its top (z = T), so the walls rise away from its material: each wall's surface is its
// inside face, the side wall's at x = 130 − T = 128.8 with its material out to x = 130, and each
// wall stands up from its inside sharp at z = T. The walls' surfaces meet on the line x = 128.8,
// y = T, and the rip there keeps each wall's metal g/2 off the plane halving the corner: each is cut
// back (g/2)·√2 from the line, so the side wall ends at y = T + (g/2)·√2 = 1.765685 (`WALL_END`)
// and the front wall at x = 128.8 − (g/2)·√2 = 128.234315. The notch takes the front wall from
// z 22 up; the side wall's end is free from z = 22 to its top at z = 40, L = 18. A flange 20 high
// picked at (130, 2, 30), on the side wall's outside face (a thickness into its material from its
// surface), turns toward that material, out along +x, flush with the wall's end ("inside": it
// starts (R + T)·tan 45° = 2.4 inside the edge, its tangent line on the wall at y = WALL_END + 2.4).
// Its height runs from its outer sharp, where the lines of the bend's outer faces meet: the side
// wall's inside face x = 128.8 and the flange's face y = WALL_END; so its far edge is at
// x = 128.8 + 20 = 148.8.
//
// In the flat: the base's tangent line is R·tan 45° = 1.2 inside the walls' inside sharp, at
// x = 127.6; their bend allowance is BA = (π/2)(R + K·T) = (π/2)(1.68) = 2.638938 (`CORNER_BA`); so
// the side wall lies from x = 127.6 + BA = 130.238938, its tangent line at z = T + R = 2.4, and its
// point at z lies at x = 127.6 + BA − 2.4 + z, y as in the part. The new bend's zone runs BA from
// its tangent line on the wall out past the wall's end, its center line at
// y = WALL_END + 2.4 − BA/2 = 2.846217, from z = 22 to z = 40: x 149.838938 to 167.838938, on the
// side wall's strip (x 130.238938 … 167.838938).
//
// The volume the flange adds: its bend, a quarter of a ring from R to R + T over L,
// (π/4)((R + T)² − R²)·L = (π/4)(4.32)(18) = 19.44π = 61.072561 (the flat's zone, BA wide at the
// neutral radius, holds (π/2)(R + K·T)·L·T = 57.00: the bend's metal lies about R + T/2); its leg,
// past its tangent line, (20 − 2.4)·L·T = 380.16; less the side wall's end from its edge to its
// tangent line, which the bend takes, 2.4·L·T = 51.84; less the rule's bend relief at the bend's end
// at z = 22, where the side wall runs on below it: a slot T = 1.2 wide past the end, from T/2 = 0.6
// inside that tangent line out through the wall's end, 1.2·(2.4 + 0.6)·T = 4.32. In all
// 61.072561 + 380.16 − 51.84 − 4.32 = 385.072561.
const CORNER_FLANGE: f64 = 19.44 * PI + 380.16 - 51.84 - 4.32;
const CORNER_BA: f64 = FRAC_PI_2 * (1.2 + 0.4 * 1.2);
const WALL_END: f64 = 1.2 + 0.4 * std::f64::consts::SQRT_2;

/// A flange on a wall's end edge that a notch left free beside a closed corner stands on that wall:
/// out from its end at 90°, along the free 18 mm, and in the flat on that wall's strip. Before, the
/// pick found the edge the notch left in the front wall's outline inside its lap at the corner (no
/// material on either side of it), hinged the flange there, and folded it back along the side
/// wall's inside.
#[test]
fn a_flange_on_a_wall_end_a_notch_left_free_stands_on_that_wall() {
    let mut s = Session::default();
    notched_corner(&mut s, true, true);
    let notched = volume(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[130, 2, 30]], "height": 20, "angle": 90}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let b = bbox(&mut s);
    assert!((b["max"][0].as_f64().unwrap_or(f64::NAN) - 148.8).abs() < 1e-6, "{b}");
    let rows = bend_rows(&mut s);
    let Some(&(start, end, _)) = rows.iter().find(|r| (r.2 - 18.0).abs() < 1e-6) else { panic!("no bend 18 long: {rows:?}") };
    let (x0, x1) = (start[0].min(end[0]), start[0].max(end[0]));
    let at = |z: f64| 127.6 + CORNER_BA - 2.4 + z;
    assert!((x0 - at(22.0)).abs() < 1e-6 && (x1 - at(40.0)).abs() < 1e-6, "{rows:?}");
    let y = WALL_END + 2.4 - CORNER_BA / 2.0;
    assert!((start[1] - y).abs() < 1e-6 && (end[1] - y).abs() < 1e-6, "{rows:?}");
    let added = volume(&mut s) - notched;
    assert!((added - CORNER_FLANGE).abs() < 1e-6 * notched, "{added} vs {CORNER_FLANGE}");
}

/// A further bend on that flange's far edge keeps clear of the side wall: picked on the flange's
/// surface (its face flush with the wall's end), it turns away from the flange's material, along
/// -y, and the part reaches no farther out than the flange. Before, the flange folded back along
/// the side wall's inside and the second leg came out through the wall, to x 158.23.
#[test]
fn a_further_bend_on_a_flange_a_notch_left_free_keeps_clear_of_the_wall() {
    let mut s = Session::default();
    notched_corner(&mut s, true, true);
    let notched = volume(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[130, 2, 30]], "height": 20, "angle": 90, "then": [{"angle": 90, "height": 30}]}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    // The second bend stands on the flange's far edge, x = 148.8. Its outer sharp is where the
    // lines of the flange's other face, y = WALL_END + T = 2.965685, and the second leg's outer
    // face, x = 148.8, meet; 30 from there along -y the leg ends at y = -27.034315.
    let b = bbox(&mut s);
    let (max_x, min_y) = (b["max"][0].as_f64().unwrap_or(f64::NAN), b["min"][1].as_f64().unwrap_or(f64::NAN));
    assert!((max_x - 148.8).abs() < 1e-6 && (min_y - (WALL_END + 1.2 - 30.0)).abs() < 1e-6, "{b}");
    // The second bend, away from the flange's material, starts (R + T)·tan 45° = 2.4 inside the far
    // edge too, so the flange keeps 20 − 2.4 − 2.4 = 15.2 flat between its bends, 2.4 less than its
    // leg alone (2.4·L·T = 51.84 less); the second adds its bend, 19.44π, and its leg,
    // (30 − 2.4)·L·T = 596.16: 990.465122 in all.
    let want = CORNER_FLANGE - 2.4 * 18.0 * 1.2 + 19.44 * PI + 27.6 * 18.0 * 1.2;
    let added = volume(&mut s) - notched;
    assert!((added - want).abs() < 1e-6 * notched, "{added} vs {want}");
}

/// The same flange on the side wall's end when the wall stands alone (no front wall, no notch) is
/// as it was: out to x 148.8, its bend on the wall's strip in the flat over the end's whole run.
#[test]
fn a_flange_on_a_lone_wall_end_stands_on_that_wall() {
    let mut s = Session::default();
    notched_corner(&mut s, false, false);
    run(&mut s, "sheet.flange", json!({"edges": [[130, 0, 30]], "height": 20, "angle": 90}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let b = bbox(&mut s);
    assert!((b["max"][0].as_f64().unwrap_or(f64::NAN) - 148.8).abs() < 1e-6, "{b}");
    // The wall ends at y = 0. The new bend meets the wall's own bend at the wall's corner, and both
    // end where their tangent lines on the wall cross: the new bend at z = T + R = 2.4. So it runs
    // from z 2.4 to 40 (37.6), at x 130.238938 to 167.838938, its center line BA/2 short of its
    // tangent line 2.4 in from the end: y = 2.4 − 1.319469 = 1.080531.
    let rows = bend_rows(&mut s);
    let Some(&(start, end, _)) = rows.iter().find(|r| (r.2 - 37.6).abs() < 1e-6) else { panic!("no bend 37.6 long: {rows:?}") };
    let (x0, x1) = (start[0].min(end[0]), start[0].max(end[0]));
    assert!((x0 - (127.6 + CORNER_BA)).abs() < 1e-6 && (x1 - (127.6 + CORNER_BA - 2.4 + 40.0)).abs() < 1e-6, "{rows:?}");
    let y = 2.4 - CORNER_BA / 2.0;
    assert!((start[1] - y).abs() < 1e-6 && (end[1] - y).abs() < 1e-6, "{rows:?}");
    // The flat: x from 0 to the wall's top, 167.838938; y from the flange's far edge, its leg
    // 20 − 2.4 = 17.6 past its zone, which runs BA − 2.4 = 0.238938 past the wall's end
    // (y = -17.838938), to the base's far edge, y = 90: 107.838938.
    let f = flat(&mut s);
    let size = (f["flat_size_mm"][0].as_f64().unwrap_or(f64::NAN), f["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN));
    let want = (127.6 + CORNER_BA - 2.4 + 40.0, 90.0 + 17.6 + CORNER_BA - 2.4);
    assert!((size.0 - want.0).abs() < 1e-6 && (size.1 - want.1).abs() < 1e-6, "{size:?} vs {want:?}");
}

// ---------------------------------------------------------------------------------------------
// `sheet.flange` segments (FR-3 #5927, FR-4 #5928): one picked edge split into stretches, each
// with its own parameter range, angle, height and side.

/// The rule the segment tests use: 2 mm, K 0.5, R 1 mm. BA(90°) = π, setback(90°, inside) = 3,
/// BA(45°) = π/2, setback(45°, inside) = 3·tan(22.5°) = 1.2426406871192852.
fn al2_rule(s: &mut Session) {
    run(s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
}

/// A 200 x 100 x 2 mm sheet under that rule, its bottom edge from (0, 0) to (200, 0).
fn al2_base(s: &mut Session) {
    al2_rule(s);
    base(s, 200.0, 100.0);
}

const SETBACK_45: f64 = 1.2426406871192852;

/// Each bend of the flat pattern: its length, its angle in degrees, its direction and the x range
/// of its centre line.
fn bends_of(f: &Value) -> Vec<(f64, f64, String, f64, f64)> {
    let mut v: Vec<(f64, f64, String, f64, f64)> = f["bends"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|b| {
            let x = |k: &str, i: usize| b[k][i].as_f64().unwrap_or(f64::NAN);
            (
                b["length"].as_f64().unwrap_or(f64::NAN),
                b["angle_deg"].as_f64().unwrap_or(f64::NAN),
                b["direction"].as_str().unwrap_or_default().to_string(),
                x("start", 0).min(x("end", 0)),
                x("start", 0).max(x("end", 0)),
            )
        })
        .collect();
    v.sort_by(|a, b| a.3.total_cmp(&b.3));
    v
}

/// Whether the flat pattern's material covers the flat point (x, y).
fn flat_has(f: &Value, p: (f64, f64)) -> bool {
    let loops = f["outline"].as_array().cloned().unwrap_or_default();
    let inside = |l: &Value| -> bool {
        let pts: Vec<(f64, f64)> = l
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|q| (q[0].as_f64().unwrap_or(f64::NAN), q[1].as_f64().unwrap_or(f64::NAN)))
            .collect();
        let m = pts.len();
        let mut c = false;
        for i in 0..m {
            let (x0, y0) = pts[i];
            let (x1, y1) = pts[(i + 1) % m];
            if ((y0 > p.1) != (y1 > p.1)) && (p.0 < (x1 - x0) * (p.1 - y0) / (y1 - y0) + x0) {
                c = !c;
            }
        }
        c
    };
    loops.iter().filter(|l| inside(l)).count() % 2 == 1
}

/// Segments that all match are one bend, as a flange without segments is (#5927, #5928).
#[test]
fn flange_segments_that_all_match_make_one_bend_like_a_whole_edge_flange() {
    let mut s = Session::default();
    al2_base(&mut s);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0,"to":0.25},{"from":0.25,"to":0.5},{"from":0.5,"to":0.75},{"from":0.75,"to":1}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 1, "four matching segments are one bend: {f}");
    assert!((bends[0].0 - 200.0).abs() < 1e-9 && (bends[0].1 - 90.0).abs() < 1e-9, "{bends:?}");
    assert_eq!(bends[0].2, "up");
    // By hand: 200·100 − 200·3 + 200·(π + 17), twice (the flat is the material).
    let want = 2.0 * (200.0 * 100.0 - 200.0 * 3.0 + 200.0 * (PI + 17.0));
    assert!((flat_area(&f) - want / 2.0).abs() < 1e-6, "{} vs {}: {f}", flat_area(&f), want / 2.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    assert!((f["flat_size_mm"][1].as_f64().unwrap_or(0.0) - 117.1415926535898).abs() < 1e-6, "{f}");
    // The same flange without segments builds the same part.
    let mut whole = Session::default();
    al2_base(&mut whole);
    run(&mut whole, "sheet.flange", json!({"edges":[[100,0,2]],"height":"20 mm","angle":"90 deg"}));
    assert!(rel(volume(&mut whole), want) < 1e-6);
    assert_eq!(flat(&mut whole)["bends"], f["bends"]);
    assert!((flat(&mut whole)["flat_size_mm"][1].as_f64().unwrap_or(0.0) - f["flat_size_mm"][1].as_f64().unwrap_or(0.0)).abs() < 1e-6);
}

/// Each segment takes its own height: two bends side by side, the taller half's panel reaching
/// further, and the far edge steps at the junction (FR-6 #5930).
#[test]
fn flange_segments_take_their_own_heights() {
    let mut s = Session::default();
    al2_base(&mut s);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0,"to":0.5,"height":"20 mm"},
            {"from":0.5,"to":1,"height":"15 mm"}]}],"height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 2, "{f}");
    assert!((bends[0].0 - 100.0).abs() < 1e-9 && (bends[1].0 - 100.0).abs() < 1e-9, "{bends:?}");
    assert!((bends[0].3 - 0.0).abs() < 1e-9 && (bends[0].4 - 100.0).abs() < 1e-9, "{bends:?}");
    assert!((bends[1].3 - 100.0).abs() < 1e-9 && (bends[1].4 - 200.0).abs() < 1e-9, "{bends:?}");
    // By hand: 200·100 − 200·3 + 100·(π + 17) + 100·(π + 12), twice.
    let want = 2.0 * (200.0 * 100.0 - 200.0 * 3.0 + 100.0 * (PI + 17.0) + 100.0 * (PI + 12.0));
    assert!((flat_area(&f) - want / 2.0).abs() < 1e-6, "{} vs {}", flat_area(&f), want / 2.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    assert!((f["flat_size_mm"][1].as_f64().unwrap_or(0.0) - 117.1415926535898).abs() < 1e-6, "{f}");
    // The stepped far edge: the tall half (x 0…100) reaches y −17.14, the short half only −12.14.
    assert!(flat_has(&f, (50.0, -16.0)), "{f}");
    assert!(!flat_has(&f, (150.0, -16.0)), "{f}");
    assert!(flat_has(&f, (150.0, -11.0)), "{f}");
    // Folded: both panels stand past the bottom edge, the tall one above the short one.
    assert!(contains(&s, [50.0, 1.0, 15.0]) && contains(&s, [150.0, 1.0, 12.0]), "{:?}", s.model.results);
    assert!(!contains(&s, [150.0, 1.0, 18.0]));
}

/// Each segment takes its own angle: two bends at 90° and 45°, the base stepping at the junction
/// by the difference of their setbacks (FR-5 #5929).
#[test]
fn flange_segments_take_their_own_angles() {
    let mut s = Session::default();
    al2_base(&mut s);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm"},
            {"from":0.5,"to":1,"angle":"45 deg","height":"15 mm"}]}],"height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 2, "{f}");
    assert!((bends[0].1 - 90.0).abs() < 1e-9 && (bends[1].1 - 45.0).abs() < 1e-9, "{bends:?}");
    assert!((bends[0].0 - 100.0).abs() < 1e-9 && (bends[1].0 - 100.0).abs() < 1e-9, "{bends:?}");
    // By hand: 200·100 − 100·3 − 100·1.2426406871192852 + 100·(π + 17)
    //           + 100·(π/2 + 13.757359312880714), twice.
    let leg45 = 15.0 - SETBACK_45;
    let want = 2.0 * (200.0 * 100.0 - 100.0 * 3.0 - 100.0 * SETBACK_45 + 100.0 * (PI + 17.0) + 100.0 * (FRAC_PI_2 + leg45));
    assert!((flat_area(&f) - want / 2.0).abs() < 1e-6, "{} vs {}", flat_area(&f), want / 2.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    // The base's flat edge steps by the difference of the setbacks at the junction.
    assert!((SETBACK_45 - 1.2426406871192852).abs() < 1e-12);
    assert!(flat_has(&f, (50.0, 2.0)) && flat_has(&f, (150.0, 2.0)), "both bend zones cover y 2: {f}");
    assert!(!flat_has(&f, (50.0, 1.0)) || flat_has(&f, (150.0, 1.0)), "the zones differ: {f}");
    let step = 3.0 - SETBACK_45;
    assert!((step - 1.7573593128807148).abs() < 1e-12);
    // The bend table gives each segment's own centre line, so an agent can check where they land.
    let table = run(&mut s, "sheet.export_bend_table", json!({"format":"json"}));
    let table: Value = serde_json::from_str(table["text"].as_str().unwrap_or_default()).unwrap_or(Value::Null);
    let rows = table["bends"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 2, "{table}");
    let out = run(&mut s, "sheet.export_dxf", json!({}));
    let dxf = out["dxf"].as_str().unwrap_or_default();
    // Both segments bend up: a bend line each on BEND_UP, as many as the export reports.
    assert_eq!((dxf_on_layer(dxf, "BEND_UP"), out["bends"].as_u64()), (2, Some(2)), "{dxf}");
    assert!(dxf_on_layer(dxf, "OUTLINE") > 0, "{dxf}");
}

/// Each segment takes its own side: one bend up, one down, and the two still sew into one solid
/// (FR-7 #5932).
#[test]
fn flange_segments_take_their_own_side() {
    let mut s = Session::default();
    al2_base(&mut s);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false},
            {"from":0.5,"to":1,"angle":"90 deg","height":"20 mm","flip":true}]}],"height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 2, "{f}");
    assert_eq!(bends[0].2, "up");
    assert_eq!(bends[1].2, "down");
    // The flat is the same as a whole-edge flange: the fold direction doesn't change its area.
    let want = 2.0 * (200.0 * 100.0 - 200.0 * 3.0 + 200.0 * (PI + 17.0));
    assert!((flat_area(&f) - want / 2.0).abs() < 1e-6, "{} vs {}", flat_area(&f), want / 2.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "one closed body: {m}");
}

/// The segments' expressions are the feature's inputs: changing the parameters moves the part.
#[test]
fn flange_segment_expressions_follow_parameters() {
    let mut s = Session::default();
    al2_base(&mut s);
    // The parameters the segments' expressions name, before the feature that uses them.
    run(&mut s, "parameters.change", json!({"name":"H","expression":"20 mm"}));
    run(&mut s, "parameters.change", json!({"name":"A","expression":"90 deg"}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"A","height":"H"},
            {"from":0.5,"to":1,"angle":"90 deg","height":"20 mm"}]}],"height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    run(&mut s, "parameters.change", json!({"name":"H","expression":"30 mm"}));
    run(&mut s, "parameters.change", json!({"name":"A","expression":"45 deg"}));
    let leg45 = 30.0 - SETBACK_45;
    let want = 2.0 * (200.0 * 100.0 - 100.0 * SETBACK_45 - 100.0 * 3.0 + 100.0 * (FRAC_PI_2 + leg45) + 100.0 * (PI + 17.0));
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    let f = flat(&mut s);
    assert!((flat_area(&f) - want / 2.0).abs() < 1e-6, "{} vs {}", flat_area(&f), want / 2.0);
    // Save and reopen: the segments are kept, and an older design without them still opens.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(no_errors_or_warnings(&reopened), "{:?}", reopened.model.results);
    assert!(rel(volume(&mut reopened), want) < 1e-6);
    assert_eq!(flat(&mut reopened), f);
    let mut older = Session::new(
        solidcraft_doc::Document::from_json(&{
            let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
            for feature in doc["features"].as_array_mut().into_iter().flatten() {
                if feature["type"] == "sheet_flange" {
                    for edge in feature["edges"].as_array_mut().into_iter().flatten() {
                        edge.as_object_mut().map(|o| o.remove("segments"));
                    }
                }
            }
            doc.to_string()
        })
        .unwrap(),
    );
    assert!(no_errors_or_warnings(&older), "{:?}", older.model.results);
    // Without segments the whole edge is one bend: 200·(π/2 + 20 − 3) at the feature's 90°/20.
    let whole = 2.0 * (200.0 * 100.0 - 200.0 * 3.0 + 200.0 * (PI + 17.0));
    assert!(rel(volume(&mut older), whole) < 1e-6, "{} vs {whole}", volume(&mut older));
    // Undo the flange (and the two parameter changes): the base is back to 200 x 100, no bends.
    for _ in 0..4 {
        if rel(volume(&mut s), 40000.0) < 1e-9 {
            break;
        }
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(rel(volume(&mut s), 40000.0) < 1e-9, "{}", volume(&mut s));
    assert_eq!(flat(&mut s)["bends"].as_array().map(Vec::len), Some(0));
}

/// Every way a `segments` list can be wrong is refused with a message naming the segment, and
/// the design stays as it was.
#[test]
fn flange_segments_refuse_what_is_not_a_partition() {
    let mut s = Session::default();
    al2_base(&mut s);
    let before = s.doc.to_json();
    let edge = |segments: Value| json!({"type":"edge","edges":[{"point":[100,0,2],"segments":segments}],"height":"20 mm","angle":"90 deg"});
    let mut many = Vec::new();
    for i in 0..65 {
        many.push(json!({"from": i as f64 / 65.0, "to": (i + 1) as f64 / 65.0}));
    }
    for (params, want) in [
        (
            json!({"type":"base","sketch":"Base","segments":[{"from":0,"to":1}]}),
            "segments is only for edge flanges (a base or contour flange has no edge to divide)",
        ),
        (edge(json!("x")), "edges[0].segments must list segments {from, to, angle?, height?, flip?, relief?}"),
        (edge(json!([])), "edges[0].segments must list 1…64 segments"),
        (edge(Value::Array(many)), "edges[0].segments must list 1…64 segments"),
        (
            edge(json!([{"from":0,"to":0.5,"radius":"1 mm"},{"from":0.5,"to":1}])),
            "edges[0].segments[0]: unknown key `radius` (a segment takes from, to, angle, height, flip and relief)",
        ),
        (edge(json!([{"to":0.5},{"from":0.5,"to":1}])), "edges[0].segments[0].from must be a fraction from 0 to 1"),
        (edge(json!([{"from":-0.1,"to":0.5},{"from":0.5,"to":1}])), "edges[0].segments[0].from must be a fraction from 0 to 1"),
        (edge(json!([{"from":0,"to":1.5},{"from":1.5,"to":1}])), "edges[0].segments[0].to must be a fraction from 0 to 1"),
        (edge(json!([{"from":0,"to":0.5},{"from":0.5,"to":0.5}])), "edges[0].segments[1].to must be more than its from"),
        (edge(json!([{"from":0.5,"to":1}])), "edges[0].segments[0].from must be 0: the segments cover the whole edge"),
        (edge(json!([{"from":0,"to":0.9}])), "edges[0].segments[0].to must be 1: the segments cover the whole edge"),
        (
            edge(json!([{"from":0,"to":0.4},{"from":0.5,"to":1}])),
            "edges[0].segments[1].from must equal the to of the segment before it (the segments must meet, with no gap or overlap)",
        ),
        (
            edge(json!([{"from":0,"to":0.6},{"from":0.5,"to":1}])),
            "edges[0].segments[1].from must equal the to of the segment before it (the segments must meet, with no gap or overlap)",
        ),
        (edge(json!([{"from":0,"to":0.5,"flip":"yes"},{"from":0.5,"to":1}])), "edges[0].segments[0].flip must be true or false"),
        (
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[{"from":0,"to":1}]}],"height":"20 mm","then":[{"height":"10 mm"}]}),
            "not supported yet: then on a segmented edge (bend each segment's far edge in its own feature)",
        ),
        (
            json!({"type":"edge","edges":[{"point":[100,0,2]}],"segments":[{"from":0,"to":1}],"height":"20 mm","angle":"90 deg"}),
            "`segments` belongs inside an `edges` item: edges [{point, segments}]",
        ),
        (
            edge(json!([{"from":0,"to":0.5,"angle":"200 deg"},{"from":0.5,"to":1}])),
            "edges[0].segments[0]: the flange angle must be between 0 and 180°",
        ),
        (
            edge(json!([{"from":0,"to":0.5,"angle":"45 deg","height":"1 mm"},{"from":0.5,"to":1}])),
            "edges[0].segments[0]: the flange height must be at least 1.243 mm for this bend",
        ),
    ] {
        let error = s.execute("sheet.flange", &params).unwrap_err();
        let text = error.to_string();
        let msg = text.strip_prefix("invalid parameters for `sheet.flange`: ").unwrap_or(&text);
        assert_eq!(msg, want, "{params}");
        assert_eq!(s.doc.to_json(), before, "{params}: the design is unchanged");
    }
    // A curved edge has no straight stretch to split.
    let mut disc = Session::default();
    run(&mut disc, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","active":true}));
    run(&mut disc, "sketch.create", json!({"plane":"XY","name":"Disc"}));
    run(&mut disc, "sketch.circle.center", json!({"center":[50,50],"radius":50}));
    run(&mut disc, "sketch.finish", json!({}));
    run(&mut disc, "sheet.flange", json!({"sketch":"Disc"}));
    // Two stretches, so the edge really is split: a single 0…1 segment is the whole edge.
    let error = disc
        .execute(
            "sheet.flange",
            &json!({"edges":[{"point":[100,50,2],"segments":[{"from":0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1,"height":"15 mm"}]}],"height":"20 mm"}),
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "not supported yet: segments on a curved edge (pick a straight edge of the sheet)");
}

/// Every way a junction relief can be wrong is refused with a message naming the edge and segment,
/// and the design stays as it was: a relief is a request for a manufacturable flat pattern, so one
/// that cannot be cut refuses the feature rather than shipping an unrelieved part (FR-13).
#[test]
fn flange_segment_reliefs_refuse_what_cannot_be_cut() {
    let mut s = Session::default();
    al2_base(&mut s);
    let before = s.doc.to_json();
    // A right-angle edge of the 200 mm side: 90° bends both, so the same-bend merge is exercised by
    // the plain pair, and the narrow stretch by the third case.
    let edge = |segments: Value| json!({"type":"edge","edges":[{"point":[100,0,2],"segments":segments}],"height":"20 mm","angle":"90 deg"});
    let pair = |relief: Value| {
        json!([{"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":relief},
               {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}])
    };
    for (params, want) in [
        (edge(pair(json!({"width":"2 mm"}))), "edges[0].segments[0].relief needs a shape (straight, rectangular, obround, tear or notch)"),
        (edge(pair(json!({"shape":"square"}))), "edges[0].segments[0].relief.shape must be straight, rectangular, obround, tear or notch"),
        (
            edge(pair(json!({"shape":"round"}))),
            "edges[0].segments[0].relief.shape: a round relief is a closed hole and does not part the junction; use obround with a depth of half its width",
        ),
        (edge(pair(json!({"shape":"straight","width":"0.005 mm"}))), "edges[0].segments[0].relief.width 0.005 mm is below 0.01 mm"),
        (edge(pair(json!({"shape":"straight","depth":"-1 mm"}))), "edges[0].segments[0].relief.depth must be at least 0"),
        (
            edge(json!([{"from":0,"to":0.5,"angle":"90 deg","height":"20 mm"},
                        {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm","relief":{"shape":"straight"}}])),
            "edges[0].segments[1].relief: the last segment of an edge has no junction after it (put the relief on the segment that ends at the junction)",
        ),
        (
            edge(json!([{"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"straight"}},
                        {"from":0.5,"to":1,"angle":"90 deg","height":"20 mm"}])),
            "edges[0].segments[0].relief: segments 1 and 2 are one bend (same angle, height and side), so there is no junction after segment 1",
        ),
        (
            edge(pair(json!({"shape":"straight","depth":"100 mm"}))),
            "edges[0].segments[0].relief: a depth of 100.000 mm is deeper than the material inboard of the junction (97.000 mm)",
        ),
        (
            edge(pair(json!({"shape":"obround","depth":"0.5 mm"}))),
            "edges[0].segments[0].relief: an obround relief needs a depth of at least half its width (1.000 mm)",
        ),
        (
            edge(json!([{"from":0,"to":0.9925,"angle":"90 deg","height":"20 mm","relief":{"shape":"straight","width":"4 mm"}},
                        {"from":0.9925,"to":1,"angle":"90 deg","height":"15 mm"}])),
            "edges[0].segments[0].relief is 4.000 mm wide, wider than segment 2 (1.500 mm); make the segment wider or the relief narrower",
        ),
    ] {
        let error = s.execute("sheet.flange", &params).unwrap_err();
        let text = error.to_string();
        let msg = text.strip_prefix("invalid parameters for `sheet.flange`: ").unwrap_or(&text);
        assert_eq!(msg, want, "{params}");
        assert_eq!(s.doc.to_json(), before, "{params}: the design is unchanged");
    }
}

/// The spec's example: three segments (90°/20 mm, 90°/15 mm, 45°/15 mm) on one edge. Three bends,
/// the base stepped where the angles differ, and the numbers the spec derives.
#[test]
fn the_spec_segment_example_builds() {
    let mut s = Session::default();
    al2_base(&mut s);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm"},
            {"from":0.5,"to":0.75,"angle":"90 deg","height":"15 mm"},
            {"from":0.75,"to":1,"angle":"45 deg","height":"15 mm","flip":false}]}],
            "height":"20 mm","angle":"90 deg","position":"inside"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 3, "{f}");
    assert!((bends[0].0 - 100.0).abs() < 1e-9 && (bends[1].0 - 50.0).abs() < 1e-9 && (bends[2].0 - 50.0).abs() < 1e-9, "{bends:?}");
    assert!((bends[0].1 - 90.0).abs() < 1e-9 && (bends[1].1 - 90.0).abs() < 1e-9 && (bends[2].1 - 45.0).abs() < 1e-9, "{bends:?}");
    // By hand: the base loses 3 over the 150 mm of the two 90° stretches and 1.2426406871192852
    // over the 45° one; the panels are 17, 12 and 13.757359312880714 long (heights 20, 15, 15),
    // and the bend allowances π, π and π/2. The 45° half's flat edge reaches 114.08551495255631.
    let leg45 = 15.0 - SETBACK_45;
    let want = 2.0 * (200.0 * 100.0 - 150.0 * 3.0 - 50.0 * SETBACK_45 + 100.0 * (PI + 17.0) + 50.0 * (PI + 12.0) + 50.0 * (FRAC_PI_2 + leg45));
    assert!((flat_area(&f) - want / 2.0).abs() < 1e-6, "{} vs {}", flat_area(&f), want / 2.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    assert!((f["flat_size_mm"][1].as_f64().unwrap_or(0.0) - 117.1415926535898).abs() < 1e-6, "{f}");
}

/// A straight edge a cut-out has taken part of can still be split: the stretch that is left lies
/// inside one straight line of the base's outline, so its fractions run along a line. A real arc
/// is still refused (#5927, #5928).
#[test]
fn flange_segments_accept_the_stretch_a_cut_out_left_of_a_straight_edge() {
    let mut s = Session::default();
    al2_base(&mut s);
    // A cut-out over x 0…100 of the plate's y = 0 edge leaves that edge from x 100 to 200.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[150,0,2],"segments":[
            {"from":0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1,"height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 2, "the usable stretch x 100…200 splits in two: {f}");
    assert!((bends[0].3 - 100.0).abs() < 1e-9 && (bends[0].4 - 150.0).abs() < 1e-9, "{bends:?}");
    assert!((bends[1].3 - 150.0).abs() < 1e-9 && (bends[1].4 - 200.0).abs() < 1e-9, "{bends:?}");
    // A chord of an arc is no line, whatever it is cut down to: still refused.
    let mut disc = Session::default();
    al2_rule(&mut disc);
    run(&mut disc, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(&mut disc, "sketch.circle.center", json!({"center": [50, 50], "radius": 50}));
    run(&mut disc, "sketch.finish", json!({}));
    run(&mut disc, "sheet.flange", json!({"sketch": "Disc"}));
    let error = disc
        .execute(
            "sheet.flange",
            &json!({"edges":[{"point":[100,50,2],"segments":[{"from":0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1,"height":"15 mm"}]}],"height":"20 mm"}),
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "not supported yet: segments on a curved edge (pick a straight edge of the sheet)");
}

/// A list whose stretches meet within the junction tolerance `sheet.flange` accepts builds exactly
/// what the whole-edge flange builds: the command's tolerance and the merge that makes one bend of
/// matching stretches are one number (#5927, #5928).
#[test]
fn flange_segments_within_the_junction_tolerance_build_like_a_whole_edge_flange() {
    let mut s = Session::default();
    al2_base(&mut s);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0.0,"to":0.5},{"from":0.5000000005,"to":1.0}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    assert_eq!(bends_of(&f).len(), 1, "a 5e-10 gap is one bend, as the whole edge is: {f}");
    let mut whole = Session::default();
    al2_base(&mut whole);
    run(&mut whole, "sheet.flange", json!({"edges":[[100,0,2]],"height":"20 mm","angle":"90 deg"}));
    assert!(rel(volume(&mut s), volume(&mut whole)) < 1e-9, "{} vs {}", volume(&mut s), volume(&mut whole));
    assert_eq!(f["bends"], flat(&mut whole)["bends"], "{f}");
}

/// A junction within the tolerance is snapped shut whatever the two stretches' angle, height or
/// side are: a list whose stretches meet 5e-10 apart with different heights builds the same part as
/// the exact partition, with no gap between the bends (#5927, #5928).
#[test]
fn flange_segments_snap_a_tolerated_junction_even_when_the_stretches_differ() {
    let mut s = Session::default();
    al2_base(&mut s);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0.0,"to":0.5,"height":"20 mm"},{"from":0.5000000005,"to":1.0,"height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 2, "two different heights stay two bends: {f}");
    assert!((bends[0].4 - bends[1].3).abs() < 1e-12, "no interior gap survives: {bends:?}");
    // The same part as the exact partition, flat pattern and all.
    let mut exact = Session::default();
    al2_base(&mut exact);
    run(
        &mut exact,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0.0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1.0,"height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&exact), "{:?}", exact.model.results);
    assert!(rel(volume(&mut s), volume(&mut exact)) < 1e-12, "{} vs {}", volume(&mut s), volume(&mut exact));
    assert_eq!(f["bends"], flat(&mut exact)["bends"], "{f}");
}

/// A stretch narrower than the junction tolerance that snapping would leave reversed is closed over
/// by the junction instead: for the spans [0, 0.5], [0.4999999995, 0.4999999997],
/// [0.4999999997, 1] the build is the exact partition's part, inside and outside the bend, and every
/// span the flat pattern reports runs forwards (#5927, #5928).
#[test]
fn flange_segments_never_reverse_a_stretch_narrower_than_the_junction() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.4999999995,"to":0.4999999997,"height":"15 mm"},
                {"from":0.4999999997,"to":1.0,"height":"20 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        // Each bend's span as the flat pattern reports it: it must run forwards.
        let spans: Vec<(f64, f64)> = f["bends"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|b| (b["start"][0].as_f64().unwrap_or(f64::NAN), b["end"][0].as_f64().unwrap_or(f64::NAN)))
            .collect();
        assert!(!spans.is_empty(), "{position}: no bend: {f}");
        for (start, end) in &spans {
            assert!(end > start, "{position}: a span runs backwards: {spans:?}");
        }
        // The middle stretch is 2e-10 of the edge, narrower than `SEGMENT_JOIN_EPS`: it cannot be a
        // bend of its own (its end is before the run before it ends, so snapping would reverse it),
        // so the junction closes over it and the two stretches left are one bend. That is the exact
        // partition of the edge the tolerance leaves, and the build is that partition's part.
        let mut exact = Session::default();
        al2_base(&mut exact);
        run(
            &mut exact,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":1.0,"height":"20 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&exact), "{position}: {:?}", exact.model.results);
        assert_eq!(spans.len(), 1, "{position}: the two stretches left are one bend: {spans:?}");
        assert!(rel(volume(&mut s), volume(&mut exact)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut exact));
        assert_eq!(f["bends"], flat(&mut exact)["bends"], "{position}: {f}");
    }
}

/// A notch cut into the plate's bottom edge leaves two straight pieces of it, and either piece
/// splits into stretches: the stretch the pick lands on lies along one line of the outline. The
/// span-level check that refuses a stretch across the notch leaves the pieces themselves splittable
/// (#5927, #5928).
#[test]
fn flange_segments_split_the_piece_a_notch_leaves() {
    let mut s = Session::default();
    al2_base(&mut s);
    // A notch x 80…120, 10 deep, cut into the bottom edge.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Notch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [80, -10], "p1": [120, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Notch", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    for pick in [[150.0, 0.0, 2.0], [50.0, 0.0, 2.0]] {
        let f = run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":pick,"segments":[
                {"from":0,"to":0.5,"height":"20 mm"},{"from":0.5,"to":1,"height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg"}),
        );
        assert!(no_errors_or_warnings(&s), "{pick:?}: {:?}", s.model.results);
        let _ = f;
    }
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 4, "each 80 mm piece splits in two: {f}");
    // The pieces are x 0…80 and x 120…200: no bend crosses the notch.
    assert!((bends[0].3 - 0.0).abs() < 1e-9 && (bends[1].4 - 80.0).abs() < 1e-9, "{bends:?}");
    assert!((bends[2].3 - 120.0).abs() < 1e-9 && (bends[3].4 - 200.0).abs() < 1e-9, "{bends:?}");
}
/// Two slivers narrower than the junction tolerance, with heights of their own, between two 20 mm
/// stretches: the run before each sliver absorbs it, so the bends tile the edge with no gap or
/// overlap, and the part is the one the equivalent merged partition builds (#5927, #5928).
#[test]
fn flange_segments_absorb_a_collapsed_stretch_so_the_edge_stays_covered() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":0.50000000075,"height":"15 mm"},
                {"from":0.50000000075,"to":0.5000000015,"height":"10 mm"},
                {"from":0.5000000015,"to":1.0,"height":"20 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = bends_of(&f);
        assert!(!bends.is_empty(), "{position}: no bend: {f}");
        // The bends tile the edge's 200 mm: the first starts at 0, each starts where the one before
        // it ends and the last ends at 200, so no interval of the edge is left uncovered (and none
        // is covered twice).
        assert!((bends[0].3 - 0.0).abs() < 1e-9, "{position}: the first bend starts at {}: {bends:?}", bends[0].3);
        assert!((bends[bends.len() - 1].4 - 200.0).abs() < 1e-9, "{position}: the last bend ends at {}: {bends:?}", bends[bends.len() - 1].4);
        for pair in bends.windows(2) {
            assert!((pair[0].4 - pair[1].3).abs() < 1e-9, "{position}: the bends leave a gap or overlap at {}: {bends:?}", pair[0].4);
        }
        // The two slivers join the 20 mm bend on either side of them (their own heights do not
        // build), so the equivalent merged partition of this list is the whole edge at 20 mm, and
        // the part is that partition's: same volume, same bends.
        let mut merged = Session::default();
        al2_base(&mut merged);
        run(&mut merged, "sheet.flange", json!({"edges":[[100,0,2]],"height":"20 mm","angle":"90 deg","position":position}));
        assert!(no_errors_or_warnings(&merged), "{position}: {:?}", merged.model.results);
        assert!(rel(volume(&mut s), volume(&mut merged)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut merged));
        assert_eq!(f["bends"], flat(&mut merged)["bends"], "{position}: {f}");
    }
}

/// Three slivers in a row, together wider than the junction tolerance: each is absorbed by the run
/// before it, so repeated absorption cannot leave a hole and the part is the merged partition's
/// (#5927, #5928).
#[test]
fn flange_segments_absorb_a_run_of_slivers_without_leaving_a_hole() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":0.50000000075,"height":"15 mm"},
                {"from":0.50000000075,"to":0.5000000015,"height":"10 mm"},
                {"from":0.5000000015,"to":0.50000000225,"height":"15 mm"},
                {"from":0.50000000225,"to":1.0,"height":"20 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = bends_of(&f);
        assert!(!bends.is_empty(), "{position}: no bend: {f}");
        assert!((bends[0].3 - 0.0).abs() < 1e-9, "{position}: the first bend starts at {}: {bends:?}", bends[0].3);
        assert!((bends[bends.len() - 1].4 - 200.0).abs() < 1e-9, "{position}: the last bend ends at {}: {bends:?}", bends[bends.len() - 1].4);
        for pair in bends.windows(2) {
            assert!((pair[0].4 - pair[1].3).abs() < 1e-9, "{position}: the bends leave a gap or overlap at {}: {bends:?}", pair[0].4);
        }
        let mut merged = Session::default();
        al2_base(&mut merged);
        run(&mut merged, "sheet.flange", json!({"edges":[[100,0,2]],"height":"20 mm","angle":"90 deg","position":position}));
        assert!(no_errors_or_warnings(&merged), "{position}: {:?}", merged.model.results);
        assert!(rel(volume(&mut s), volume(&mut merged)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut merged));
        assert_eq!(f["bends"], flat(&mut merged)["bends"], "{position}: {f}");
    }
}

/// The chain judge round 5 found: [0, 0.5], [0.4999999992, 0.4999999994],
/// [0.4999999986, 0.4999999988], [0.4999999988, 1] at 20 mm, 15 mm, 20 mm and 20 mm. Every stretch
/// starts where the edge is already covered, so the runs are sorted, contiguous and never overlap,
/// and the part is the merged partition's (#5927, #5928).
#[test]
fn flange_segments_a_backward_sliver_chain_never_makes_overlapping_runs() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.4999999992,"to":0.4999999994,"height":"15 mm"},
                {"from":0.4999999986,"to":0.4999999988,"height":"20 mm"},
                {"from":0.4999999988,"to":1.0,"height":"20 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = bends_of(&f);
        assert_eq!(bends.len(), 1, "{position}: the 20 mm stretches either side of the slivers are one bend: {bends:?}");
        assert!((bends[0].3 - 0.0).abs() < 1e-9, "{position}: the bend starts at {}: {bends:?}", bends[0].3);
        assert!((bends[0].4 - 200.0).abs() < 1e-9, "{position}: the bend ends at {}: {bends:?}", bends[0].4);
        // The merged partition [(0, 0.5, 20), (0.5, 1, 20)] is the whole edge at 20 mm: the build
        // must be that partition's part, flat pattern and all.
        let mut merged = Session::default();
        al2_base(&mut merged);
        run(
            &mut merged,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":1.0,"height":"20 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&merged), "{position}: {:?}", merged.model.results);
        assert!(rel(volume(&mut s), volume(&mut merged)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut merged));
        assert_eq!(f["bends"], flat(&mut merged)["bends"], "{position}: {f}");
    }
}

/// A chain that moves backwards at a junction, then forwards again across the tolerance: the
/// stretches after the backward sliver start where the edge is covered, so the runs stay sorted,
/// contiguous and non-overlapping, and the part is the exact partition's (#5927, #5928).
#[test]
fn flange_segments_a_backward_then_forward_chain_stays_contiguous() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.4999999992,"to":0.4999999994,"height":"15 mm"},
                {"from":0.4999999986,"to":0.6,"height":"15 mm"},
                {"from":0.5999999992,"to":1.0,"height":"20 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = bends_of(&f);
        assert_eq!(bends.len(), 3, "{position}: 20 mm, 15 mm, 20 mm: {bends:?}");
        assert!((bends[0].3 - 0.0).abs() < 1e-9, "{position}: the first bend starts at {}: {bends:?}", bends[0].3);
        assert!((bends[2].4 - 200.0).abs() < 1e-9, "{position}: the last bend ends at {}: {bends:?}", bends[2].4);
        for pair in bends.windows(2) {
            assert!(pair[1].3 >= pair[0].4, "{position}: a run starts {} before the run before it ends at {}: {bends:?}", pair[1].3, pair[0].4);
            assert!((pair[0].4 - pair[1].3).abs() < 1e-9, "{position}: the bends leave a gap at {}: {bends:?}", pair[0].4);
        }
        // The exact partition of the edge the tolerance leaves.
        let mut exact = Session::default();
        al2_base(&mut exact);
        run(
            &mut exact,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":0.6,"height":"15 mm"},
                {"from":0.6,"to":1.0,"height":"20 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&exact), "{position}: {:?}", exact.model.results);
        assert!(rel(volume(&mut s), volume(&mut exact)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut exact));
        assert_eq!(f["bends"], flat(&mut exact)["bends"], "{position}: {f}");
    }
}

/// An overlap at the first junction: the second stretch starts just under the first one's end, and
/// the stretch after it starts under the sliver's end. Every run starts where the edge is covered,
/// so none starts before the run before it ends (#5927, #5928).
#[test]
fn flange_segments_a_first_junction_overlap_never_starts_a_run_before_the_first_ends() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.4999999992,"to":0.4999999994,"height":"15 mm"},
                {"from":0.4999999986,"to":1.0,"height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = bends_of(&f);
        assert_eq!(bends.len(), 2, "{position}: 20 mm then 15 mm: {bends:?}");
        for pair in bends.windows(2) {
            assert!(pair[1].3 >= pair[0].4, "{position}: a run starts {} before the run before it ends at {}: {bends:?}", pair[1].3, pair[0].4);
            assert!((pair[0].4 - pair[1].3).abs() < 1e-12, "{position}: the bends leave a gap at {}: {bends:?}", pair[0].4);
        }
        let mut exact = Session::default();
        al2_base(&mut exact);
        run(
            &mut exact,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":1.0,"height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&exact), "{position}: {:?}", exact.model.results);
        assert!(rel(volume(&mut s), volume(&mut exact)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut exact));
        assert_eq!(f["bends"], flat(&mut exact)["bends"], "{position}: {f}");
    }
}

/// The exact chain judge round 6 found: [0, 7.5e-10], [7.5e-10, 1.5e-9], [1.5e-9, 1] at 20 mm and
/// 90°, inside and outside the bend. Neither leading stretch can be a bend of its own, so the run
/// that covers them takes them; it still starts at the edge's start, so nothing of the edge is left
/// uncovered and the part is the whole-edge flange's, bends, flat size and all (#5927, #5928).
#[test]
fn flange_segments_absorb_leading_slivers_and_still_start_the_bend_at_zero() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.00000000075},
                {"from":0.00000000075,"to":0.0000000015},
                {"from":0.0000000015,"to":1.0}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = bends_of(&f);
        assert_eq!(bends.len(), 1, "{position}: the whole edge is one bend: {bends:?}");
        assert!((bends[0].3 - 0.0).abs() < 1e-12, "{position}: the bend starts at {}: {bends:?}", bends[0].3);
        assert!((bends[0].4 - 200.0).abs() < 1e-12, "{position}: the bend ends at {}: {bends:?}", bends[0].4);
        // The same part as the whole-edge flange of that height and angle: volume, flat size and
        // the bend table (each bend's length, angle, direction and centre line).
        let mut whole = Session::default();
        al2_base(&mut whole);
        run(&mut whole, "sheet.flange", json!({"edges":[[100,0,2]],"height":"20 mm","angle":"90 deg","position":position}));
        assert!(no_errors_or_warnings(&whole), "{position}: {:?}", whole.model.results);
        let whole_flat = flat(&mut whole);
        assert!(rel(volume(&mut s), volume(&mut whole)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut whole));
        assert_eq!(f["bends"], whole_flat["bends"], "{position}: {f}");
        assert_eq!(f["flat_size_mm"], whole_flat["flat_size_mm"], "{position}: {f}");
    }
}

/// The same leading chain, then a stretch of another height: the absorbed stretches do not shift
/// the junction, so the 20 mm bend covers the edge from 0 to the junction at 0.5 and the 15 mm one
/// the rest, exactly as the partition with the slivers merged away builds (#5927, #5928).
#[test]
fn flange_segments_leading_slivers_do_not_shift_the_junction() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.00000000075},
                {"from":0.00000000075,"to":0.0000000015},
                {"from":0.0000000015,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":1.0,"height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = bends_of(&f);
        assert_eq!(bends.len(), 2, "{position}: 20 mm then 15 mm: {bends:?}");
        assert!((bends[0].3 - 0.0).abs() < 1e-12, "{position}: the first bend starts at {}: {bends:?}", bends[0].3);
        assert!((bends[0].4 - 100.0).abs() < 1e-12, "{position}: the first bend ends at {}: {bends:?}", bends[0].4);
        assert!((bends[1].3 - 100.0).abs() < 1e-12, "{position}: the second bend starts at {}: {bends:?}", bends[1].3);
        assert!((bends[1].4 - 200.0).abs() < 1e-12, "{position}: the second bend ends at {}: {bends:?}", bends[1].4);
        let mut exact = Session::default();
        al2_base(&mut exact);
        run(
            &mut exact,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.5,"height":"20 mm"},
                {"from":0.5,"to":1.0,"height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&exact), "{position}: {:?}", exact.model.results);
        assert!(rel(volume(&mut s), volume(&mut exact)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut exact));
        assert_eq!(f["bends"], flat(&mut exact)["bends"], "{position}: {f}");
    }
}

/// A single sliver at the very start, then the rest of the edge: the sliver cannot be a bend of its
/// own, and the run that covers it starts at the edge's start, so the part is the whole-edge
/// flange's (#5927, #5928).
#[test]
fn flange_segments_a_single_leading_sliver_builds_the_whole_edge_flange() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
                {"from":0.0,"to":0.0000000001},
                {"from":0.0000000001,"to":1.0}]}],
                "height":"20 mm","angle":"90 deg","position":position}),
        );
        assert!(no_errors_or_warnings(&s), "{position}: {:?}", s.model.results);
        let f = flat(&mut s);
        let bends = bends_of(&f);
        assert_eq!(bends.len(), 1, "{position}: the whole edge is one bend: {bends:?}");
        assert!((bends[0].3 - 0.0).abs() < 1e-12, "{position}: the bend starts at {}: {bends:?}", bends[0].3);
        assert!((bends[0].4 - 200.0).abs() < 1e-12, "{position}: the bend ends at {}: {bends:?}", bends[0].4);
        let mut whole = Session::default();
        al2_base(&mut whole);
        run(&mut whole, "sheet.flange", json!({"edges":[[100,0,2]],"height":"20 mm","angle":"90 deg","position":position}));
        assert!(no_errors_or_warnings(&whole), "{position}: {:?}", whole.model.results);
        assert!(rel(volume(&mut s), volume(&mut whole)) < 1e-9, "{position}: {} vs {}", volume(&mut s), volume(&mut whole));
        assert_eq!(f["bends"], flat(&mut whole)["bends"], "{position}: {f}");
    }
}

/// A stored design whose segment list is slivers only: every stretch is narrower than the junction
/// tolerance, so none of them can be a bend of its own. `sheet.flange` cannot write such a list (its
/// last `to` must reach the edge's end), but a design file can hold one; the edge still builds
/// whole, as the feature's own bend, instead of losing its flange (#5927, #5928).
#[test]
fn flange_segments_a_sliver_only_edge_builds_the_whole_edge() {
    let mut s = Session::default();
    al2_base(&mut s);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[{"from":0,"to":1}]}],"height":"20 mm","angle":"90 deg"}),
    );
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    {
        let doc = std::sync::Arc::make_mut(&mut s.doc);
        for f in doc.features.iter_mut() {
            let solidcraft_doc::FeatureKind::SheetFlange { edges, .. } = &mut f.kind else { continue };
            for e in edges.iter_mut() {
                if !e.segments.is_empty() {
                    let at = |from: f64, to: f64| solidcraft_doc::FlangeSegment { from, to, angle: None, height: None, flip: None, relief: None };
                    e.segments = vec![at(0.0, 2.5e-10), at(2.5e-10, 5e-10), at(5e-10, 7.5e-10), at(7.5e-10, 1e-9)];
                }
            }
        }
    }
    s.refresh();
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let f = flat(&mut s);
    let bends = bends_of(&f);
    assert_eq!(bends.len(), 1, "the whole edge is one bend: {bends:?}");
    assert!((bends[0].3 - 0.0).abs() < 1e-12, "the bend starts at {}: {bends:?}", bends[0].3);
    assert!((bends[0].4 - 200.0).abs() < 1e-12, "the bend ends at {}: {bends:?}", bends[0].4);
    let mut whole = Session::default();
    al2_base(&mut whole);
    run(&mut whole, "sheet.flange", json!({"edges":[[100,0,2]],"height":"20 mm","angle":"90 deg"}));
    assert!(no_errors_or_warnings(&whole), "{:?}", whole.model.results);
    assert!(rel(volume(&mut s), volume(&mut whole)) < 1e-9, "{} vs {}", volume(&mut s), volume(&mut whole));
    assert_eq!(f["bends"], flat(&mut whole)["bends"], "{f}");
}

/// A stored segment list that does not tile the edge is refused when the build reads it, naming the
/// edge and the segment: a `from` or `to` outside 0…1, a gap wider than the junction tolerance, or a
/// last `to` short of the edge's end. `sheet.flange` refuses these already, so only a design file
/// can hold them; building past the edge or leaving part of it bare is worse than saying so (#5927,
/// #5928). A list of slivers only is still the fallback below: it builds the edge whole.
#[test]
fn flange_segments_stored_bounds_outside_the_partition_are_refused() {
    let cases: [(&str, [(f64, f64); 2], &str); 5] = [
        ("from past the edge", [(0.0, 0.5), (2.0, 1.0)], "edges[0].segments[1].from must be a fraction from 0 to 1"),
        ("to past the edge", [(0.0, 0.5), (0.5, 1.5)], "edges[0].segments[1].to must be a fraction from 0 to 1"),
        (
            "a gap wider than the junction tolerance",
            [(0.0, 0.4), (0.5, 1.0)],
            "edges[0].segments[1].from must equal the to of the segment before it (the segments must meet, with no gap or overlap)",
        ),
        (
            "an overlap wider than the junction tolerance",
            [(0.0, 0.6), (0.5, 1.0)],
            "edges[0].segments[1].from must equal the to of the segment before it (the segments must meet, with no gap or overlap)",
        ),
        ("short of the edge's end", [(0.0, 0.5), (0.5, 0.9)], "edges[0].segments[1].to must be 1: the segments cover the whole edge"),
    ];
    for (what, list, want) in cases {
        let mut s = Session::default();
        al2_base(&mut s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[{"from":0,"to":1}]}],"height":"20 mm","angle":"90 deg"}),
        );
        assert!(no_errors_or_warnings(&s), "{what}: {:?}", s.model.results);
        {
            let doc = std::sync::Arc::make_mut(&mut s.doc);
            for f in doc.features.iter_mut() {
                let solidcraft_doc::FeatureKind::SheetFlange { edges, .. } = &mut f.kind else { continue };
                for e in edges.iter_mut() {
                    if !e.segments.is_empty() {
                        e.segments = list
                            .iter()
                            .map(|&(from, to)| solidcraft_doc::FlangeSegment { from, to, angle: None, height: None, flip: None, relief: None })
                            .collect();
                    }
                }
            }
        }
        s.refresh();
        let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.iter().any(|e| e == want), "{what}: {errors:?}");
    }
}

/// A through-all cut that passes a hair off the top corner of a flange where it meets the mitre
/// of the next flange (#15269). A 60 × 100 plate (2 mm sheet, R 2) gets 30 mm flanges on its
/// x = 0 and y = 100 edges; a cut in the YZ plane tapers the first flange from its mitre corner,
/// y = 98 − √2 at z = 30, down to z = 10 at y = 0. With the cut's corner 0.00001 to 0.0001 mm
/// along the top edge from the flange's corner, or its taper passing that close to the corner,
/// SMLib's 2D boolean took the two for one point and the flange's outline came back open ("sew:
/// the faces do not close"), or with an edge that short, which SMLib refused.
///
/// On a sheet made from surfaces (#6748) no cut is moved onto a corner: a cut through the corner,
/// or clear of it by the body's working tolerance (10⁻⁶ of its size, at least 10⁻⁵ mm), builds and
/// the flange loses its part above the taper; one that passes nearer than that but not through it
/// is refused by name, and the part stays as it was.
#[test]
fn a_cut_passing_a_hair_off_a_flange_corner_builds() {
    // The flange's flat panel runs 26 from its bend (z = 4) to its top (z = 30) and c along y. The
    // taper runs from (y 0, z 10) at slope k; the flange loses what lies above it.
    let c = 98.0 - 2f64.sqrt();
    let removed = |k: f64, end: f64| {
        let y = (20.0 / k).min(end);
        20.0 * y - k * y * y / 2.0
    };
    let mut failed = Vec::new();
    for d in [0.0, 1e-5, -1e-5, 3e-5, -3e-5, 1e-4, -1e-4, 1.2e-4, -1.2e-4, 1e-3, -1e-3, 96.5858 - c] {
        for along in [true, false] {
            let mut s = Session::default();
            run(
                &mut s,
                "sheet.manage_rules",
                json!({"name": "Steel 2mm", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.4", "active": true}),
            );
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 100]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Part"}));
            run(&mut s, "sheet.flange", json!({"edges": [[0, 50, 2], [30, 100, 2]], "height": 30}));
            let before = volume(&mut s);
            let size = s.model.state().bodies.iter().find(|b| b.name == "Part").map_or(f64::NAN, |b| b.body.size());
            let reach = (size * 1e-6).max(1e-5);
            // Along: the cut's corner on the flange's top edge, d from its corner. Past: the taper
            // runs on 1 mm past the mitre, d above the corner there.
            let (corner, k) = if along { ([c + d, 30.0], 20.0 / (c + d)) } else { ([c + 1.0, 10.0 + (c + 1.0) * (20.0 + d) / c], (20.0 + d) / c) };
            run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Cut"}));
            run(&mut s, "sketch.line", json!({"points": [corner, [0, 10], [-5, 10], [-5, 35], [corner[0], 35]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            let what = format!("{d:e}, {}", if along { "corner along the top edge" } else { "taper past the corner" });
            let cut = json!({"sketch": "Cut", "profiles": "all", "through_all": true, "direction": "symmetric", "operation": "cut"});
            // How far the flange's corner (y c, z 30) lies from the cut's outline: along, from the
            // taper through (c + d, 30) and (0, 10), the nearer of its edges, |d|·20/√((c + d)² + 20²);
            // past, from the taper through (0, 10) at slope (20 + d)/c, |d|·c/√(c² + (20 + d)²).
            let off =
                if along { d.abs() * 20.0 / ((c + d).det_powi(2) + 400.0).sqrt() } else { d.abs() * c / (c * c + (20.0 + d).det_powi(2)).sqrt() };
            if off > solidcraft_geom::LINEAR_TOL && off < reach {
                let e = s.execute("solid.extrude", &cut).err().map(|e| e.to_string()).unwrap_or_default();
                assert!(e.contains("from a corner of `Part`") && e.contains("not through it"), "{what}: {off:e} from the corner: {e}");
                assert!((volume(&mut s) - before).abs() < 1e-9 * before, "{what}: the part changed");
                continue;
            }
            if let Err(e) = s.execute("solid.extrude", &cut) {
                failed.push(format!("{what}: {e}"));
                continue;
            }
            // The cut passes through the corner when it passes within the sew's tolerance of it
            // (under 0.00016 mm here). The taper then turns about its far end by that much at
            // most, which moves the volume by under 2 mm × c × 0.00016 / 2 = 0.016 mm³.
            let want = before - 2.0 * removed(k, c.min(corner[0]));
            let got = volume(&mut s);
            assert!((got - want).abs() < 0.016, "{what}: {got} vs {want}");
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// #18576: a 1.5 mm sheet with a closed spline outline and a 0.72 mm square notch cut into its
/// edge folds 90° about a line away from the notch. v0.43.0 refused the half-depth notch ("an
/// edge not read exactly in the plane"). With no notch, a half-depth one or one through the
/// sheet, the fold is one sound body and adds the same bend volume to the flat sheet, so the
/// notch is kept as cut.
#[test]
fn a_spline_sheet_with_a_notch_at_its_edge_folds() {
    let sheet = |notch: Option<f64>, fold: bool| {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Rule", "thickness": 1.5, "k_factor": 0.44, "bend_radius": 1.5, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SheetOutline"}));
        let points = [[30.0, 0.0], [22.7, 15.1], [0.0, 18.0], [-22.7, 15.1], [-30.0, 0.0], [-19.7, -13.1], [0.0, -22.0], [19.7, -13.1]];
        run(&mut s, "sketch.spline.fit_point", json!({"points": points, "periodic": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "SheetOutline", "type": "base", "body_name": "Base"}));
        if let Some(depth) = notch {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Notch", "offset": 1.5}));
            run(&mut s, "sketch.rectangle.center", json!({"center": [0, 18], "corner": [0.36, 18.36]}));
            run(&mut s, "sketch.finish", json!({}));
            let cut = json!({"sketch": "Notch", "distance": depth, "direction": "negative", "operation": "cut", "targets": ["Base"]});
            run(&mut s, "solid.extrude", cut);
        }
        if fold {
            run(&mut s, "sheet.fold", json!({"points": [[12, -1, 1.5], [12, 1, 1.5]], "angle": "90 deg", "fixed": [-12, 0, 1.5]}));
        }
        let state = s.world_state().unwrap();
        assert_eq!(state.bodies.len(), 1, "{notch:?} fold {fold}");
        assert!(state.bodies[0].body.validity().is_empty(), "{notch:?} fold {fold}: {:?}", state.bodies[0].body.validity());
        drop(state);
        volume(&mut s)
    };
    let bend = sheet(None, true) - sheet(None, false);
    assert!(bend > 1.0, "the bend adds material: {bend}");
    for depth in [0.75, 1.5] {
        let flat = sheet(Some(depth), false);
        assert!(flat < sheet(None, false) - 0.1, "the notch is cut: {flat}");
        let folded = sheet(Some(depth), true);
        assert!((folded - flat - bend).abs() < 1e-3, "depth {depth}: the fold adds {} not {bend}", folded - flat);
    }
}

/// A 400 x 300 panel, 0.7 thick, R 0.7, hem gap 1.2, K 0.5 (so the folded sheet holds its flat
/// area times the thickness), as in #19706.
fn hem_panel(s: &mut Session) {
    run(
        s,
        "sheet.manage_rules",
        json!({"name": "S", "thickness": "0.7 mm", "bend_radius": "0.7 mm", "k_factor": "0.5", "hem_gap": "1.2 mm", "active": true}),
    );
    run(s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [400, 300]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"base": "P", "name": "Panel", "body_name": "Panel"}));
}

/// Where the metal of one flat panel of the sheet lies inside another's, near the points `at`:
/// sampled `step` apart at five depths through each panel's thickness, within `within` of each
/// point (in the panel's own chart), each such point tested against every other flat panel. The
/// volume can't see this: the faces of two panels that pass through each other still bound the
/// sum of their volumes.
fn panel_overlaps(s: &Session, at: &[[f64; 3]], within: f64, step: f64) -> Vec<String> {
    let sh = &s.model.state().surface_sheets[0];
    let t = sh.thickness;
    let places = sh.folded_places().expect("the sheet folds");
    // Points in a panel's chart as (x, y), so that the test names no kernel type.
    let inside = |q: (f64, f64), poly: &[(f64, f64)]| {
        let n = poly.len();
        let mut odd = false;
        for k in 0..n {
            let (a, b) = (poly[k], poly[(k + 1) % n]);
            let d = (b.0 - a.0, b.1 - a.1);
            let u = (((q.0 - a.0) * d.0 + (q.1 - a.1) * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-30)).clamp(0.0, 1.0);
            if (a.0 + d.0 * u - q.0).det_hypot(a.1 + d.1 * u - q.1) < 1e-6 {
                return false;
            }
            if (a.1 > q.1) != (b.1 > q.1) && q.0 < a.0 + (q.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                odd = !odd;
            }
        }
        odd
    };
    let flat: Vec<(usize, solidcraft_feature_sheet_metal::Rigid3, Vec<(f64, f64)>)> = sh
        .sheet
        .panels
        .iter()
        .enumerate()
        .filter(|(_, p)| matches!(p.surface, solidcraft_feature_sheet_metal::Surface::Plane))
        .filter_map(|(i, p)| {
            let poly = p.region.outer.segs.iter().map(|g| g.start()).map(|v| (v.x, v.y)).collect();
            Some((i, places.get(i).copied().flatten()?, poly))
        })
        .collect();
    let mut out = Vec::new();
    for (i, pi, poly) in &flat {
        for c in at {
            let o = pi.inverse().point((*c).into());
            let n = (within / step).ceil() as i64;
            for (u, v) in (-n..=n).flat_map(|u| (-n..=n).map(move |v| (u, v))) {
                let q = (o.x + (u as f64 + 0.5) * step, o.y + (v as f64 + 0.5) * step);
                if !inside(q, poly) {
                    continue;
                }
                for depth in [0.05, 0.25, 0.5, 0.75, 0.95] {
                    let w = pi.point([q.0, q.1, t * depth].into());
                    for (k, pk, other) in &flat {
                        let l = pk.inverse().point(w);
                        if k != i && l.z > 1e-6 && l.z < t - 1e-6 && inside((l.x, l.y), other) {
                            out.push(format!("panel {i} at ({:.3}, {:.3}, {:.3}) is inside panel {k}", w.x, w.y, w.z));
                        }
                    }
                }
            }
        }
    }
    out
}

/// The base's four corners, for [`panel_overlaps`].
const HEM_PANEL_CORNERS: [[f64; 3]; 4] = [[0.0, 0.0, 0.0], [400.0, 0.0, 0.0], [0.0, 300.0, 0.0], [400.0, 300.0, 0.0]];

/// Hems on edges that meet at a corner (#19706) build: each is the sheet carried on over its
/// edge, and two of them close the corner where they meet, mitred on the line halving it, the
/// rule's corner gap apart, as two flanges' returns do. Before, each was a strip the length of its
/// edge, the two legs lay on each other in the corner, and the sew refused them ("ambiguous edge
/// contact"). That holds for hems in one feature or two, on two, three or four edges, and for
/// hems whose legs overlap in height without lying in one plane (gaps 1.2 and 1.4 or 1.6, less
/// than a thickness apart). The folded sheet holds its flat area times the thickness (K 0.5), no
/// panel's metal lies in another's at any corner, and it unfolds and refolds.
#[test]
fn hems_on_edges_that_meet_at_a_corner_build_mitred_at_the_corner() {
    let (left, top, right, bottom) = (json!([0, 150, 0.7]), json!([200, 300, 0.7]), json!([400, 150, 0.7]), json!([200, 0, 0.7]));
    let cases: Vec<(&str, Vec<Value>)> = vec![
        ("two edges, one feature", vec![json!({"edges": [left, top], "length": 12})]),
        ("two edges, two features", vec![json!({"edges": [left], "length": 12}), json!({"edges": [top], "length": 12})]),
        ("three edges", vec![json!({"edges": [left, top, right], "length": 12})]),
        ("four edges", vec![json!({"edges": [left, top, right, bottom], "length": 12})]),
        ("gaps 1.2 and 1.4", vec![json!({"edges": [left], "length": 12}), json!({"edges": [top], "length": 12, "gap": 1.4})]),
        ("gaps 1.2 and 1.6", vec![json!({"edges": [left], "length": 12}), json!({"edges": [top], "length": 12, "gap": 1.6})]),
        ("lengths 12 and 20", vec![json!({"edges": [left], "length": 12}), json!({"edges": [top], "length": 20})]),
    ];
    for (name, hems) in cases {
        let mut s = Session::default();
        hem_panel(&mut s);
        for hem in hems {
            run(&mut s, "sheet.hem", hem);
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}: {:?}", s.model.results);
        assert!(one_valid_shell(&s), "{name}: one valid shell");
        let overlaps = panel_overlaps(&s, &HEM_PANEL_CORNERS, 15.0, 0.25);
        assert!(overlaps.is_empty(), "{name}: {} points, first {:?}", overlaps.len(), overlaps.first());
        let folded = volume(&mut s);
        run(&mut s, "sheet.unfold", json!({}));
        let area: f64 = s.model.state().surface_sheets[0].shown().regions.iter().map(|r| r.area()).sum();
        assert!(rel(folded, area * 0.7) < 1e-9, "{name}: folded {folded} vs flat {}", area * 0.7);
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - folded).abs() < 1e-6 * folded, "{name}: refolds");
    }
}

/// Hems at a corner whose metal can't meet keep their square ends, each the length of its edge:
/// one folded under and one over, or their gaps (1.2 and 3) more than a thickness apart. By hand
/// (T 0.7, length 12, R = gap / 2): each mm of hem holds the half ring π/2·((R + T)² − R²) and
/// the leg (12 − R − T)·T, on edges 300 and 400 long, beside the 400 x 300 x 0.7 base.
#[test]
fn hems_at_a_corner_whose_metal_cant_meet_keep_their_square_ends() {
    let per_mm = |gap: f64| {
        let r = gap / 2.0;
        PI / 2.0 * ((r + 0.7f64).det_powi(2) - r * r) + (12.0 - r - 0.7) * 0.7
    };
    let cases = [("one under, one over", json!({"flip": true}), 1.2), ("gaps 1.2 and 3", json!({"gap": 3}), 3.0)];
    for (name, extra, gap) in cases {
        let mut s = Session::default();
        hem_panel(&mut s);
        run(&mut s, "sheet.hem", json!({"edges": [[0, 150, 0.7]], "length": 12}));
        let mut top = json!({"edges": [[200, 300, 0.7]], "length": 12});
        for (k, v) in extra.as_object().unwrap() {
            top[k] = v.clone();
        }
        run(&mut s, "sheet.hem", top);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}: {:?}", s.model.results);
        assert_eq!(panel_overlaps(&s, &HEM_PANEL_CORNERS, 15.0, 0.25), Vec::<String>::new(), "{name}");
        let want = 400.0 * 300.0 * 0.7 + 300.0 * per_mm(1.2) + 400.0 * per_mm(gap);
        assert!(rel(volume(&mut s), want) < 1e-9, "{name}: {} vs {want}", volume(&mut s));
    }
}

/// A hem beside an edge flange at a corner, made before the flange or after it: corners close
/// only between two hems, so the two keep their ends as they are, and the order they are made in
/// doesn't change the part. Both orders build one valid shell, with no panel's metal in another's,
/// and hold the same volume. A flange flipped toward the material, whose sharp lies on the hem's
/// edge's line, gives the same volume in either order too: only a contour flange's own bends stop
/// a hem short (#29606).
#[test]
fn a_hem_beside_an_edge_flange_builds_alike_in_either_order() {
    for flip in [false, true] {
        let flange = ("sheet.flange", json!({"edges": [[200, 0, 0.7]], "height": 20, "flip": flip}));
        let hem = ("sheet.hem", json!({"edges": [[0, 150, 0.7]], "length": 12}));
        let mut volumes = Vec::new();
        for (name, steps) in [("flange, then hem", [&flange, &hem]), ("hem, then flange", [&hem, &flange])] {
            let mut s = Session::default();
            hem_panel(&mut s);
            for (id, p) in steps {
                run(&mut s, id, p.clone());
            }
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}, flip {flip}: {:?}", s.model.results);
            assert!(one_valid_shell(&s), "{name}, flip {flip}: one valid shell");
            // With a flange flipped toward the material, the base, the flange and the hem share
            // metal at the corner as the sheet holds them, in either order (the hem is not
            // shortened, as before #29606): only that the order doesn't matter is checked here.
            if !flip {
                assert_eq!(panel_overlaps(&s, &HEM_PANEL_CORNERS, 15.0, 0.25), Vec::<String>::new(), "{name}");
            }
            volumes.push(volume(&mut s));
        }
        assert!(rel(volumes[0], volumes[1]) < 1e-9, "flip {flip}: {volumes:?}");
    }
}

/// solidcore#3455, as reported: on the default rule (T 2.5, R = T, K 0.44, hem gap 0.01, so each
/// hem's bend has an inside radius of 0.005), a 100 x 60 base with 10 long hems on its bottom and
/// right edges, which meet at the corner (50, -30). Before, the sew refused them ("ambiguous edge
/// contact"). They build as one valid shell with one inside and one outside cylinder per hem, no
/// panel's metal lies in another's at the corner, and the sheet unfolds and refolds.
///
/// By hand, each mm of a square-ended hem holds the half ring π/2·((R + T)² − R²) and the leg
/// (10 − R − T)·T. Mitred at the corner, the two hems hold less than square-ended hems the length
/// of their edges (100 and 60), which would both fill the corner, and each gives up at most the
/// other's length plus a thickness of its run.
#[test]
fn two_hems_on_the_default_rule_build_at_the_corner_they_share() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -30], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": 1}));
    run(&mut s, "sheet.hem", json!({"flip": false, "edges": [[0, -30, 1], [50, 0, 1]], "length": "10"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(one_valid_shell(&s), "one valid shell");
    assert_eq!(faces(&mut s).1, 4, "an inside and an outside cylinder for each hem");
    let overlaps = panel_overlaps(&s, &[[50.0, -30.0, 0.0]], 15.0, 0.25);
    assert!(overlaps.is_empty(), "{} points, first {:?}", overlaps.len(), overlaps.first());
    let (t, r) = (2.5f64, 0.005f64);
    let per_mm = PI / 2.0 * ((r + t).det_powi(2) - r * r) + (10.0 - r - t) * t;
    let (base, square) = (100.0 * 60.0 * t, 160.0 * per_mm);
    let folded = volume(&mut s);
    assert!(folded < base + square, "{folded} vs square ends {}", base + square);
    assert!(folded > base + square - 2.0 * (10.0 + t) * per_mm, "{folded}: a hem lost more than the corner");
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - folded).abs() < 1e-6 * folded, "refolds");
}

/// #20417: a sheet metal sheet in a moved component folds where its sketch line lies in the
/// world, not where the line would lie before the move. Sketched outside the moved sheet the
/// fold is refused; sketched on the moved sheet the sheet folds there.
#[test]
fn a_fold_line_sketched_outside_a_moved_component_acts_where_it_lies() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Plate", "active": true, "thickness": "2 mm", "k_factor": 0.4, "bend_radius": "2 mm"}));
    run(&mut s, "component.create", json!({"name": "P", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "P", "translate": [200, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    // Sketched at world x = 50: does not touch the sheet at world x in [200, 320].
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2, "name": "FL_Off"}));
    run(&mut s, "sketch.line", json!({"points": [[50, 0], [50, 60]]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("sheet.fold", &json!({"sketch": "FL_Off", "curve": "l1"})).unwrap_err().to_string();
    assert!(err.contains("the fold line must lie on a flat face of the sheet"), "{err}");

    // Sketched at world x = 250: lies directly on the sheet (local x = 50 in component P).
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2, "name": "FL_On"}));
    run(&mut s, "sketch.line", json!({"points": [[250, 0], [250, 60]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.fold", json!({"sketch": "FL_On", "curve": "l1"}));

    let m = run(&mut s, "inspect.measure", json!({}));
    let bb = &m["bodies"][0]["bbox"];
    let min_x = bb["min"][0].as_f64().unwrap();
    let max_x = bb["max"][0].as_f64().unwrap();
    assert!(min_x > 240.0 && min_x < 250.0, "min_x: {min_x}");
    assert!(max_x > 310.0 && max_x < 325.0, "max_x: {max_x}");
}

/// #20720: walls on the side edges of a ramp and of the run past it, on the outside of the bend
/// between the two (where the walls part as they rise), are left open, with the Flange saying
/// so, as the flat-first sheet left them: closed, each would grow past its end into the V over
/// the bend, and laid flat the two growths would cover the same material. Each wall ends square
/// at the bend's tangent line, (R + T)·tan(15°) = 2·tan 15° = 0.535898 back from its sharp, so
/// that in the flat the walls stand apart beside the bend's zone. Unfold, which failed with
/// "sew: ambiguous edge contact", then lays the sheet out in one valid piece, and Refold gives
/// the part back.
#[test]
fn walls_on_the_outside_of_a_bend_are_left_open_and_unfold() {
    let mut s = Session::default();
    riser(&mut s);
    // Walls 30 high on the left edge of the ramp and of the run, on the outside of the bend
    // between them (the points are on those edges, halfway along each).
    run(&mut s, "sheet.flange", json!({"edges":[[0, 134.141016, 20.866025], [0, 219.282032, 40.866025]],"height":30}));
    let said = last_warning(&s);
    assert!(said.contains(solidcraft_doc::OUTSIDE_BEND_OPEN), "{said}");
    assert_eq!(said.matches(solidcraft_doc::OUTSIDE_BEND_OPEN).count(), 1, "{said}");
    // No rip parts the two walls: the V stays open.
    let rips =
        s.model.state().surface_sheets[0].sheet.joints.iter().filter(|j| matches!(j.kind, solidcraft_feature_sheet_metal::JointKind::Rip(_))).count();
    assert_eq!(rips, 0);
    // Each wall's bend is (R + T)·tan(15°) = 2·tan 15° = 0.5358983848622454 shorter than the
    // same wall made alone, where no other wall meets it over the bend.
    let setback = 0.535_898_384_862_245_4;
    let both = wall_bends(&s);
    for (k, edge) in [json!([0, 134.141016, 20.866025]), json!([0, 219.282032, 40.866025])].into_iter().enumerate() {
        let mut alone = Session::default();
        riser(&mut alone);
        run(&mut alone, "sheet.flange", json!({"edges":[edge],"height":30}));
        let one = wall_bends(&alone);
        assert_eq!(one.len(), 1, "{one:?}");
        assert!((both[k] - (one[0] - setback)).abs() < 1e-6, "wall {k}: {both:?} vs alone {one:?}");
    }
    let formed = volume(&mut s);
    let body = &s.model.state().bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1);
    assert_eq!(flat_pieces(&s).len(), 1);
    run(&mut s, "sheet.unfold", json!({}));
    let laid = &s.model.state().bodies[0].body;
    assert!(laid.validity().is_empty() && laid.shell_count() == 1);
    run(&mut s, "sheet.refold", json!({}));
    assert!(rel(volume(&mut s), formed) < 1e-6);
}

/// A 60 x 100 x 1 mm plate (R 1, K 0.4) with a ramp 80 long at 30° on its far edge, then a run
/// 100 long bent back 30°: a Z-shaped riser.
fn riser(s: &mut Session) {
    run(s, "sheet.manage_rules", json!({"name":"Steel 1mm","thickness":"1 mm","bend_radius":"1 mm","k_factor":"0.4","active":true}));
    base(s, 60.0, 100.0);
    run(s, "sheet.flange", json!({"edges":[[30, 100, 1]],"height":80,"angle":"30 deg","then":[{"angle":"30 deg","height":100,"flip":true}]}));
}

/// The lengths of a sheet's 90° bends (its walls'), in the order of their joints.
fn wall_bends(s: &Session) -> Vec<f64> {
    s.model.state().surface_sheets[0]
        .sheet
        .joints
        .iter()
        .filter_map(|j| match &j.kind {
            solidcraft_feature_sheet_metal::JointKind::Bend(b) if (b.angle - FRAC_PI_2).abs() < 1e-9 => Some(b.length),
            _ => None,
        })
        .collect()
}

/// A 2 mm sheet, R 2, K 0.44, whose outline (20, 0), (100, 0), (100, 60), (−25, 60) has a left
/// side running 0.75 along its bottom edge for every mm toward that edge, and a 90° flange 26 high
/// picked on the bottom face, set inside: it turns down, toward the material, so the sheet's
/// surface (the top, z 2) is the bend's outside and the flange's outer face is the edge's plane,
/// y 0. The sharp lies where the two meet, y 0, z 2, with each tangent line R + T = 4 from it.
fn slanted_flange(s: &mut Session) {
    run(s, "sheet.manage_rules", json!({"name": "T", "thickness": "2 mm", "active": true, "bend_radius": "2 mm", "k_factor": 0.44}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.line", json!({"points": [[20, 0], [100, 0], [100, 60], [-25, 60]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"type": "base", "sketch": "Base"}));
    run(s, "sheet.flange", json!({"type": "edge", "height": 26, "angle": 90, "position": "inside", "edges": [[60, 0, 0]]}));
}

/// The flange carries the plate's side straight on across the sharp: on the part's surfaces,
/// unfolded about it, the plate's side and the flange's are one line. The plate's side meets the
/// sharp at x 20, so the flange's runs down its outer face from there, 0.75 along for every mm
/// down: 18 mm below the sharp (z −16) at x 33.5. Set off by 0.75 × the bend deduction,
/// 2 (R + T) − (π/2)(R + K T) = 3.476, so that the flat's edge ran straight, it lay at x 30.893.
#[test]
fn a_flange_on_a_slanted_edge_carries_the_plates_side_straight_on_across_the_sharp() {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    let mut s = Session::default();
    slanted_flange(&mut s);
    let body = &s.model.state().bodies[0].body;
    let at = |x: f64, y: f64, z: f64| body.classify_point(cad_values::Vec3::new(x, y, z)).unwrap();
    // The plate's side as drawn, 30 from the edge.
    assert_eq!((at(-2.2, 30.0, 1.0), at(-2.8, 30.0, 1.0)), (Inside, Outside));
    // The flange's, 18 below the sharp, halfway through the sheet.
    assert_eq!((at(33.8, 1.0, -16.0), at(33.2, 1.0, -16.0)), (Inside, Outside));
}

/// The bend's end follows the two sides through the bend, square through the sheet. The bend's
/// axis lies R + T = 4 inside both surfaces, at y 4, z −2. The ray 22.5° round from the plate meets
/// the plate's surface 4 tan 22.5° = 1.657 past its tangent line (y 4), at y 2.343, where the
/// plate's side runs at x 20 − 0.75 × 2.343 = 18.243: so the end crosses that ray there, at every
/// depth (halfway through the sheet, 3 from the axis: y 2.852, z 0.772). A straight line across
/// the flat from where the side crosses one tangent line (x 17) to where it crosses the other
/// (x 23) would put it a quarter of the way, at x 18.5.
#[test]
fn a_bends_free_end_follows_the_slanted_sides_square_through_the_sheet() {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    let mut s = Session::default();
    slanted_flange(&mut s);
    let body = &s.model.state().bodies[0].body;
    let at = |x: f64, y: f64, z: f64| body.classify_point(cad_values::Vec3::new(x, y, z)).unwrap();
    let (sin, cos) = (PI / 8.0).det_sin_cos();
    let (y, z) = (4.0 - 3.0 * sin, -2.0 + 3.0 * cos);
    let x = 20.0 - 0.75 * (4.0 - 4.0 * (PI / 8.0).det_tan());
    assert!((x - 18.242641).abs() < 1e-6, "{x}");
    assert_eq!((at(x + 0.12, y, z), at(x - 0.12, y, z)), (Inside, Outside));
}

/// A 120° flange set inside and picked on the top face turns away from the material, so its sharp
/// lies T tan 60° = 3.464 inside the edge, more than the thickness: the edge is cut back to it
/// before the flange is laid on. The flange's side still carries the plate's on, 0.75 along the
/// edge for every mm out, so in the flat it runs parallel to the plate's side: x falls 0.75 for
/// every mm y rises, the plate's x = 20 − 0.75 y.
#[test]
fn a_flange_whose_sharp_is_cut_back_into_the_plate_still_carries_its_slanted_side() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "T", "thickness": "2 mm", "active": true, "bend_radius": "2 mm", "k_factor": 0.44}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [100, 0], [100, 60], [-25, 60]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "height": 26, "angle": 120, "position": "inside", "edges": [[60, 0, 2]]}));
    // The flange's side in the flat: from the flange's corner left of the middle at the bottom up
    // to its neighbour on the outline.
    let f = flat(&mut s);
    let pts = outline_points(&f);
    let n = pts.len();
    let Some((k, low)) = pts.iter().copied().enumerate().filter(|(_, p)| p.0 < 60.0).min_by(|a, b| a.1.1.total_cmp(&b.1.1)) else {
        panic!("no flange corner: {pts:?}")
    };
    let up =
        [pts.get((k + n - 1) % n), pts.get((k + 1) % n)].into_iter().flatten().copied().filter(|p| p.0 < 60.0).max_by(|a, b| a.1.total_cmp(&b.1));
    let Some(up) = up else { panic!("the flange's side has no top: {pts:?}") };
    let slope = (up.0 - low.0) / (up.1 - low.1);
    assert!((slope + 0.75).abs() < 1e-9, "the flange's side runs {slope} along for each mm across, not -0.75: {low:?} {up:?}");
}

/// The corners of a regular base of `n` sides 100 long, counterclockwise from (0, 0) along +x, as
/// #19833's script draws its 20-sided one.
fn regular_base(n: usize) -> Vec<(f64, f64)> {
    let mut at = (0.0, 0.0);
    (0..n)
        .map(|i| {
            let here = at;
            let (sin, cos) = (2.0 * PI * i as f64 / n as f64).det_sin_cos();
            at = (at.0 + 100.0 * cos, at.1 + 100.0 * sin);
            here
        })
        .collect()
}

/// #19833's tray: a 1 mm sheet (R 1, K 0.5, flange gap 0.5) on a regular base of `n` sides 100
/// long, then 90° walls `height` high, in one feature, on the edges `walls` (0 is the one along
/// +x from the origin), each picked on the sheet's top face. What the walls' feature says.
fn regular_tray(n: usize, walls: &[usize], height: f64) -> (Session, Result<Value, String>) {
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "T1", "thickness": "1 mm", "k_factor": "0.5", "bend_radius": "1 mm", "gap": "0.5 mm", "active": true}),
    );
    let pts = regular_base(n);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "base"}));
    run(&mut s, "sketch.line", json!({"points": pts.iter().map(|p| [p.0, p.1]).collect::<Vec<_>>(), "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "base", "body_name": "tray"}));
    let edges: Vec<Value> = walls
        .iter()
        .map(|&k| {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            json!([(a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, 1])
        })
        .collect();
    let made = s.execute("sheet.flange", &json!({"body": "tray", "height": height, "angle": "90 deg", "edges": edges})).map_err(|e| e.to_string());
    (s, made)
}

/// Walls on every edge of a regular base build, mitred at every corner, however many sides it
/// has (#19833). Carried on across the sharp, the plate's sides beside a wall lean in over it by
/// cot(360°/n) for each mm up, so on a base of 20 sides they cross 100 / (2 cot 18°) = 16.25 up,
/// below the walls' 20: the wall was refused although the mitres with the walls beside it, square
/// up from its corners at 90°, replace both sides. Each wall's sharp lies on its inner face, 1 in
/// from the base's edge (the bend set inside), so its bend runs from corner to corner of the base
/// set in by 1: 100 − 2 tan(180°/n). At each corner the mitre leaves the rule's gap between the
/// two walls on the line halving the corner, and both walls stand on to their full 20 there.
#[test]
fn walls_on_every_edge_of_a_regular_base_build_mitred_whatever_its_number_of_sides() {
    use solidcraft_feature_sheet_metal::{JointKind, Lap};
    for n in [16, 20, 24] {
        let (s, made) = regular_tray(n, &(0..n).collect::<Vec<_>>(), 20.0);
        assert!(made.is_ok(), "{n} sides: {made:?}");
        assert!(no_errors_or_warnings(&s), "{n} sides: {:?}", s.model.results);
        let bends = wall_bends(&s);
        let want = 100.0 - 2.0 * (PI / n as f64).det_tan();
        assert!(bends.len() == n && bends.iter().all(|l| (l - want).abs() < 1e-9), "{n} sides: {bends:?} vs {want}");
        let state = s.model.state();
        let mitres = state.surface_sheets[0]
            .sheet
            .joints
            .iter()
            .filter(|j| matches!(&j.kind, JointKind::Rip(r) if matches!(r.lap, Lap::Miter { gap } if (gap - 0.5).abs() < 1e-12)))
            .count();
        assert_eq!(mitres, n, "{n} sides: a mitre at each corner");
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty() && body.shell_count() == 1, "{n} sides: {:?}", body.validity());
        // Each wall and each corner is built alike, as on the 16 sides that built before #19833
        // (178 faces, 400 edges, 224 vertices): 11 faces, 25 edges and 14 vertices for each side,
        // and the base's two faces.
        assert_eq!((body.face_count(), body.edge_count(), body.vertex_count()), (11 * n + 2, 25 * n, 14 * n), "{n} sides");
        let pts = regular_base(n);
        let half = PI / 2.0 - PI / n as f64;
        for k in 0..n {
            let (a, b, c) = (pts[k], pts[(k + 1) % n], pts[(k + 2) % n]);
            // Halfway through the wall on edge k at its middle: material up to 20, none above.
            let d = ((b.0 - a.0) / 100.0, (b.1 - a.1) / 100.0);
            let mid = ((a.0 + b.0) / 2.0 - d.1 * 0.5, (a.1 + b.1) / 2.0 + d.0 * 0.5);
            assert!(contains(&s, [mid.0, mid.1, 19.9]) && !contains(&s, [mid.0, mid.1, 20.1]), "{n} sides: wall {k}");
            // At the corner b, halfway through both walls on the line halving it: the gap. Each
            // wall ends square to itself, its inner corner half the gap off that line, so halfway
            // out to its outer face it ends 0.25 + 0.5 sin(180°/n) off it.
            let e = ((c.0 - b.0) / 100.0, (c.1 - b.1) / 100.0);
            let Some(u) = cad_values::Vec2::new(e.0 - d.0, e.1 - d.1).normalized() else { panic!("{n} sides: corner {k}") };
            let p = (b.0 + u.x * 0.5 / half.det_sin(), b.1 + u.y * 0.5 / half.det_sin());
            let t = (u.y, -u.x);
            let gap = 0.25 + 0.5 * (PI / n as f64).det_sin();
            for (side, z) in [(-1.0, 10.0), (1.0, 10.0), (-1.0, 19.5), (1.0, 19.5)] {
                let at = |off: f64| [p.0 + t.0 * side * off, p.1 + t.1 * side * off, z];
                assert!(!contains(&s, at(0.0)) && !contains(&s, at(gap - 0.05)), "{n} sides: corner {k} is not open on its mitre at z {z}");
                assert!(contains(&s, at(gap + 0.05)), "{n} sides: corner {k}, no wall {} off its mitre at z {z}", side * (gap + 0.05));
            }
        }
        // The folded part holds its flat's material.
        let mut s = s;
        let f = flat(&mut s);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{n} sides: {f}");
        let (outline, vol) = (outline_points(&f), volume(&mut s));
        assert!(rel(vol, polygon_area(&outline)) < 1e-3, "{n} sides: {vol} vs {}", polygon_area(&outline));
    }
}

/// A wall alone on an edge of the 20-sided base has no wall beside it to mitre with: its sides
/// carry on the plate's, leaning in over it by cot 18° = 3.078 for each mm up, and cross
/// 100 / (2 × 3.078) = 16.25 up. Its sharp lies 1 up (on its inner face), so a wall 20 high (its
/// sides 19 from the sharp) is refused, with the message it always had, and one 15 high (14) builds.
#[test]
fn a_wall_alone_whose_sides_cross_below_its_height_is_still_refused() {
    let (_, made) = regular_tray(20, &[0], 20.0);
    let e = made.err().unwrap_or_default();
    assert!(e.contains("the edges beside it close the flange before it reaches its height"), "{e}");
    let (s, made) = regular_tray(20, &[0], 15.0);
    assert!(made.is_ok() && no_errors_or_warnings(&s), "{made:?} {:?}", s.model.results);
}

/// Walls on all but the last edge of the 20-sided base (the one into the origin): the walls beside
/// the gap meet a wall at one corner only. There the mitre replaces the side; at the gap the side
/// carries on the plate's again, as on any wall. The wall on edge 0 starts at the origin, where the
/// last edge comes in from (−95.106, 30.902), 18° off +x. On the base's top (z 1) that edge meets
/// the wall's sharp, its inner face 1 in, cot 18° = 3.078 before the origin, and the wall's side
/// leans on from there by 3.078 for each mm up: at z 10 it runs −3.078 + 9 × 3.078 = 24.62 along
/// the wall from the origin. The wall on edge 18 ends at the gap's other corner, and its side runs
/// as far back from that corner, mirrored. Each crosses the mitre at its wall's other end
/// 100 / 3.078 = 32.5 up, above the wall's 19 from its sharp, so the walls build.
#[test]
fn walls_beside_a_gap_in_a_regular_base_keep_the_plates_side_where_no_wall_meets_them() {
    use solidcraft_feature_sheet_metal::JointKind;
    let (s, made) = regular_tray(20, &(0..19).collect::<Vec<_>>(), 20.0);
    assert!(made.is_ok() && no_errors_or_warnings(&s), "{made:?} {:?}", s.model.results);
    assert_eq!(wall_bends(&s).len(), 19);
    let state = s.model.state();
    let rips = state.surface_sheets[0].sheet.joints.iter().filter(|j| matches!(j.kind, JointKind::Rip(_))).count();
    assert_eq!(rips, 18, "a mitre at each corner between two walls");
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1, "{:?}", body.validity());
    let k = 1.0 / (PI / 10.0).det_tan();
    let x = -k + 9.0 * k;
    assert!((x - 24.622).abs() < 1e-3, "{x}");
    let pts = regular_base(20);
    // The wall on edge `wall`, from its corner `end` `along` it and `into` it from its outer face.
    let at = |wall: usize, end: usize, along: f64, into: f64| {
        let (a, b) = (pts[wall], pts[(wall + 1) % 20]);
        let d = ((b.0 - a.0) / 100.0, (b.1 - a.1) / 100.0);
        let sign = if end == wall { 1.0 } else { -1.0 };
        let o = pts[end];
        [o.0 + d.0 * along * sign - d.1 * into, o.1 + d.1 * along * sign + d.0 * into, 10.0]
    };
    for (wall, end) in [(0, 0), (18, 19)] {
        for into in [0.2, 0.5, 0.8] {
            assert!(contains(&s, at(wall, end, x + 0.3, into)) && !contains(&s, at(wall, end, x - 0.3, into)), "wall {wall}'s free side, {into} in");
        }
    }
}

/// A 100 x 60 base (the default rule: 2.5 mm, K 0.44, R 2.5) and a flange profile drawn on the
/// outer face of a flange turned up 90° on its y = 0 edge: that face is the plane y = 0 and the
/// outer virtual sharp the line y = 0, z = 0, so the sketch's (x, y) are world (x, z) (#3516).
fn profile_on_front(s: &mut Session, points: &[[f64; 2]], hole: Option<([f64; 2], f64)>) {
    base(s, 100.0, 60.0);
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Shape"}));
    run(s, "sketch.line", json!({"points": points, "closed": true}));
    if let Some((center, radius)) = hole {
        run(s, "sketch.circle.center", json!({"center": center, "radius": radius}));
    }
    run(s, "sketch.finish", json!({}));
}

/// The default rule's 90° bend: its setback (R + T)·tan 45° = 5, and the volume of its metal for
/// each mm along it, a quarter ring from R to R + T: (π/4)·(5² − 2.5²) = 4.6875π.
const PROFILE_SETBACK: f64 = 5.0;
const PROFILE_BEND_PER_MM: f64 = 4.6875 * PI;

#[test]
fn a_drawn_profile_sketch_builds_the_same_flange_as_its_height_and_follows_the_angle() {
    // The plain flange and the one from the profile sketch it draws are the same part, at 90°
    // and at 50° (where the profile's plane leans).
    for angle in [90.0, 50.0] {
        let mut plain = Session::default();
        base(&mut plain, 100.0, 60.0);
        run(&mut plain, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "angle": format!("{angle} deg")}));
        let mut drawn = Session::default();
        base(&mut drawn, 100.0, 60.0);
        let undo = drawn.undo.len();
        run(
            &mut drawn,
            "sheet.flange",
            json!({"edges": [[50, 0, 2.5]], "height": 20, "angle": format!("{angle} deg"), "profile_sketch": true, "name": "Lip"}),
        );
        assert_eq!(drawn.undo.len(), undo + 1, "one undo step");
        assert!(drawn.doc.find_feature("Lip Profile").is_some());
        assert!(no_errors_or_warnings(&drawn), "{angle}°: {:?}", drawn.model.results);
        let (a, b) = (volume(&mut plain), volume(&mut drawn));
        assert!(rel(b, a) < 1e-9, "{angle}°: {b} for {a}");
        assert_eq!(flat(&mut drawn)["flat_size_mm"], flat(&mut plain)["flat_size_mm"]);
        // The sketch is four joined lines with no constraints or dimensions: its four corners free.
        let sketch = run(&mut drawn, "sketch.inspect", json!({"sketch": "Lip Profile"}));
        assert_eq!(sketch["dof"], 8, "{sketch}");
        assert_eq!(sketch["curves"].as_array().map(Vec::len), Some(4), "{sketch}");
        assert_eq!(sketch["constraints"].as_array().map(Vec::len), Some(0), "{sketch}");
        // Undo takes the sketch and the flange away together.
        run(&mut drawn, "edit.undo", json!({}));
        assert!(drawn.doc.find_feature("Lip Profile").is_none());
        assert!(rel(volume(&mut drawn), 15000.0) < 1e-9);
    }
}

#[test]
fn a_profile_sketch_shapes_the_flange_cuts_its_holes_and_reopens() {
    // A tab 60 wide (x 20…80) and 20 high whose top corners are cut back 10 x 15: its sides run
    // straight across the bend (z 0…5, the bend's (R + T)·tan 45°) and then taper.
    let tab = [[20.0, 0.0], [80.0, 0.0], [80.0, 5.0], [70.0, 20.0], [30.0, 20.0], [20.0, 5.0]];
    let square = [[20.0, 0.0], [80.0, 0.0], [80.0, 20.0], [20.0, 20.0]];
    let mut a = Session::default();
    profile_on_front(&mut a, &square, None);
    run(&mut a, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 1, "profile": "Shape"}));
    let mut b = Session::default();
    profile_on_front(&mut b, &tab, Some(([50.0, 13.0], 3.0)));
    run(&mut b, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 1, "profile": "Shape"}));
    assert!(no_errors_or_warnings(&b), "{:?}", b.model.results);
    let (va, vb) = (volume(&mut a), volume(&mut b));
    // Two corners of 10 x 15 / 2 and a hole of radius 3, all through 2.5 mm.
    let want = va - (2.0 * 75.0 + PI * 9.0) * 2.5;
    assert!((vb - want).abs() < 1e-3, "{vb} for {want}");
    // The bend is the profile's 60 mm, the flange as high as the profile (20 mm).
    let f = flat(&mut b);
    assert!((f["bends"][0]["length"].as_f64().unwrap_or(0.0) - 60.0).abs() < 1e-6, "{f}");
    let want_y = 60.0 - 5.0 + FRAC_PI_2 * (2.5 + 0.44 * 2.5) + 15.0;
    assert!((f["flat_size_mm"][1].as_f64().unwrap_or(0.0) - want_y).abs() < 1e-6, "{f}");
    // The hole is a true circle in the flat pattern and the DXF.
    assert!(
        f["cutout_shapes"].as_array().is_some_and(|c| c.iter().any(|x| (x["circle"]["radius"].as_f64().unwrap_or(0.0) - 3.0).abs() < 1e-9)),
        "{f}"
    );
    let dxf = run(&mut b, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_owned();
    assert!(dxf_count(&dxf, |g| matches!(g, DxfShape::Circle { .. })) >= 1);
    // It reopens as it was.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&b.doc.to_json()).unwrap());
    assert!((volume(&mut reopened) - vb).abs() < 1e-6);
    assert_eq!(flat(&mut reopened), f);
    let body = &b.model.state().bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1);
}

/// A profile shorter than its edge gets the rule's bend relief at each end where the base runs on
/// past the bend, and none at an end on the base's corner: the base, cut back to the bend's
/// tangent line under the flange only, keeps its edge beside it.
#[test]
fn a_profile_flange_short_of_its_edge_gets_the_bend_relief_where_the_base_runs_on() {
    // The default rule's relief is T = 2.5 wide and T/2 = 1.25 deep: a slot 2.5 along past the
    // bend's end, from 1.25 inside the base's tangent line (y = 5 + 1.25 = 6.25) out through its
    // edge (y = 0): 2.5 x 6.25 = 15.625 of the base's area each. The flange is 20 high from the
    // outer sharp, 15 past its tangent line.
    for (x0, x1, reliefs) in [(0.0, 35.0, 1.0), (5.0, 35.0, 2.0), (0.0, 100.0, 0.0)] {
        let what = format!("profile x {x0}…{x1}");
        let mut s = Session::default();
        profile_on_front(&mut s, &[[x0, 0.0], [x1, 0.0], [x1, 20.0], [x0, 20.0]], None);
        run(&mut s, "sheet.flange", json!({"edges": [[20, 0, 2.5]], "height": 1, "profile": "Shape"}));
        assert!(no_errors_or_warnings(&s), "{what}: {:?}", s.model.results);
        let l = x1 - x0;
        let base = 6000.0 - PROFILE_SETBACK * l - reliefs * 2.5 * 6.25;
        let want = 2.5 * (base + 15.0 * l) + PROFILE_BEND_PER_MM * l;
        assert!(rel(volume(&mut s), want) < 1e-6, "{what}: {} vs {want}", volume(&mut s));
        // The relief beside the end at x1 (where the base runs on, short of x = 100), and the
        // base's edge kept past it.
        if x1 < 100.0 {
            assert!(!contains(&s, [x1 + 1.25, 3.0, 1.25]), "{what}: the relief past x = {x1}");
            assert!(contains(&s, [x1 + 3.75, 3.0, 1.25]), "{what}: the base's edge past the relief");
            assert!(contains(&s, [x1 + 1.25, 8.0, 1.25]), "{what}: the base past the relief's end");
        }
        if x0 > 0.0 {
            assert!(!contains(&s, [x0 - 1.25, 3.0, 1.25]), "{what}: the relief before x = {x0}");
            assert!(contains(&s, [x0 - 3.75, 3.0, 1.25]), "{what}: the base's edge before the relief");
        }
        // Under the flange the base ends at the bend: its outer sharp's corner is the bend's.
        assert!(!contains(&s, [(x0 + x1) / 2.0, 0.5, 0.5]), "{what}: the base under the flange is cut back");
        let f = flat(&mut s);
        assert!((f["bends"][0]["length"].as_f64().unwrap_or(0.0) - l).abs() < 1e-6, "{what}: {f}");
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{what}: {f}");
    }
}

#[test]
fn a_profile_sketch_that_cannot_be_a_flange_is_refused() {
    let cases: [(&[[f64; 2]], Option<([f64; 2], f64)>, &str); 8] = [
        // Below the edge, into the base.
        (&[[20.0, -3.0], [80.0, -3.0], [80.0, 20.0], [20.0, 20.0]], None, "runs 3.000 mm below the edge, into the base"),
        // Past the end of the edge.
        (&[[-10.0, 0.0], [80.0, 0.0], [80.0, 20.0], [-10.0, 20.0]], None, "runs 10.000 mm past the end of its edge"),
        // A side leaning across the bend, out to its tangent line 5 up, is refused, naming the
        // side as the sketch shows it and how far it leans by then (see `sheet_surface_profile`):
        // a trapezoid narrowing 10 over 20 up each side leans 2.5 in on both (whichever side is read
        // first is named); one side leaning in, one leaning out; a flange flared past the base's
        // corners.
        (
            &[[20.0, 0.0], [80.0, 0.0], [70.0, 20.0], [30.0, 20.0]],
            None,
            "0.000) in the sketch), 2.500 mm in toward the middle by the bend's tangent line, 5.000 mm out from the edge. Draw that side square to the edge out to there; past it the profile may taper",
        ),
        (
            &[[20.0, 0.0], [80.0, 0.0], [80.0, 20.0], [30.0, 20.0]],
            None,
            "not supported yet: the flange's profile leans across the bend at its left side (standing on the edge at (20.000, 0.000) in the sketch), 2.500 mm in toward the middle",
        ),
        (
            &[[20.0, 0.0], [80.0, 0.0], [90.0, 20.0], [20.0, 20.0]],
            None,
            "leans across the bend at its right side (standing on the edge at (80.000, 0.000) in the sketch), 2.500 mm out past the end of the bottom line",
        ),
        (&[[0.0, 0.0], [100.0, 0.0], [110.0, 20.0], [-10.0, 20.0]], None, "2.500 mm out past the end of the bottom line by the bend's tangent line"),
        // A side that stops short of the bend's tangent line, 5 out.
        (
            &[[20.0, 0.0], [80.0, 0.0], [80.0, 3.0], [85.0, 3.0], [85.0, 20.0], [20.0, 20.0]],
            None,
            "its right side (standing on the edge at (80.000, 0.000) in the sketch) must run on as one straight line until it is 5.000 mm out from the edge (the bend's tangent line), not stop 3.000 mm out",
        ),
        // A hole in the bend.
        (&[[20.0, 0.0], [80.0, 0.0], [80.0, 20.0], [20.0, 20.0]], Some(([50.0, 4.0], 2.0)), "cuts into its bend at"),
    ];
    for (points, hole, why) in cases {
        let mut s = Session::default();
        profile_on_front(&mut s, points, hole);
        let before = s.doc.to_json();
        let e = s.execute("sheet.flange", &json!({"edges": [[50, 0, 2.5]], "height": 1, "profile": "Shape"})).unwrap_err();
        assert!(e.to_string().contains(why), "{why}: {e}");
        assert_eq!(s.doc.to_json(), before);
    }
    // Drawing a profile sketch for a flange that cannot be made leaves no sketch behind.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    let before = s.doc.to_json();
    assert!(s.execute("sheet.flange", &json!({"edges": [[50, 0, 2.5]], "height": 1, "profile_sketch": true})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn deleting_a_flange_deletes_its_profile_sketch_and_undo_brings_both_back() {
    // The profile sketch only shapes its flange, so it goes with it; one another feature also
    // uses stays.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "profile_sketch": true, "name": "Lip"}));
    assert!(s.doc.find_feature("Lip Profile").is_some());
    run(&mut s, "timeline.delete", json!({"feature": "Lip"}));
    assert!(s.doc.find_feature("Lip").is_none() && s.doc.find_feature("Lip Profile").is_none());
    assert!(rel(volume(&mut s), 15000.0) < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.find_feature("Lip").is_some() && s.doc.find_feature("Lip Profile").is_some());
    // Shared with an extrude: the sketch stays when the flange goes.
    run(&mut s, "solid.extrude", json!({"sketch": "Lip Profile", "distance": 1, "operation": "new_body", "name": "Copy"}));
    run(&mut s, "timeline.delete", json!({"feature": "Lip"}));
    assert!(s.doc.find_feature("Lip").is_none() && s.doc.find_feature("Lip Profile").is_some() && s.doc.find_feature("Copy").is_some());
}

#[test]
fn each_drawn_profile_sketch_gets_a_name_of_its_own() {
    // Two flanges that draw their profile sketch without a name: the second sketch is
    // "Flange Profile 2", not a clash with the first.
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "profile_sketch": true}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 2.5]], "height": 20, "profile_sketch": true}));
    assert!(s.doc.find_feature("Flange Profile").is_some());
    assert!(s.doc.find_feature("Flange Profile 2").is_some());
}

/// `profile` and `profile_sketch` are refused with segments, `then`, `height_from` or more than
/// one edge, and together, naming why; nothing is made.
#[test]
fn a_profile_flange_with_what_it_cannot_take_is_refused() {
    let square = [[20.0, 0.0], [80.0, 0.0], [80.0, 20.0], [20.0, 20.0]];
    let cases = [
        (json!({"edges": [[50, 0, 2.5], [50, 60, 2.5]], "height": 20, "profile": "Shape"}), "takes one edge"),
        (
            json!({"edges": [{"point": [50, 0, 2.5], "segments": [{"from": 0, "to": 0.5}, {"from": 0.5, "to": 1}]}], "height": 20, "profile": "Shape"}),
            "takes one edge",
        ),
        (json!({"edges": [[50, 0, 2.5]], "height": 20, "profile": "Shape", "then": [{"height": 10}]}), "then on a flange from a profile sketch"),
        (json!({"edges": [[50, 0, 2.5]], "height": 20, "profile": "Shape", "height_from": "inner"}), "leave out height_from"),
        (json!({"edges": [[50, 0, 2.5]], "height": 20, "profile_sketch": true, "then": [{"height": 10}]}), "then on a flange from a profile sketch"),
        (json!({"edges": [[50, 0, 2.5]], "height": 20, "profile": "Shape", "profile_sketch": true}), "not both"),
    ];
    for (p, why) in cases {
        let mut s = Session::default();
        profile_on_front(&mut s, &square, None);
        let before = s.doc.to_json();
        let e = s.execute("sheet.flange", &p).unwrap_err();
        assert!(e.to_string().contains(why), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

/// A profile sketch is read where it is drawn: one on a plane parallel to the flange's faces but
/// on neither of them (in front of the flange, or inside its material), one whose bottom line lies
/// above the edge (the flange would reach below it, down to the edge), and one with a second closed
/// loop outside the outline the size of a hole inside it are each refused, saying why. The hole
/// alone is fine.
#[test]
fn a_profile_sketch_off_the_flange_or_with_a_loose_loop_is_refused() {
    let square = [[20.0, 0.0], [80.0, 0.0], [80.0, 20.0], [20.0, 20.0]];
    let flange = json!({"edges": [[50, 0, 2.5]], "height": 1, "profile": "Shape"});
    // The flange's outer face is the plane y = 0 and its other face y = 2.5 (inside).
    for (y, ok) in [(-10.0, false), (1.25, false), (2.5, true)] {
        let mut s = Session::default();
        base(&mut s, 100.0, 60.0);
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Shape"}));
        run(&mut s, "sketch.line", json!({"points": square, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let before = s.doc.to_json();
        match s.execute("sheet.flange", &flange) {
            Ok(_) => assert!(ok, "y = {y}: built"),
            Err(e) => {
                assert!(!ok, "y = {y}: {e}");
                assert!(e.to_string().contains(solidcraft_doc::PROFILE_OFF_PLANE), "y = {y}: {e}");
                assert_eq!(s.doc.to_json(), before, "y = {y}");
            }
        }
    }
    let mut s = Session::default();
    profile_on_front(&mut s, &[[20.0, 2.0], [80.0, 2.0], [80.0, 20.0], [20.0, 20.0]], None);
    let e = s.execute("sheet.flange", &flange).unwrap_err();
    assert!(e.to_string().contains("must start on the edge: its bottom line lies 2.000 mm above it"), "{e}");
    // A hole of radius 3 inside, and a loop of radius 3 outside the outline, beside the flange.
    let mut s = Session::default();
    profile_on_front(&mut s, &square, Some(([50.0, 13.0], 3.0)));
    run(&mut s, "sketch.edit", json!({"sketch": "Shape"}));
    run(&mut s, "sketch.circle.center", json!({"center": [90, 13], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    let e = s.execute("sheet.flange", &flange).unwrap_err();
    assert!(e.to_string().contains("must hold one closed profile (holes inside it are fine), not 2"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// [`profile_on_front`]'s plate with a flange from a 100 x 40 profile on its front edge that holds
/// a Ø10 hole at (60, 25) and a slot 8 wide from (15, 25) to (35, 25), two lines and two arcs: the
/// flange's id, and the curves of the hole and the slot.
fn holed_profile_flange(s: &mut Session) -> (u64, Vec<String>) {
    profile_on_front(s, &[[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [0.0, 40.0]], None);
    run(s, "sketch.edit", json!({"sketch": "Shape"}));
    let circle = run(s, "sketch.circle.center", json!({"center": [60, 25], "radius": 5}));
    let slot = run(s, "sketch.slot.center_to_center", json!({"p0": [15, 25], "p1": [35, 25], "width": 8}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 1, "profile": "Shape"}));
    let flange = s.doc.features.last().map_or(0, |f| f.id);
    let curves: Vec<String> =
        circle["curves"].as_array().into_iter().chain(slot["curves"].as_array()).flatten().filter_map(|c| c.as_str().map(str::to_string)).collect();
    assert_eq!(curves.len(), 5, "{circle} {slot}");
    (flange, curves)
}

/// Each face of the sheet's body: its name (empty for none), whether it is exact, and its centroid.
fn named_sheet_faces(s: &mut Session) -> Vec<(String, bool, Vec3)> {
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let c = &f["centroid"];
            let at = Vec3::new(c[0].as_f64().unwrap_or(f64::NAN), c[1].as_f64().unwrap_or(f64::NAN), c[2].as_f64().unwrap_or(f64::NAN));
            (f["name"].as_str().unwrap_or_default().to_string(), f["exact"].as_bool().unwrap_or(false), at)
        })
        .collect()
}

#[cfg(feature = "solidcore")]
/// Every named face (`f`), edge (`e`) and vertex (`v`) of the sheet's body, with where it is: a
/// face's centroid, an edge's middle, a vertex's point.
fn sheet_names_by_place(s: &mut Session) -> Vec<(char, String, Vec3)> {
    let mut all: Vec<(char, String, Vec3)> = named_sheet_faces(s).into_iter().filter(|f| !f.0.is_empty()).map(|(n, _, at)| ('f', n, at)).collect();
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
    let edges = run(s, "model.edges", json!({"body": body}));
    for e in edges["edges"].as_array().into_iter().flatten() {
        let (Some(name), Some(m)) = (e["name"].as_str().filter(|n| !n.is_empty()), e["mid"].as_array()) else { continue };
        let at = Vec3::new(m[0].as_f64().unwrap_or(f64::NAN), m[1].as_f64().unwrap_or(f64::NAN), m[2].as_f64().unwrap_or(f64::NAN));
        all.push(('e', name.to_string(), at));
    }
    let state = s.model.state();
    let b = state.body(&body).unwrap();
    let points = &b.body.record().vertices;
    for (name, v) in solidcraft_doc::naming::vertex_names(b).into_iter().zip(points) {
        if !name.is_empty() {
            all.push(('v', name, Vec3::new(v.point[0], v.point[1], v.point[2])));
        }
    }
    all
}

/// #3516 (#20573 is the base flange's twin): the walls of a profile flange's holes and slots are
/// named after the curves of its profile sketch, `F<flange>:side:<curve>` (each piece of a wall
/// numbered along its curve), as a cut's are, never counted among the flange's faces
/// (`F<flange>:face:<k>`), which renumber when the part is edited. Every face is named exactly.
#[test]
fn a_profile_flanges_hole_and_slot_walls_are_named_after_their_profile_curves() {
    let mut s = Session::default();
    let (flange, curves) = holed_profile_flange(&mut s);
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let faces = named_sheet_faces(&mut s);
    let inexact: Vec<_> = faces.iter().filter(|f| !f.1 || f.0.is_empty()).collect();
    assert!(inexact.is_empty(), "named from no history: {inexact:?}");
    // The walls: the faces whose middles lie in the hole or the slot, seen from the front.
    let small = 1e-6;
    let in_hole = |p: Vec3| (p.x - 60.0).det_hypot(p.z - 25.0) < 5.0 + small;
    let in_slot = |p: Vec3| p.x > 11.0 - small && p.x < 39.0 + small && p.z > 21.0 - small && p.z < 29.0 + small;
    let walls: Vec<&(String, bool, Vec3)> = faces.iter().filter(|f| in_hole(f.2) || in_slot(f.2)).collect();
    assert!(walls.len() >= 5, "{faces:?}");
    let curve_of = |name: &str| {
        let rest = name.strip_prefix(&format!("F{flange}:side:"))?;
        Some(rest.split('#').next().unwrap_or(rest).to_string())
    };
    for (name, _, at) in &walls {
        let curve = curve_of(name);
        assert!(curve.as_ref().is_some_and(|c| curves.contains(c)), "the wall at {at:?} is `{name}`, not after a curve of {curves:?}");
    }
    // Each curve of the hole and the slot names a wall, the hole's by its circle.
    for c in &curves {
        assert!(walls.iter().any(|w| curve_of(&w.0).as_deref() == Some(c.as_str())), "no wall after `{c}`: {walls:?}");
    }
    assert!(walls.iter().filter(|w| in_hole(w.2)).all(|w| curve_of(&w.0).as_deref() == curves.first().map(String::as_str)), "{walls:?}");
}

#[cfg(feature = "solidcore")]
/// #3516: an edit upstream of a profile flange's walls renames nothing it did not make: a hole
/// added to the profile sketch, and a hole cut through the base before the flange. Every face,
/// edge and vertex the part had keeps its name, compared where each is (a face the hole cuts
/// into, where its name still names one face).
#[test]
fn a_profile_flanges_names_hold_when_holes_are_added_upstream() {
    for edit in ["profile", "base"] {
        let mut s = Session::default();
        let (flange, _) = holed_profile_flange(&mut s);
        let before = sheet_names_by_place(&mut s);
        assert!(before.iter().any(|(k, n, _)| *k == 'f' && n.starts_with(&format!("F{flange}:side:"))), "{before:?}");
        if edit == "profile" {
            run(&mut s, "sketch.edit", json!({"sketch": "Shape"}));
            run(&mut s, "sketch.circle.center", json!({"center": [85, 25], "radius": 4}));
            run(&mut s, "sketch.finish", json!({}));
        } else {
            // Before the profile's sketch and the flange.
            let at = s.doc.features.iter().position(|f| f.name == "Shape").unwrap();
            run(&mut s, "timeline.rollback", json!({"position": at}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
            run(&mut s, "sketch.circle.center", json!({"center": [50, 30], "radius": 5}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Hole", "through_all": true, "operation": "cut", "direction": "symmetric"}));
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
        }
        assert!(no_errors_or_warnings(&s), "{edit}: {:?}", s.model.results);
        let after = sheet_names_by_place(&mut s);
        assert!(after.len() > before.len(), "{edit}: the hole adds faces, edges and vertices");
        let mut renamed = Vec::new();
        for (kind, name, at) in &before {
            let now = after.iter().filter(|(k, _, p)| k == kind && p.dist(*at) < 1e-6).map(|(_, n, _)| n.as_str()).collect::<Vec<_>>();
            // A face the new hole cuts into (the flange's caps, the base's) has moved its middle:
            // it keeps its name, on one face.
            let reshaped = *kind == 'f' && now.is_empty() && after.iter().filter(|(k, n, _)| *k == 'f' && n == name).count() == 1;
            if now != [name.as_str()] && !reshaped {
                renamed.push(format!("{kind} {name} at {at:?} is now {now:?}"));
            }
        }
        assert!(renamed.is_empty(), "{edit}: {renamed:#?}");
    }
}

/// #3516: a construction plane on the straight wall of a profile flange's slot stays on that wall
/// when holes are added to the profile, one before the slot's wall among the flange's faces: the
/// wall's name is its curve's, never its place among them.
#[test]
fn a_plane_on_a_profile_flanges_slot_wall_stays_on_it_when_the_profile_gains_holes() {
    use solidcraft_doc::construct::ConstructGeom;
    let mut s = Session::default();
    let (flange, _) = holed_profile_flange(&mut s);
    // The slot's straight wall below its middle, at z = 21.
    let faces = named_sheet_faces(&mut s);
    let (name, _, at) =
        faces.iter().find(|f| (f.2.z - 21.0).abs() < 1e-6 && (f.2.x - 25.0).abs() < 1e-6).cloned().unwrap_or_else(|| panic!("{faces:?}"));
    assert!(name.starts_with(&format!("F{flange}:side:")), "{name}");
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [at.x, at.y, at.z]}, "offset": 1, "name": "On Slot"}));
    let plane = |s: &Session| {
        let state = s.model.state();
        match state.construct.iter().find(|c| c.name == "On Slot").map(|c| &c.geom) {
            Some(ConstructGeom::Plane(p)) => *p,
            other => panic!("construction plane: {other:?}"),
        }
    };
    let was = plane(&s);
    assert!((was.normal().z.abs() - 1.0).abs() < 1e-9 && ((was.origin.z - 21.0).abs() - 1.0).abs() < 1e-9, "{was:?}");
    run(&mut s, "sketch.edit", json!({"sketch": "Shape"}));
    run(&mut s, "sketch.circle.center", json!({"center": [6, 25], "radius": 3}));
    run(&mut s, "sketch.circle.center", json!({"center": [85, 25], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let now = plane(&s);
    assert!(now.origin.dist(was.origin) < 1e-9 && now.normal().dist(was.normal()) < 1e-9, "moved off the slot's wall: {was:?} -> {now:?}");
    assert!(named_sheet_faces(&mut s).iter().any(|f| f.0 == name && f.2.dist(at) < 1e-6), "`{name}` is no longer the slot's wall");
}

#[test]
fn the_rules_bend_relief_shape_changes_the_relief_beside_a_bend_end() {
    // A 160 x 30 bar with a 20 x 30 leg at its left end and a 90° flange 15 high on the bar's top
    // edge (x 20…160): the flange's bend ends beside the leg, where the rule's bend relief (2 wide,
    // 1 deep, T 2, R 1, K 0.5) is cut. Inside, the bend line is at y = 27 and the flange's far
    // edge at 27 + π + 12 in the flat, so the rectangular slot (x 18…20, from y = 26 to 2 past
    // that) takes 2 x (1 + π + 12 + 2) of the leg. An obround leaves the two corners its half
    // round misses, (2 − π/2) of area; a tear takes nothing and cuts the flat pattern instead.
    let part = |shape: &str| {
        let mut s = Session::default();
        run(
            &mut s,
            "sheet.manage_rules",
            json!({"name": "R", "thickness": 2, "k_factor": 0.5, "bend_radius": 1,
            "relief_width": 2, "relief_depth": 1, "bend_relief_shape": shape, "active": true}),
        );
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [160, 0], [160, 30], [20, 30], [20, 60], [0, 60]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"edges": [[90, 30, 2]], "height": 15, "angle": "90 deg"}));
        let flat = run(&mut s, "sheet.flat_pattern", json!({}));
        (volume(&mut s), flat)
    };
    let (square, square_flat) = part("rectangular");
    let (round, _) = part("obround");
    let (torn, flat) = part("tear");
    let pi = std::f64::consts::PI;
    let slot = 2.0 * (1.0 + pi + 12.0 + 2.0);
    assert!((round - square - (2.0 - pi / 2.0) * 2.0).abs() < 1e-6, "{round} vs {square}");
    assert!((torn - square - slot * 2.0).abs() < 1e-6, "{torn} vs {square}");
    // The tear's cut has no width, so it is a slit beside the outline rather than part of it:
    // along the bend's end at x = 20, from 1 inside the base's tangent line (y = 26) out to the
    // flange's far edge (27 + π + 12). The slot cuts the outline and leaves no slit.
    assert!(square_flat.get("slits").is_none(), "{square_flat}");
    let at = |p: &Value, x: f64, y: f64| (p[0].as_f64().unwrap_or(f64::NAN) - x).abs() < 1e-6 && (p[1].as_f64().unwrap_or(f64::NAN) - y).abs() < 1e-6;
    let far = 27.0 + pi + 12.0;
    let slits = flat["slits"].as_array().cloned().unwrap_or_default();
    assert!(slits.iter().any(|s| (at(&s[0], 20.0, 26.0) && at(&s[1], 20.0, far)) || (at(&s[1], 20.0, 26.0) && at(&s[0], 20.0, far))), "{slits:?}");
}

#[test]
fn an_edge_flanges_own_bend_relief_shape_overrides_the_rules() {
    // The bar and leg of `the_rules_bend_relief_shape_changes_the_relief_beside_a_bend_end`, the
    // rule's relief rectangular: the flange's own shape cuts what the rule with that shape would.
    let part = |rule: &str, own: Option<&str>| {
        let mut s = Session::default();
        run(
            &mut s,
            "sheet.manage_rules",
            json!({"name": "R", "thickness": 2, "k_factor": 0.5, "bend_radius": 1,
            "relief_width": 2, "relief_depth": 1, "bend_relief_shape": rule, "active": true}),
        );
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [160, 0], [160, 30], [20, 30], [20, 60], [0, 60]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        let mut p = json!({"edges": [[90, 30, 2]], "height": 15, "angle": "90 deg"});
        if let Some(shape) = own {
            p["bend_relief_shape"] = json!(shape);
        }
        run(&mut s, "sheet.flange", p);
        let saved = s.doc.features.last().map(|f| serde_json::to_value(&f.kind).unwrap()).unwrap();
        (volume(&mut s), saved)
    };
    for shape in ["obround", "tear"] {
        let (by_rule, _) = part(shape, None);
        let (own, saved) = part("rectangular", Some(shape));
        assert!((own - by_rule).abs() < 1e-6, "{shape}: {own} vs {by_rule}");
        assert_eq!(saved["bend_relief_shape"], shape);
    }
    // The flange's rectangular wins over the rule's obround, and none follows the rule (and is
    // not saved).
    let (square, _) = part("rectangular", None);
    assert!((part("obround", Some("Rectangular")).0 - square).abs() < 1e-6);
    assert!(part("rectangular", None).1.get("bend_relief_shape").is_none());
}

#[test]
fn a_flanges_bend_relief_shape_is_refused_on_a_base_flange_or_when_unknown() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 30], [0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("sheet.flange", &json!({"sketch": "Base", "bend_relief_shape": "obround"})).unwrap_err().to_string();
    assert!(err.contains("bend_relief_shape"), "{err}");
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let err = s.execute("sheet.flange", &json!({"edges": [[30, 30, 2]], "height": 15, "bend_relief_shape": "round"})).unwrap_err().to_string();
    assert!(err.contains("rectangular, obround or tear"), "{err}");
}

/// Lips folded up along the four edges of a window in a sheet, each line from corner relief to
/// corner relief: only the strip between the line and the window folds, the frame round it
/// stays, and each fold after the first finds the base where it was.
#[test]
fn lips_fold_up_round_a_window_between_its_corner_reliefs() {
    let (t, r, k) = (2.5, 2.5, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 160]}));
    // The window 80 x 80, a 13 x 13 relief at each corner reaching 1 into it.
    let window = [
        [48, 28],
        [61, 28],
        [61, 40],
        [139, 40],
        [139, 28],
        [152, 28],
        [152, 41],
        [140, 41],
        [140, 119],
        [152, 119],
        [152, 132],
        [139, 132],
        [139, 120],
        [61, 120],
        [61, 132],
        [48, 132],
        [48, 119],
        [60, 119],
        [60, 41],
        [48, 41],
        [48, 28],
    ];
    run(&mut s, "sketch.line", json!({"points": window}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Frame", "profiles": [{"point": [10, 10]}]}));
    let blank = (200.0 * 160.0 - (80.0 * 80.0 + 4.0 * 168.0)) * t;
    assert!(rel(volume(&mut s), blank) < 1e-9, "{} vs {blank}", volume(&mut s));
    for line in [[[50, 32], [50, 128]], [[150, 32], [150, 128]], [[52, 30], [148, 30]], [[52, 130], [148, 130]]] {
        let ends = json!([[line[0][0], line[0][1], t], [line[1][0], line[1][1], t]]);
        run(&mut s, "sheet.fold", json!({"points": ends, "angle": 90, "position": "start", "fixed": [10, 80, t]}));
    }
    // Four bends 78 long; each lip a 10 strip, its leg 10 - BA above the bend.
    let f = flat(&mut s);
    assert_eq!(f["bends"].as_array().map(Vec::len), Some(4), "{f}");
    let want = blank + 4.0 * 78.0 * t * (FRAC_PI_2 * (r + t / 2.0) - ba);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    let b = bbox(&mut s);
    let at = |k: &str, i: usize| b[k][i].as_f64().unwrap_or(f64::NAN);
    assert!(at("min", 0).abs() < 1e-6 && (at("max", 0) - 200.0).abs() < 1e-6 && (at("max", 1) - 160.0).abs() < 1e-6, "{b}");
    assert!((at("max", 2) - (t + r + 10.0 - ba)).abs() < 1e-6, "{b}");
    run(&mut s, "sheet.unfold", json!({}));
    assert!(rel(volume(&mut s), blank) < 1e-6, "{} vs {blank}", volume(&mut s));
}

/// A slot lip's vacated material stays absent when a later fold carries the lip along.
#[test]
fn a_fold_carries_a_slot_lip_without_filling_its_root() {
    for tabs in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 1, "bend_radius": 1, "k_factor": 0.5, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        if tabs {
            run(
                &mut s,
                "sketch.line",
                json!({"points": [[0, 0], [100, 0], [100, 60], [0, 60], [0, 50], [90, 50], [90, 45], [0, 45]], "closed": true}),
            );
            run(
                &mut s,
                "sketch.line",
                json!({"points": [[20, 10], [70, 10], [70, 11], [21, 11], [21, 43], [70, 43], [70, 44], [20, 44]], "closed": true}),
            );
        } else {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        }
        run(
            &mut s,
            "sketch.line",
            json!({"points": [[30, 20], [40, 20], [40, 21], [31, 21], [31, 39], [40, 39], [40, 40], [30, 40]], "closed": true}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Blank", "profiles": [{"point": [5, 5]}]}));
        let before = flat(&mut s);
        // The 100 × 60 sheet less a C slot: 10 × 20 minus its 9 × 18 tongue, 1 mm thick.
        // The nested case also removes a 90 × 5 notch and a 50 × 34 - 49 × 32 C slot.
        let want = 6000.0 - (200.0 - 162.0) - if tabs { 450.0 + 132.0 } else { 0.0 };
        assert!((volume(&mut s) - want).abs() < 1e-6);
        run(&mut s, "sheet.fold", json!({"points": [[37, 20, 1], [37, 40, 1]], "fixed": [10, 30, 1]}));
        if tabs {
            run(&mut s, "sheet.fold", json!({"points": [[60, 10, 1], [60, 44, 1]], "fixed": [90, 30, 1]}));
        }
        let x = if tabs { 85 } else { 70 };
        run(&mut s, "sheet.fold", json!({"points": [[x, 0, 1], [x, 60, 1]], "fixed": [90, 30, 1]}));
        assert_eq!(s.model.state().bodies.len(), 1);
        let body = &s.model.state().bodies[0].body;
        assert!(body.validity().is_empty() && body.shell_count() == 1, "{:?}", body.validity());
        assert!(rel(volume(&mut s), want) < 1e-5);
        let after = flat(&mut s);
        assert_eq!(after["bends"].as_array().map(Vec::len), Some(if tabs { 4 } else { 2 }));
        for key in ["outline", "cutouts"] {
            assert_eq!(flat_points(&after[key], 1.0), flat_points(&before[key], 1.0), "{key}: {after}");
        }
        assert!((flat_area(&after) - want).abs() < 1e-6);
    }
}

/// #23209: a fold builds when the outline has a vertex, in line with its neighbours, a hair
/// beside the bend zone's edge, as it does with the vertex on that edge or left out, and folds
/// the same part. Blank 200 x 100, t 2, r 3, K 0.44, folded 90° at y 30 (centerline): the zone's
/// lower edge is at y 26.952655126018.
#[test]
fn a_fold_builds_with_an_outline_vertex_a_hair_beside_the_zone_edge() {
    let edge = 26.952655126018;
    let folded = |vertex: Option<f64>| {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Rule", "active": true, "thickness": "2 mm", "bend_radius": "3 mm", "k_factor": 0.44}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let mut points = vec![json!([0, 0]), json!([200, 0]), json!([200, 100]), json!([0, 100])];
        if let Some(d) = vertex {
            points.insert(2, json!([200, edge + d]));
        }
        let lines: Vec<String> = (1..=points.len()).map(|i| format!("l{i}")).collect();
        run(&mut s, "sketch.line", json!({"closed": true, "points": points}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": lines}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "S", "rule": "Rule", "name": "Base"}));
        run(
            &mut s,
            "sheet.fold",
            json!({"points": [[0, 30, 0], [200, 30, 0]], "angle": "90 deg", "position": "centerline", "fixed": [100, 10, 0], "name": "Fold"}),
        );
        volume(&mut s)
    };
    let plain = folded(None);
    assert!(plain > 40_000.0 + 1.0, "{plain}");
    for d in [0.0, 2e-7, -2e-7, -1e-6, 1e-4] {
        let v = folded(Some(d));
        assert!(rel(v, plain) < 1e-9, "vertex {d:e} beside the zone's edge: volume {v}, {plain} without it");
    }
}

/// Our .063 rule (T 1.6002, R 0.889, K 0.48) on a 100 × 60 base, a 90° flange 17.5962 high on the
/// edge y = 0 (a 15.107 leg).
fn a063_flange(s: &mut Session, position: &str, ends: [f64; 4]) -> Result<Value, String> {
    a063_flanges(s, json!([[50, 0, 1.6002]]), position, ends)
}

/// [`a063_flange`] on the base's `edges`, one feature.
fn a063_flanges(s: &mut Session, edges: Value, position: &str, ends: [f64; 4]) -> Result<Value, String> {
    run(
        s,
        "sheet.manage_rules",
        json!({"name": "A063", "thickness": "1.6002 mm", "k_factor": 0.48, "bend_radius": "0.889 mm", "relief_width": "0.8 mm", "relief_depth": "1 mm", "active": true}),
    );
    base(s, 100.0, 60.0);
    let mut p = json!({"edges": edges, "height": "17.5962 mm", "position": position});
    for (key, v) in ["start_setback", "end_setback", "start_extension", "end_extension"].iter().zip(ends) {
        if v != 0.0 {
            p[*key] = json!(format!("{v} mm"));
        }
    }
    s.execute("sheet.flange", &p).map_err(|e| e.to_string())
}

#[test]
fn edge_flange_set_backs_and_extensions_match_freecad() {
    // FreeCAD's SMBendWall (gap1, gap2, extend1, extend2 on the same part, run as a separate
    // program): the volume, the least and greatest x and the flat's area.
    let cases: [(&str, [f64; 4], f64, (f64, f64), f64); 10] = [
        ("outside", [0.0; 4], 12443.192, (0.0, 100.0), 7770.996),
        ("outside", [0.5, 0.5, 0.0, 0.0], 12414.772, (0.0, 100.0), 7753.286),
        ("outside", [0.0, 0.0, 2.4892, 2.4892], 12563.541, (-2.4892, 102.4892), 7846.205),
        ("outside", [0.0, 0.0, 4.0, 0.0], 12539.889, (-4.0, 100.0), 7831.424),
        ("outside", [1.0, 0.0, 3.0, 0.0], 12487.295, (-2.0, 100.0), 7798.607),
        ("inside", [2.0, 2.0, 0.0, 0.0], 11938.19, (0.0, 100.0), 7455.61),
        ("inside", [0.0, 0.0, 2.4892, 2.4892], 12165.219, (-2.4892, 102.4892), 7597.285),
        // Set-backs narrower than the 0.8 relief: the plate beside each is cut back to the
        // bend's tangent line, nothing of it left against the bend's end.
        ("inside", [0.2, 0.2, 0.0, 0.0], 12033.503, (0.0, 100.0), 7514.992),
        ("inside", [0.5, 0.5, 0.0, 0.0], 12016.451, (0.0, 100.0), 7504.366),
        ("inside", [0.2, 0.2, 0.2, 0.2], 12043.172, (0.0, 100.0), 7521.035),
    ];
    for (position, ends, vol, (x0, x1), area) in cases {
        let what = format!("{position} {ends:?}");
        let mut s = Session::default();
        a063_flange(&mut s, position, ends).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!((volume(&mut s) - vol).abs() < 1e-3, "{what}: volume {} want {vol}", volume(&mut s));
        let b = bbox(&mut s);
        let (lo, hi) = (b["min"][0].as_f64().unwrap_or(f64::NAN), b["max"][0].as_f64().unwrap_or(f64::NAN));
        assert!((lo - x0).abs() < 1e-6 && (hi - x1).abs() < 1e-6, "{what}: x {lo}..{hi} want {x0}..{x1}");
        let got = flat_area(&flat(&mut s));
        assert!((got - area).abs() < 1e-3, "{what}: flat area {got} want {area}");
    }
}

#[test]
fn an_extension_adds_only_its_strip_of_flat_leg_and_a_set_back_shortens_the_bend() {
    let (t, leg) = (1.6002, 15.107);
    let mut plain = Session::default();
    a063_flange(&mut plain, "inside", [0.0; 4]).unwrap_or_default();
    let (v0, a0) = (volume(&mut plain), flat_area(&flat(&mut plain)));
    for e in [0.5, 3.0] {
        let mut s = Session::default();
        a063_flange(&mut s, "inside", [0.0, 0.0, e, 0.0]).unwrap_or_default();
        assert!((flat_area(&flat(&mut s)) - (a0 + e * leg)).abs() < 1e-6, "extension {e}");
        assert!(rel(volume(&mut s), v0 + e * leg * t) < 1e-9, "extension {e}");
    }
    let mut gap = Session::default();
    a063_flange(&mut gap, "inside", [0.0, 3.0, 0.0, 0.0]).unwrap_or_default();
    let bends = flat(&mut gap)["bends"].clone();
    let length = bends[0]["length_mm"].as_f64().or_else(|| bends[0]["length"].as_f64()).unwrap_or(f64::NAN);
    assert!((length - 97.0).abs() < 1e-6, "the bend stops 3 mm short: {bends}");
    let saved = serde_json::to_value(gap.doc.features.last().map(|f| f.kind.clone())).unwrap_or_default();
    assert_eq!(saved["end_setback"], "3 mm");
    assert!(saved.get("start_setback").is_none() && saved.get("start_extension").is_none(), "{saved}");
}

#[test]
fn a_flange_round_three_edges_takes_its_ends_at_its_free_ends_only() {
    // A U of walls on the base's edges y = 0, x = 0 and x = 100, inside, the corners at y = 0
    // mitred. FreeCAD's SMBendWall on the same edges: a 0.5 gap at each end takes 28.420 off,
    // as on the one edge, the corners left as they are.
    let (t, leg) = (1.6002, 15.107);
    let u = || json!([[50, 0, 1.6002], [0, 30, 1.6002], [100, 30, 1.6002]]);
    let built = |ends: [f64; 4]| {
        let mut s = Session::default();
        a063_flanges(&mut s, u(), "inside", ends).unwrap_or_else(|e| panic!("{ends:?}: {e}"));
        s
    };
    let corner = [[0.25, 0.25, 0.8], [0.8, 0.8, 10.0], [0.1, 1.0, 0.8], [1.0, 0.1, 0.8], [99.75, 0.25, 0.8], [99.2, 0.8, 10.0]];
    let at = |s: &Session| corner.map(|p| contains(s, p));
    let mut plain = built([0.0; 4]);
    let (v0, c0) = (volume(&mut plain), at(&plain));
    let mut gap = built([0.5, 0.5, 0.0, 0.0]);
    assert!((volume(&mut gap) - (v0 - 28.42)).abs() < 1e-3, "set-back: {} from {v0}", volume(&mut gap));
    assert_eq!(at(&gap), c0, "the corners stay as they are");
    // Beside each free end the base is cut back to the bend's tangent line (x 2.4892 in).
    assert!(!contains(&gap, [1.0, 59.75, 0.8]) && !contains(&gap, [99.0, 59.75, 0.8]) && contains(&gap, [3.0, 59.75, 0.8]));
    let ext = 2.0 * 0.5 * leg * t;
    let mut run_on = built([0.0, 0.0, 0.5, 0.5]);
    assert!(rel(volume(&mut run_on), v0 + ext) < 1e-9, "extension: {} from {v0}", volume(&mut run_on));
    assert_eq!(at(&run_on), c0, "the corners stay as they are");
    assert!(contains(&run_on, [0.8, 60.25, 10.0]) && contains(&run_on, [99.2, 60.25, 10.0]));
    // The same set-back and extension at each end builds, the two adding up.
    let mut both = built([0.2, 0.2, 0.2, 0.2]);
    let mut gap = built([0.2, 0.2, 0.0, 0.0]);
    let less = volume(&mut gap) - v0;
    let ext = 2.0 * 0.2 * leg * t;
    assert!((volume(&mut both) - (v0 + less + ext)).abs() < 1e-6, "both: {} from {v0}", volume(&mut both));
}

#[test]
fn a_set_back_beside_a_wall_counts_from_the_end_of_the_flat_edge() {
    // FreeCAD's SMBendWall, a wall on the plate's y = 0 edge, then one with 0.5 mm gaps on its
    // x = 0 edge: the second wall from y 0.5 to 59.5, nothing closed against the first, and the
    // part's volume.
    let mut s = Session::default();
    a063_flange(&mut s, "outside", [0.0; 4]).unwrap_or_else(|e| panic!("{e}"));
    let p = json!({"edges": [[0, 30, 1.6002]], "height": "17.5962 mm", "position": "outside", "start_setback": "0.5 mm", "end_setback": "0.5 mm"});
    s.execute("sheet.flange", &p).unwrap_or_else(|e| panic!("{e}"));
    assert!((volume(&mut s) - 14119.968).abs() < 1e-3, "volume {}", volume(&mut s));
    let points = json!([[-1.2, 0.45, 10], [-1.2, 0.55, 10], [-1.2, 59.45, 10], [-1.2, 59.55, 10], [0.05, -1.7, 10]]);
    let got = s.execute("inspect.classify_points", &json!({"body": "Body1", "points": points})).unwrap_or_default();
    let classes: Vec<&str> = got["results"].as_array().into_iter().flatten().filter_map(|r| r["class"].as_str()).collect();
    assert_eq!(classes, ["outside", "inside", "inside", "outside", "inside"], "{got}");
}

/// A negative set-back or extension is refused on a feature whose edges all meet at their ends,
/// where none of them is used, as on one edge: it stays on the feature, and an edge it is later
/// used on would take it.
#[test]
fn a_negative_set_back_is_refused_where_every_end_meets_another_edge() {
    let ring = json!([[50, 0, 1.6002], [100, 30, 1.6002], [50, 60, 1.6002], [0, 30, 1.6002]]);
    let mut s = Session::default();
    assert!(a063_flanges(&mut s, ring.clone(), "inside", [0.0; 4]).is_ok());
    for ends in [[-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, -1.0]] {
        let mut s = Session::default();
        let error = a063_flanges(&mut s, ring.clone(), "inside", ends).unwrap_err();
        assert!(error.contains("zero or more"), "{ends:?}: {error}");
    }
}

#[test]
fn flange_set_backs_follow_parameters_and_bad_ones_are_refused() {
    let mut s = Session::default();
    a063_flange(&mut s, "outside", [0.0, 0.0, 2.4892, 2.4892]).unwrap_or_default();
    let width = |s: &mut Session| {
        let b = bbox(s);
        b["max"][0].as_f64().unwrap_or(f64::NAN) - b["min"][0].as_f64().unwrap_or(f64::NAN)
    };
    assert!((width(&mut s) - 104.9784).abs() < 1e-6);
    let names = s.doc.features.last().map(|f| f.param_names.clone()).unwrap_or_default();
    assert_eq!(names.len(), 4, "{names:?}");
    for name in names.iter().skip(2) {
        run(&mut s, "parameters.change", json!({"name": name, "expression": "1 mm"}));
    }
    assert!((width(&mut s) - 102.0).abs() < 1e-6, "{}", width(&mut s));
    let features = s.doc.features.len();
    for (p, why) in [
        (json!({"edges": [[50, 60, 1.6002]], "height": 20, "start_setback": "-1 mm"}), "zero or more"),
        (json!({"edges": [[50, 60, 1.6002]], "height": 20, "end_extension": "-1 mm"}), "zero or more"),
        (json!({"edges": [[50, 60, 1.6002]], "height": 20, "start_setback": "60 mm", "end_setback": "40 mm"}), "no length"),
        (json!({"edges": [[50, 60, 1.6002]], "height": 20, "start_setback": "banana"}), "start_setback"),
        (json!({"type": "base", "sketch": "Base", "start_setback": "5 mm"}), "only for edge flanges"),
    ] {
        let error = s.execute("sheet.flange", &p).unwrap_err().to_string();
        assert!(error.contains(why), "{p}: {error}");
        assert_eq!(s.doc.features.len(), features, "{p}");
    }
}

/// A 100 x 60 plate drawn with `hole` (a closed polyline, or a circle by center and radius) near its
/// edge along y 0, and a 26 mm flange set inside on that edge (2 mm sheet, R 2, K 0.44). The bend's
/// axis lies R + T = 4 inside both surfaces, at y 4, z −2: the plate's surface (its top) meets the
/// bend at its tangent line, y 4, and the sharp runs along the edge, y 0.
fn plate_with_hole_by_a_flange(s: &mut Session, hole: Value) {
    run(s, "sheet.manage_rules", json!({"name": "T", "thickness": "2 mm", "active": true, "bend_radius": "2 mm", "k_factor": 0.44}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, 60], [0, 60]], "closed": true}));
    match hole.get("center") {
        Some(_) => run(s, "sketch.circle.center", hole),
        None => run(s, "sketch.line", hole),
    };
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"type": "base", "sketch": "Base", "profiles": [{"point": [10, 30]}]}));
    run(s, "sheet.flange", json!({"type": "edge", "height": 26, "angle": 90, "position": "inside", "edges": [[30, 0, 0]]}));
}

/// The point `rho` from the bend's axis (y 4, z −2) on the ray `deg` degrees round from the plate
/// toward the flange, `x` along the bend.
fn on_the_bend(x: f64, deg: f64, rho: f64) -> solidcraft_kernel::api::Vec3 {
    let phi = deg.to_radians();
    solidcraft_kernel::api::Vec3::new(x, 4.0 - rho * phi.det_sin(), -2.0 + rho * phi.det_cos())
}

/// A slot drawn through the plate where the flange's bend runs (x 50 to 56, from y 10 down to y 1,
/// past the bend's tangent line at y 4) runs on into the bend, square through the sheet: the
/// plate's surface holds it up to 3 past the tangent line, which the ray atan(3/4) = 36.87° round
/// the bend meets, so the bend is cut through on every ray short of that, at every depth, and
/// whole past it. Before, the bend kept its material there and the slot stopped at the tangent
/// line.
#[test]
fn a_slot_drawn_where_a_flanges_bend_runs_is_cut_on_through_the_bend() {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    let mut s = Session::default();
    plate_with_hole_by_a_flange(&mut s, json!({"points": [[50, 1], [56, 1], [56, 10], [50, 10]], "closed": true}));
    let body = &s.model.state().bodies[0].body;
    let at = |p: solidcraft_kernel::api::Vec3| body.classify_point(p).unwrap();
    // Through the plate, and beside it.
    assert_eq!((at(solidcraft_kernel::api::Vec3::new(53.0, 6.0, 1.0)), at(solidcraft_kernel::api::Vec3::new(48.0, 6.0, 1.0))), (Outside, Inside));
    for rho in [2.1, 3.0, 3.9] {
        assert_eq!(
            (at(on_the_bend(53.0, 20.0, rho)), at(on_the_bend(53.0, 36.0, rho)), at(on_the_bend(53.0, 38.0, rho)), at(on_the_bend(48.0, 20.0, rho))),
            (Outside, Outside, Inside, Inside),
            "{rho} from the bend's axis"
        );
    }
}

/// A round hole drawn through the plate where the flange's bend runs (Ø4 at (60, 3)) runs on into
/// the bend square through the sheet, as the plate's surface holds it: the ray atan(1/2) = 26.57°
/// round the bend meets the plate's surface 2 past the tangent line (y 2), where the circle is
/// 2√3/2 = 1.732 either side of x 60. So on that ray, at every depth, the bend is cut through
/// within 1.70 of x 60 and whole 1.76 from it.
#[test]
fn a_round_hole_drawn_where_a_flanges_bend_runs_is_cut_on_through_the_bend() {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    let mut s = Session::default();
    plate_with_hole_by_a_flange(&mut s, json!({"center": [60, 3], "radius": 2}));
    let body = &s.model.state().bodies[0].body;
    let at = |p: solidcraft_kernel::api::Vec3| body.classify_point(p).unwrap();
    assert_eq!(at(solidcraft_kernel::api::Vec3::new(60.0, 4.5, 1.0)), Outside);
    let deg = 0.5f64.det_atan().to_degrees();
    for rho in [2.1, 3.0, 3.9] {
        assert_eq!(
            (at(on_the_bend(58.3, deg, rho)), at(on_the_bend(61.7, deg, rho)), at(on_the_bend(58.24, deg, rho)), at(on_the_bend(61.76, deg, rho))),
            (Outside, Outside, Inside, Inside),
            "{rho} from the bend's axis"
        );
        // Its deepest point is 3 past the tangent line, on the ray 36.87° round.
        assert_eq!((at(on_the_bend(60.0, 36.0, rho)), at(on_the_bend(60.0, 38.0, rho))), (Outside, Inside), "{rho} from the bend's axis");
    }
}

/// A 100 x 60 x 2 flange (K = 0.5) with a 70 high edge flange folded sharply, unfolded, and a Ø10
/// hole cut in the flat beside the bend. The bend's sharp lies R tan(angle/2) past its tangent
/// line, farther than the bend is wide, (R + 1) angle: at 150° and R 4, 14.93 against 13.09; at
/// R 10, 37.32 against 28.80; at 165° and R 4, 30.38 against 14.40. So each panel's chart reaches
/// under the bend onto the other's flat material, and a hole there is not that panel's: the flat,
/// and the sheet folded again, lose the hole's area times the thickness, π 5² 2 = 50π, and nothing
/// in the bend. The base's flat ends at x 100, the flange's starts the bend's width past it. A
/// hole centred at x 98 does run into the bend: with the neutral surface midway (K = 0.5) the
/// bend's material weighs as it does flat, so it too takes 50π.
#[test]
fn a_hole_beside_a_sharply_folded_bend_cuts_no_slit_in_it() {
    let hole = PI * 25.0 * 2.0;
    for (radius, degrees, gap) in [(4.0, 150.0_f64, 1.0), (10.0, 150.0, 4.0), (4.0, 165.0, 4.0)] {
        let width = (radius + 1.0) * degrees.to_radians();
        for x in [100.0 - gap - 5.0, 100.0 + width + gap + 5.0, 98.0] {
            let case = format!("R {radius}, {degrees}°, hole at x {x}");
            let mut s = Session::default();
            run(&mut s, "sheet.manage_rules", json!({"name": "r", "thickness": 2, "k_factor": 0.5, "bend_radius": radius, "active": true}));
            base(&mut s, 100.0, 60.0);
            run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 70, "angle": format!("{degrees} deg"), "position": "outside"}));
            let folded = exact_volume(&s);
            run(&mut s, "sheet.unfold", json!({}));
            let flat = exact_volume(&s);
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "base": [x, 30, -10], "axis": "Z", "operation": "cut"}));
            let cut = exact_volume(&s);
            assert!((flat - cut - hole).abs() < 0.01, "{case}: the flat lost {}", flat - cut);
            run(&mut s, "sheet.refold", json!({}));
            let refolded = exact_volume(&s);
            assert!((folded - refolded - hole).abs() < 0.01, "{case}: folded again it lost {}", folded - refolded);
        }
    }
}

/// The 100 x 60 x 2 flange (R 4, K = 0.5) with a 60 high edge flange folded 150°, unfolded. The
/// bend is (4 + 1) · 150° = 13.09 wide in the flat from x 100, its middle at x 106.545. A cut
/// there lies on the bend alone, on neither panel, and is not another panel's (#37412): a Ø10
/// recess 1 deep takes π 5² 1 = 25π, and a hole flared from Ø6 to Ø10 is refused, a countersink
/// having no place in a bend.
#[test]
fn a_recess_or_flared_hole_wholly_inside_a_sharp_bend_is_read_as_the_bends() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "r", "thickness": 2, "k_factor": 0.5, "bend_radius": 4, "active": true}));
    base(&mut s, 100.0, 60.0);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 2]], "height": 60, "angle": "150 deg", "position": "outside"}));
    run(&mut s, "sheet.unfold", json!({}));
    let flat = exact_volume(&s);
    let middle = 100.0 + 5.0 * 150.0_f64.to_radians() / 2.0;

    let flare = json!({"radius": 3, "top_radius": 5, "height": 2, "base": [middle, 30, 0], "operation": "cut"});
    let error = s.execute("solid.cone", &flare).unwrap_err().to_string();
    assert!(error.contains("a countersink reaches into a bend zone"), "{error}");
    assert!((exact_volume(&s) - flat).abs() < 0.01, "refused, yet {} became {}", flat, exact_volume(&s));

    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "base": [middle, 30, 1], "axis": "Z", "operation": "cut"}));
    let taken = flat - exact_volume(&s);
    assert!((taken - PI * 25.0).abs() < 0.01, "the recess took {taken}");
}

/// `sheet-hole-beside-sharp-bend-0.70.0.sc` is the 100 x 60 x 2 flange (R 4, K = 0.5) with a 70
/// high edge flange folded 150°, unfolded, a Ø10 hole cut at (94, 30), saved with its model by the
/// 0.70.0 release, which also cut a slit in the bend: the file holds 19126.089 mm³. Without the
/// slit the flat is the base, and the 120 area of each unit of length of the 60 wide strip past
/// it: the bend's 5 · 150° on the neutral surface and the flange less its outside setback
/// (R + t) tan 75° = 6 (2 + √3); less the hole's π 5² 2 = 50π: 19126.637 mm³. 0.70.0 numbered
/// Unfold's results as the file has them, or this build numbers them anew; either way the body
/// came out differently, so the saved one is kept and said, and Undo shows the one without the
/// slit.
#[test]
#[allow(clippy::disallowed_methods, reason = "the expected volume, by hand")]
fn a_hole_beside_a_sharp_bend_saved_by_0_70_0_says_it_came_out_differently() {
    use std::io::{Read as _, Write as _};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hole-beside-sharp-bend.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-hole-beside-sharp-bend-0.70.0.sc")).unwrap();
    // The same file with each feature's result tag at this build's numbers.
    let retagged = dir.path().join("retagged.sc");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&retagged).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut cache: Value = serde_json::from_slice(&data).unwrap();
            for feature in cache["model"]["features"].as_array_mut().unwrap() {
                for (family, number) in feature["results"].as_object_mut().unwrap() {
                    let family = solidcraft_kernel::result_versions::Family::named(family).unwrap();
                    *number = json!(solidcraft_kernel::result_versions::version(family));
                }
            }
            data = serde_json::to_vec(&cache).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or_default();
    let saved = 19126.089;
    let strip = 5.0 * 150.0_f64.to_radians() + 70.0 - 6.0 * (2.0 + 3.0f64.sqrt());
    let whole = 100.0 * 60.0 * 2.0 + 60.0 * 2.0 * strip - PI * 25.0 * 2.0;
    for file in [path, retagged] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        assert_eq!(s.model.recomputed, 0, "{file:?} shown as saved at once");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{file:?}: {said:?}");
        assert!((volume(&mut s) - saved).abs() < 0.01, "{file:?} kept as saved: {}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - whole).abs() < 0.01, "{file:?} rebuilt without the slit: {}", volume(&mut s));
    }
}

/// `sheet-slot-under-bend-0.66.0.sc` is the slot above, saved with its model by the 0.66.0
/// release, before a hole drawn where a bend runs was cut on through it: 16470.478 mm³, the bend
/// whole under the slot. Cut on, the bend loses the 6 mm wide wedge between radii 2 and 4 short of
/// the ray atan(3/4), 6 · atan(3/4)/2 · (4² − 2²) = 23.166 mm³. A window shows the saved model at
/// once and rebuilds it beside the window, keeping each feature's saved result while its kernel
/// result numbers are this build's and its fingerprint matches. 0.66.0's numbers are older, so its
/// sheet is rebuilt; the same file with its results numbered as this build numbers them (a build
/// after 0.66.0 and before the slot was cut on) is rebuilt only by the sheet kinds'
/// `"sheet-cut-under-bend-20684"` salt. Either way the body came out differently, so the saved one
/// is kept and said; Undo shows the cut bend.
#[test]
fn a_slot_under_a_bend_saved_by_0_66_0_says_it_came_out_differently() {
    use std::io::{Read as _, Write as _};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slot-under-bend.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-slot-under-bend-0.66.0.sc")).unwrap();
    // The same file with each feature's result tag at this build's numbers.
    let retagged = dir.path().join("retagged.sc");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&retagged).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut cache: Value = serde_json::from_slice(&data).unwrap();
            for feature in cache["model"]["features"].as_array_mut().unwrap() {
                for (family, number) in feature["results"].as_object_mut().unwrap() {
                    let family = solidcraft_kernel::result_versions::Family::named(family).unwrap();
                    *number = json!(solidcraft_kernel::result_versions::version(family));
                }
            }
            data = serde_json::to_vec(&cache).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or_default();
    let saved = 16470.478;
    let cut = 6.0 * 0.75f64.det_atan() / 2.0 * (4.0 * 4.0 - 2.0 * 2.0);
    for file in [path, retagged] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        assert_eq!(s.model.recomputed, 0, "{file:?} shown as saved at once");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{file:?}: {said:?}");
        assert!((volume(&mut s) - saved).abs() < 0.01, "{file:?} kept as saved: {}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - (saved - cut)).abs() < 0.01, "{file:?} rebuilt, the bend cut under the slot: {}", volume(&mut s));
    }
}

/// `sheet.flat_pattern` reports the blank's own length × width (`blank_size_mm`), the
/// counter-clockwise turn (`blank_angle_deg`, kept to 0.01°) that brings its length horizontal,
/// and how its axes were chosen (`blank_axes`: `"bends"` or `"min_area"`), while keeping
/// `flat_size_mm` as the axis-aligned bounding box (#25204).
#[test]
fn flat_pattern_reports_blank_size_angle_and_axes() {
    // 1. The 120 × 20 mm blank tilted at 30° from #23254 / #25204.
    let rad = 30.0_f64.to_radians();
    let (c, sn) = (rad.det_cos(), rad.det_sin());
    let p0 = [0.0, 0.0];
    let p1 = [120.0 * c, 120.0 * sn];
    let p2 = [120.0 * c - 20.0 * sn, 120.0 * sn + 20.0 * c];
    let p3 = [-20.0 * sn, 20.0 * c];

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Strip"}));
    run(&mut s, "sketch.line", json!({"points": [p0, p1, p2, p3, p0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Strip"}));

    let f = flat(&mut s);
    let t = f["thickness"].as_f64().unwrap();
    let want_box_x = 120.0 * c + 20.0 * sn; // 113.923048...
    let want_box_y = 120.0 * sn + 20.0 * c; // 77.320508...
    assert!((f["flat_size_mm"][0].as_f64().unwrap() - want_box_x).abs() < 1e-6, "{f}");
    assert!((f["flat_size_mm"][1].as_f64().unwrap() - want_box_y).abs() < 1e-6, "{f}");
    assert!((f["flat_size_mm"][2].as_f64().unwrap() - t).abs() < 1e-9, "{f}");
    assert!((f["blank_size_mm"][0].as_f64().unwrap() - 120.0).abs() < 1e-6, "{f}");
    assert!((f["blank_size_mm"][1].as_f64().unwrap() - 20.0).abs() < 1e-6, "{f}");
    assert_eq!(f["blank_angle_deg"].as_f64().unwrap(), 330.0, "{f}");
    assert_eq!(f["blank_axes"], "min_area", "{f}");

    // Summary mode reports the exact same blank fields.
    let summary = run(&mut s, "sheet.flat_pattern", json!({"summary": true}));
    for key in ["flat_size_mm", "blank_size_mm", "blank_angle_deg", "blank_axes"] {
        assert_eq!(summary[key], f[key], "{key}");
    }

    // 2. Add a 90° flange on the short end of that 30° strip: blank_axes switches to "bends",
    // keeping blank_angle_deg == 330° and blank width == 20 mm.
    let mid_end = [0.5 * (p1[0] + p2[0]), 0.5 * (p1[1] + p2[1]), t];
    run(&mut s, "sheet.flange", json!({"edges": [mid_end], "height": "30 mm", "angle": "90 deg"}));
    let bent = flat(&mut s);
    let allowance = bent["bends"][0]["allowance"].as_f64().unwrap();
    assert_eq!(bent["blank_axes"], "bends", "{bent}");
    assert_eq!(bent["blank_angle_deg"].as_f64().unwrap(), 330.0, "{bent}");
    assert!((bent["blank_size_mm"][1].as_f64().unwrap() - 20.0).abs() < 1e-6, "{bent}");
    // With inside/outside flange length, the developed blank length is strictly larger than 120 mm
    // and strictly smaller than the inflated axis-aligned box area.
    let blank_len = bent["blank_size_mm"][0].as_f64().unwrap();
    let box_area = bent["flat_size_mm"][0].as_f64().unwrap() * bent["flat_size_mm"][1].as_f64().unwrap();
    assert!(blank_len > 120.0 + allowance * 0.5, "{bent}");
    assert!(blank_len * 20.0 < box_area * 0.5, "oriented blank area should be far smaller than tilted bbox: {bent}");

    // 3. Axis-aligned vertical strip (40 × 100): length = 100, width = 40, turn = 90°.
    let mut vert = Session::default();
    run(&mut vert, "sketch.create", json!({"plane": "XY", "name": "Vert"}));
    run(&mut vert, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 100]}));
    run(&mut vert, "sketch.finish", json!({}));
    run(&mut vert, "sheet.flange", json!({"type": "base", "sketch": "Vert"}));
    let fv = flat(&mut vert);
    assert!((fv["blank_size_mm"][0].as_f64().unwrap() - 100.0).abs() < 1e-6, "{fv}");
    assert!((fv["blank_size_mm"][1].as_f64().unwrap() - 40.0).abs() < 1e-6, "{fv}");
    assert_eq!(fv["blank_angle_deg"].as_f64().unwrap(), 90.0, "{fv}");
    assert_eq!(fv["blank_axes"], "min_area", "{fv}");

    // 4. Circular blank (radius 25 mm): exact diameter 50 × 50 at 0°.
    let mut disc = Session::default();
    run(&mut disc, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(&mut disc, "sketch.circle.center", json!({"center": [0, 0], "radius": 25}));
    run(&mut disc, "sketch.finish", json!({}));
    run(&mut disc, "sheet.flange", json!({"type": "base", "sketch": "Disc"}));
    let fd = flat(&mut disc);
    assert!((fd["blank_size_mm"][0].as_f64().unwrap() - 50.0).abs() < 1e-6, "{fd}");
    assert!((fd["blank_size_mm"][1].as_f64().unwrap() - 50.0).abs() < 1e-6, "{fd}");
    assert_eq!(fd["blank_angle_deg"].as_f64().unwrap(), 0.0, "{fd}");
    assert_eq!(fd["blank_axes"], "min_area", "{fd}");
}

/// #25467: when an active sheet metal component has geometry projected from an inactive (and
/// hidden) component so both sheets share an edge coordinate, `sheet.flange` and `sheet.hem`
/// must act on the active component's sheet — never the inactive component's — and must refuse
/// edges or explicit bodies that belong only to an inactive component.
#[test]
fn edge_flange_targets_active_component_and_ignores_hidden_or_inactive_coincident_sheet() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Parent", "activate": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "ParentSk"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "ParentSk", "body_name": "ParentSheet"}));

    run(&mut s, "component.create", json!({"name": "Child", "parent": "root", "activate": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "ChildSk"}));
    run(&mut s, "sketch.project", json!({"refs": [{"body": "ParentSheet", "face": [50, 30, 0]}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "ChildSk", "body_name": "ChildSheet"}));
    s.visibility.hidden_bodies.push("ParentSheet".into());
    s.doc_mut().visibility.hidden_bodies.push("ParentSheet".into());

    // Without explicit `body`, an edge flange at the shared edge must land on ChildSheet.
    let flange_id = run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[100, 30, 0]], "height": 20}))["feature"].as_u64().unwrap();
    let st = s.model.state();
    let parent_sheet = st.surface_sheets.iter().find(|sh| sh.body == "ParentSheet").unwrap();
    let child_sheet = st.surface_sheets.iter().find(|sh| sh.body == "ChildSheet").unwrap();
    assert_eq!(parent_sheet.sheet.panels.len(), 1, "hidden inactive ParentSheet must stay untouched");
    assert_eq!(child_sheet.sheet.panels.len(), 2, "active ChildSheet must receive the flange");
    let flange_feat = s.doc.feature(flange_id).unwrap();
    let child_base_id = s.model.state().body("ChildSheet").unwrap().feature;
    assert!(
        flange_feat.edge_names.first().is_some_and(|n| n.starts_with(&format!("F{child_base_id}:"))),
        "edge name should belong to ChildSheet (F{child_base_id}), got {:?}",
        flange_feat.edge_names
    );

    // Same for sheet.hem on another shared edge of ChildSheet.
    run(&mut s, "sheet.hem", json!({"edges": [[0, 30, 0]], "length": 8}));
    let st = s.model.state();
    assert_eq!(st.surface_sheets.iter().find(|sh| sh.body == "ParentSheet").unwrap().sheet.panels.len(), 1);
    assert!(st.surface_sheets.iter().find(|sh| sh.body == "ChildSheet").unwrap().sheet.panels.len() > 2);

    // When a third component with no sheets is active, neither implicit edge picks nor an explicit
    // body name may modify an inactive component's sheet.
    run(&mut s, "component.create", json!({"name": "Empty", "parent": "root", "activate": true}));
    let implicit_err = s.execute("sheet.flange", &json!({"type": "edge", "edges": [[50, 0, 0]], "height": 15})).unwrap_err().to_string();
    assert!(!implicit_err.is_empty());
    let explicit_err =
        s.execute("sheet.flange", &json!({"type": "edge", "body": "ParentSheet", "edges": [[50, 0, 0]], "height": 15})).unwrap_err().to_string();
    assert!(explicit_err.contains("activate"), "{explicit_err}");
    assert_eq!(s.model.state().surface_sheets.iter().find(|sh| sh.body == "ParentSheet").unwrap().sheet.panels.len(), 1);

    // A feature owned by an assembly component targeting a descendant sheet by saved edge name
    // must keep resolving that descendant sheet even if a coincident sheet is added in the assembly
    // component itself.
    let mut asm = Session::default();
    run(&mut asm, "component.create", json!({"name": "Sub", "activate": true}));
    run(&mut asm, "sketch.create", json!({"plane": "XY", "name": "SubSk"}));
    run(&mut asm, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 40]}));
    run(&mut asm, "sketch.finish", json!({}));
    run(&mut asm, "sheet.flange", json!({"type": "base", "sketch": "SubSk", "body_name": "SubSheet"}));
    run(&mut asm, "component.activate", json!({"component": "root"}));
    let sub_flange_id = run(&mut asm, "sheet.flange", json!({"type": "edge", "edges": [[80, 20, 0]], "height": 12}))["feature"].as_u64().unwrap();
    // Insert a coincident sheet owned directly by root *before* the flange in the timeline.
    run(&mut asm, "timeline.rollback", json!({"to": sub_flange_id - 1}));
    run(&mut asm, "sketch.create", json!({"plane": "XY", "name": "RootSk"}));
    run(&mut asm, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 40]}));
    run(&mut asm, "sketch.finish", json!({}));
    run(&mut asm, "sheet.flange", json!({"type": "base", "sketch": "RootSk", "body_name": "RootSheet"}));
    run(&mut asm, "timeline.roll_to_end", json!({}));
    assert!(no_errors_or_warnings(&asm), "saved descendant edge name must still resolve: {:?}", asm.model.results);
    let st = asm.model.state();
    assert_eq!(st.surface_sheets.iter().find(|sh| sh.body == "RootSheet").unwrap().sheet.panels.len(), 1);
    assert_eq!(st.surface_sheets.iter().find(|sh| sh.body == "SubSheet").unwrap().sheet.panels.len(), 2);
}

/// A 90 degree edge flange and a shallow one on two adjacent edges of a plate (#26223). The two
/// flange planes meet along a line that leans from the plate's by only the shallow flange's
/// angle, so closing the corner on it ran the 90 degree flange's end out along it, `height /
/// tan(angle)` past the plate: a wedge hundreds of mm long. Neither flange may reach past the
/// shallow flange alone, which ends the furthest out.
#[test]
fn a_ninety_degree_flange_beside_a_shallow_one_is_not_run_out_into_a_wedge() {
    let max_x = |edges: Vec<Value>| {
        let mut s = Session::default();
        base(&mut s, 500.0, 1000.0);
        run(&mut s, "sheet.flange", json!({"edges": edges, "height": "50"}));
        assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
        bbox(&mut s)["max"][0].as_f64().unwrap_or(f64::NAN)
    };
    // Flanges 15 degrees and more off the plane meet on a line that leans enough to mitre on.
    for angle in [2.8, 10.0] {
        let shallow = json!({"point": [500, 500, 1], "angle": format!("{angle} deg"), "height": "50"});
        let wall = json!({"point": [250, 0, 1], "angle": "90 deg", "height": "50"});
        let alone = max_x(vec![shallow.clone()]);
        let both = max_x(vec![wall, shallow]);
        assert!(both <= alone + 1e-6, "{angle} deg: the corner ran a flange out to x = {both}, the shallow flange alone ends at {alone}");
    }
}

#[test]
fn obsolete_sheet_face_attachment_reopens_only_on_its_unique_exact_plane() {
    let mut s = Session::default();
    base(&mut s, 100.0, 60.0);
    circle_sketch(&mut s, "Holes", json!({"face": [30, 20, 2.5]}), [30.0, 20.0], 4.0);
    let id = s.doc.find_feature("Holes").unwrap().id;
    let plane = s.model.state().sketch(id).unwrap().plane;
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let sketch = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
    // Old sheet labels are panel/side labels, never indices in today's face array.
    sketch["plane"].as_object_mut().unwrap().remove("anchor");
    sketch["plane"]["name"] = json!("sheet:Body1:#0:bottom");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(reopened.model.state().sketch(id).unwrap().plane, plane);
    // Rectangular stock: 100 * 60 * 2.5 mm³. No geometric change on reopen.
    assert!((volume(&mut reopened) - 15000.0).abs() < 1e-6);
    cut_through(&mut reopened, "Holes");
    // Through circle: pi * (4/2)^2 * 2.5 = 10 pi mm³ removed.
    assert!((volume(&mut reopened) - (15000.0 - 10.0 * PI)).abs() < 1e-5);
    let again = Session::new(solidcraft_doc::Document::from_json(&reopened.doc.to_json()).unwrap());
    assert!(again.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(again.model.state().sketch(id).unwrap().plane, plane);

    // A pick on the stock must not recover a saved plane displaced from that face.
    let mut displaced = saved.clone();
    let sketch = displaced["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
    sketch["plane"]["plane"]["origin"] = json!([plane.origin.x, plane.origin.y, plane.origin.z + 1.0]);
    let rejected = Session::new(solidcraft_doc::Document::from_json(&displaced.to_string()).unwrap());
    let error = rejected.model.results.iter().find(|r| r.name == "Holes").unwrap().error.as_ref().unwrap();
    assert!(error.contains("sheet:Body1:#0:bottom"));

    let sketch = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
    sketch["plane"]["at"] = json!([300, 200, 2.5]);
    let rejected = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let error = rejected.model.results.iter().find(|r| r.name == "Holes").unwrap().error.as_ref().unwrap();
    assert!(error.contains("sheet:Body1:#0:bottom"));
}

#[test]
fn obsolete_sheet_face_construction_plane_recovers_in_the_shown_component_frame() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "SheetPart", "grounded": false}));
    base(&mut s, 100.0, 60.0);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let id =
        run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 20, 2.5]}, "offset": 3, "name": "Above"}))["feature"].as_u64().unwrap();
    let original_state = s.model.state();
    let original = original_state.construct.iter().find(|c| c.feature == id).unwrap();
    let solidcraft_doc::construct::ConstructGeom::Plane(original) = &original.geom else { panic!("plane") };
    let original = *original;
    let mut before: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let feature = before["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
    let mut legacy = feature["plane"]["base"].clone();
    legacy.as_object_mut().unwrap().remove("anchor");
    legacy["name"] = json!("sheet:Body1:#0:bottom");

    // Move after saving the attachment: the sheet's top is now at z = 22.5,
    // while its component-local face remains at z = 2.5.
    run(&mut s, "occurrence.move", json!({"occurrence": "SheetPart", "translate": [0, 0, 20]}));
    run(&mut s, "component.capture_position", json!({}));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for shown in [true, false] {
        let mut design = saved.clone();
        let feature = design["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
        let mut picked = legacy.clone();
        if shown {
            let z = picked["plane"]["origin"][2].as_f64().unwrap();
            picked["plane"]["origin"][2] = json!(z + 20.0);
            picked["at"] = json!([30, 20, 22.5]);
        }
        feature["plane"]["base"] = picked;
        let reopened = Session::new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap());
        if shown {
            assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
            let recovered_state = reopened.model.state();
            let recovered = recovered_state.construct.iter().find(|c| c.feature == id).unwrap();
            let solidcraft_doc::construct::ConstructGeom::Plane(recovered) = &recovered.geom else { panic!("plane") };
            // Translating the face translates the offset plane equally, preserving its axes.
            let mut expected = original;
            expected.origin.z += 20.0;
            assert_eq!(*recovered, expected);
        } else {
            let error = reopened.model.result(id).unwrap().error.as_deref().unwrap();
            assert!(error.contains("sheet:Body1:#0:bottom"), "{error}");
            assert!(reopened.model.state().construct.iter().all(|c| c.feature != id));
        }
    }
}

/// #29606's model (T-5707): a contour flange makes a U of walls 400 high joined by R30 bends, on a
/// rule of T 1.5 and R = T, with a hem (length 15, flipped) on `edges`.
fn contour_u_with_hems(edges: &Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "1.5 mm", "bend_radius": "1.5 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": [[-400, 0], [-400, -350], [400, -350], [400, 0]], "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "U", "curves": ["l1", "l2", "l3"], "distance": 400, "radius": 30}));
    run(&mut s, "sheet.hem", json!({"edges": edges, "length": 15, "flip": true}));
    s
}

/// Where each hem of [`contour_u_with_hems`] ends beside the bend the left and back walls share, in
/// the body's coordinates: the left wall's hem runs along y, the back wall's along x.
fn contour_u_hem_ends(s: &Session) -> Vec<(&'static str, f64)> {
    let sh = &s.model.state().surface_sheets[0];
    let places = sh.folded_places().expect("the sheet folds");
    // The contour flange's three walls come first.
    let hems = sh.sheet.panels.iter().enumerate().skip(3);
    hems.map(|(i, p)| {
        let place = places.get(i).copied().flatten().unwrap_or_else(|| panic!("hem panel {i} is placed"));
        let w: Vec<_> = p.region.outer.segs.iter().map(|g| g.start()).map(|v| place.point([v.x, v.y, 0.0].into())).collect();
        let min = |f: fn(&cad_values::Vec3) -> f64| w.iter().map(f).fold(f64::INFINITY, f64::min);
        let max = |f: fn(&cad_values::Vec3) -> f64| w.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
        if max(|v| v.x) - min(|v| v.x) < 20.0 { ("left", min(|v| v.y)) } else { ("back", min(|v| v.x)) }
    })
    .collect()
}

/// Asserts that the hems end where `want` says, in order.
#[track_caller]
fn assert_hem_ends(s: &Session, want: &[(&str, f64)], what: &str) {
    let got = contour_u_hem_ends(s);
    let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.0 == w.0 && (g.1 - w.1).abs() < 1e-6);
    assert!(same, "{what}: the hems end at {got:?}, not {want:?}");
}

/// #29606, as reported: a hem on the walls' top edges beside one bend, on both edges at once or on
/// one alone, built straight on to the bend's sharp, 30 mm (R·tan 45°, the sheet's surface lying
/// on the bend's inside) past where the bend starts, hanging off the part beside the bend, with no
/// error or warning. The wall's edge as the sheet holds it runs to the sharp. Each hem ends at the
/// bend's tangent line (y = -320 on the left wall, x = -370 on the back wall), one hem panel per
/// edge, and the feature warns that it stops there.
#[test]
fn a_hem_beside_a_contour_flanges_bend_stops_where_the_bend_starts() {
    let (left, back) = (json!([-398.5, -159.25, 400]), json!([0, -348.5, 400]));
    let cases = [
        ("both edges", json!([left, back]), vec![("left", -320.0), ("back", -370.0)]),
        ("left edge", json!([left]), vec![("left", -320.0)]),
        ("back edge", json!([back]), vec![("back", -370.0)]),
    ];
    for (name, edges, want) in cases {
        let s = contour_u_with_hems(&edges);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}: {:?}", s.model.results);
        assert_hem_ends(&s, &want, name);
        // And it says so: the hem stops short of its edge's end.
        let warning = s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(warning.contains(solidcraft_doc::HEM_STOPS_AT_BEND), "{name}: {warning:?}");
    }
}

/// Opens `fixture`, [`contour_u_with_hems`] on both edges as a build from before #29606 saved it
/// with its model, in a window: the hems run on to the bends' sharps, 30 mm past a bend at three
/// ends (the left wall's at one, the back wall's at both).
/// A window shows the saved bodies at once and evaluates again only the features whose
/// fingerprints changed (a script's open evaluates them all). The rebuild beside it says the body
/// came out differently and keeps it as saved, and Undo shows the rebuilt one, each hem ending
/// where the bend starts.
fn opens_hems_saved_past_a_bend(fixture: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let fresh = volume(&mut contour_u_with_hems(&json!([[-398.5, -159.25, 400], [0, -348.5, 400]])));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    // 90 mm of hem at 23.8 mm³ a mm is 2142 mm³, less what the two share where they cross.
    assert!((2000.0..2142.0).contains(&(saved - fresh)), "shown as saved at first: {} mm³ more than rebuilt", saved - fresh);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), fresh) < 1e-9, "rebuilt: {} mm³, not {fresh}", volume(&mut s));
    assert_hem_ends(&s, &[("left", -320.0), ("back", -370.0)], "rebuilt");
}

/// `sheet-hem-at-bend-0.63.0.sc`, written by the 0.63.0 release CLI. That release is from before
/// every sheet metal feature was made to rebuild once (#28481), so its hems are evaluated again
/// whatever the hem's own salt.
#[test]
fn hems_saved_past_a_bend_by_0_63_0_say_they_came_out_differently() {
    opens_hems_saved_past_a_bend("sheet-hem-at-bend-0.63.0.sc");
}

/// `sheet-hem-at-bend-before-29606.sc`, saved by a 0.64.0 build with main's `crates/doc` from just
/// before the change: only the salt in the hem's fingerprint has it evaluated again.
#[test]
fn hems_saved_past_a_bend_before_29606_say_they_came_out_differently() {
    opens_hems_saved_past_a_bend("sheet-hem-at-bend-before-29606.sc");
}

fn u_channel_with_returns(first_pos: &str, second_pos: &str, reverse_returns: bool) -> Session {
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "S2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": 0.44, "gap": "2 mm", "active": true}),
    );
    base(&mut s, 50.0, 42.0);
    run(&mut s, "sheet.flange", json!({"edges": [[25.0, 0.0, 2.0], [25.0, 42.0, 2.0]], "height": "40", "angle": "90 deg", "position": first_pos}));
    let box_bounds = bbox(&mut s);
    let y_min = box_bounds["min"][1].as_f64().unwrap();
    let y_max = box_bounds["max"][1].as_f64().unwrap();
    let mut return_edges = vec![[50.0, y_min + 2.0, 22.0], [50.0, y_max - 2.0, 22.0]];
    if reverse_returns {
        return_edges.reverse();
    }
    run(&mut s, "sheet.flange", json!({"edges": return_edges, "height": "20", "angle": "90 deg", "position": second_pos}));
    s
}

/// #14212: inside-position bends on a U-channel leave the base plate's outer strip edge
/// `thickness` outside the bend anchor; closing corners against those inside bends must close both
/// symmetric return corners cleanly, and flush solid cuts on the base plate whose cut wall merges
/// coplanarly with the bend end walls at x = 46 must succeed.
#[test]
fn inside_u_channel_return_flanges_close_corners_and_allow_flush_box_cut() {
    let x_end = 48.0 - 2.0_f64.sqrt();
    let expected_delta = -(x_end - 46.0) * 34.0 * 2.0;
    for corner in [[46.0, 4.0, 0.0], [46.0, 0.0, 0.0]] {
        let width = if corner[1] == 0.0 { 42.0 } else { 34.0 };
        let mut s = u_channel_with_returns("inside", "inside", false);
        assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
        let pre_cut_vol = volume(&mut s);
        let bends = bend_lengths(&mut s);
        assert_eq!(bends.len(), 4);
        assert!((bends[0] - 46.0).abs() < 1e-6 && (bends[1] - 46.0).abs() < 1e-6, "bends: {bends:?}");
        assert!((bends[2] - 36.0).abs() < 1e-6 && (bends[3] - 36.0).abs() < 1e-6, "bends: {bends:?}");

        run(&mut s, "solid.box", json!({"corner": corner, "length": 4.0, "width": width, "height": 2.0, "operation": "cut"}));
        assert!(no_errors_or_warnings(&s), "corner {corner:?}: {:?}", s.model.results);
        let body = &s.model.state().bodies[0].body;
        assert!(body.validity().is_empty() && body.shell_count() == 1);
        let delta = volume(&mut s) - pre_cut_vol;
        assert!((delta - expected_delta).abs() < 1e-4, "corner {corner:?}: delta {delta} vs {expected_delta}");
        flat(&mut s);
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
    }
}

#[test]
fn inside_u_channel_return_flanges_allow_face_extrude_cut_partial_and_flush() {
    let x_end = 48.0 - 2.0_f64.sqrt();
    for (distance, expected_delta) in [(-4.0, -4.0 * 34.0 * 2.0), (-(x_end - 46.0), -(x_end - 46.0) * 34.0 * 2.0)] {
        let mut s = u_channel_with_returns("inside", "inside", false);
        let pre_cut_vol = volume(&mut s);
        run(&mut s, "solid.extrude", json!({"face": [x_end, 21.0, 1.0], "distance": distance, "operation": "cut"}));
        assert!(no_errors_or_warnings(&s), "distance {distance}: {:?}", s.model.results);
        let body = &s.model.state().bodies[0].body;
        assert!(body.validity().is_empty() && body.shell_count() == 1);
        let delta = volume(&mut s) - pre_cut_vol;
        assert!((delta - expected_delta).abs() < 1e-4, "distance {distance}: delta {delta} vs {expected_delta}");
        flat(&mut s);
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
    }
}

#[test]
fn cut_into_bend_along_coplanar_end_wall_remains_refused() {
    let mut s = u_channel_with_returns("inside", "inside", false);
    let err = s
        .execute("solid.box", &json!({"corner": [44.0, 0.0, 0.0], "length": 6.0, "width": 42.0, "height": 2.0, "operation": "cut"}))
        .unwrap_err()
        .to_string();
    assert!(!err.is_empty());
}

#[test]
fn symmetric_double_return_flanges_close_both_corners_across_positions_and_pick_order() {
    for (first_pos, second_pos) in [("inside", "inside"), ("outside", "inside"), ("material_outside", "inside"), ("outside", "outside")] {
        for reverse in [false, true] {
            let mut s = u_channel_with_returns(first_pos, second_pos, reverse);
            assert!(no_errors_or_warnings(&s), "({first_pos}, {second_pos}, rev={reverse}): {:?}", s.model.results);
            let body = &s.model.state().bodies[0].body;
            assert!(body.validity().is_empty() && body.shell_count() == 1);
            let bends = bend_lengths(&mut s);
            assert_eq!(bends.len(), 4, "({first_pos}, {second_pos}, rev={reverse}): {bends:?}");
            assert!(
                (bends[0] - bends[1]).abs() < 1e-6 && (bends[2] - bends[3]).abs() < 1e-6,
                "({first_pos}, {second_pos}, rev={reverse}): asymmetric bends {bends:?}"
            );
            let mut rip_pairs: Vec<[usize; 2]> = s.model.state().surface_sheets[0]
                .sheet
                .joints
                .iter()
                .filter_map(|j| {
                    matches!(j.kind, solidcraft_feature_sheet_metal::JointKind::Rip(_))
                        .then_some([j.a.panel.min(j.b.panel), j.a.panel.max(j.b.panel)])
                })
                .collect();
            rip_pairs.sort_unstable();
            assert_eq!(rip_pairs, vec![[0, 3], [0, 4]], "({first_pos}, {second_pos}, rev={reverse}): missing return corner rips");
            flat(&mut s);
            run(&mut s, "sheet.unfold", json!({}));
            run(&mut s, "sheet.refold", json!({}));
        }
    }
}

/// Redefining an unfold that named no body with its one sheet named keeps the fixed point.
#[test]
fn redefining_unfold_with_its_own_sheet_named_keeps_the_fixed_point() {
    let mut s = Session::default();
    hat(&mut s);
    run(&mut s, "sheet.unfold", json!({"fixed": [0, 0, 57.5], "name": "Flat"}));
    let before = bbox(&mut s);
    run(&mut s, "timeline.redefine", json!({"feature": "Flat", "command": "sheet.unfold", "params": {"body": "Hat"}}));
    assert_eq!(bbox(&mut s), before);
}

/// With the history marker before an unfold that named no body, the one body left in the model
/// need not be the one it unfolded: its fixed point is not carried over to it.
#[test]
fn redefining_a_rolled_back_unfold_does_not_move_its_fixed_point_to_another_sheet() {
    let mut s = Session::default();
    hat(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [200, 20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Other"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0], [20, 30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "contour", "sketch": "Other", "curves": ["l1", "l2"], "distance": "40 mm", "body_name": "Ell"}));
    run(&mut s, "sheet.unfold", json!({"fixed": [200, 0, 0], "name": "Flat"}));
    // Back to before the second flange: only the hat is left.
    let second = s.doc.features.len() - 2;
    run(&mut s, "timeline.roll_to", json!({"position": second}));
    run(&mut s, "timeline.redefine", json!({"feature": "Flat", "command": "sheet.unfold", "params": {"body": "Hat"}}));
}

/// A rule's bare lengths are in the design's unit, as the Sheet Metal Rules dialog saves them: in
/// an inch design a thickness of 0.05 makes a 0.05 in (1.27 mm) sheet, not a 0.05 mm one. The
/// K-factor has no unit and stays as typed.
#[test]
fn a_rules_bare_lengths_are_in_the_designs_unit() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    let reply = run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": 0.05, "bend_radius": "0.06", "k_factor": 0.4, "active": true}));
    assert_eq!(
        (&reply["rule"]["thickness"], &reply["rule"]["bend_radius"], &reply["rule"]["k_factor"]),
        (&json!("0.05 in"), &json!("0.06 in"), &json!("0.4"))
    );
    assert!((reply["values"]["thickness"].as_f64().unwrap_or(f64::NAN) - 1.27).abs() < 1e-9, "{reply}");
    assert!((reply["values"]["bend_radius"].as_f64().unwrap_or(f64::NAN) - 1.524).abs() < 1e-9, "{reply}");
    base(&mut s, 100.0, 60.0);
    let v = volume(&mut s);
    assert!((v - 100.0 * 60.0 * 1.27).abs() < 1e-3, "a 100 x 60 mm sheet 1.27 mm thick, not {v} mm³");
}

/// #31196: a design 0.62.0 saved with an outward return reaching the wall beside opens as it was
/// saved and says it came out differently; Undo shows the rebuilt one, the gap off that wall.
#[test]
fn a_saved_outward_return_opens_as_saved_and_says_it_rebuilds_differently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outward-return.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-outward-return-0.62.0.sc")).unwrap();
    let mut s = Session::default();
    let opened = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(opened.to_string().contains("came out differently"), "{opened}");
    // 0.2 mm past the neighbouring wall's inner face (x = 2), in the outward return.
    let in_return = |s: &mut Session| {
        let got = run(s, "inspect.classify_points", json!({"body": "Body1", "points": [[2.2, -5, 24]]}));
        got["results"][0]["class"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(in_return(&mut s), "inside", "kept as it was saved");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(in_return(&mut s), "outside", "rebuilt, it keeps the gap");
}

#[test]
fn old_single_flange_panel_attachment_reopens_only_on_its_verified_cap() {
    let mut s = Session::default();
    plate_with_flange(&mut s);
    circle_sketch(&mut s, "Legacy", json!({"face": [50, 2.5, 12]}), [30.0, -8.0], 3.6);
    let flange = s.doc.find_feature("EdgeFlange1").unwrap().id;
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old["format"] = json!(solidcraft_doc::format::format_string(BEFORE_SHEET_FACE_NAMES));
    old.as_object_mut().unwrap().remove("format_pending");
    let sketch = old["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Legacy").unwrap();
    sketch["plane"].as_object_mut().unwrap().remove("anchor");
    sketch["plane"]["name"] = json!(format!("sheet:Body1:F{flange}.0:top"));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "legacy sketch should rebuild");
    let id = s.doc.find_feature("Legacy").unwrap().id;
    assert_eq!(s.model.state().sketch(id).unwrap().plane, reopened.model.state().sketch(id).unwrap().plane);
    assert!(matches!(reopened.doc.sketch_face_attachment(id, &reopened.model), solidcraft_doc::FaceAttachmentStatus::Legacy { plane: Some(_) }));
    // Saving and reopening must keep the recovered frame and attachment status.
    let saved = Session::new(solidcraft_doc::Document::from_json(&reopened.doc.to_json()).unwrap());
    assert!(saved.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(reopened.model.state().sketch(id).unwrap().plane, saved.model.state().sketch(id).unwrap().plane);
    assert!(matches!(saved.doc.sketch_face_attachment(id, &saved.model), solidcraft_doc::FaceAttachmentStatus::Legacy { plane: Some(_) }));
    // Translating the owning component leaves the saved local plane unchanged. The
    // attachment check must use that same local frame, not the displayed placement.
    let mut moved = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    let made = run(&mut moved, "component.create", json!({"name": "Moved sheet", "grounded": false}));
    let component = made["component"].as_u64().unwrap();
    let occurrence = made["occurrence"].as_u64().unwrap();
    run(&mut moved, "occurrence.move", json!({"occurrence": occurrence, "translate": [200, 0, 0], "capture": true}));
    for feature in &mut moved.doc_mut().features {
        feature.component = component;
    }
    let moved = Session::new(solidcraft_doc::Document::from_json(&moved.doc.to_json()).unwrap());
    assert!(moved.model.results.iter().all(|r| r.error.is_none()), "{:?}", moved.model.results);
    assert_eq!(moved.model.state().sketch(id).unwrap().plane, reopened.model.state().sketch(id).unwrap().plane);
    assert!(matches!(moved.doc.sketch_face_attachment(id, &moved.model), solidcraft_doc::FaceAttachmentStatus::Legacy { plane: Some(_) }));
    // A root sketch reads that moved sheet at world x + 200. Its saved frame and
    // point translate by exactly 200 mm; the unframed body is still at local x.
    let mut cross_component = (*moved.doc).clone();
    let feature = cross_component.feature_mut(id).unwrap();
    feature.component = 0;
    if let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { at, plane, .. }, .. } = &mut feature.kind {
        at.x += 200.0;
        plane.origin.x += 200.0;
    } else {
        panic!("expected a face sketch");
    }
    let cross_component = Session::new(cross_component);
    assert!(cross_component.model.results.iter().all(|r| r.error.is_none()), "{:?}", cross_component.model.results);
    let mut expected = moved.model.state().sketch(id).unwrap().plane;
    expected.origin.x += 200.0;
    assert_eq!(cross_component.model.state().sketch(id).unwrap().plane, expected);
    assert!(matches!(
        cross_component.doc.sketch_face_attachment(id, &cross_component.model),
        solidcraft_doc::FaceAttachmentStatus::Legacy { plane: Some(_) }
    ));
    // The same feature number is insufficient when the saved point is no longer on its cap.
    let sketch = old["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Legacy").unwrap();
    sketch["plane"]["at"] = json!([500, 500, 500]);
    let lost = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert!(lost.model.results.iter().any(|r| r.error.as_ref().is_some_and(|e| e.to_string().contains("lost face attachment"))));
    assert!(matches!(lost.doc.sketch_face_attachment(id, &lost.model), solidcraft_doc::FaceAttachmentStatus::Lost { .. }));
    assert!(lost.model.state().sketch(id).is_none());
    let solidcraft_doc::FaceAttachmentStatus::Lost { repair_plane: Some(guide), .. } = lost.doc.sketch_face_attachment(id, &lost.model) else {
        panic!("an unresolved sheet attachment must retain its saved repair guide");
    };
    assert_eq!(guide, reopened.model.state().sketch(id).unwrap().plane);
    // The guide follows the unique author occurrence even though no sketch solved.
    let mut moved_lost = (*moved.doc).clone();
    let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { at, .. }, .. } = &mut moved_lost.feature_mut(id).unwrap().kind
    else {
        panic!("expected a face sketch");
    };
    *at = cad_values::Vec3::new(500.0, 500.0, 500.0);
    let moved_lost = Session::new(moved_lost);
    assert!(moved_lost.model.state().sketch(id).is_none());
    let solidcraft_doc::FaceAttachmentStatus::Lost { repair_plane: Some(moved_guide), .. } =
        moved_lost.doc.sketch_face_attachment(id, &moved_lost.model)
    else {
        panic!("the saved guide must follow its author occurrence");
    };
    // The occurrence's translation is +200 mm along X, with no rotation.
    let mut expected_guide = guide;
    expected_guide.origin.x += 200.0;
    assert_eq!(moved_guide, expected_guide);
}

/// A Join operation does not bridge empty space between a tab and a sheet panel.
#[test]
fn a_flange_pick_on_a_disconnected_tab_explains_the_gap() {
    let mut s = Session::default();
    base(&mut s, 80.0, 50.0);
    rectangle_tool(&mut s, "Tab", [82.0, 10.0], [92.0, 20.0]);
    let joined = run(&mut s, "solid.extrude", json!({"sketch": "Tab", "distance": 2.5, "operation": "join"}));
    assert!(joined["warning"].as_str().unwrap_or_default().contains("separate pieces"), "{joined}");
    let error = s.execute("sheet.flange", &json!({"edges": [[92, 15, 2.5]], "height": 10})).unwrap_err().to_string();
    assert!(error.contains("joined piece that is not connected to the sheet"), "{error}");
    // An unrelated point outside both solids still gets the ordinary edge-pick diagnostic.
    let error = s.execute("sheet.flange", &json!({"edges": [[120, 15, 2.5]], "height": 10})).unwrap_err().to_string();
    assert!(error.contains("pick one on the sheet") && !error.contains("not connected"), "{error}");
    // The same point cannot describe the root sheet when editing another component.
    let other = run(&mut s, "component.create", json!({"name": "Other"}))["component"].clone();
    run(&mut s, "component.activate", json!({"component": other}));
    let error = s.execute("sheet.flange", &json!({"edges": [[92, 15, 2.5]], "height": 10})).unwrap_err().to_string();
    assert!(error.contains("pick one on the sheet") && !error.contains("not connected"), "{error}");
}

/// The holes of a perforation field are not in the body, so `solid.scale` cannot scale them
/// there: what is measured takes them off at the scaled size and place.
#[test]
fn scaling_a_perforated_sheet_scales_its_holes() {
    // A 20 x 10 x 0.8 panel with two radius-1 holes at (2, 2) and (12, 2).
    let panel = || {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Panel 0.8", "thickness": "0.8", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Blank", "body_name": "Panel"}));
        run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "1", "pattern": "square"}));
        s
    };
    let mut s = panel();
    let removed = 2.0 * PI * 0.8;
    let plain = 160.0 - removed;
    let centre = [(160.0 * 10.0 - removed * 7.0) / plain, (160.0 * 5.0 - removed * 2.0) / plain, 0.4];
    let check = |s: &mut Session, k: f64, mirrored: f64, what: &str| {
        let got = volume(s);
        assert!(rel(got, plain * k * k * k) < 1e-9, "{what}: {got}, not {}", plain * k * k * k);
        let com = run(s, "inspect.center_of_mass", json!({}))["center"].clone();
        for (i, want) in centre.iter().enumerate() {
            let want = want * k * if i == 0 { mirrored } else { 1.0 };
            assert!((com[i].as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-6, "{what}: {com}, axis {i} not {want}");
        }
    };
    check(&mut s, 1.0, 1.0, "as made");
    run(&mut s, "solid.scale", json!({"bodies": ["Panel"], "factor": 2}));
    check(&mut s, 2.0, 1.0, "doubled");
    run(&mut s, "solid.scale", json!({"bodies": ["Panel"], "factor": 1.5}));
    check(&mut s, 3.0, 1.0, "scaled twice");
    // A mirrored copy keeps its holes where the copy is.
    run(&mut s, "solid.mirror", json!({"bodies": ["Panel"], "plane": "YZ"}));
    let copy = run(&mut s, "inspect.measure", json!({}))["bodies"][1]["name"].clone();
    let com = run(&mut s, "inspect.center_of_mass", json!({"bodies": [copy]}))["center"].clone();
    for (i, want) in [-centre[0] * 3.0, centre[1] * 3.0, centre[2] * 3.0].into_iter().enumerate() {
        assert!((com[i].as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-6, "mirrored: {com}, axis {i} not {want}");
    }
    // Factors that differ give a hole no exact area: said, never a wrong number.
    run(&mut s, "solid.scale", json!({"bodies": ["Panel"], "factors": [2, 1, 1]}));
    let why = s.execute("inspect.measure", &json!({})).map(|v| v.to_string()).unwrap_or_else(|e| e.to_string());
    assert!(why.contains("under a scale whose factors differ"), "{why}");
    // Holes cut into the solid are scaled with it, so no factors are refused for them.
    let mut s = panel();
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "1", "pattern": "square", "cut": "model"}));
    run(&mut s, "solid.scale", json!({"bodies": ["Panel"], "factors": [2, 1, 1]}));
    let got = volume(&mut s);
    assert!(rel(got, plain * 2.0) < 1e-6, "cut into the solid: {got}, not {}", plain * 2.0);
    // A body named twice is scaled twice, and its holes with it.
    let mut s = panel();
    run(&mut s, "solid.scale", json!({"bodies": ["Panel", "Panel"], "factor": 2}));
    check(&mut s, 4.0, 1.0, "named twice");
    // A sheet feature that builds the body from the sheet again drops the scale, and the holes
    // with it.
    let mut s = panel();
    run(&mut s, "sheet.unfold", json!({}));
    let before_unfold = s.doc.features.len() - 1;
    run(&mut s, "timeline.rollback", json!({"position": before_unfold}));
    run(&mut s, "solid.scale", json!({"bodies": ["Panel"], "factor": 2}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let got = volume(&mut s);
    assert!(rel(got, plain) < 1e-9, "built again: {got}, not {plain}");
}

/// A design 0.62.0 saved with a perforated panel scaled by 2 opens with its holes scaled with it:
/// the saved sheet has no scale for them.
#[test]
fn a_saved_scale_of_a_perforated_sheet_opens_with_its_holes_scaled() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("perforation-scaled.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-perforation-scaled-0.62.0.sc")).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let want = (160.0 - 2.0 * PI * 0.8) * 8.0;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-9, "opened: {got}, not {want}");
}

/// tangency-labs/solidcore#3751: a 90 degree inside return on the top edge of an 80 mm outside
/// upstand builds and unfolds when the base sheet's outline is skewed by 0.1 mm over 600 mm.
#[test]
fn a_return_flange_on_a_slightly_skewed_upstand_builds_and_unfolds() {
    let build = |skew: f64| {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Test", "thickness": 1.2, "bend_radius": 1.2, "k_factor": 0.5, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [600.0, 0.0], [600.0, 2000.0], [0.0, 2000.0 + skew]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "body_name": "Panel"}));
        run(
            &mut s,
            "sheet.flange",
            json!({
                "type": "edge",
                "edges": [[600.0, 1000.0, 1.2], [300.0, 2000.0 + 0.5 * skew, 1.2]],
                "height": 80.0,
                "position": "outside",
                "body": "Panel"
            }),
        );
        let pick = if skew == 0.0 { [300.0, 2002.4, 80.0] } else { [300.1694046214493, 2002.4499717992298, 79.99999999975348] };
        run(
            &mut s,
            "sheet.flange",
            json!({
                "type": "edge",
                "edges": [pick],
                "height": 13.0,
                "position": "inside",
                "body": "Panel",
                "angle": "90 deg",
                "flip": false
            }),
        );
        let folded_measure = run(&mut s, "inspect.measure", json!({}));
        let folded_vol = folded_measure["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        let folded_bbox = folded_measure["bodies"][0]["bbox"].clone();
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "skew {skew}");
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty(), "skew {skew}: {:?}", body.validity());
        let folded_topo = (body.face_count(), body.edge_count(), body.vertex_count(), body.shell_count());
        let expected_topo = if skew == 0.0 { (32, 66, 36, 1) } else { (34, 72, 40, 1) };
        assert_eq!(folded_topo, expected_topo, "folded skew {skew}");
        // Verify the 13 mm return flange panel sits in one horizontal plane at the top of the
        // 80 mm upstand, extends 13 mm from the upstand's inner face (y = 2001.2 at x = 600),
        // and keeps its free edge parallel to the skewed upstand.
        let sh = &state.surface_sheets[0];
        assert_eq!(sh.sheet.panels.len(), 4, "skew {skew}");
        assert_eq!(sh.bends.len(), 3, "skew {skew}");
        let places = sh.folded_places().expect("the sheet folds");
        let ret_place = places[3].expect("return flange panel is placed");
        let ret_world: Vec<_> =
            sh.sheet.panels[3].region.outer.segs.iter().map(|g| ret_place.point([g.start().x, g.start().y, 0.0].into())).collect();
        let z_min = ret_world.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let z_max = ret_world.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!(z_max - z_min < 1e-6 && z_min > 78.0 && z_max <= 80.0 + 1e-6, "return flange Z: {z_min}..{z_max}");
        let free_verts: Vec<_> = ret_world.iter().copied().filter(|p| p.y > 2010.0).collect();
        assert!(free_verts.len() >= 2, "missing return free-edge vertices: {ret_world:?}");
        let left_free = free_verts.iter().copied().min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        let right_free = free_verts.iter().copied().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        assert!(right_free.x - left_free.x > 590.0, "free edge span too short: {left_free:?}..{right_free:?}");
        for v in [left_free, right_free] {
            let want_y = 2001.2 + 13.0 + skew * (1.0 - v.x / 600.0);
            assert!((v.y - want_y).abs() < 1e-3, "skew {skew}: free vertex {v:?} vs want_y {want_y}");
        }
        run(&mut s, "sheet.unfold", json!({"body": "Panel"}));
        let flat_vol = volume(&mut s);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "unfolded skew {skew}");
        let flat = &state.bodies[0].body;
        assert!(flat.validity().is_empty(), "unfolded skew {skew}: {:?}", flat.validity());
        assert_eq!((flat.face_count(), flat.edge_count(), flat.vertex_count(), flat.shell_count()), expected_topo, "unfolded skew {skew}");
        // With K = 0.5 the neutral surface is the mid-surface, so bending preserves volume.
        assert!(rel(folded_vol, flat_vol) < 1e-9, "skew {skew}: folded {folded_vol} vs flat {flat_vol}");
        (folded_vol, folded_bbox)
    };
    let (rect_vol, rect_bbox) = build(0.0);
    let (skew_vol, skew_bbox) = build(0.1);
    assert!((skew_bbox["max"][2].as_f64().unwrap() - 80.0).abs() < 1e-6, "{skew_bbox}");
    let rect_ymax = rect_bbox["max"][1].as_f64().unwrap();
    let skew_ymax = skew_bbox["max"][1].as_f64().unwrap();
    assert!((rect_ymax - 2014.2).abs() < 1e-5, "rect_ymax {rect_ymax}");
    // The 0.1 mm skew shifts the x = 0 end of the 13 mm return by +0.1 mm along Y.
    assert!((skew_ymax - rect_ymax - 0.1).abs() < 1e-4, "skew_ymax {skew_ymax} vs rect_ymax {rect_ymax}");
    // The 0.1 mm skew increases the base trapezoid area by 30 mm^2 (+36 mm^3 volume) plus the
    // small corner-mitre difference on the slightly longer skewed upstand/return.
    assert!((skew_vol - rect_vol - 36.0).abs() < 1.0, "skew {skew_vol} vs rect {rect_vol}");
}

/// #34871: an outside edge flange on the far edge of a mitred 90° flange (closed against a 45°
/// flange) must end where that far edge meets the mitre, leaving one solid instead of a loose
/// triangular prism below the mitred corner.
#[test]
fn outside_edge_flange_on_mitred_flange_far_edge_leaves_one_solid() {
    let build = |rule_extra: Value, extra: Value| {
        let mut s = Session::default();
        let mut rule = json!({
            "name": "S25",
            "thickness": "2.5 mm",
            "bend_radius": "2.5 mm",
            "k_factor": 0.44,
            "gap": "0.2 mm",
            "corner_relief_shape": "round",
            "corner_relief": "8 mm",
            "active": true
        });
        if let (Some(dst), Some(src)) = (rule.as_object_mut(), rule_extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        run(&mut s, "sheet.manage_rules", rule);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 100]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "flip": true}));
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[100, 0, 0]], "height": "42.43 mm", "angle": "45 deg", "position": "inside", "flip": true, "name": "Diagonal"}),
        );
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[0, 50, 0]], "height": "30 mm", "angle": "90 deg", "position": "inside", "flip": true, "name": "End"}),
        );
        let mut drip = json!({"type": "edge", "edges": [[0, 50, -30]], "height": "14.5 mm", "angle": "90 deg", "name": "Drip"});
        if let (Some(dst), Some(src)) = (drip.as_object_mut(), extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        run(&mut s, "sheet.flange", drip);
        assert!(no_errors_or_warnings(&s), "{extra}: {:?}", s.model.results);
        s
    };

    for (label, rule_extra, extra, check_loose_centroid) in [
        ("outside", json!({}), json!({"position": "outside"}), true),
        ("inside_offset_5", json!({}), json!({"position": "inside", "offset": "5 mm"}), true),
        ("inside", json!({}), json!({"position": "inside"}), false),
        ("middle", json!({}), json!({"position": "middle"}), false),
        ("material_outside", json!({}), json!({"position": "material_outside"}), false),
        ("outside_zero_relief", json!({"relief_width": "0 mm"}), json!({"position": "outside"}), true),
        ("outside_tear_relief", json!({"bend_relief_shape": "tear"}), json!({"position": "outside"}), true),
    ] {
        let mut s = build(rule_extra, extra);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{label}");
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty(), "{label}: {:?}", body.validity());
        assert_eq!(body.shell_count(), 1, "{label}: expected a single solid, got {} shells", body.shell_count());
        if check_loose_centroid {
            // The old loose triangular prism sat at (1.25, -29.6, -34.17) below End's far edge.
            let pts = json!([[1.25, -29.6, -34.17], [1.25, 50.0, -15.0], [-10.0, 50.0, -33.75]]);
            let got = run(&mut s, "inspect.classify_points", json!({"body": "Body1", "points": pts}));
            let classes: Vec<&str> = got["results"].as_array().into_iter().flatten().filter_map(|r| r["class"].as_str()).collect();
            assert_eq!(classes, ["outside", "inside", "inside"], "{label}: {got}");
        }
        let f = flat(&mut s);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "{label}: flat outline: {f}");
        run(&mut s, "sheet.unfold", json!({}));
        assert_eq!(s.model.state().bodies[0].body.shell_count(), 1, "{label}: unfolded shell count");
    }
}

/// #34871: `sheet-mitred-flange-overhang-0.69.0.sc` is the `outside` edge flange above, saved
/// with its model by the 0.69.0 release, before unsupported slanted overhangs past a bend end were
/// trimmed: 82498.777 mm³ across two shells (including the loose `2.5 × 2.5 × 2.5 / 2 = 7.8125` mm³
/// triangular prism around `(1.25, -29.6, -34.17)`). Opening it as saved — and with its cached
/// results retagged at this build's kernel result numbers, where only the `SheetFlange`
/// `"sheet-mitred-flange-overhang-34871"` fingerprint salt triggers a rebuild — shows the saved
/// two-shell body, reports that the part came out differently, and `edit.undo` switches to the
/// rebuilt single-shell solid (`82490.965 mm³`, `7.8125 mm³` less) without the loose prism.
#[test]
fn a_mitred_edge_flange_overhang_saved_by_0_69_0_says_it_came_out_differently() {
    use std::io::{Read as _, Write as _};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mitred-flange-overhang.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-mitred-flange-overhang-0.69.0.sc")).unwrap();
    let retagged = dir.path().join("retagged.sc");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&retagged).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut cache: Value = serde_json::from_slice(&data).unwrap();
            for feature in cache["model"]["features"].as_array_mut().unwrap() {
                for (family, number) in feature["results"].as_object_mut().unwrap() {
                    let family = solidcraft_kernel::result_versions::Family::named(family).unwrap();
                    *number = json!(solidcraft_kernel::result_versions::version(family));
                }
            }
            data = serde_json::to_vec(&cache).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();

    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or_default();
    let saved = 82498.7771;
    let loose_prism = 2.5 * (0.5 * 2.5 * 2.5);
    let loose_pt = json!([[1.25, -29.6, -34.17]]);
    let loose_class = |s: &mut Session| {
        run(s, "inspect.classify_points", json!({"body": "Body1", "points": loose_pt}))["results"][0]["class"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    for file in [path, retagged] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        assert_eq!(s.model.recomputed, 0, "{file:?} shown as saved at once");
        assert_eq!(s.model.state().bodies[0].body.shell_count(), 2, "{file:?} saved as 2 shells");
        assert_eq!(loose_class(&mut s), "inside", "{file:?} saved loose prism present");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{file:?}: {said:?}");
        assert!((volume(&mut s) - saved).abs() < 0.01, "{file:?} kept as saved: {}", volume(&mut s));
        assert_eq!(s.model.state().bodies[0].body.shell_count(), 2, "{file:?} kept as 2 shells");
        run(&mut s, "edit.undo", json!({}));
        let rebuilt = volume(&mut s);
        assert_eq!(s.model.state().bodies[0].body.shell_count(), 1, "{file:?} rebuilt as 1 shell");
        assert_eq!(loose_class(&mut s), "outside", "{file:?} rebuilt loose prism removed");
        assert!((rebuilt - (saved - loose_prism)).abs() < 0.01, "{file:?} rebuilt volume {rebuilt} vs expected {}", saved - loose_prism);
    }
}

/// A box whose front wall laps a tab onto the inside of the right wall (the default rule, 2.5 mm
/// steel), the tab's outer face `gap` off that wall's inner face at x = 102.5.
fn lapped_box(gap: f64) -> Session {
    let mut s = Session::default();
    base(&mut s, 100.0, 80.0);
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 0, 2.5]], "height": 40, "position": "outside"}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [[100, 40, 2.5], [0, 40, 2.5]], "height": 40, "position": "outside", "start_setback": 2.5, "end_setback": 2.5}),
    );
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [[100, -2.5, 20]], "height": 15, "position": "inside", "offset": 2.5 - gap, "end_setback": 2.5}),
    );
    s
}

/// A tab whose face lies on a wall is joined to it: points in both read inside, a hole through the
/// lap removes a cylinder of 3.3 mm across through both sheets and the gap, pi x 1.65^2 x (5 + gap)
/// (42.765 mm3 at none), and a hole in that wall away from the lap removes one sheet of it,
/// pi x 1.65^2 x 2.5 = 21.382 mm3. A tab 0.01 mm off the wall does as before.
#[test]
fn a_tab_lying_on_a_wall_is_joined_to_it() {
    let bore = |depth: f64| PI * 1.65 * 1.65 * depth;
    for gap in [0.0, 1e-6, 0.01] {
        let mut s = lapped_box(gap);
        let points = json!([[101.25 - gap, 6, 20], [101.25 - gap, 1, 20], [103.75, 6, 20]]);
        let classes = |s: &mut Session| {
            let read = run(s, "inspect.classify_points", json!({"body": "Body1", "points": points}));
            read["results"].as_array().into_iter().flatten().map(|r| r["class"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(classes(&mut s), ["inside"; 3], "gap {gap}");
        let whole = exact_volume(&s);
        run(&mut s, "solid.hole", json!({"position": [105, 40, 20], "diameter": 3.3, "depth": 2.5}));
        let far = whole - exact_volume(&s);
        assert!((far - bore(2.5)).abs() < 1e-2, "gap {gap}: the far hole removed {far}");
        assert_eq!(classes(&mut s), ["inside"; 3], "gap {gap}");
        let before = exact_volume(&s);
        run(&mut s, "solid.hole", json!({"position": [105, 6, 20], "diameter": 3.3, "depth": 5.0 + gap}));
        let lap = before - exact_volume(&s);
        assert!((lap - bore(5.0)).abs() < 1e-2, "gap {gap}: the lap hole removed {lap}");
    }
}

/// A hem closed to a few millionths of a millimetre builds, though its leg lies on the plate and the
/// two can't be joined there. The plate is 80 deep and 1.5 thick; the bend is half a ring from
/// r = gap / 2 to r + 1.5; and the leg is what is left of the hem's 20: 15128.43 mm3 over its 100.
/// The last one is 4 thick and 140 wide with a leg of 8, 50558.584 mm3: there the two are joined, but
/// to a body whose volume can't be measured.
#[test]
fn a_hem_closed_almost_flat_builds() {
    for (gap, t, bend, width, length, edge) in [
        (1e-6, 1.5, 1.5, 100.0, 20.0, [50.0, 0.0, 1.5]),
        (5e-6, 1.5, 1.5, 100.0, 20.0, [50.0, 0.0, 1.5]),
        (1e-6, 4.0, 6.0, 140.0, 8.0, [70.0, 80.0, 0.0]),
    ] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "S", "thickness": t, "bend_radius": bend, "k_factor": 0.44, "active": true}));
        base(&mut s, width, 80.0);
        run(&mut s, "sheet.hem", json!({"edges": [edge], "length": length, "gap": gap}));
        let r = gap / 2.0;
        let want = width * (80.0 * t + PI / 2.0 * t * (t + 2.0 * r) + (length - r - t) * t);
        let got = exact_volume(&s);
        assert!((got - want).abs() < 1e-3, "gap {gap}, {t} thick: {got} vs {want}");
    }
}

/// SolidCraft 0.69.0 saved `sheet-tab-on-a-wall-0.69.0.sc` from the box above with no gap and the
/// hole away from the lap, which there also took the 7.5 x 32.5 x 2.5 mm of wall behind the tab
/// (45990.335931458656 mm3). Opened, it is shown as saved, the rebuild says the body came out
/// differently, and Undo shows it with the hole's one sheet of wall gone and no more.
#[test]
fn a_tab_lying_on_a_wall_saved_by_0_69_0_says_it_came_out_differently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tab-on-a-wall.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-tab-on-a-wall-0.69.0.sc")).unwrap();
    let saved = 45990.335931458656;
    let want = exact_volume(&lapped_box(0.0)) - PI * 1.65 * 1.65 * 2.5;
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut s) - saved).abs() < 0.01, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 0.01, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - want).abs() < 0.01, "rebuilt: {} vs {want}", volume(&mut s));
}

/// A Combine that keeps only the sliver of a plate lying past the end of an edge flange's bend, a
/// tear relief beside it, keeps that sliver (#37295). Nothing of the plate is left beyond the
/// bend's band, and trimming the sliver as an overhang the bend would sever (#34871) took the last
/// of the plate: "a solid needs 4…200000 faces".
///
/// The plate is 500 x 78 x 2 with its top at z = 0, and the flange leaves 50 mm at each end of its
/// edge y = -39. Each volume is the tool's outline clipped to the plate, by its corners, times how
/// deep the tool reaches into the thickness.
#[test]
fn intersect_keeps_the_sliver_beside_a_tear_relief() {
    let area = |p: &[[f64; 2]]| {
        let twice: f64 = p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
        twice.abs() / 2.0
    };
    // Where the line from `a` to `b` passes x = 250, or y = -39.
    let at_x = |a: [f64; 2], b: [f64; 2]| [250.0, a[1] + (b[1] - a[1]) * (250.0 - a[0]) / (b[0] - a[0])];
    let at_y = |a: [f64; 2], b: [f64; 2]| [a[0] + (b[0] - a[0]) * (-39.0 - a[1]) / (b[1] - a[1]), -39.0];

    let within = vec![[200.0, -39.0], [200.0, -38.0], [235.296, -38.0]];
    let past_the_side = vec![[200.0, -39.0], [200.0, -38.0], [213.867, -38.0], [252.6, -38.5]];
    let clipped_side = vec![
        past_the_side[0],
        past_the_side[1],
        past_the_side[2],
        at_x(past_the_side[2], past_the_side[3]),
        at_x(past_the_side[0], past_the_side[3]),
    ];
    let past_the_edge = vec![[-200.0, -45.0], [-200.0, -38.0], [-238.024, -38.0]];
    let clipped_edge = vec![[-200.0, -39.0], past_the_edge[1], past_the_edge[2], at_y(past_the_edge[2], past_the_edge[0])];

    for (label, tool, from, height, expected) in [
        ("within the edge", &within, -1.0, 2.0, area(&within)),
        ("past the plate's side", &past_the_side, -3.0, 2.0, area(&clipped_side)),
        ("past the plate's edge, at the other end", &past_the_edge, -2.0, 2.0, 2.0 * area(&clipped_edge)),
    ] {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Sheet", "thickness": 2, "bend_radius": 1, "k_factor": 0.44, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-250, -39], "p1": [250, 39]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Plate", "flip": true}));
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[0, -39, -2]], "height": 12, "position": "material_outside", "start_setback": 50, "end_setback": 50, "bend_relief_shape": "tear"}),
        );
        let mut points = tool.clone();
        points.push(tool[0]);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Kept"}));
        run(&mut s, "sketch.line", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Kept", "distance": height, "start_offset": from, "operation": "new_body"}));
        run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Body2"], "operation": "intersect"}));
        assert!(no_errors_or_warnings(&s), "{label}: {:?}", s.model.results);
        let body = &s.model.state().bodies[0].body;
        assert!(body.validity().is_empty(), "{label}: {:?}", body.validity());
        assert_eq!(body.shell_count(), 1, "{label}");
        let got = volume(&mut s);
        assert!((got - expected).abs() < 1e-6, "{label}: volume {got}, expected {expected}");
    }
}

/// A cut that runs off the plate's side and leaves a 1 mm strip along the edge, past the end of an
/// edge flange's bend, keeps the strip (#37295): a loose piece beside the relief. The cut takes 50 x
/// 18 x 2 mm less the 2 x 1 mm of it the relief had taken. A design saved by 0.70.0, which dropped the
/// strip (48 x 1 x 2 mm past the 2 mm relief) and filled the 2 x 1 x 2 mm of the relief beside the
/// cut, opens as saved, says it came out differently, and Undo shows it with the strip.
#[test]
fn a_cut_beside_a_bend_end_keeps_the_strip_it_leaves() {
    let strip = json!([[240.0, -38.5, -1.0], [240.0, -37.0, -1.0]]);
    let holds = |s: &mut Session, when: &str, expected: f64, shells: usize, classes: [&str; 2]| {
        let got = volume(s);
        assert!((got - expected).abs() < 1e-3, "{when}: volume {got}, expected {expected}");
        assert_eq!(s.model.state().bodies[0].body.shell_count(), shells, "{when}");
        let at = run(s, "inspect.classify_points", json!({"body": "Body1", "points": strip}));
        let at: Vec<&str> = at["results"].as_array().into_iter().flatten().filter_map(|r| r["class"].as_str()).collect();
        assert_eq!(at, classes, "{when}");
    };
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Sheet", "thickness": 2, "bend_radius": 1, "k_factor": 0.44, "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-250, -39], "p1": [250, 39]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Plate", "flip": true}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [[0, -39, -2]], "height": 12, "position": "material_outside", "start_setback": 50, "end_setback": 50}),
    );
    let uncut = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, -38], "p1": [260, -20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pocket", "operation": "cut", "distance": 5, "direction": "negative"}));
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    let cut = uncut - 2.0 * (50.0 * 18.0 - 2.0 * 1.0);
    holds(&mut s, "cut now", cut, 2, ["inside", "outside"]);
    let f = flat(&mut s);
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(2), "the strip is in the flat too: {f}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-beside-bend-end-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let without = cut - 48.0 * 2.0 + 2.0 * 2.0;
    holds(&mut s, "opened as 0.70.0 saved it", without, 1, ["outside", "outside"]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    holds(&mut s, "kept as saved", without, 1, ["outside", "outside"]);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", cut, 2, ["inside", "outside"]);
}

/// The same cut made first, and the flange put on the edge beside it (#37295): the plate less 50 x
/// 18 x 2 mm, the flange, and its two 2 mm reliefs, which at the cut find only the 1 mm strip. The
/// strip is a loose piece past the relief, as in 0.69.0. 0.70.0 dropped it without a word: a design it
/// saved opens as saved, says it came out differently, and Undo shows it with the strip.
#[test]
fn a_flange_beside_a_cut_keeps_the_strip_past_its_bends_end() {
    let plate = |outline: Value, setback: f64, cut: bool| {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Sheet", "thickness": 2, "bend_radius": 1, "k_factor": 0.44, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
        run(&mut s, "sketch.line", json!({"points": outline}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Plate", "flip": true}));
        if cut {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, -38], "p1": [260, -20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Pocket", "operation": "cut", "distance": 5, "direction": "negative"}));
        }
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[0, -39, -2]], "height": 12, "position": "material_outside", "start_setback": setback, "end_setback": setback}),
        );
        s
    };
    let square = json!([[-250, -39], [250, -39], [250, 39], [-250, 39], [-250, -39]]);
    let holds = |s: &mut Session, when: &str, expected: f64, shells: usize| {
        let got = volume(s);
        assert!((got - expected).abs() < 1e-3, "{when}: volume {got}, expected {expected}");
        assert_eq!(s.model.state().bodies[0].body.shell_count(), shells, "{when}");
    };
    // The relief beside the cut takes 2 x 1 mm less of the plate, which the cut had taken.
    let cut = volume(&mut plate(square.clone(), 50.0, false)) - 2.0 * (50.0 * 18.0 - 2.0 * 1.0);
    let mut s = plate(square, 50.0, true);
    assert!(no_errors_or_warnings(&s), "{:?}", s.model.results);
    holds(&mut s, "cut first", cut, 2);
    let f = flat(&mut s);
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(2), "the strip is in the flat too: {f}");

    for (version, saved, shells) in [("0.69.0", cut, 2), ("0.70.0", cut - 48.0 * 2.0, 1)] {
        let file = format!("src/tests/fixtures/sheet-bend-end-beside-a-cut-{version}.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, &format!("opened as {version} saved it"), saved, shells);
        let said = s.settle_recheck(true).join(" ");
        assert_eq!(said.contains("came out differently"), shells == 1, "{version}: {said:?}");
        holds(&mut s, &format!("{version}, kept as saved"), saved, shells);
        if shells == 1 {
            run(&mut s, "edit.undo", json!({}));
            holds(&mut s, "rebuilt", cut, 2);
        }
    }

    // The corners of a plate that widens towards the bend are still cut away past its ends, but the
    // flange says so.
    let s = plate(json!([[-250, -39], [250, -39], [172, 39], [-172, 39], [-250, -39]]), 3.0, false);
    assert_eq!(s.model.state().bodies[0].body.shell_count(), 1);
    let said = format!("{:?}", s.model.results.iter().map(|r| &r.warning).collect::<Vec<_>>());
    assert_eq!(said.matches("the corner past the bend's end at").count(), 2, "{said}");
}

/// A slanted plate's corners past a bend's ends go with the bend however the plate's outline is drawn
/// there (#37295): with one point more on their straight sides, chamfered by 1 mm, or rounded by 0.5 mm,
/// the flange is the one the sharp corners get, all of each corner lying in what the bend takes.
#[test]
fn a_split_chamfered_or_rounded_corner_past_a_bends_end_goes_with_the_bend() {
    // The right corner's points from the front edge up (the left one's mirrored), whether an arc of
    // 0.5 mm joins them, and how much shorter the front edge is at each end.
    let made = |corner: &[[f64; 2]], round: bool, shorter: f64| {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Sheet", "thickness": 2, "bend_radius": 1, "k_factor": 0.44, "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
        let left: Vec<[f64; 2]> = corner.iter().rev().map(|&[x, y]| [-x, y]).collect();
        let top = [[70.0, 30.0], [-70.0, 30.0]];
        if round {
            let ([a, b], [c, d]) = ([corner[0], corner[1]], [left[0], left[1]]);
            run(&mut s, "sketch.arc.center_point", json!({"center": [a[0], a[1] + 0.5], "start": a, "end": b}));
            run(&mut s, "sketch.arc.center_point", json!({"center": [d[0], d[1] + 0.5], "start": c, "end": d}));
            run(&mut s, "sketch.line", json!({"points": [d, a]}));
            run(&mut s, "sketch.line", json!({"points": [b, top[0], top[1], c]}));
        } else {
            let outline: Vec<[f64; 2]> = corner.iter().chain(&top).chain(&left).chain(&corner[..1]).copied().collect();
            run(&mut s, "sketch.line", json!({"points": outline}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Plate", "flip": true}));
        let setback = 3.0 - shorter;
        let flange = json!({"type": "edge", "edges": [[0, -30, -2]], "height": 12, "start_setback": setback, "end_setback": setback, "position": "material_outside"});
        run(&mut s, "sheet.flange", flange);
        assert_eq!(s.model.state().bodies[0].body.shell_count(), 1);
        let said = format!("{:?}", s.model.results.iter().map(|r| &r.warning).collect::<Vec<_>>());
        assert_eq!(said.matches("the corner past the bend's end at").count(), 2, "{said}");
        volume(&mut s)
    };
    let sharp = made(&[[100.0, -30.0]], false, 0.0);
    // The side runs from (100, -30) at 1 : 2 back: 1 mm along it is (1, 2) / sqrt 5, and a round of
    // 0.5 mm touches both sides (1 + sqrt 5) / 4 from the corner. The bend takes the plate's first 1 mm.
    let (w, back) = (1.0 / 5f64.sqrt(), (1.0 + 5f64.sqrt()) / 4.0);
    let up = |far: f64| [100.0 - far * w, -30.0 + 2.0 * far * w];
    for (what, corner, round, shorter) in [
        ("split", [[100.0, -30.0], [99.4, -28.8]], false, 0.0),
        ("chamfered", [[99.0, -30.0], up(1.0)], false, 1.0),
        ("rounded", [[100.0 - back, -30.0], up(back)], true, back),
    ] {
        let got = made(&corner, round, shorter);
        assert!((got - sharp).abs() < 1e-6, "{what}: {got}, sharp {sharp}");
    }
}

/// So do the corners of a plate whose sides are arcs bowing into it, wider at the bend: the flange is
/// the one 0.70.0 builds, one piece in the part and in the flat, and it says that the corners were cut
/// away. By hand: the plate past the bend's tangent line, a bend as wide as the plate is there, and
/// the flange above it. The first plate's arcs were taken for cut-outs and the flange refused,
/// the second's corners stayed as two loose pieces of 14.8 mm².
#[test]
fn a_corner_whose_side_bows_into_the_plate_goes_with_the_bend() {
    for (radius, relief, width, center, end, top) in [
        (2.0_f64, json!({"relief_width": 3, "bend_relief_shape": "obround"}), 72.798, [-50.816_f64, 50.412], [15.160_f64, 22.649], 50.212),
        (1.0, json!({"relief_width": 0.5}), 117.255, [-104.661, 406.353], [42.180, 13.270], 31.815),
    ] {
        let mut s = Session::default();
        let mut rule = json!({"name": "Sheet", "thickness": 2, "bend_radius": radius, "k_factor": 0.44, "active": true});
        for (key, value) in relief.as_object().unwrap() {
            rule[key.as_str()] = value.clone();
        }
        run(&mut s, "sheet.manage_rules", rule);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
        // The center given to three decimals, put exactly as far from both of its arc's ends.
        let (mid, chord) = ([end[0] / 2.0, end[1] / 2.0], end[0].det_hypot(end[1]));
        let square = [-end[1] / chord, end[0] / chord];
        let off = (center[0] - mid[0]) * square[0] + (center[1] - mid[1]) * square[1];
        let center = [mid[0] + square[0] * off, mid[1] + square[1] * off];
        let mirrored = |p: [f64; 2]| [width - p[0], p[1]];
        // Anticlockwise about their centers: the left one from its lower end up, the right one down.
        run(&mut s, "sketch.arc.center_point", json!({"center": center, "start": [0, 0], "end": end}));
        run(&mut s, "sketch.arc.center_point", json!({"center": mirrored(center), "start": mirrored(end), "end": [width, 0]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [width, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [end, [end[0], top], mirrored([end[0], top]), mirrored(end)]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Plate", "flip": true}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[width / 2.0, 0, -2]], "height": 15, "angle": 90, "position": "inside"}));
        assert_eq!(s.model.state().bodies[0].body.shell_count(), 1);
        let said = format!("{:?}", s.model.results.iter().map(|r| &r.warning).collect::<Vec<_>>());
        assert_eq!(said.matches("the corner past the bend's end at").count(), 2, "{said}");
        let f = flat(&mut s);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "no loose piece: {f}");
        // The arc's x at height y is cx + sqrt(r^2 - (y - cy)^2), and its integral up to y as below.
        let ([cx, cy], thick) = (center, 2.0);
        let (r, line) = (cx.det_hypot(cy), radius + thick);
        let root = |y: f64| (r * r - (y - cy) * (y - cy)).sqrt();
        let up_to = |y: f64| cx * y + ((y - cy) * root(y) + r * r * (y - cy).det_atan2(root(y))) / 2.0;
        let plate = width * (top - line) - 2.0 * (up_to(end[1]) - up_to(line)) - 2.0 * end[0] * (top - end[1]);
        let wide = width - 2.0 * (cx + root(line));
        let bend = wide * std::f64::consts::FRAC_PI_4 * (line * line - radius * radius);
        let expected = thick * plate + bend + wide * thick * (15.0 - line);
        let got = volume(&mut s);
        assert!((got - expected).abs() < 1e-5, "{got}, expected {expected}");
    }
}
