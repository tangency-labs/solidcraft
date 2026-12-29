//! A Single hole placed by distances from reference edges (#37): the centre sits at the typed
//! distances from straight edges of its face, measured in the face's plane, follows the edges
//! when the part changes (also after the design is saved and reopened), and a bad reference is
//! refused with an error. A cylinder takes the same references for its base (#6380), and so does a
//! cone (#24230). A hole, a cylinder or a cone may instead go on the centre of a round edge, moved
//! by an offset on its face (#18047).

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::PI;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::FeatureKind;

use crate::{EngineError, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn solid_at(s: &Session, p: Vec3) -> bool {
    s.model.state().bodies.iter().any(|b| b.body.classify_point(p).unwrap() == solidcraft_kernel::PointClass::Inside)
}

/// The bore (5 mm across, 4 mm deep, down from the top face at z = `top`) is about (x, y):
/// empty on its axis and up to 2 mm from it, solid 3 mm from it in every direction (the margins
/// leave room for the facets of a larger body's coarser mesh).
fn bore_at(s: &Session, x: f64, y: f64, top: f64) {
    let at = Vec3::new(x, y, top - 2.0);
    for k in 0..8 {
        let a = PI / 4.0 * f64::from(k);
        let p = |r: f64| at + Vec3::new(a.det_cos(), a.det_sin(), 0.0) * r;
        assert!(!solid_at(s, p(0.0)) && !solid_at(s, p(2.0)), "the bore about ({x}, {y}) is empty {a} rad from +x");
        assert!(solid_at(s, p(3.0)), "the wall about ({x}, {y}) is solid {a} rad from +x");
    }
}

/// The last feature's position and reference edges.
fn hole(s: &Session) -> (Vec3, Vec<solidcraft_doc::HoleReference>) {
    match &s.doc.features.last().map(|f| &f.kind) {
        Some(FeatureKind::Hole { position, references, .. }) => (position.0, references.clone()),
        other => panic!("the last feature is not a hole: {other:?}"),
    }
}

/// A 50 × 40 × 10 box from the origin whose length and width are parameters.
fn plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "50 mm"}));
    run(&mut s, "parameters.add", json!({"name": "wid", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "len", "width": "wid", "height": 10, "corner": [0, 0, 0]}));
    s
}

/// A Ø5 × 4 hole picked at (30, 25) on the top, with these references.
fn referenced(references: Value) -> Value {
    json!({"position": [30, 25, 10], "diameter": 5, "depth": 4, "name": "H", "references": references})
}

#[test]
fn a_hole_sits_at_its_distances_from_two_edges() {
    let mut s = plate();
    // 10 mm from the left edge (x = 0) and 12 mm from the front edge (y = 0) of the top.
    run(&mut s, "solid.hole", referenced(json!([{"edge": [0, 20, 10], "distance": 10}, {"edge": [25, 0, 10], "distance": "12 mm"}])));
    let (position, refs) = hole(&s);
    assert!(position.dist(Vec3::new(10.0, 12.0, 10.0)) < 1e-6, "the hole is placed at (10, 12), not {position:?}");
    assert_eq!(refs.len(), 2);
    bore_at(&s, 10.0, 12.0, 10.0);
    assert!(solid_at(&s, Vec3::new(30.0, 25.0, 8.0)), "nothing is drilled where the face was picked");
    // The distances are the hole's parameters, named like its other inputs.
    let f = s.doc.find_feature("H").unwrap();
    let labels: Vec<&str> = f.kind.inputs().iter().map(|(label, _, _)| *label).collect();
    assert_eq!(labels.iter().filter(|l| **l == "Reference distance").count(), 2, "{labels:?}");
    assert_eq!(f.param_names.len(), labels.len());
    assert_eq!(f.edge_names.len(), 2, "each reference edge keeps its persistent name");
    // One reference: the hole moves square to that edge and keeps its place along it.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.hole", referenced(json!([{"edge": [0, 20, 10], "distance": 10}])));
    bore_at(&s, 10.0, 25.0, 10.0);
}

#[test]
fn a_larger_hole_goes_on_the_centre_of_a_hole_already_drilled() {
    // #8919: the centre lies in the opening of the Ø10 hole, not on the top's material, and is
    // still on the face: the Ø20 hole opens it up. A centre past the face's outline stays refused.
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [25, 20, 10], "diameter": 10, "name": "Small"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 10, 10], "diameter": 20, "name": "Big",
        "references": [{"edge": [0, 20, 10], "distance": 25}, {"edge": [25, 0, 10], "distance": 20}]}),
    );
    let (position, _) = hole(&s);
    assert!(position.dist(Vec3::new(25.0, 20.0, 10.0)) < 1e-6, "the hole is placed at (25, 20), not {position:?}");
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().volume;
    let expect = 50.0 * 40.0 * 10.0 - PI * 100.0 * 10.0;
    assert!((volume(&s) - expect).abs() < 1e-6 * expect, "{} != {expect}", volume(&s));
    // Rebuilt from the design (the edges found again): still on the face.
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "60 mm"}));
    let big = s.doc.find_feature("Big").unwrap().id;
    assert!(s.model.result(big).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(big).map(|r| &r.error));
    let expect = 60.0 * 40.0 * 10.0 - PI * 100.0 * 10.0;
    assert!((volume(&s) - expect).abs() < 1e-6 * expect, "{} != {expect}", volume(&s));
    let p = json!({"position": [10, 10, 10], "diameter": 20, "references": [{"edge": [0, 20, 10], "distance": 25}, {"edge": [25, 0, 10], "distance": 50}]});
    match s.execute("solid.hole", &p) {
        Err(e) => assert!(e.to_string().contains("off its face"), "{e}"),
        Ok(_) => panic!("a centre past the face's outline is refused"),
    }
}

#[test]
fn a_reference_edge_is_found_on_its_own_part_when_another_part_touches_the_hole() {
    // A pad lies on the plate where the hole is picked, so both surfaces are as near as can be
    // and the pad comes first: the plate's edges must still be found on the plate.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 4, "corner": [25, 20, 10], "operation": "new", "body_name": "Pad"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.hole", referenced(json!([{"edge": [0, 20, 10], "distance": 10}, {"edge": [25, 0, 10], "distance": "12 mm"}])));
    let (position, _) = hole(&s);
    assert!(position.dist(Vec3::new(10.0, 12.0, 10.0)) < 1e-6, "the hole is placed at (10, 12), not {position:?}");
}

#[test]
fn a_hole_follows_its_edges_when_the_box_grows() {
    let mut s = plate();
    // From the far edges: 10 mm from x = len, 12 mm from y = wid.
    run(&mut s, "solid.hole", referenced(json!([{"edge": [50, 20, 10], "distance": 10}, {"edge": [25, 40, 10], "distance": 12}])));
    bore_at(&s, 40.0, 28.0, 10.0);
    let id = s.doc.find_feature("H").unwrap().id;
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "80 mm"}));
    run(&mut s, "parameters.change", json!({"name": "wid", "expression": "65 mm"}));
    assert!(s.model.result(id).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(id).map(|r| &r.error));
    bore_at(&s, 70.0, 53.0, 10.0);
    assert!(solid_at(&s, Vec3::new(40.0, 28.0, 8.0)), "the old spot is solid again");
    // A distance is a parameter too: changing it moves the hole.
    let d = s.doc.find_feature("H").unwrap().param_names.last().cloned().unwrap();
    run(&mut s, "parameters.change", json!({"name": d, "expression": "20 mm"}));
    bore_at(&s, 70.0, 45.0, 10.0);
    // Smaller than where the hole was placed: it still follows its edges.
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "30 mm"}));
    bore_at(&s, 20.0, 45.0, 10.0);
    // Saved and reopened, the hole keeps its references and its place.
    let mut t = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    t.refresh();
    bore_at(&t, 20.0, 45.0, 10.0);
    assert_eq!(hole(&t).1, hole(&s).1);
}

#[test]
fn a_referenced_hole_can_be_patterned_and_mirrored() {
    // #8055, #6754: a pattern or mirror places its copies from the hole's own spot, found again
    // after the hole has been drilled. Through the plate, its centre is then in the opening, with
    // no face under it.
    let mut s = plate();
    let mut through = referenced(json!([{"edge": [0, 20, 10], "distance": 10}, {"edge": [25, 0, 10], "distance": 12}]));
    through.as_object_mut().unwrap().remove("depth");
    run(&mut s, "solid.hole", through);
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 12, "dir2": [0, 1, 0], "count2": 2, "spacing2": 12, "name": "P"}),
    );
    for (x, y) in [(10.0, 12.0), (22.0, 12.0), (10.0, 24.0), (22.0, 24.0)] {
        bore_at(&s, x, y, 10.0);
    }
    run(&mut s, "solid.mirror", json!({"features": ["H"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}, "name": "M"}));
    bore_at(&s, 40.0, 12.0, 10.0);
    // The copies still follow the hole's edges.
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "60 mm"}));
    let p = s.doc.find_feature("P").unwrap().id;
    assert!(s.model.result(p).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(p).map(|r| &r.error));
    bore_at(&s, 22.0, 24.0, 10.0);
}

#[test]
fn a_referenced_hole_is_copied_after_a_later_fillet_rounds_its_reference_edge() {
    // #24660: an 80 × 40 × 10 extrude of a sketch rectangle, a hole 15 mm from the right top
    // edge (x = 40) and 12 mm from the front top edge (y = -20), so at (25, -8), and then a fillet
    // on that right edge. The copies place the hole as it was placed: the rounded edge's name
    // finds no edge in the model after the fillet, and they were refused ("the reference …
    // no longer exists as it was picked").
    for (command, params, copy) in [
        ("solid.mirror", json!({"features": ["H"], "plane": "YZ", "name": "M"}), (-25.0, -8.0)),
        ("solid.pattern.rectangular", json!({"features": ["H"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 12, "name": "P"}), (25.0, 4.0)),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-40, -20], "p1": [40, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [0], "distance": 10}));
        let measure = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0].clone();
        let block = measure(&mut s);
        run(
            &mut s,
            "solid.hole",
            json!({"position": [20, 5, 10], "diameter": 5, "depth": 4, "name": "H", "references": [{"edge": [40, 0, 10], "distance": 15}, {"edge": [0, -20, 10], "distance": 12}]}),
        );
        bore_at(&s, 25.0, -8.0, 10.0);
        let drilled = measure(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 10]], "radius": 2}));
        let rounded = measure(&mut s);
        let r = s.execute(command, &params);
        assert!(r.is_ok(), "{command}: {r:?}");
        bore_at(&s, 25.0, -8.0, 10.0);
        bore_at(&s, copy.0, copy.1, 10.0);
        // The copy is one more bore like the hole's, in the same one shell.
        let copied = measure(&mut s);
        let volume = |m: &Value| m["volume_mm3"].as_f64().expect("a volume");
        let want = volume(&rounded) - (volume(&block) - volume(&drilled));
        assert!((volume(&copied) - want).abs() < 1e-6 * want, "{command}: {} mm³, expected {want} mm³", volume(&copied));
        let count = |m: &Value, what: &str| m[what].as_i64().expect("a count");
        assert_eq!(copied["kernel"]["shells"].as_i64(), Some(1), "{command}: {copied}");
        for what in ["faces", "edges", "vertices"] {
            let want = count(&rounded, what) + count(&drilled, what) - count(&block, what);
            assert_eq!(count(&copied, what), want, "{command}: {what}: block {block}, drilled {drilled}, rounded {rounded}, copied {copied}");
        }
    }
}

/// #33236: a hole placed from the design's origin and axes, with no edge to measure from. The
/// plate is not centred on the origin's foot, and grows toward +x with `len`, so a hole that
/// followed an edge would move; these must stay where the origin and the axes put them.
/// - the origin, offset (5, -3): the centre is at (5, -3) on the top, X along world X;
/// - the Y and X axes at 12 and 7: at (12, 7) when picked on their +x, +y side, and at (-12, -7)
///   when picked on the other side (the distance grows toward the side the hole is on);
/// - an edge and an axis together: 5 mm from the plate's right edge, on the X axis.
///
/// Each reference's stored name is empty for a datum (found by what it is), and a saved design
/// reopens with the same references and the same bore.
#[test]
fn a_hole_is_placed_from_the_designs_origin_and_axes() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "50 mm"}));
    run(&mut s, "solid.box", json!({"length": "len", "width": 40, "height": 10, "corner": [-20, -20, 0]}));
    let at = |x: f64, y: f64, references: Value| json!({"position": [x, y, 10], "diameter": 5, "depth": 4, "references": references});
    run(&mut s, "solid.hole", at(10.0, 8.0, json!([{"origin": true, "offset": [5, -3]}])));
    let (position, refs) = hole(&s);
    assert!(position.dist(Vec3::new(5.0, -3.0, 10.0)) < 1e-6, "on the origin moved by (5, -3), not {position:?}");
    assert_eq!(refs[0].datum, Some(solidcraft_doc::HoleDatum::Origin));
    bore_at(&s, 5.0, -3.0, 10.0);
    run(&mut s, "solid.hole", at(10.0, 8.0, json!([{"axis": "y", "distance": 12}, {"axis": "x", "distance": "7 mm"}])));
    assert!(hole(&s).0.dist(Vec3::new(12.0, 7.0, 10.0)) < 1e-6, "12 from the Y axis and 7 from the X axis: {:?}", hole(&s).0);
    bore_at(&s, 12.0, 7.0, 10.0);
    run(&mut s, "solid.hole", at(-10.0, -8.0, json!([{"axis": "y", "distance": 12}, {"axis": "x", "distance": 7}])));
    assert!(hole(&s).0.dist(Vec3::new(-12.0, -7.0, 10.0)) < 1e-6, "on the side it was picked: {:?}", hole(&s).0);
    bore_at(&s, -12.0, -7.0, 10.0);
    // The right edge is at x = 30: 5 mm in from it, on the X axis.
    run(&mut s, "solid.hole", at(10.0, 8.0, json!([{"edge": [30, 10, 10], "distance": 5}, {"axis": "X", "distance": 0}])));
    assert!(hole(&s).0.dist(Vec3::new(25.0, 0.0, 10.0)) < 1e-6, "5 from the right edge, on the X axis: {:?}", hole(&s).0);
    let last = s.doc.features.last().unwrap();
    assert_eq!(last.edge_names.len(), 2);
    assert!(!last.edge_names[0].is_empty() && last.edge_names[1].is_empty(), "the edge keeps its name, the axis has none: {:?}", last.edge_names);
    // The plate grows toward +x: the datum holes stay, the edge's moves with the edge.
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "60 mm"}));
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    bore_at(&s, 5.0, -3.0, 10.0);
    bore_at(&s, 12.0, 7.0, 10.0);
    bore_at(&s, -12.0, -7.0, 10.0);
    bore_at(&s, 35.0, 0.0, 10.0);
    // Saved and reopened: the same references and bores.
    let mut t = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    t.refresh();
    assert_eq!(hole(&t).1, hole(&s).1);
    bore_at(&t, 5.0, -3.0, 10.0);
    bore_at(&t, 35.0, 0.0, 10.0);
}

/// #34880 review: the origin stays where it is while a later Move carries the body, so a pattern
/// of a hole placed from it starts from the hole as carried. A hole 5, -3 from the origin, the
/// plate moved 10 mm along +x: the hole is at (15, -3), and a pattern 20 mm along +x puts its copy
/// at (35, -3). The marker the pattern shows before OK is there too; taking the hole back
/// through the Move without carrying the origin with it put the marker at (25, -3).
#[test]
fn a_hole_on_the_origin_is_patterned_from_where_a_move_carried_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 8, 10], "diameter": 5, "name": "H", "references": [{"origin": true, "offset": [5, -3]}]}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [10, 0, 0]}));
    bore_at(&s, 15.0, -3.0, 10.0);
    let pattern = json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "P"});
    let markers = s.pattern_markers("solid.pattern.rectangular", &pattern).expect("the pattern's markers");
    let near = |p: Vec3, x: f64| (p.x - x).abs() < 1e-6 && (p.y + 3.0).abs() < 1e-6;
    assert!(
        markers.iter().any(|m| near(m.positions[0], 35.0)),
        "a marker at (35, -3): {:?}",
        markers.iter().map(|m| m.positions).collect::<Vec<_>>()
    );
    run(&mut s, "solid.pattern.rectangular", pattern);
    bore_at(&s, 15.0, -3.0, 10.0);
    bore_at(&s, 35.0, -3.0, 10.0);
}

/// #34880 review: a Move that turns the body carries holes placed from the origin and the axes
/// with it, as it carries a hole placed from edges: the plate turned 90 degrees about Z, the hole
/// 5, -3 from the origin is at (3, 5), the one 12 from the Y axis and 7 from the X axis at
/// (-7, 12), and the one 5 mm in from the right edge (x = 50), on the X axis, at (0, 45).
#[test]
fn holes_on_the_origin_and_axes_turn_with_a_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    let at = |x: f64, y: f64, references: Value| json!({"position": [x, y, 10], "diameter": 5, "depth": 4, "references": references});
    run(&mut s, "solid.hole", at(10.0, 8.0, json!([{"origin": true, "offset": [5, -3]}])));
    run(&mut s, "solid.hole", at(10.0, 8.0, json!([{"axis": "y", "distance": 12}, {"axis": "x", "distance": 7}])));
    run(&mut s, "solid.hole", at(40.0, 8.0, json!([{"edge": [50, 10, 10], "distance": 5}, {"axis": "x", "distance": 0}])));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "angle": "90 deg"}));
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    bore_at(&s, 3.0, 5.0, 10.0);
    bore_at(&s, -7.0, 12.0, 10.0);
    bore_at(&s, 0.0, 45.0, 10.0);
}

/// #34880 review: in an inch design a bare reference distance is inches, as every other bare
/// length of the hole is: 1 from the Y axis puts the centre 25.4 mm from it, not 1 mm. Read in
/// millimetres the hole went to x = 1, still on the plate, so only the bore's place shows it.
#[test]
fn a_bare_datum_distance_reads_in_the_design_unit() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "solid.box", json!({"length": "70 mm", "width": "40 mm", "height": "10 mm", "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 8, 10], "diameter": "5 mm", "depth": "4 mm", "references": [{"axis": "y", "distance": 1}, {"axis": "x", "distance": "5 mm"}]}),
    );
    assert!(hole(&s).0.dist(Vec3::new(25.4, 5.0, 10.0)) < 1e-6, "1 in from the Y axis: {:?}", hole(&s).0);
    bore_at(&s, 25.4, 5.0, 10.0);
}

/// #34880 review: a cylinder placed from the axes alone stays where the Move took it, so a
/// pattern copies it from there: 5 mm from the Y axis on the X axis, the plate moved 10 mm
/// along +x, a pattern 20 mm along +x puts the copy at x = 35. Taking the base back through
/// the Move, as for a base placed from the body's own edges, put it at x = 25.
#[test]
fn a_cylinder_on_the_axes_is_patterned_from_where_a_move_carried_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [8, 2, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "name": "Peg", "references": [{"axis": "y", "distance": 5}, {"axis": "x", "distance": 0}]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [10, 0, 0]}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Peg"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "P"}));
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    for x in [15.0, 35.0] {
        assert!(solid_at(&s, Vec3::new(x, 0.0, 12.5)), "a peg at x = {x}");
    }
    assert!(!solid_at(&s, Vec3::new(25.0, 0.0, 12.5)), "no peg at x = 25");
}

/// #34880 review: a cylinder placed from an edge and an axis moves with the body as a whole, so a
/// pattern copies it from where the Move took it: 5 mm in from the right edge (x = 50) on the X
/// axis is (45, 0); the plate moved 5 mm along +y puts it at (45, 5), and a pattern 20 mm along
/// -x puts the copy at (25, 5). Taking the base back through the whole Move, while the axis had
/// stayed where it was, put the copy at (25, 0).
#[test]
fn a_cylinder_on_an_edge_and_an_axis_is_patterned_from_where_a_move_carried_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [40, 2, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "name": "Peg", "references": [{"edge": [50, 10, 10], "distance": 5}, {"axis": "x", "distance": 0}]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 5, 0]}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Peg"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 20, "name": "P"}));
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    for x in [45.0, 25.0] {
        assert!(solid_at(&s, Vec3::new(x, 5.0, 12.5)), "a peg at ({x}, 5)");
    }
    assert!(!solid_at(&s, Vec3::new(25.0, 0.0, 12.5)), "no peg at (25, 0)");
}

/// #34880 review: the markers of a pattern of a Cylinder or Cone placed from an edge and an axis
/// stand where its copies go after a Move across the plate, as after one along the axis. The
/// feature 5 mm in from the right edge (x = 50) on the X axis stands at (45, 0); the plate moved
/// 5 mm along +y takes it to (45, 5), and a pattern 20 mm along -x copies it to (25, 5): its
/// marker, at the copy's middle 2.5 mm above the top, is at (25, 5, 12.5), and none is at y = 10,
/// where taking the Move twice put it.
#[test]
fn edge_and_axis_features_moved_across_keep_their_markers_on_their_copies() {
    for (cmd, extra) in [("solid.cylinder", json!({"radius": 2})), ("solid.cone", json!({"radius": 2, "top_radius": 1}))] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
        let mut params = json!({"base": [40, 2, 10], "axis": [0, 0, 1], "height": 5, "operation": "join", "name": "Peg", "references": [{"edge": [50, 10, 10], "distance": 5}, {"axis": "x", "distance": 0}]});
        for (k, v) in extra.as_object().unwrap() {
            params[k] = v.clone();
        }
        run(&mut s, cmd, params);
        run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 5, 0]}));
        let pattern = json!({"features": ["Peg"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 20, "name": "P"});
        let markers = s.pattern_markers("solid.pattern.rectangular", &pattern).expect("the pattern's markers");
        let positions: Vec<Vec3> = markers.iter().flat_map(|m| m.positions).collect();
        let near = |q: Vec3| positions.iter().any(|p| (*p - q).len() < 1e-6);
        assert!(near(Vec3::new(25.0, 5.0, 12.5)), "{cmd}: a marker at (25, 5, 12.5): {positions:?}");
        assert!(!positions.iter().any(|p| (p.y - 10.0).abs() < 1e-6), "{cmd}: no marker at y = 10: {positions:?}");
        run(&mut s, "solid.pattern.rectangular", pattern);
        assert!(solid_at(&s, Vec3::new(25.0, 5.0, 12.0)), "{cmd}: the copy at (25, 5)");
    }
}

/// #34880 review: a hole placed from the origin, on a plate moved 5 mm up along its drill, is
/// copied by a pattern from its moved place: the copy 20 mm along +x is a bore 4 mm down from the
/// moved top face (z = 15). The origin's lift was taken from the hole's drawn point (z = 10)
/// while the origin was carried up, so the copy started 5 mm too low, a void under the top.
#[test]
fn a_hole_on_the_origin_moved_along_its_drill_is_patterned_from_its_moved_place() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 10], "diameter": 5, "depth": 4, "name": "H", "references": [{"origin": true, "offset": [5, -3]}]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 5]}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "P"}));
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    bore_at(&s, 5.0, -3.0, 15.0);
    bore_at(&s, 25.0, -3.0, 15.0);
}

/// #34880 review: a pattern replays a hole placed from the origin in the opening it has already
/// drilled, where the point finds no face it enters: the copies are placed as the hole is, not
/// refused as a drill along a face.
#[test]
fn a_hole_on_the_origin_replays_in_its_own_opening() {
    let mut s = plate();
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 10, 10], "diameter": 5, "depth": 4, "name": "H", "references": [{"origin": true, "offset": [8, 6]}]}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 15, "name": "P"}));
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    for x in [8.0, 23.0, 38.0] {
        bore_at(&s, x, 6.0, 10.0);
    }
}

/// #34880 review: the distances from the X and Y axes keep their parameter names when the two
/// references change places in an edit: both axes store the origin as their point, so keyed by
/// that point the names went by position, and a parameter that read the X distance (5) read the
/// Y one (8) after the swap.
#[test]
fn datum_distances_keep_their_names_when_the_axes_change_places() {
    let x = json!({"axis": "x", "distance": "5"});
    let y = json!({"axis": "y", "distance": "8"});
    let mut s = plate();
    run(&mut s, "solid.hole", referenced(json!([x, y])));
    let names = |s: &Session| {
        let f = s.doc.find_feature("H").unwrap();
        f.kind
            .inputs()
            .into_iter()
            .zip(&f.param_names)
            .filter(|((label, _, _), _)| *label == "Reference distance")
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>()
    };
    let original = names(&s);
    let [x_name, y_name] = original.as_slice() else { panic!("expected two distances: {original:?}") };
    run(&mut s, "parameters.add", json!({"name": "x_gap", "expression": x_name}));
    // the stored references, in the other order (an edit sets the feature's own form)
    let stored = match &s.doc.find_feature("H").unwrap().kind {
        FeatureKind::Hole { references, .. } => serde_json::to_value(references).unwrap(),
        _ => panic!("H is a hole"),
    };
    let reversed: Vec<Value> = stored.as_array().unwrap().iter().rev().cloned().collect();
    run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"references": reversed}}));
    assert_eq!(names(&s), [y_name.clone(), x_name.clone()]);
    assert_eq!(run(&mut s, "expr.evaluate", json!({"expression": "x_gap"}))["value"], 5.0);
}

/// #34880 review: a pattern copies from where a turning Move took them a hole placed from the
/// origin, a cone placed from the axes, and a hole placed from two edges alone, and its markers
/// before OK are there too. The plate turned 90 degrees about Z puts the origin's hole (5, -3)
/// at (3, 5), the cone 12 from the Y axis and 7 from the X axis at (-7, 12), and the hole 20 in
/// from the right edge (x = 50) and 12 in from the back edge (y = 20), at (30, 8), at (-8, 30); a
/// pattern 10 mm along +y copies them to (3, 15), (-7, 22) and (-8, 40).
#[test]
fn datum_and_edge_features_turned_by_a_move_are_patterned_from_there() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 10], "diameter": 5, "depth": 4, "name": "H", "references": [{"origin": true, "offset": [5, -3]}]}),
    );
    run(
        &mut s,
        "solid.cone",
        json!({"base": [12, 7, 10], "axis": [0, 0, 1], "radius": 3, "top_radius": 1, "height": 5, "operation": "join", "name": "K", "references": [{"axis": "y", "distance": 12}, {"axis": "x", "distance": 7}]}),
    );
    run(
        &mut s,
        "solid.hole",
        json!({"position": [30, 8, 10], "diameter": 5, "depth": 4, "name": "E", "references": [{"edge": [50, 10, 10], "distance": 20}, {"edge": [10, 20, 10], "distance": 12}]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "angle": "90 deg"}));
    let pattern = json!({"features": ["H", "K", "E"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 10, "name": "P"});
    let markers = s.pattern_markers("solid.pattern.rectangular", &pattern).expect("the pattern's markers");
    let shown = |x: f64, y: f64| markers.iter().any(|m| m.positions.iter().any(|p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6));
    for (x, y) in [(3.0, 15.0), (-8.0, 40.0)] {
        assert!(shown(x, y), "a marker at ({x}, {y}): {:?}", markers.iter().map(|m| m.positions).collect::<Vec<_>>());
    }
    run(&mut s, "solid.pattern.rectangular", pattern);
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    for (x, y) in [(3.0, 5.0), (3.0, 15.0), (-8.0, 30.0), (-8.0, 40.0)] {
        bore_at(&s, x, y, 10.0);
    }
    cone_at(&s, -7.0, 12.0);
    cone_at(&s, -7.0, 22.0);
}

/// #34880 review: an edge reference saved without its name (older designs) beside an axis keeps
/// each distance's parameter name when the two change places in an edit: the edge's name is
/// found again from the model, the axis is keyed by what it is, so a parameter that read the
/// edge's distance (5) still reads 5 after the swap.
#[test]
fn an_unnamed_edge_and_an_axis_keep_their_names_when_they_change_places() {
    let mut s = plate();
    run(&mut s, "solid.hole", referenced(json!([{"edge": [50, 20, 10], "distance": "5"}, {"axis": "x", "distance": "7"}])));
    let id = s.doc.find_feature("H").unwrap().id;
    if let Some(f) = s.doc_mut().feature_mut(id) {
        f.edge_names = vec![String::new(), String::new()];
    }
    s.refresh();
    let names = |s: &Session| {
        let f = s.doc.find_feature("H").unwrap();
        f.kind
            .inputs()
            .into_iter()
            .zip(&f.param_names)
            .filter(|((label, _, _), _)| *label == "Reference distance")
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>()
    };
    let original = names(&s);
    let [edge_name, axis_name] = original.as_slice() else { panic!("expected two distances: {original:?}") };
    run(&mut s, "parameters.add", json!({"name": "edge_gap", "expression": edge_name}));
    let stored = match &s.doc.find_feature("H").unwrap().kind {
        FeatureKind::Hole { references, .. } => serde_json::to_value(references).unwrap(),
        _ => panic!("H is a hole"),
    };
    let reversed: Vec<Value> = stored.as_array().unwrap().iter().rev().cloned().collect();
    run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"references": reversed}}));
    assert_eq!(names(&s), [axis_name.clone(), edge_name.clone()]);
    assert_eq!(run(&mut s, "expr.evaluate", json!({"expression": "edge_gap"}))["value"], 5.0);
    bore_at(&s, 45.0, 7.0, 10.0);
}

/// #33236: what a datum reference cannot be. An axis square to the face (Z on the top) has no
/// line on it; the origin is the only reference, as a circle is; an axis takes a distance and
/// the origin an offset; a datum takes no edge; an unknown axis is named.
#[test]
fn a_datum_reference_that_cannot_place_a_hole_is_refused() {
    let mut s = plate();
    let refused = |s: &mut Session, references: Value, words: &str| match s.execute("solid.hole", &referenced(references.clone())) {
        Err(e) => assert!(e.to_string().contains(words), "{references}: {e}"),
        Ok(_) => panic!("{references} is refused"),
    };
    refused(&mut s, json!([{"axis": "z", "distance": 5}]), "square to the face");
    refused(&mut s, json!([{"origin": true}, {"axis": "x", "distance": 5}]), "the origin is the only reference");
    refused(&mut s, json!([{"axis": "x", "offset": [1, 2]}]), "give its `distance`");
    refused(&mut s, json!([{"origin": true, "distance": 3}]), "give its `offset`");
    refused(&mut s, json!([{"axis": "x", "edge": [0, 20, 10], "distance": 3}]), "takes no `edge`");
    refused(&mut s, json!([{"axis": "w", "distance": 3}]), "must be \"x\", \"y\" or \"z\"");
    refused(&mut s, json!([{"origin": true, "axis": "x"}]), "give one");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, FeatureKind::Hole { .. })), "nothing was added");
    // The origin's offsets are measured square to the drill: on a drill tilted to the top face
    // they would leave it, and the cylinder would start inside the plate (#34880 review).
    let tilted = json!({"base": [25, 20, 10], "axis": [-1, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": [{"origin": true}]});
    match s.execute("solid.cylinder", &tilted) {
        Err(e) => assert!(e.to_string().contains("square to the face"), "{e}"),
        Ok(_) => panic!("a tilted cylinder on the origin is refused"),
    }
}

/// #34880 review: a cylinder placed from the origin whose `base` lies off the plate is refused,
/// naming the base, though its offset (25, 20) puts the centre on the top: the face looked up at
/// the base took the top (the only face at that height) and the base at x = -5 was dropped. The
/// same cylinder with its base on the top builds there, and the refused one adds nothing.
#[test]
fn a_cylinder_on_the_origin_whose_base_is_off_its_face_is_refused() {
    let mut s = plate();
    let before = s.doc.features.len();
    let cylinder = |base: Value| json!({"base": base, "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": [{"origin": true, "offset": [25, 20]}]});
    match s.execute("solid.cylinder", &cylinder(json!([-5, 20, 10]))) {
        Err(e) => assert!(e.to_string().contains("`base` [-5, 20, 10] lies off the face"), "{e}"),
        Ok(_) => panic!("a base off the plate is refused"),
    }
    assert_eq!(s.doc.features.len(), before, "nothing was added");
    run(&mut s, "solid.cylinder", cylinder(json!([10, 8, 10])));
    assert!(solid_at(&s, Vec3::new(25.0, 20.0, 12.5)), "the cylinder stands at the offset's centre");
}

/// #34880 review: a cylinder placed from an axis checks that its base itself lies on the face the
/// distance is measured on, as one placed from the origin does. On the 50 x 40 plate, a base at
/// (55, 20, 10) is beside the plate, level with its top: the top was picked by its plane, and the
/// distance of 25 mm from the Y axis put the centre back on it, so the cylinder was built. It is
/// refused now and adds nothing; the same cylinder with its base on the top stands at x = 25.
#[test]
fn a_cylinder_on_an_axis_whose_base_is_off_its_face_is_refused() {
    let mut s = plate();
    let before = s.doc.features.len();
    let cylinder = |base: Value| json!({"base": base, "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": [{"axis": "y", "distance": 25}]});
    match s.execute("solid.cylinder", &cylinder(json!([55, 20, 10]))) {
        Err(e) => assert!(e.to_string().contains("`base` [55, 20, 10] lies off the face"), "{e}"),
        Ok(_) => panic!("a base off the plate is refused"),
    }
    assert_eq!(s.doc.features.len(), before, "nothing was added");
    run(&mut s, "solid.cylinder", cylinder(json!([10, 20, 10])));
    assert!(solid_at(&s, Vec3::new(25.0, 20.0, 12.5)), "the cylinder stands 25 mm from the Y axis");
}

/// #34880 review: a cylinder whose `base` finds no flat face under the origin reference is
/// refused, not placed at the offset. Plate A is the 50 × 40 × 10 box at the origin, plate B the
/// same box 70 mm along X and 10 mm up. The base (10, 8, 20) is 10 mm over A, the nearest body,
/// on no face; the offset (80, 5) puts the centre on B's top, where evaluation would then find a
/// face and build it. A base on A's top with an offset on it builds.
#[test]
fn a_cylinder_whose_base_is_on_no_face_under_the_origin_reference_is_refused() {
    let mut s = plate();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [70, 0, 10], "operation": "new", "body_name": "B"}));
    let before = s.doc.features.len();
    let cylinder = |base: Value, offset: Value| json!({"base": base, "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "new", "references": [{"origin": true, "offset": offset}]});
    match s.execute("solid.cylinder", &cylinder(json!([10, 8, 20]), json!([80, 5]))) {
        Err(e) => assert!(e.to_string().contains("no flat face at this point"), "{e}"),
        Ok(_) => panic!("a base on no face is refused"),
    }
    assert_eq!(s.doc.features.len(), before, "nothing was added");
    run(&mut s, "solid.cylinder", cylinder(json!([10, 8, 10]), json!([30, 20])));
    assert!(solid_at(&s, Vec3::new(30.0, 20.0, 12.5)), "the cylinder stands on A at the offset");
}

/// #34880 review: a hole that names the body it cuts measures its origin reference on that body.
/// A (20 × 40 × 10) and B (50 × 40 × 10) are separate bodies at the origin, their tops level. A
/// hole picked at (10, 8) on the top, cutting B, with the origin offset (30, 20): the centre is
/// on B's top and off A's. Taken on A, the body found first at the pick, it was refused as off
/// its face; it is drilled in B at (30, 20).
#[test]
fn a_holes_origin_reference_measures_on_the_body_it_cuts() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 10], "diameter": 5, "depth": 4, "targets": ["B"], "references": [{"origin": true, "offset": [30, 20]}]}),
    );
    bore_at(&s, 30.0, 20.0, 10.0);
}

/// #34880 review: a hole that names the body it cuts measures its axis reference on that body
/// too. A (20 × 40 × 10) and B (50 × 40 × 10) are separate bodies at the origin, their tops
/// level. A hole picked at (10, 8) on the top, cutting B, 30 from the Y axis: the centre (30, 8)
/// is on B's top and off A's. Taken on A, the body found first at the pick, it was refused as off
/// its face; it is drilled in B at (30, 8).
#[test]
fn a_holes_axis_reference_measures_on_the_body_it_cuts() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 10], "diameter": 5, "depth": 4, "targets": ["B"], "references": [{"axis": "y", "distance": 30}]}),
    );
    bore_at(&s, 30.0, 8.0, 10.0);
}

/// #34880 review: a Cylinder that names the body it joins takes its origin reference on that
/// body, as a hole does: on the same two bodies, a cylinder joined to B from (10, 8) on the top
/// with the origin offset (30, 20) stands on B at (30, 20). Taken on A it was refused as off its
/// face, both when made and when evaluated.
#[test]
fn a_cylinders_origin_reference_measures_on_the_body_it_cuts() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [10, 8, 10], "axis": [0, 0, 1], "radius": 2, "height": 4, "operation": "join", "targets": ["B"], "references": [{"origin": true, "offset": [30, 20]}]}),
    );
    assert!(solid_at(&s, Vec3::new(30.0, 20.0, 12.0)), "the cylinder stands on B at (30, 20)");
}

/// #34880 review: an offset from the design's origin that takes the hole's centre off the face it
/// was picked on is refused with that reason, as reference edges' distances are, and adds nothing.
/// The plate's top is 50 x 40 from the origin: (80, 5) is off it, (45, 35) on it.
#[test]
fn an_origin_offset_off_the_face_is_refused() {
    let mut s = plate();
    let before = s.doc.features.len();
    let at = |offset: Value| json!({"position": [10, 8, 10], "diameter": 5, "depth": 4, "references": [{"origin": true, "offset": offset}]});
    match s.execute("solid.hole", &at(json!([80, 5]))) {
        Err(EngineError::Internal(..)) | Ok(_) => panic!("a centre off the plate is refused"),
        Err(e) => assert!(e.to_string().contains("off its face"), "{e}"),
    }
    assert_eq!(s.doc.features.len(), before, "a refused hole adds nothing");
    run(&mut s, "solid.hole", at(json!([45, 35])));
    bore_at(&s, 45.0, 35.0, 10.0);
}

/// #34880 review: an origin offset is checked against the face the hole was picked on, not the
/// face its centre lands on. Two plates side by side, tops at z = 10: the hole picked at (10, 8)
/// on plate A (x 0 to 50) with the offset (80, 5) puts its centre on plate B (x 70 to 120). It is
/// refused for Hole and Cylinder alike and adds nothing; before, the centre replaced the position
/// and evaluation found B's face there, so B was drilled.
#[test]
fn an_origin_offset_onto_another_plate_is_refused() {
    let mut s = plate();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [70, 0, 0], "operation": "new"}));
    let before = s.doc.features.len();
    let hole = json!({"position": [10, 8, 10], "diameter": 5, "depth": 4, "references": [{"origin": true, "offset": [80, 5]}]});
    let cylinder = json!({"base": [10, 8, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": [{"origin": true, "offset": [80, 5]}]});
    for (command, p) in [("solid.hole", hole), ("solid.cylinder", cylinder)] {
        match s.execute(command, &p) {
            Err(EngineError::Internal(..)) | Ok(_) => panic!("{command}: an offset onto the other plate is refused"),
            Err(e) => assert!(e.to_string().contains("off its face"), "{command}: {e}"),
        }
    }
    assert_eq!(s.doc.features.len(), before, "a refused placement adds nothing");
    assert!(solid_at(&s, Vec3::new(80.0, 5.0, 8.0)), "plate B is not drilled");
}

/// #34880 review: a pattern's markers of a cylinder placed from the design's origin, after a Move
/// took the plate 30 mm up and off the cylinder's drawn base. The cylinder (base offset (25, 20) on
/// the top at z = 10) is carried to z = 40 with the plate; a pattern 10 mm along +x copies it to
/// (35, 20). Before, the marker seed rebuilt the cylinder at its drawn base, where no face is now,
/// and the whole pattern's markers were refused; the pattern itself built.
#[test]
fn an_origin_cylinder_moved_off_its_base_keeps_its_pattern_markers() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [25, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "name": "C", "references": [{"origin": true, "offset": [25, 20]}]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 30]}));
    let pattern = json!({"features": ["C"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "P"});
    let markers = s.pattern_markers("solid.pattern.rectangular", &pattern).expect("the pattern's markers");
    // the copy's marker, at the moved cylinder's middle: its base carried to z = 40, 5 mm high
    let at_copy = |p: &Vec3| (p.x - 35.0).abs() < 1e-6 && (p.y - 20.0).abs() < 1e-6 && (p.z - 42.5).abs() < 1e-6;
    assert!(
        markers.iter().any(|m| m.positions.iter().any(at_copy)),
        "a marker at (35, 20, 42.5): {:?}",
        markers.iter().map(|m| m.positions).collect::<Vec<_>>()
    );
    run(&mut s, "solid.pattern.rectangular", pattern);
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    for x in [25.0, 35.0] {
        assert!(solid_at(&s, Vec3::new(x, 20.0, 42.0)), "a cylinder at ({x}, 20) above the moved plate");
    }
}

/// #34880 review: a pattern by Total Length of a cylinder, a cone or a hole placed from the
/// origin, an edge and an axis, or an edge alone, after a Move took the plate 30 mm up, 5 mm along
/// that edge, or turned it a quarter about Y. The source is 4 mm wide along the pattern: three
/// copies over 14 mm stand 5 mm apart. Before, a source was measured at its drawn place, where the
/// moved plate has no face, and the pattern was refused; and a turned cylinder measured as drawn
/// is 5 mm wide there and a turned hole 6 mm (its height and depth), which would set the copies 4.5
/// or 4 mm apart. The copies of a boss on an edge alone, moved along that edge, stood 5 mm behind
/// it on `main` too: it was taken where the edge is now at its drawn place along it.
#[test]
fn a_total_length_measures_a_referenced_source_where_a_move_took_it() {
    type Placed = fn(Vec3) -> Vec3;
    let sources = [
        ("solid.cylinder", json!({"base": [25, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "name": "C"}), true),
        (
            "solid.cone",
            json!({"base": [25, 20, 10], "axis": [0, 0, 1], "radius": 2, "top_radius": 1.5, "height": 5, "operation": "join", "name": "C"}),
            true,
        ),
        ("solid.hole", json!({"position": [25, 20, 10], "diameter": 4, "depth": 6, "name": "C"}), false),
    ];
    let references = [
        json!([{"origin": true, "offset": [25, 20]}]),
        json!([{"edge": [50, 20, 10], "distance": 25}, {"axis": "x", "distance": 20}]),
        json!([{"edge": [50, 20, 10], "distance": 25}]),
    ];
    // where a point of the drawn plate is after the Move, and the pattern's way over its face
    let up: Placed = |p| p + Vec3::new(0.0, 0.0, 30.0);
    let along_edge: Placed = |p| p + Vec3::new(0.0, 5.0, 0.0);
    let turned: Placed = |p| Vec3::new(p.z, p.y, -p.x);
    let moves = [
        (json!({"bodies": ["Plate"], "translate": [0, 0, 30]}), up, Vec3::new(1.0, 0.0, 0.0)),
        (json!({"bodies": ["Plate"], "translate": [0, 5, 0]}), along_edge, Vec3::new(1.0, 0.0, 0.0)),
        (json!({"bodies": ["Plate"], "axis": [0, 1, 0], "angle": 90}), turned, Vec3::new(0.0, 0.0, -1.0)),
    ];
    for (command, source, adds) in &sources {
        for refs in &references {
            for (to, placed, along) in &moves {
                let case = format!("{command} {refs} {to}");
                let mut s = Session::default();
                run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
                let mut source = source.clone();
                source["references"] = refs.clone();
                run(&mut s, command, source);
                run(&mut s, "solid.move", to.clone());
                let pattern = json!({"features": ["C"], "dir1": [along.x, along.y, along.z], "count1": 3, "distance1": "count_total", "extent1": 14, "name": "P"});
                let markers = s.pattern_markers("solid.pattern.rectangular", &pattern);
                let made = s.execute("solid.pattern.rectangular", &pattern);
                assert!(made.is_ok(), "{case}: {made:?}");
                for f in &s.doc.features {
                    assert!(
                        s.model.result(f.id).is_some_and(|r| r.error.is_none()),
                        "{case}: {}: {:?}",
                        f.name,
                        s.model.result(f.id).map(|r| &r.error)
                    );
                }
                // 1 mm above the face for a boss, 1 mm below it for a hole
                let first = placed(Vec3::new(25.0, 20.0, if *adds { 11.0 } else { 9.0 }));
                for way in [0.0, 5.0, 10.0, 11.5] {
                    assert_eq!(solid_at(&s, first + *along * way), *adds, "{case}: a copy reaches {way} mm along the pattern");
                }
                for way in [-2.5, 2.5, 7.5, 12.5] {
                    assert_eq!(solid_at(&s, first + *along * way), !*adds, "{case}: no copy reaches {way} mm along the pattern");
                }
                // a boss's marker is at its middle, 2.5 mm above the face: the first copy's is 5 mm on
                let middle = placed(Vec3::new(25.0, 20.0, 12.5)) + *along * 5.0;
                match markers {
                    Ok(m) => {
                        assert!(!*adds || m.iter().any(|m| m.positions.iter().any(|p| (*p - middle).len() < 1e-6)), "{case}: no marker at {middle:?}")
                    }
                    Err(e) => panic!("{case}: markers: {e}"),
                }
            }
        }
    }
}

/// #34880 review: two Single holes on one sketch point (50, 20), which an edit then placed 90 and
/// 80 mm from the edge at x = 100, are measured where those references put them, x = 10 and 20,
/// after a Move took the plate 30 mm up. Together they are 14 mm wide, so two copies over a Total
/// Length of 34 mm stand 20 mm apart: the holes of the second at x = 30 and 40. Both were measured
/// on the sketch point, 4 mm wide, which put them 30 mm apart, at x = 40 and 50.
#[test]
fn a_total_length_measures_holes_on_a_sketch_point_where_their_references_put_them() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": [50, 20], "id": "q"}));
    for name in ["A", "B"] {
        let hole = json!({"sketch": "S", "points": ["q"], "single": true, "direction": [0, 0, -1], "diameter": 4, "depth": 6, "name": name});
        run(&mut s, "solid.hole", hole);
    }
    for (name, distance) in [("A", "90"), ("B", "80")] {
        run(&mut s, "timeline.edit", json!({"feature": name, "set": {"references": [{"edge": [100, 20, 10], "distance": distance}]}}));
    }
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 30]}));
    let pattern = json!({"features": ["A", "B"], "dir1": [1, 0, 0], "count1": 2, "distance1": "count_total", "extent1": 34, "name": "P"});
    run(&mut s, "solid.pattern.rectangular", pattern);
    let bored: Vec<f64> = [10.0, 20.0, 30.0, 40.0, 50.0].into_iter().filter(|x| !solid_at(&s, Vec3::new(*x, 20.0, 39.0))).collect();
    assert_eq!(bored, [10.0, 20.0, 30.0, 40.0], "the holes along the plate");
}

/// #34880 review: a hole measured from an edge of a plate that a Move took 20 mm down counts once in a
/// Total Length along a direction that runs down with the drill as well. The copies are marked where
/// they are with the plate made 20 mm lower and no Move. The hole was built at its drawn spot against
/// the moved plate, so it started on the lowered face, and the Move was then added again. In a part
/// placed 100 mm along x too.
#[test]
fn a_total_length_moves_a_hole_measured_from_edges_once() {
    for in_a_part in [false, true] {
        let marked = |moved: bool| {
            let mut s = Session::default();
            if in_a_part {
                run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
            }
            for (name, x, z) in [("A", 0.0, 0.0), ("B", 40.0, if moved { 0.0 } else { -20.0 })] {
                run(&mut s, "solid.box", json!({"length": 30, "width": 40, "height": 10, "corner": [x, 0, z], "body_name": format!("Plate {name}")}));
                let top = z + 10.0;
                let edge = json!([{"edge": [x + 30.0, 20, top], "distance": 15}]);
                run(
                    &mut s,
                    "solid.hole",
                    json!({"position": [x + 15.0, 20, top], "direction": [0, 0, -1], "diameter": 4, "depth": 6, "references": edge, "name": name}),
                );
            }
            if moved {
                run(&mut s, "solid.move", json!({"bodies": ["Plate B"], "translate": [0, 0, -20]}));
            }
            if in_a_part {
                let occurrence = s.doc.occurrences[0].id;
                run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]}));
                run(&mut s, "component.activate", json!({"component": 0}));
            }
            let pattern = json!({"features": ["A", "B"], "dir1": [0.6, 0, -0.8], "count1": 2, "distance1": "count_total", "extent1": 200});
            format!("{:.6?}", s.pattern_markers("solid.pattern.rectangular", &pattern))
        };
        let expected = marked(false);
        assert!(expected.contains('.'), "the copies are marked: {expected}");
        assert_eq!(marked(true), expected, "in a part: {in_a_part}");
    }
}

/// #34880 review: a boss or a hole placed by references on a plate in a component, which is then
/// placed 100 mm along x and turned on its side, and the plate turned a quarter by a Move there. A
/// pattern made in the root puts the copy on the plate, 8 mm along it from the boss, and so its
/// marker, by a spacing and by a Total Length. Before, the Move was taken about the root's origin
/// where the source is kept in its component: the copy of a boss measured from two edges stood
/// 100 mm beside the plate (on `main` too), and the markers were refused or stood off the plate.
#[test]
fn copies_of_a_source_in_a_placed_component_follow_a_move_of_its_body() {
    let sources = [
        ("solid.cylinder", json!({"base": [25, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "name": "C"}), true),
        ("solid.hole", json!({"position": [25, 20, 10], "diameter": 4, "depth": 6, "name": "C"}), false),
    ];
    let references = [
        json!([{"edge": [50, 20, 10], "distance": 25}, {"edge": [25, 0, 10], "distance": 20}]),
        json!([{"edge": [50, 20, 10], "distance": 25}]),
        json!([{"origin": true, "offset": [25, 20]}]),
    ];
    // the part placed 100 mm along x, and turned a quarter about x as well: where a point of the
    // component is in the root
    type Placed = fn(Vec3) -> Vec3;
    let beside: Placed = |p| p + Vec3::new(100.0, 0.0, 0.0);
    let on_its_side: Placed = |p| Vec3::new(p.x, -p.z, p.y) + Vec3::new(100.0, 0.0, 0.0);
    for (command, source, adds) in &sources {
        for refs in &references {
            for (turned, placed) in [(false, beside), (true, on_its_side)] {
                for layout in [json!({"count1": 2, "spacing1": 8}), json!({"count1": 2, "distance1": "count_total", "extent1": 12})] {
                    let case = format!("{command} {refs}, on its side: {turned}, {layout}");
                    let mut s = Session::default();
                    run(&mut s, "component.create", json!({"name": "P", "grounded": false}));
                    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
                    let mut source = source.clone();
                    source["references"] = refs.clone();
                    run(&mut s, command, source);
                    // a quarter about the component's z: (25, 20) goes to (-20, 25)
                    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [0, 0, 1], "angle": 90}));
                    let occurrence = s.doc.occurrences[0].id;
                    if turned {
                        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [1, 0, 0], "angle": "90 deg"}));
                    }
                    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]}));
                    run(&mut s, "component.activate", json!({"component": 0}));
                    let mut pattern = json!({"features": ["C"], "dir1": [1, 0, 0], "name": "Pat"});
                    for (key, value) in layout.as_object().unwrap() {
                        pattern[key] = value.clone();
                    }
                    let markers = s.pattern_markers("solid.pattern.rectangular", &pattern);
                    let made = s.execute("solid.pattern.rectangular", &pattern);
                    assert!(made.is_ok(), "{case}: {made:?}");
                    for f in &s.doc.features {
                        let error = s.model.result(f.id).map(|r| &r.error);
                        assert!(error.is_some_and(Option::is_none), "{case}: {}: {error:?}", f.name);
                    }
                    // the bodies are kept in the component's frame: 1 mm above the face for a boss, 1 mm below it for a hole
                    let z = if *adds { 11.0 } else { 9.0 };
                    for x in [-20.0, -12.0] {
                        assert_eq!(solid_at(&s, Vec3::new(x, 25.0, z)), *adds, "{case}: a copy at ({x}, 25) on the plate");
                    }
                    assert_eq!(solid_at(&s, Vec3::new(-16.0, 25.0, z)), !*adds, "{case}: none between them");
                    // a boss's marker is at its middle, a hole's at its mouth, in the root's frame
                    let middle = placed(Vec3::new(-12.0, 25.0, if *adds { 12.5 } else { 10.0 }));
                    let markers = markers.unwrap_or_else(|e| panic!("{case}: markers: {e}"));
                    assert!(
                        markers.iter().any(|m| m.positions.iter().any(|p| (*p - middle).len() < 1e-6)),
                        "{case}: no marker at {middle:?}: {:?}",
                        markers.iter().map(|m| m.positions).collect::<Vec<_>>()
                    );
                }
            }
        }
    }
}

/// #34880 review: a cylinder, a cone or a hole at an offset from a circle keeps that offset on its
/// body when a Move turns it, and so do its copies and their markers. A boss 8 mm in radius stands
/// on a plate about (20, 15), its top at z = 15. The source stands on that top 4 mm from the centre
/// along +x, and its copy 8 mm back across it, 4 mm from the centre on the other side, after the
/// part was turned a quarter about Z or about Y. So by a spacing, by a Total Length and by a
/// Mirror, and also for a circle whose saved name is lost, which is found by its point. Before, the
/// offset was measured along the world's X again after the turn: a cylinder's copy stood beside the
/// boss (on `main` too), and markers and lengths were taken there; a circle without its name was
/// looked for where it was drawn, where the turned part has no edge.
#[test]
fn copies_keep_their_offset_from_a_circle_on_a_turned_body() {
    type Placed = fn(Vec3) -> Vec3;
    let sources = [
        ("solid.cylinder", json!({"base": [24, 15, 15], "axis": [0, 0, 1], "radius": 1, "height": 3, "operation": "join", "name": "C"}), true),
        (
            "solid.cone",
            json!({"base": [24, 15, 15], "axis": [0, 0, 1], "radius": 1, "top_radius": 0.5, "height": 3, "operation": "join", "name": "C"}),
            true,
        ),
        ("solid.hole", json!({"position": [24, 15, 15], "diameter": 2, "depth": 3, "name": "C"}), false),
    ];
    // where a point of the drawn part is after the turn
    let about_z: Placed = |p| Vec3::new(-p.y, p.x, p.z);
    let about_y: Placed = |p| Vec3::new(p.z, p.y, -p.x);
    for (command, source, adds) in &sources {
        for (axis, placed) in [([0, 0, 1], about_z), ([0, 1, 0], about_y)] {
            for (copier, named) in [("spacing", true), ("total length", true), ("mirror", true), ("spacing", false), ("total length", false)] {
                let case = format!("{command} turned about {axis:?}, copied by {copier}, the circle named: {named}");
                let mut s = Session::default();
                run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Part"}));
                run(&mut s, "solid.cylinder", json!({"base": [20, 15, 10], "axis": [0, 0, 1], "radius": 8, "height": 5, "operation": "join"}));
                let mut source = source.clone();
                source["references"] = json!([{"circle": [28, 15, 15], "offset": [4, 0]}]);
                run(&mut s, command, source);
                if !named {
                    let id = s.doc.find_feature("C").unwrap().id;
                    let f = s.doc_mut().feature_mut(id).unwrap();
                    assert!(f.edge_names.iter().any(|n| !n.is_empty()), "{case}: the circle had a name");
                    f.edge_names.clear();
                    s.refresh();
                }
                run(&mut s, "solid.move", json!({"bodies": ["Part"], "axis": axis, "angle": 90}));
                // the boss's centre and the way back across its top, as the turn took them
                let (centre, back) = (placed(Vec3::new(20.0, 15.0, 15.0)), placed(Vec3::new(-1.0, 0.0, 0.0)));
                let along = json!([back.x, back.y, back.z]);
                let (copy, params) = match copier {
                    "spacing" => ("solid.pattern.rectangular", json!({"features": ["C"], "dir1": along, "count1": 2, "spacing1": 8, "name": "P"})),
                    // the source is 2 mm wide along the pattern
                    "total length" => (
                        "solid.pattern.rectangular",
                        json!({"features": ["C"], "dir1": along, "count1": 2, "distance1": "count_total", "extent1": 10, "name": "P"}),
                    ),
                    _ => (
                        "solid.mirror",
                        json!({"features": ["C"], "plane": {"origin": [centre.x, centre.y, centre.z], "normal": along}, "name": "P"}),
                    ),
                };
                if copier != "mirror" {
                    let markers = s.pattern_markers(copy, &params).unwrap_or_else(|e| panic!("{case}: markers: {e}"));
                    // a boss's marker is at its middle, 1.5 mm above the top
                    let middle = placed(Vec3::new(16.0, 15.0, 16.5));
                    assert!(
                        !*adds || markers.iter().any(|m| m.positions.iter().any(|p| (*p - middle).len() < 1e-6)),
                        "{case}: no marker at {middle:?}: {:?}",
                        markers.iter().map(|m| m.positions).collect::<Vec<_>>()
                    );
                }
                let made = s.execute(copy, &params);
                assert!(made.is_ok(), "{case}: {made:?}");
                for f in &s.doc.features {
                    let r = s.model.result(f.id);
                    assert!(r.is_some_and(|r| r.error.is_none()), "{case}: {}: {:?}", f.name, r.map(|r| &r.error));
                }
                // 1 mm above the top for a boss, 1 mm below it for a hole: the source and its copy
                // 4 mm on either side of the centre, and nothing of either at the centre
                let at = |x: f64| solid_at(&s, placed(Vec3::new(x, 15.0, if *adds { 16.0 } else { 14.0 })));
                assert_eq!((at(24.0), at(16.0), at(20.0)), (*adds, *adds, !*adds), "{case}: the source, its copy and the centre between them");
            }
        }
    }
}

/// #34880 review: a pattern's markers of a cylinder placed from an edge and an axis, after a Move
/// took the plate 30 mm up and off the cylinder's drawn base. The cylinder 5 mm in from the
/// plate's right edge and 2 mm from the X axis stands at (45, 2) and is carried to z = 40; a
/// pattern 20 mm along -x copies it to (25, 2). Before, a seed with any edge reference was rebuilt
/// at its drawn base, where no face is now, and the whole pattern's markers were refused.
#[test]
fn an_edge_and_axis_cylinder_moved_off_its_base_keeps_its_pattern_markers() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [40, 5, 10], "axis": [0, 0, 1], "radius": 1, "height": 5, "operation": "join", "name": "C", "references": [{"edge": [50, 20, 10], "distance": 5}, {"axis": "x", "distance": 2}]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 30]}));
    let pattern = json!({"features": ["C"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 20, "name": "P"});
    let markers = s.pattern_markers("solid.pattern.rectangular", &pattern).expect("the pattern's markers");
    let at_copy = |p: &Vec3| (p.x - 25.0).abs() < 1e-6 && (p.y - 2.0).abs() < 1e-6 && (p.z - 42.5).abs() < 1e-6;
    assert!(
        markers.iter().any(|m| m.positions.iter().any(at_copy)),
        "a marker at (25, 2, 42.5): {:?}",
        markers.iter().map(|m| m.positions).collect::<Vec<_>>()
    );
    run(&mut s, "solid.pattern.rectangular", pattern);
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    for x in [45.0, 25.0] {
        assert!(solid_at(&s, Vec3::new(x, 2.0, 42.0)), "a cylinder at ({x}, 2) above the moved plate");
    }
}

/// #34880 review: a pattern that runs to a reference edge measures from its seed's middle, and a
/// seed placed from the design's origin is resolved where its base was drawn, as its markers
/// are. The cylinder 10 mm along X and 20 mm along Y from the origin stands on the top (z = 10);
/// the plate is moved 30 mm up, and a pattern of 3 along +x to 10 mm before the moved right
/// edge (x = 50) puts copies at x = 25 and 40. Before, the seed was rebuilt on the model as it
/// is now, where no face is at the drawn base, and the whole pattern was refused.
#[test]
fn an_origin_cylinder_moved_off_its_base_is_patterned_to_a_reference_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [10, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "name": "C", "references": [{"origin": true, "offset": [10, 20]}]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 30]}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["C"], "dir1": [1, 0, 0], "count1": 3, "reference1": {"edge": [50, 20, 40]}, "offset1": 10, "name": "P"}),
    );
    for f in &s.doc.features {
        assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{}: {:?}", f.name, s.model.result(f.id).map(|r| &r.error));
    }
    for x in [10.0, 25.0, 40.0] {
        assert!(solid_at(&s, Vec3::new(x, 20.0, 42.0)), "a cylinder at ({x}, 20) above the moved plate");
    }
}

/// #34880 review: a cylinder placed from the design's origin whose base point has no flat face
/// (here 50 mm above the plate) is refused and adds nothing, while the nearest body is far away:
/// before, the plate was taken as its body and the cylinder was built in empty space. The same
/// cylinder with its base on the plate's top builds.
#[test]
fn a_cylinder_on_the_origin_in_empty_space_is_refused() {
    let mut s = plate();
    let before = s.doc.features.len();
    let at = |z: f64| json!({"base": [25, 20, z], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "new", "references": [{"origin": true, "offset": [25, 20]}]});
    match s.execute("solid.cylinder", &at(60.0)) {
        Err(EngineError::Internal(..)) | Ok(_) => panic!("a base in empty space is refused"),
        Err(e) => assert!(e.to_string().contains("no flat face at this point"), "{e}"),
    }
    assert_eq!(s.doc.features.len(), before, "a refused cylinder adds nothing");
    run(&mut s, "solid.cylinder", at(10.0));
    assert_eq!(s.doc.features.len(), before + 1, "on the plate's top it builds");
}

#[test]
fn a_bad_reference_is_refused() {
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [25, 20, 10], "diameter": 10, "name": "Bore"}));
    let before = s.doc.features.len();
    let edge = |p: [f64; 3], d: Value| json!({"edge": p, "distance": d});
    for (refs, why) in [
        (json!([edge([25.0, 30.0, 10.0], json!(5))]), "no edge"),
        (json!([edge([30.0, 20.0, 10.0], json!(5))]), "not straight"),
        (json!([edge([0.0, 0.0, 5.0], json!(5))]), "square to the face"),
        (json!([edge([0.0, 20.0, 10.0], json!(5)), edge([50.0, 20.0, 10.0], json!(5))]), "parallel"),
        (json!([edge([0.0, 20.0, 10.0], json!(5)), edge([25.0, 0.0, 10.0], json!(5)), edge([50.0, 20.0, 10.0], json!(5))]), "at most 2"),
        (json!([edge([0.0, 20.0, 10.0], json!("-5 mm"))]), "0 or more"),
        (json!([edge([0.0, 20.0, 10.0], json!(500))]), "off its face"),
        (json!([edge([0.0, 20.0, 10.0], json!("5 deg"))]), "references"),
        (json!([edge([0.0, 20.0, 10.0], json!("nope"))]), "references"),
        (json!([{"edge": [0, 20], "distance": 5}]), "edge"),
        (json!([{"edge": [0, 20, 10]}]), "distance"),
        (json!({"edge": [0, 20, 10], "distance": 5}), "list"),
    ] {
        let p = referenced(refs.clone());
        match s.execute("solid.hole", &p) {
            Err(EngineError::Internal(..)) | Ok(_) => panic!("{refs} is refused"),
            Err(e) => assert!(e.to_string().contains(why), "{refs}: {e}"),
        }
        assert_eq!(s.doc.features.len(), before, "{refs} adds nothing");
    }
    // Not with sketch points or a position given as expressions.
    for p in [
        json!({"position": ["30 mm", "25 mm", "10 mm"], "diameter": 5, "references": [edge([0.0, 20.0, 10.0], json!(5))]}),
        json!({"sketch": 1, "points": ["p1"], "diameter": 5, "references": [edge([0.0, 20.0, 10.0], json!(5))]}),
    ] {
        assert!(s.execute("solid.hole", &p).is_err(), "{p}");
    }
}

#[test]
fn hostile_references_never_panic() {
    let mut s = plate();
    let values = crate::tests::hostile_values();
    let mut panicked = Vec::new();
    for v in &values {
        for refs in [
            v.clone(),
            json!([v]),
            json!([v, v]),
            json!([{"edge": v, "distance": 5}]),
            json!([{"edge": [0, 20, 10], "distance": v}]),
            json!([{"edge": [0, 20, 10], "distance": 5}, {"edge": v, "distance": v}]),
            json!([{"circle": v}]),
            json!([{"circle": [30, 20, 10], "offset": v}]),
            json!([{"circle": [30, 20, 10], "offset": [v, v]}]),
            json!([{"circle": v, "offset": [0, v]}, {"edge": v, "distance": 5}]),
        ] {
            for at in [json!([30, 25, 10]), json!([0, 0, 10]), json!([1e300, 0, 10]), v.clone()] {
                let p = json!({"position": at, "diameter": 5, "references": refs});
                if let Err(EngineError::Internal(id, msg)) = s.execute("solid.hole", &p) {
                    panicked.push(format!("{id} {p}: {msg}"));
                }
            }
        }
    }
    assert!(panicked.is_empty(), "solid.hole panicked:\n{}", panicked.join("\n"));
}

/// The last feature's base and reference edges.
fn cylinder(s: &Session) -> (solidcraft_doc::PointExpr, Vec<solidcraft_doc::HoleReference>) {
    match &s.doc.features.last().map(|f| &f.kind) {
        Some(FeatureKind::Cylinder { base, references, .. }) => (base.clone(), references.clone()),
        other => panic!("the last feature is not a cylinder: {other:?}"),
    }
}

/// A Ø6 × 5 cylinder joined onto the plate's top (z = 10), picked at (30, 25), with these
/// references.
fn standing(references: Value) -> Value {
    json!({"base": [30, 25, 10], "axis": [0, 0, 1], "radius": 3, "height": 5, "operation": "join", "name": "C", "references": references})
}

#[test]
fn reference_distances_keep_their_names_when_edges_are_reordered_or_removed() {
    let left = json!({"edge": [0, 20, 10], "distance": "5"});
    let front = json!({"edge": [25, 0, 10], "distance": "8"});
    let refs = json!([left, front]);
    for (command, params, name) in
        [("solid.hole", referenced(refs.clone()), "H"), ("solid.cylinder", standing(refs.clone()), "C"), ("solid.cone", standing_cone(refs), "K")]
    {
        let mut s = plate();
        run(&mut s, command, params);
        let names = |s: &Session| {
            let f = s.doc.find_feature(name).unwrap();
            f.kind
                .inputs()
                .into_iter()
                .zip(&f.param_names)
                .filter(|((label, _, _), _)| *label == "Reference distance")
                .map(|(_, name)| name.clone())
                .collect::<Vec<_>>()
        };
        let original = names(&s);
        let [left_name, front_name] = original.as_slice() else { panic!("expected two distances: {original:?}") };
        run(&mut s, "parameters.add", json!({"name": "left_clearance", "expression": left_name}));
        // Old designs may have missing edge names. Pick a different point on the same left edge.
        let id = s.doc.find_feature(name).unwrap().id;
        s.doc_mut().feature_mut(id).unwrap().edge_names[0].clear();
        run(&mut s, "timeline.edit", json!({"feature": name, "set": {"references": [front, {"edge": [0, 30, 10], "distance": "5"}]}}));
        assert_eq!(names(&s), [front_name.clone(), left_name.clone()]);
        run(&mut s, "timeline.edit", json!({"feature": name, "set": {"references": [left]}}));
        assert_eq!(names(&s).as_slice(), std::slice::from_ref(left_name));
        assert_eq!(run(&mut s, "expr.evaluate", json!({"expression": "left_clearance"}))["value"], 5.0);
        // Replacing the remaining reference with another edge must give it a fresh distance.
        run(&mut s, "timeline.edit", json!({"feature": name, "set": {"references": [front]}}));
        assert_ne!(&names(&s)[0], left_name);
    }
}

/// The cylinder (Ø6, from z = 10 to 15) stands about (x, y): solid on its axis and up to 2 mm
/// from it, empty 4 mm from it in every direction.
fn pin_at(s: &Session, x: f64, y: f64) {
    let at = Vec3::new(x, y, 12.5);
    for k in 0..8 {
        let a = PI / 4.0 * f64::from(k);
        let p = |r: f64| at + Vec3::new(a.det_cos(), a.det_sin(), 0.0) * r;
        assert!(solid_at(s, p(0.0)) && solid_at(s, p(2.0)), "the cylinder about ({x}, {y}) is solid {a} rad from +x");
        assert!(!solid_at(s, p(4.0)), "beside the cylinder about ({x}, {y}) is empty {a} rad from +x");
    }
}

#[test]
fn a_cylinder_follows_its_edges_when_the_plate_changes() {
    let mut s = plate();
    // 10 mm from the far edge (x = len), 12 mm from the front edge (y = 0).
    let refs = json!([{"edge": [50, 20, 10], "distance": 10}, {"edge": [25, 0, 10], "distance": "12 mm"}]);
    run(&mut s, "solid.cylinder", standing(refs.clone()));
    let (base, references) = cylinder(&s);
    assert_eq!(base.map(|c| c.to_string()), ["40", "12", "10"].map(String::from), "the base keeps where the distances put it");
    assert_eq!(references.len(), 2);
    pin_at(&s, 40.0, 12.0);
    let f = s.doc.find_feature("C").unwrap();
    let id = f.id;
    assert_eq!(f.edge_names.len(), 2, "each reference edge keeps its persistent name");
    // The distances are inputs (Inspect Feature lists them) and parameters.
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": "C"}));
    let labels: Vec<&str> = inspected["inputs"].as_array().unwrap().iter().filter_map(|i| i["label"].as_str()).collect();
    assert_eq!(labels.iter().filter(|l| **l == "Reference distance").count(), 2, "{labels:?}");
    // The plate grows: the cylinder stays 10 mm from its far edge.
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "80 mm"}));
    assert!(s.model.result(id).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(id).map(|r| &r.error));
    pin_at(&s, 70.0, 12.0);
    assert!(!solid_at(&s, Vec3::new(40.0, 12.0, 12.5)), "nothing stands at the old spot");
    // A distance changed as a parameter moves it.
    let d = s.doc.find_feature("C").unwrap().param_names.last().cloned().unwrap();
    run(&mut s, "parameters.change", json!({"name": d, "expression": "20 mm"}));
    pin_at(&s, 70.0, 20.0);
    // Undo and redo.
    run(&mut s, "edit.undo", json!({}));
    pin_at(&s, 70.0, 12.0);
    run(&mut s, "edit.redo", json!({}));
    pin_at(&s, 70.0, 20.0);
    // Saved and reopened, it keeps its references and its place.
    let mut t = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    t.refresh();
    pin_at(&t, 70.0, 20.0);
    assert_eq!(cylinder(&t).1, cylinder(&s).1);
    run(&mut t, "parameters.change", json!({"name": "len", "expression": "60 mm"}));
    pin_at(&t, 50.0, 20.0);
}

#[test]
fn a_cylinder_without_references_stays_at_its_base() {
    let mut s = plate();
    run(&mut s, "solid.cylinder", standing(json!([])));
    assert!(cylinder(&s).1.is_empty());
    assert!(!s.doc.to_json().contains("references"), "a cylinder without references is saved as before");
    pin_at(&s, 30.0, 25.0);
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "80 mm"}));
    pin_at(&s, 30.0, 25.0);
    // One reference: it moves square to that edge and keeps its place along it.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.cylinder", standing(json!([{"edge": [0, 20, 10], "distance": 10}])));
    pin_at(&s, 10.0, 25.0);
}

#[test]
fn a_bad_cylinder_reference_is_refused() {
    let mut s = plate();
    let before = s.doc.features.len();
    let edge = |p: [f64; 3], d: Value| json!({"edge": p, "distance": d});
    for (refs, why) in [
        (json!([edge([25.0, 30.0, 10.0], json!(5))]), "no edge"),
        (json!([edge([0.0, 20.0, 10.0], json!(5)), edge([50.0, 20.0, 10.0], json!(5))]), "parallel"),
        (json!([edge([0.0, 20.0, 10.0], json!(5)), edge([25.0, 0.0, 10.0], json!(5)), edge([50.0, 20.0, 10.0], json!(5))]), "at most 2"),
        (json!([edge([0.0, 20.0, 10.0], json!("-5 mm"))]), "0 or more"),
        (json!([edge([0.0, 20.0, 10.0], json!(500))]), "off its face"),
        (json!([edge([0.0, 20.0, 10.0], json!("5 deg"))]), "references"),
    ] {
        match s.execute("solid.cylinder", &standing(refs.clone())) {
            Err(EngineError::Internal(..)) | Ok(_) => panic!("{refs} is refused"),
            Err(e) => assert!(e.to_string().contains(why), "{refs}: {e}"),
        }
        assert_eq!(s.doc.features.len(), before, "{refs} adds nothing");
    }
    let p = json!({"base": ["30 mm", "25 mm", "10 mm"], "radius": 3, "height": 5, "references": [edge([0.0, 20.0, 10.0], json!(5))]});
    assert!(s.execute("solid.cylinder", &p).is_err(), "not with a base given as expressions");
    let values = crate::tests::hostile_values();
    let mut panicked = Vec::new();
    for v in &values {
        for refs in [v.clone(), json!([v]), json!([{"edge": v, "distance": 5}]), json!([{"edge": [0, 20, 10], "distance": v}])] {
            for base in [json!([30, 25, 10]), json!([1e300, 0, 10]), v.clone()] {
                let p = json!({"base": base, "radius": 3, "height": 5, "references": refs});
                if let Err(EngineError::Internal(id, msg)) = s.execute("solid.cylinder", &p) {
                    panicked.push(format!("{id} {p}: {msg}"));
                }
            }
        }
    }
    assert!(panicked.is_empty(), "solid.cylinder panicked:\n{}", panicked.join("\n"));
}

#[test]
fn a_referenced_hole_patterned_on_a_shelled_body_stays_in_its_wall() {
    // #23221: a hole placed by edge distances on one wall of a hollow/shelled body is already
    // drilled when a pattern or mirror replays it, so its centre sits in the bore opening.
    // Pattern copies must stay in the front wall (y in 0..4), not jump across the cavity into
    // the back wall (y in 56..60).
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 200, "width": 60, "height": 55}));
    run(&mut s, "solid.shell", json!({"faces": [[100, 33, 55]], "thickness": 4}));
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [140, 0, 22],
            "diameter": 4,
            "depth": 9,
            "name": "H",
            "references": [
                {"edge": [170, 0, 55], "distance": 33},
                {"edge": [200, 0, 33], "distance": 60}
            ]
        }),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 18, "name": "P"}));
    for x in [140.0, 158.0, 176.0, 194.0] {
        assert!(!solid_at(&s, Vec3::new(x, 2.0, 22.0)), "front wall should have a bore at x={x}");
        assert!(solid_at(&s, Vec3::new(x, 2.0, 25.0)) && solid_at(&s, Vec3::new(x, 2.0, 19.0)), "front wall should be solid beside bore at x={x}");
        assert!(solid_at(&s, Vec3::new(x, 58.0, 22.0)), "back wall must stay solid at x={x}");
    }
    // Mirroring the front-wall hole across the box's midplane drills the back wall at x = 140.
    run(&mut s, "solid.mirror", json!({"features": ["H"], "plane": {"origin": [0, 30, 0], "normal": [0, 1, 0]}, "name": "M"}));
    assert!(!solid_at(&s, Vec3::new(140.0, 58.0, 22.0)), "mirrored hole should land in back wall at x=140");
    for x in [158.0, 176.0, 194.0] {
        assert!(solid_at(&s, Vec3::new(x, 58.0, 22.0)), "unmirrored back wall positions must stay solid at x={x}");
    }
}

#[test]
fn a_single_reference_and_shallow_blind_hole_pattern_stay_in_their_wall() {
    // One reference edge on a shelled body: copies stay in the front wall.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 200, "width": 60, "height": 55}));
    run(&mut s, "solid.shell", json!({"faces": [[100, 33, 55]], "thickness": 4}));
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [140, 0, 22],
            "diameter": 4,
            "depth": 9,
            "name": "H1",
            "references": [{"edge": [170, 0, 55], "distance": 33}]
        }),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 18, "name": "P1"}));
    for x in [140.0, 158.0, 176.0] {
        assert!(!solid_at(&s, Vec3::new(x, 2.0, 22.0)), "single-ref front wall should have a bore at x={x}");
        assert!(solid_at(&s, Vec3::new(x, 58.0, 22.0)), "single-ref back wall must stay solid at x={x}");
    }

    // Shallow blind hole whose bottom lies within `size * 1e-4` of the front face: flat_face
    // must still resolve to the outer wall bordered by the reference edges, not the bore bottom.
    let mut b = Session::default();
    run(&mut b, "solid.box", json!({"corner": [0, 0, 0], "length": 2000, "width": 600, "height": 550}));
    run(&mut b, "solid.shell", json!({"faces": [[1000, 330, 550]], "thickness": 40}));
    run(
        &mut b,
        "solid.hole",
        json!({
            "position": [1400, 0, 220],
            "diameter": 40,
            "depth": 0.05,
            "name": "H2",
            "references": [
                {"edge": [1700, 0, 550], "distance": 330},
                {"edge": [2000, 0, 330], "distance": 600}
            ]
        }),
    );
    run(&mut b, "solid.pattern.rectangular", json!({"features": ["H2"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 180, "name": "P2"}));
    for x in [1400.0, 1580.0] {
        assert!(!solid_at(&b, Vec3::new(x, 0.025, 220.0)), "shallow blind bore should open at y=0 for x={x}");
        assert!(solid_at(&b, Vec3::new(x, 0.1, 220.0)), "shallow blind bore should stop before y=0.1 for x={x}");
        assert!(solid_at(&b, Vec3::new(x, 580.0, 220.0)), "back wall must stay solid at x={x}");
    }
}

/// A 200 × 140 × 20 plate with a 20 × 140 × 100 wall standing on its x = 0 end, and a Ø20 hole
/// through the plate at (100, 40): 80 mm from the wall top's inner edge (x = 20, z = 100) and
/// 30 mm from the plate top's back edge (y = 70). The two edges border no face in common.
fn plate_with_wall_and_hole() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 140, "height": 20, "corner": [0, -70, 0]}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 140, "height": 100, "corner": [0, -70, 0], "operation": "join", "targets": ["Body1"]}));
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [100, 40, 20],
            "diameter": 20,
            "depth": 20,
            "name": "H",
            "references": [{"edge": [20, 0, 100], "distance": 80}, {"edge": [100, 70, 20], "distance": 30}]
        }),
    );
    s
}

/// The Ø20 bore through the plate is about (x, y): empty on its axis and up to 8 mm from it,
/// solid 12 mm from it in every direction.
fn wide_bore_at(s: &Session, x: f64, y: f64) {
    let at = Vec3::new(x, y, 10.0);
    for k in 0..8 {
        let a = PI / 4.0 * f64::from(k);
        let p = |r: f64| at + Vec3::new(a.det_cos(), a.det_sin(), 0.0) * r;
        assert!(!solid_at(s, p(0.0)) && !solid_at(s, p(8.0)), "the bore about ({x}, {y}) is empty {a} rad from +x");
        assert!(solid_at(s, p(12.0)), "the wall about ({x}, {y}) is solid {a} rad from +x");
    }
}

fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

#[test]
fn a_hole_whose_reference_edges_share_no_face_can_be_mirrored_and_patterned() {
    // #23504: one edge is on the wall's top, the other on the plate's top. When the hole is made
    // its centre lies on the plate's top; when a mirror or pattern replays it, the centre is in
    // the opening, and the copy must still be placed in the plate's top.
    let plate_and_wall = 200.0 * 140.0 * 20.0 + 20.0 * 140.0 * 80.0;
    let bore = PI * 10.0 * 10.0 * 20.0;
    let mut s = plate_with_wall_and_hole();
    wide_bore_at(&s, 100.0, 40.0);
    run(&mut s, "solid.mirror", json!({"plane": "XZ", "features": ["H"], "name": "M"}));
    wide_bore_at(&s, 100.0, 40.0);
    wide_bore_at(&s, 100.0, -40.0);
    let v = total_volume(&mut s);
    assert!((v - (plate_and_wall - 2.0 * bore)).abs() < 1.0, "two Ø20 × 20 bores are cut, volume {v}");

    let mut s = plate_with_wall_and_hole();
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [0, -1, 0], "count1": "3", "spacing1": "45", "name": "P"}));
    for y in [40.0, -5.0, -50.0] {
        wide_bore_at(&s, 100.0, y);
    }
    let v = total_volume(&mut s);
    assert!((v - (plate_and_wall - 3.0 * bore)).abs() < 1.0, "three Ø20 × 20 bores are cut, volume {v}");
    // The copies follow the hole's distances.
    let h = s.doc.find_feature("H").unwrap();
    let first = h.kind.inputs().iter().position(|(label, _, _)| *label == "Reference distance").unwrap();
    let d = h.param_names[first].clone();
    run(&mut s, "parameters.change", json!({"name": d, "expression": "120 mm"}));
    let p = s.doc.find_feature("P").unwrap().id;
    assert!(s.model.result(p).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(p).map(|r| &r.error));
    for y in [40.0, -5.0, -50.0] {
        wide_bore_at(&s, 140.0, y);
    }
}

#[test]
fn a_copied_hole_on_a_chamfer_hinge_keeps_the_face_it_was_drilled_into() {
    // #23504 review: a 40 mm plate whose x = 200 top edge has a 30 mm chamfer, so the top face
    // and the chamfer meet along x = 170. A Ø20 hole is placed with its centre on that line, 150
    // mm from the wall top's edge and 30 mm from the top's back edge, drilled down with a Ø40 × 90°
    // countersink. Replayed, its centre is in the opening and both the top and the chamfer lie in
    // planes through it; the top's rim is 20 mm away but the chamfer, below it where the
    // countersink narrows, only about 14.1 mm. The copy must still be measured in the top's plane:
    // in the chamfer's plane the distance to the wall's edge reads about 12.6 mm longer and the
    // copy would move.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 140, "height": 40, "corner": [0, -70, 0]}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 140, "height": 120, "corner": [0, -70, 0], "operation": "join", "targets": ["Body1"]}));
    run(&mut s, "solid.chamfer", json!({"edges": [[200, 0, 40]], "distance": 30}));
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [150, 40, 40],
            "diameter": 20,
            "depth": 40,
            "type": "countersink",
            "cs_diameter": 40,
            "cs_angle": 90,
            "name": "H",
            "references": [{"edge": [20, 0, 120], "distance": 150}, {"edge": [100, 70, 40], "distance": 30}]
        }),
    );
    wide_bore_at(&s, 170.0, 40.0);
    run(&mut s, "solid.mirror", json!({"plane": "XZ", "features": ["H"], "name": "M"}));
    wide_bore_at(&s, 170.0, -40.0);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [0, -1, 0], "count1": "3", "spacing1": "45", "name": "P"}));
    for y in [40.0, -5.0, -50.0] {
        wide_bore_at(&s, 170.0, y);
    }
}

/// The plate with a Ø16 × 5 boss on its top, its centre at (`bx`, `by`): parameters.
fn plate_with_boss() -> Session {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "bx", "expression": "20 mm"}));
    run(&mut s, "parameters.add", json!({"name": "by", "expression": "15 mm"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": ["bx", "by", "10 mm"], "axis": [0, 0, 1], "radius": 8, "height": 5, "operation": "join", "name": "Boss"}),
    );
    s
}

/// A Ø5 × 4 hole picked on the boss's top (z = 15), placed on the centre of the boss's top edge
/// (picked at its +x side) moved by `offset`.
fn on_boss(offset: Value) -> Value {
    json!({"position": [21, 16, 15], "diameter": 5, "depth": 4, "name": "H", "references": [{"circle": [28, 15, 15], "offset": offset}]})
}

#[test]
fn circle_offset_parameters_follow_the_same_rim_through_a_redefine() {
    let mut s = plate_with_boss();
    run(&mut s, "solid.hole", on_boss(json!([1, 2])));
    let offsets = |s: &Session| {
        let f = s.doc.find_feature("H").unwrap();
        f.kind
            .inputs()
            .into_iter()
            .zip(&f.param_names)
            .filter(|((label, _, _), _)| matches!(*label, "Offset X" | "Offset Y"))
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>()
    };
    let original = offsets(&s);
    assert_eq!(original.len(), 2);
    for (rim_height, same_rim) in [(15, true), (10, false)] {
        let mut params = on_boss(json!([2, 1]));
        params["references"][0]["circle"] = json!([20, 23, rim_height]);
        run(&mut s, "timeline.redefine", json!({"feature": "H", "command": "solid.hole", "params": params}));
        if same_rim {
            assert_eq!(offsets(&s), original);
        } else {
            let replaced = offsets(&s);
            assert_eq!(replaced.len(), 2);
            assert!(replaced.iter().all(|name| !name.is_empty() && !original.contains(name)));
        }
    }
}

#[test]
fn a_hole_goes_on_the_centre_of_a_round_edge_and_follows_it() {
    let mut s = plate_with_boss();
    run(&mut s, "solid.hole", on_boss(json!([0, 0])));
    let (position, refs) = hole(&s);
    assert!(position.dist(Vec3::new(20.0, 15.0, 15.0)) < 1e-6, "the hole is on the boss's centre, not {position:?}");
    assert_eq!(refs.len(), 1);
    assert!(refs[0].circle.is_some(), "{refs:?}");
    bore_at(&s, 20.0, 15.0, 15.0);
    let f = s.doc.find_feature("H").unwrap();
    let id = f.id;
    assert_eq!(f.edge_names.len(), 1, "the circle keeps its persistent name");
    // The offsets are the hole's inputs, named like its other inputs.
    let labels: Vec<&str> = f.kind.inputs().iter().map(|(label, _, _)| *label).collect();
    for l in ["Offset X", "Offset Y"] {
        assert!(labels.contains(&l), "{labels:?}");
    }
    // The boss moves: the hole stays on its centre.
    run(&mut s, "parameters.change", json!({"name": "bx", "expression": "30 mm"}));
    run(&mut s, "parameters.change", json!({"name": "by", "expression": "22 mm"}));
    assert!(s.model.result(id).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(id).map(|r| &r.error));
    bore_at(&s, 30.0, 22.0, 15.0);
    assert!(solid_at(&s, Vec3::new(20.0, 15.0, 8.0)), "the old spot is solid again");
    // Saved and reopened, it keeps its reference and its place.
    let mut t = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    t.refresh();
    bore_at(&t, 30.0, 22.0, 15.0);
    assert_eq!(hole(&t).1, hole(&s).1);
    run(&mut t, "parameters.change", json!({"name": "bx", "expression": "25 mm"}));
    bore_at(&t, 25.0, 22.0, 15.0);
}

#[test]
fn a_hole_on_a_round_edge_moves_by_its_offset() {
    let mut s = plate_with_boss();
    // X and Y are the world's on a face square to Z; the offsets are expressions.
    run(&mut s, "solid.hole", on_boss(json!([2, "-1 mm"])));
    let (position, _) = hole(&s);
    assert!(position.dist(Vec3::new(22.0, 14.0, 15.0)) < 1e-6, "the offset moves the hole to (22, 14), not {position:?}");
    bore_at(&s, 22.0, 14.0, 15.0);
    // An offset is a parameter: changing it moves the hole.
    let f = s.doc.find_feature("H").unwrap();
    let k = f.kind.inputs().iter().position(|(label, _, _)| *label == "Offset X").unwrap();
    let x = f.param_names[k].clone();
    run(&mut s, "parameters.change", json!({"name": x, "expression": "-2 mm"}));
    bore_at(&s, 18.0, 14.0, 15.0);
    // The rim at the boss's foot (z = 10) places a hole on its top just the same: the centre is
    // on the hole's face. (Undo the offset's change, then the hole.)
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.hole", json!({"position": [21, 16, 15], "diameter": 5, "depth": 4, "name": "H", "references": [{"circle": [28, 15, 10]}]}));
    assert!(hole(&s).0.dist(Vec3::new(20.0, 15.0, 15.0)) < 1e-6, "{:?}", hole(&s).0);
    bore_at(&s, 20.0, 15.0, 15.0);
}

#[test]
fn a_bad_reference_circle_is_refused() {
    let mut s = plate_with_boss();
    let before = s.doc.features.len();
    let circle = |p: [f64; 3]| json!({"circle": p});
    for (refs, why) in [
        (json!([circle([20.0, 15.0, 15.0])]), "no edge"),
        (json!([circle([0.0, 20.0, 10.0])]), "not a circle"),
        (json!([circle([28.0, 15.0, 15.0]), {"edge": [0, 20, 10], "distance": 5}]), "only reference"),
        (json!([{"edge": [0, 20, 10], "distance": 5}, circle([28.0, 15.0, 15.0])]), "only reference"),
        (json!([{"circle": [28, 15, 15], "offset": [1, 2, 3]}]), "offset"),
        (json!([{"circle": [28, 15, 15], "offset": [1, "5 deg"]}]), "references"),
        (json!([{"circle": [28, 15]}]), "circle"),
    ] {
        let p = json!({"position": [21, 16, 15], "diameter": 5, "depth": 4, "references": refs});
        match s.execute("solid.hole", &p) {
            Err(EngineError::Internal(..)) | Ok(_) => panic!("{refs} is refused"),
            Err(e) => assert!(e.to_string().contains(why), "{refs}: {e}"),
        }
        assert_eq!(s.doc.features.len(), before, "{refs} adds nothing");
    }
    // A hole drilled into the plate's side can't take the boss's top circle: its axis is Z.
    let p = json!({"position": [0, 20, 5], "direction": [1, 0, 0], "diameter": 3, "depth": 4, "references": [circle([28.0, 15.0, 15.0])]});
    match s.execute("solid.hole", &p) {
        Err(e) => assert!(e.to_string().contains("axis"), "{e}"),
        Ok(_) => panic!("a circle square to the drill is refused"),
    }
}

#[test]
fn a_cylinder_stands_on_the_centre_of_a_round_edge() {
    let mut s = plate_with_boss();
    // A Ø6 pin on the boss's top, concentric with it.
    let p = json!({"base": [21, 16, 15], "axis": [0, 0, 1], "radius": 3, "height": 5, "operation": "join", "name": "Pin", "references": [{"circle": [28, 15, 15]}]});
    run(&mut s, "solid.cylinder", p);
    let (base, _) = cylinder(&s);
    assert_eq!(base.map(|c| c.to_string()), ["20", "15", "15"].map(String::from), "the base keeps where the circle put it");
    let at = |x: f64, y: f64| Vec3::new(x, y, 17.5);
    assert!(solid_at(&s, at(20.0, 15.0)) && solid_at(&s, at(22.0, 15.0)) && !solid_at(&s, at(24.0, 15.0)), "the pin stands on the boss's centre");
    run(&mut s, "parameters.change", json!({"name": "bx", "expression": "30 mm"}));
    assert!(solid_at(&s, at(30.0, 15.0)) && !solid_at(&s, at(20.0, 15.0)), "the pin follows the boss");
}

/// The last feature's base and reference edges, a cone's.
fn cone(s: &Session) -> (solidcraft_doc::PointExpr, Vec<solidcraft_doc::HoleReference>) {
    match &s.doc.features.last().map(|f| &f.kind) {
        Some(FeatureKind::Cone { base, references, .. }) => (base.clone(), references.clone()),
        other => panic!("the last feature is not a cone: {other:?}"),
    }
}

/// A cone joined onto the plate's top (z = 10), picked at (30, 25): Ø6 at its base, Ø2 at its top,
/// 5 high, with these references.
fn standing_cone(references: Value) -> Value {
    json!({"base": [30, 25, 10], "axis": [0, 0, 1], "radius": 3, "top_radius": 1, "height": 5, "operation": "join", "name": "K", "references": references})
}

/// The cone stands about (x, y): 1 mm above the plate (radius 2.6 there) it is solid on its axis
/// and 2 mm from it, empty 3.5 mm from it in every direction.
fn cone_at(s: &Session, x: f64, y: f64) {
    let at = Vec3::new(x, y, 11.0);
    for k in 0..8 {
        let a = PI / 4.0 * f64::from(k);
        let p = |r: f64| at + Vec3::new(a.det_cos(), a.det_sin(), 0.0) * r;
        assert!(solid_at(s, p(0.0)) && solid_at(s, p(2.0)), "the cone about ({x}, {y}) is solid {a} rad from +x");
        assert!(!solid_at(s, p(3.5)), "beside the cone about ({x}, {y}) is empty {a} rad from +x");
    }
}

#[test]
fn a_cone_follows_its_edges_when_the_plate_changes() {
    let mut s = plate();
    // 10 mm from the far edge (x = len), 12 mm from the front edge (y = 0), as the cylinder's.
    let refs = json!([{"edge": [50, 20, 10], "distance": 10}, {"edge": [25, 0, 10], "distance": "12 mm"}]);
    run(&mut s, "solid.cone", standing_cone(refs));
    let (base, references) = cone(&s);
    assert_eq!(base.map(|c| c.to_string()), ["40", "12", "10"].map(String::from), "the base keeps where the distances put it");
    assert_eq!(references.len(), 2);
    cone_at(&s, 40.0, 12.0);
    let f = s.doc.find_feature("K").unwrap();
    let id = f.id;
    assert_eq!(f.edge_names.len(), 2, "each reference edge keeps its persistent name");
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": "K"}));
    let labels: Vec<&str> = inspected["inputs"].as_array().unwrap().iter().filter_map(|i| i["label"].as_str()).collect();
    assert_eq!(labels.iter().filter(|l| **l == "Reference distance").count(), 2, "{labels:?}");
    // The plate grows: the cone stays 10 mm from its far edge.
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "80 mm"}));
    assert!(s.model.result(id).is_some_and(|r| r.error.is_none()), "{:?}", s.model.result(id).map(|r| &r.error));
    cone_at(&s, 70.0, 12.0);
    assert!(!solid_at(&s, Vec3::new(40.0, 12.0, 11.0)), "nothing stands at the old spot");
    // A distance changed as a parameter moves it; undo and redo.
    let d = s.doc.find_feature("K").unwrap().param_names.last().cloned().unwrap();
    run(&mut s, "parameters.change", json!({"name": d, "expression": "20 mm"}));
    cone_at(&s, 70.0, 20.0);
    run(&mut s, "edit.undo", json!({}));
    cone_at(&s, 70.0, 12.0);
    run(&mut s, "edit.redo", json!({}));
    cone_at(&s, 70.0, 20.0);
    // Saved and reopened, it keeps its references and its place.
    let mut t = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    t.refresh();
    cone_at(&t, 70.0, 20.0);
    assert_eq!(cone(&t).1, cone(&s).1);
    run(&mut t, "parameters.change", json!({"name": "len", "expression": "60 mm"}));
    cone_at(&t, 50.0, 20.0);
}

#[test]
fn a_cone_without_references_stays_at_its_base() {
    let mut s = plate();
    run(&mut s, "solid.cone", standing_cone(json!([])));
    assert!(cone(&s).1.is_empty());
    assert!(!s.doc.to_json().contains("references"), "a cone without references is saved as before");
    cone_at(&s, 30.0, 25.0);
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "80 mm"}));
    cone_at(&s, 30.0, 25.0);
}

#[test]
fn a_cone_stands_on_the_centre_of_a_round_edge() {
    let mut s = plate_with_boss();
    // A cone on the boss's top (z = 15), concentric with it, moved 1 mm along X.
    let p = json!({"base": [21, 16, 15], "axis": [0, 0, 1], "radius": 3, "top_radius": 1, "height": 5, "operation": "join", "name": "Tip",
        "references": [{"circle": [28, 15, 15], "offset": [1, 0]}]});
    run(&mut s, "solid.cone", p);
    let (base, _) = cone(&s);
    assert_eq!(base.map(|c| c.to_string()), ["21", "15", "15"].map(String::from), "the base keeps where the circle put it");
    let at = |x: f64, y: f64| Vec3::new(x, y, 16.0);
    assert!(solid_at(&s, at(21.0, 15.0)) && solid_at(&s, at(23.0, 15.0)) && !solid_at(&s, at(24.5, 15.0)), "the cone stands on the boss's centre");
    run(&mut s, "parameters.change", json!({"name": "bx", "expression": "30 mm"}));
    assert!(solid_at(&s, at(31.0, 15.0)) && !solid_at(&s, at(21.0, 15.0)), "the cone follows the boss");
}

#[test]
fn a_distance_without_a_unit_is_read_in_the_designs_unit() {
    // #36809: in an inch design a plain 0.5 is 0.5 in, as the feature is built, not 0.5 mm. The
    // face x = 30 of a step runs from z = 2 to z = 10, and one distance is from an edge of the
    // plate's foot at z = 0: 0.25 in puts the hole at z = 6.35, on the face; 0.25 mm would not.
    let step = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 2, "corner": [0, 0, 0], "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 50, "height": 8, "corner": [0, 0, 2], "operation": "join", "targets": ["P"]}));
        run(&mut s, "document.units", json!({"units": "in"}));
        s
    };
    let into_step = |side: Value, up: Value| {
        json!({"position": [30, 25, 6], "diameter": "1 mm", "depth": "3 mm", "name": "H",
            "references": [{"edge": [30, 50, 6], "distance": side}, {"edge": [50, 25, 0], "distance": up}]})
    };
    let drilled = |s: &Session, how: &str| {
        let id = s.doc.find_feature("H").unwrap().id;
        assert!(s.model.result(id).is_some_and(|r| r.error.is_none()), "{how}: {:?}", s.model.result(id).map(|r| &r.error));
        let (position, _) = hole(s);
        assert!(position.dist(Vec3::new(30.0, 37.3, 6.35)) < 1e-6, "{how}: the hole is placed at (30, 37.3, 6.35), not {position:?}");
        assert!(!solid_at(s, Vec3::new(28.5, 37.3, 6.35)) && solid_at(s, Vec3::new(28.5, 38.3, 6.35)), "{how}: the bore is there");
    };
    for (side, up) in
        [(json!("0.5 in"), json!("0.25")), (json!(0.5), json!(0.25)), (json!("0.5"), json!("0.25 in")), (json!("12.7 mm"), json!("=0.25"))]
    {
        let mut s = step();
        run(&mut s, "solid.hole", into_step(side.clone(), up.clone()));
        drilled(&s, &format!("{side}, {up}"));
    }
    // Edited later, the same: from 1 in and 0.2 in to 0.5 in and 0.25 in.
    let mut s = step();
    run(&mut s, "solid.hole", into_step(json!("1 in"), json!("0.2 in")));
    run(&mut s, "timeline.redefine", json!({"feature": "H", "command": "solid.hole", "params": into_step(json!("0.5"), json!("0.25"))}));
    drilled(&s, "redefined");
    // And a plain distance past the face is refused as it is typed: 3 in, where 3 mm would fit.
    let mut s = plate();
    run(&mut s, "document.units", json!({"units": "in"}));
    let before = s.doc.features.len();
    for (command, mut params) in [
        ("solid.hole", referenced(json!([{"edge": [0, 20, 10], "distance": "3"}]))),
        ("solid.cylinder", standing(json!([{"edge": [0, 20, 10], "distance": "3"}]))),
        ("solid.cone", standing_cone(json!([{"edge": [0, 20, 10], "distance": "3"}]))),
    ] {
        in_mm(&mut params);
        match s.execute(command, &params) {
            Err(e) => assert!(e.to_string().contains("off its face"), "{command}: {e}"),
            Ok(r) => panic!("{command} takes 3 in on a 50 mm plate: {r}"),
        }
        assert_eq!(s.doc.features.len(), before, "{command} adds nothing");
    }
}

/// The sizes of a hole's, a cylinder's or a cone's parameters, given as bare numbers, in mm.
fn in_mm(params: &mut Value) {
    for key in ["diameter", "depth", "radius", "top_radius", "height"] {
        if let Some(v) = params.get_mut(key) {
            *v = json!(format!("{v} mm"));
        }
    }
}

#[test]
fn what_stands_on_references_keeps_the_place_a_plain_number_gives_it() {
    // #36809: the base a cylinder or a cone keeps, and a hole's position, are where the feature is
    // built in an inch design: on the plate, 1 in and 0.5 in from its edges; on the boss, 0.1 in
    // along X and 0.1 in back along Y from the centre of its top edge (20, 15).
    let number = |e: &solidcraft_doc::Expr| e.to_string().parse::<f64>().unwrap();
    let edges = json!([{"edge": [0, 20, 10], "distance": 1}, {"edge": [25, 0, 10], "distance": "0.5"}]);
    let circle = json!([{"circle": [28, 15, 15], "offset": ["0.1", -0.1]}]);
    let near = |p: Vec3, q: Vec3| assert!(p.dist(q) < 1e-6, "at {q:?}, not {p:?}");
    for (mut s, references, picked, at) in
        [(plate(), edges, [30, 25, 10], Vec3::new(25.4, 12.7, 10.0)), (plate_with_boss(), circle, [21, 16, 15], Vec3::new(22.54, 12.46, 15.0))]
    {
        run(&mut s, "document.units", json!({"units": "in"}));
        let mut place = |command: &str, mut params: Value, key: &str| {
            in_mm(&mut params);
            params[key] = json!(picked);
            run(&mut s, command, params);
            let id = s.doc.features.last().unwrap().id;
            assert!(s.model.result(id).is_some_and(|r| r.error.is_none()), "{command}: {:?}", s.model.result(id).map(|r| &r.error));
            let placed = match command {
                "solid.hole" => hole(&s).0,
                "solid.cylinder" => Vec3::from(cylinder(&s).0.each_ref().map(number)),
                _ => Vec3::from(cone(&s).0.each_ref().map(number)),
            };
            near(placed, at);
            // Built there: a hole leaves its axis empty below the face, the others stand on it.
            assert_eq!(solid_at(&s, at - Vec3::Z), command != "solid.hole", "{command} below the face");
            assert_eq!(solid_at(&s, at + Vec3::Z), command != "solid.hole", "{command} above the face");
            run(&mut s, "edit.undo", json!({}));
        };
        place("solid.hole", referenced(references.clone()), "position");
        place("solid.cylinder", standing(references.clone()), "base");
        place("solid.cone", standing_cone(references), "base");
    }
}

#[test]
fn a_bad_cone_reference_is_refused() {
    let mut s = plate();
    let before = s.doc.features.len();
    let edge = |p: [f64; 3], d: Value| json!({"edge": p, "distance": d});
    for (refs, why) in [
        (json!([edge([25.0, 30.0, 10.0], json!(5))]), "no edge"),
        (json!([edge([0.0, 20.0, 10.0], json!(5)), edge([50.0, 20.0, 10.0], json!(5))]), "parallel"),
        (json!([edge([0.0, 20.0, 10.0], json!(500))]), "cone's base off its face"),
        (json!([edge([0.0, 20.0, 10.0], json!("5 deg"))]), "references"),
    ] {
        match s.execute("solid.cone", &standing_cone(refs.clone())) {
            Err(EngineError::Internal(..)) | Ok(_) => panic!("{refs} is refused"),
            Err(e) => assert!(e.to_string().contains(why), "{refs}: {e}"),
        }
        assert_eq!(s.doc.features.len(), before, "{refs} adds nothing");
    }
    let p = json!({"base": ["30 mm", "25 mm", "10 mm"], "radius": 3, "height": 5, "references": [edge([0.0, 20.0, 10.0], json!(5))]});
    match s.execute("solid.cone", &p) {
        Err(e) => assert!(e.to_string().contains("place a cone by its `base` given as numbers"), "{e}"),
        Ok(_) => panic!("not with a base given as expressions"),
    }
    let values = crate::tests::hostile_values();
    let mut panicked = Vec::new();
    for v in &values {
        for refs in [v.clone(), json!([v]), json!([{"edge": v, "distance": 5}]), json!([{"circle": v}])] {
            for base in [json!([30, 25, 10]), v.clone()] {
                let p = json!({"base": base, "radius": 3, "height": 5, "references": refs});
                if let Err(EngineError::Internal(id, msg)) = s.execute("solid.cone", &p) {
                    panicked.push(format!("{id} {p}: {msg}"));
                }
            }
        }
    }
    assert!(panicked.is_empty(), "solid.cone panicked:\n{}", panicked.join("\n"));
}
/// #34880 review: a Cylinder scoped to a part (`*component:<id>`, as a cut from a part's face is
/// stored) takes its origin reference on that part's bodies, when made and when a pattern copies
/// it. A (20 × 40 × 10) is a top-level body and B (50 × 40 × 10) the one body of part P, both at
/// the origin, their tops level. A cylinder joined to P from (10, 8) with the origin offset
/// (30, 20) stands on B at (30, 20), and a pattern 10 mm along +y puts its copy at (30, 30). With
/// the marker taken as a body name, no body matched it, and the cylinder was refused.
#[test]
fn a_part_scoped_cylinders_origin_reference_measures_on_the_part() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    let p = run(&mut s, "component.create", json!({"name": "P"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "B"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let scope = format!("*component:{}", p["component"].as_u64().unwrap());
    run(
        &mut s,
        "solid.cylinder",
        json!({"name": "C", "base": [10, 8, 10], "axis": [0, 0, 1], "radius": 2, "height": 4, "operation": "join", "participants": [scope], "references": [{"origin": true, "offset": [30, 20]}]}),
    );
    assert!(solid_at(&s, Vec3::new(30.0, 20.0, 12.0)), "the cylinder stands on B at (30, 20)");
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["C"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 10, "name": "PC"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(solid_at(&s, Vec3::new(30.0, 30.0, 12.0)), "the pattern's copy stands on B at (30, 30)");
}

/// #34880 review: a hole placed in the air over the plate, by the origin reference, is taken onto
/// the top it drills into before the offset moves it. On the 50 × 40 × 10 plate, a hole at
/// (10, 8, 20) drilled down 4 mm with the origin offset (25, 20) is drilled at (25, 20) from the top.
/// Before, the offset moved the point in the air, evaluation snapped it, and the command then
/// refused the hole as off every face.
#[test]
fn a_hole_in_the_air_placed_by_the_origin_is_drilled_from_the_face_below() {
    let mut s = plate();
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 20], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "references": [{"origin": true, "offset": [25, 20]}]}),
    );
    bore_at(&s, 25.0, 20.0, 10.0);
}

/// #34880 review: `timeline.edit` can't merge a base of formulas into a cylinder placed by
/// references, as `solid.cylinder` refuses that pair when it is made. Before the check the edit
/// was accepted and stored `["bx", 15, 10]` beside the origin reference; now it is refused with
/// the creation's message and the cylinder keeps its numeric base.
#[test]
fn a_formula_base_merged_into_a_referenced_cylinder_is_refused() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "bx", "expression": "15 mm"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"name": "C", "base": [10, 8, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "new", "references": [{"origin": true, "offset": [30, 20]}]}),
    );
    let before = serde_json::to_value(&s.doc.features.iter().find(|f| f.name == "C").unwrap().kind).unwrap();
    let err = s
        .execute("timeline.edit", &json!({"feature": "C", "set": {"base": ["bx", 15, 10]}}))
        .expect_err("a base of formulas beside references is refused");
    assert!(err.to_string().contains("given as numbers, not length expressions"), "{err}");
    let after = serde_json::to_value(&s.doc.features.iter().find(|f| f.name == "C").unwrap().kind).unwrap();
    assert_eq!(after, before, "the refused edit leaves the cylinder as it was");
}

/// #34880 review: a hole that names no bodies, made while one is hidden, drills the shown ones
/// (#7520), and its origin reference is measured on them too. A (20 × 40 × 10) overlaps the plate
/// B (50 × 40 × 10), both from the origin, A made first; with A hidden, a hole picked at
/// (10, 8, 10) and placed by the origin offset (30, 20) is drilled into B at (30, 20), and A is
/// left whole. Before, the origin was measured on A, the first body at the pick, and the centre
/// (30, 20), off A, was refused.
#[test]
fn a_hole_naming_no_body_measures_its_origin_on_the_shown_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
    run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": false}));
    let r =
        run(&mut s, "solid.hole", json!({"position": [10, 8, 10], "depth": 4, "diameter": 5, "references": [{"origin": true, "offset": [30, 20]}]}));
    assert_eq!(r["changed_bodies"], json!(["B"]), "{r}");
    bore_at(&s, 30.0, 20.0, 10.0);
    let a = solidcraft_kernel::measure(&s.model.state().body("A").unwrap().body).unwrap().volume;
    assert!((a - 20.0 * 40.0 * 10.0).abs() < 1e-6, "the hidden body is not drilled: {a}");
    assert_eq!(s.doc.features.last().unwrap().participants, ["B"]);
}

/// #34880 review: a hole placed in the air, taken onto the face below before its origin reference
/// moves it, says in its reply how far its start moved, as a hole placed without references does:
/// from (10, 8, 20) down to the plate's top at z = 10, 10 mm. The same hole without references
/// gives the same sentence.
#[test]
fn a_hole_in_the_air_placed_by_the_origin_says_how_far_its_start_moved() {
    let note = |r: &Value| r["note"].as_str().unwrap_or_default().to_string();
    let mut s = plate();
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 20], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "references": [{"origin": true, "offset": [25, 20]}]}),
    );
    assert!(note(&r).contains("Start moved 10 mm to the first face along the axis."), "{r}");
    bore_at(&s, 25.0, 20.0, 10.0);
    let mut plain = plate();
    let r = run(&mut plain, "solid.hole", json!({"position": [10, 8, 20], "direction": [0, 0, -1], "depth": 4, "diameter": 5}));
    assert!(note(&r).contains("Start moved 10 mm to the first face along the axis."), "{r}");
}

/// #34880 review: in an inch design that sentence gives the distance in inches, as it does for a
/// hole without references: from 1.5 in down to the plate's top at 1 in, 0.5 in. It said 12.7 mm.
#[test]
fn a_hole_in_the_air_placed_by_the_origin_says_its_start_in_the_designs_unit() {
    let note = |references: Option<Value>| {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "solid.box", json!({"length": "2 in", "width": "2 in", "height": "1 in", "corner": [0, 0, 0], "body_name": "Plate"}));
        let mut hole = json!({"position": [12.7, 12.7, 38.1], "direction": [0, 0, -1], "diameter": "0.25 in", "depth": "0.25 in"});
        if let Some(references) = references {
            hole["references"] = references;
        }
        run(&mut s, "solid.hole", hole)["note"].as_str().unwrap_or_default().to_string()
    };
    let placed = note(Some(json!([{"origin": true, "offset": ["1 in", "0.75 in"]}])));
    assert_eq!(placed, "Start moved 0.5 in to the first face along the axis.");
    assert_eq!(placed, note(None), "the same words as without references");
}

/// #34880 review: a hole that names no bodies is taken from the air onto the bodies it cuts, the
/// active component's own, before its origin reference moves it, as evaluation snaps it. The root
/// holds the plate B (50 × 40 × 10, from the origin) and part P the plate A (20 × 40 × 10) 10 mm
/// above it, from (0, 0, 20). With the root active, a hole at (10, 8, 40) drilled down 4 mm with the
/// origin offset (30, 20) is drilled into B at (30, 20) from its top at z = 10, and A is left whole.
/// Before, the start was taken onto A's top, the first body along the axis, and the centre
/// (30, 20), off A, was refused.
#[test]
fn a_hole_naming_no_body_snaps_onto_the_active_components_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "B"}));
    run(&mut s, "component.create", json!({"name": "P"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 20], "body_name": "A"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 40], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "references": [{"origin": true, "offset": [30, 20]}]}),
    );
    assert_eq!(r["changed_bodies"], json!(["B"]), "{r}");
    bore_at(&s, 30.0, 20.0, 10.0);
    let a = solidcraft_kernel::measure(&s.model.state().body("A").unwrap().body).unwrap().volume;
    assert!((a - 20.0 * 40.0 * 10.0).abs() < 1e-6, "the part's body is not drilled: {a}");
    assert!(s.doc.features.last().unwrap().participants.is_empty(), "the hole still names no bodies");
}

/// #34880 review: a hole is placed on the bodies it is stored to cut. An empty `participants` names
/// none, so the `targets` count, for both (#36994). On the scene above (B in the root, its top at
/// z = 10, A of part P 10 mm above it, x from 0 to 20, the root active) the hole names no
/// participants and targets A, from (10, 8, 40) with the origin offset (12, 25). It is stored cutting
/// A and placed on A: drilled at (12, 25) from A's top, z = 30, and B is left whole. Placed as a hole
/// that names no bodies, its start would go through to B's top.
#[test]
fn an_empty_participants_list_places_the_hole_on_the_targets_it_is_stored_to_cut() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "B"}));
    run(&mut s, "component.create", json!({"name": "P"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 20], "body_name": "A"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 40], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "participants": [], "targets": ["A"], "references": [{"origin": true, "offset": [12, 25]}]}),
    );
    assert_eq!(r["changed_bodies"], json!(["A"]), "{r}");
    bore_at(&s, 12.0, 25.0, 30.0);
    assert_eq!(s.doc.features.last().unwrap().participants, ["A"], "the hole is stored cutting its target");
    let b = solidcraft_kernel::measure(&s.model.state().body("B").unwrap().body).unwrap().volume;
    assert!((b - 50.0 * 40.0 * 10.0).abs() < 1e-6, "B is not drilled: {b}");
}

/// Part P's plate A (20 x 40 x 10, made first) and the root's plate B (50 x 40 x 10), both from
/// the origin, so their tops meet at z = 10; the root is active.
fn plates_sharing_a_top() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "P"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
    s
}

/// #34880 review: a hole that names no bodies measures its origin reference on the bodies it
/// cuts, the active component's own, not on another component's body that shares the face. On
/// [`plates_sharing_a_top`], a hole started in the air at (10, 8, 40), so it names no bodies, is
/// taken onto the top at z = 10 and moved by the origin offset (30, 20): it is drilled into B at
/// (30, 20). Before, the origin was measured on A, the first body with a face there, and the
/// centre (30, 20), off A, was refused. A pick on the shared top itself names A, the other
/// component's body picked, and is placed on A, as on `main`.
#[test]
fn a_hole_naming_no_body_measures_its_origin_on_the_bodies_it_cuts() {
    let mut s = plates_sharing_a_top();
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 40], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "references": [{"origin": true, "offset": [30, 20]}]}),
    );
    assert_eq!(r["changed_bodies"], json!(["B"]), "{r}");
    assert!(s.doc.features.last().unwrap().participants.is_empty(), "the hole is stored naming no bodies");
    bore_at(&s, 30.0, 20.0, 10.0);
}

/// #34880 review: the same when the hole is worked out again. On [`plates_sharing_a_top`], a hole
/// started in the air at (10, 8, 40) with the origin offset (ox, 20), ox = 10 mm, is drilled at
/// (10, 20), where the tops meet, into B; with ox changed to 30 mm it moves to (30, 20) in B.
/// Before, evaluation measured the origin on A (every body counting for a hole that names none),
/// and the offset, now off A, was refused.
#[test]
fn a_hole_naming_no_body_keeps_its_origin_on_the_bodies_it_cuts_when_its_offset_changes() {
    let mut s = plates_sharing_a_top();
    run(&mut s, "parameters.add", json!({"name": "ox", "expression": "10 mm"}));
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 40], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "references": [{"origin": true, "offset": ["ox", 20]}]}),
    );
    assert_eq!(r["changed_bodies"], json!(["B"]), "{r}");
    assert!(s.doc.features.last().unwrap().participants.is_empty(), "the hole is stored naming no bodies");
    run(&mut s, "parameters.change", json!({"name": "ox", "expression": "30 mm"}));
    bore_at(&s, 30.0, 20.0, 10.0);
}

/// #34880 review: a hole that names no bodies keeps the names of its reference edges on the
/// bodies it cuts, as it is placed there and as evaluation reads the names back. On
/// [`plates_sharing_a_top`] (part P's A, made first, and the root's B, their tops meeting at
/// z = 10 and their front top edges both along y = 0), a hole started in the air at (10, 8, 40),
/// so it names no bodies, 8 mm from the front top edge at (10, 0, 10), is drilled into B, and the
/// name it keeps for that edge is B's. Before, the name was taken over every body, and A's edge
/// gave it.
#[test]
fn a_hole_naming_no_body_keeps_its_reference_edge_names_on_the_bodies_it_cuts() {
    let mut s = plates_sharing_a_top();
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 40], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "references": [{"edge": [10, 0, 10], "distance": 8}]}),
    );
    assert_eq!(r["changed_bodies"], json!(["B"]), "{r}");
    let in_b = |x: f64| {
        let st = s.model.state();
        let b = st.bodies.iter().find(|b| b.name == "B").expect("B");
        b.body.classify_point(Vec3::new(x, 8.0, 8.0)).unwrap() == solidcraft_kernel::PointClass::Inside
    };
    assert!(!in_b(10.0) && !in_b(12.0) && in_b(13.0), "B is drilled about (10, 8), where A overlaps it");
    let f = s.doc.features.last().unwrap();
    assert!(f.participants.is_empty(), "the hole is stored naming no bodies");
    let st = s.model.state();
    let edge = [Vec3::new(10.0, 0.0, 10.0)];
    let on = |body: &str| solidcraft_doc::hole_reference::reference_edge_names(&st, Vec3::new(10.0, 8.0, 10.0), &edge, &[body.to_string()]);
    let (on_a, on_b) = (on("A"), on("B"));
    assert!(on_b.len() == 1 && !on_b[0].is_empty() && on_a != on_b, "the plates' edges have names of their own: {on_a:?} {on_b:?}");
    assert_eq!(f.edge_names, on_b, "the edge's name is B's, not A's {on_a:?}");
}

/// #34880 review: an edit that sends a hole's references again keeps the names of its reference
/// edges on the bodies the hole cuts, as evaluation reads them. On [`plates_sharing_a_top`], the
/// hole of `a_hole_naming_no_body_keeps_its_reference_edge_names_on_the_bodies_it_cuts` (naming
/// no bodies, drilled into B 8 mm from the front top edge) gets the same reference again through
/// `timeline.edit`: the edge keeps B's name. Before, the edit took the name over every body, and
/// A's edge, made first, gave it.
#[test]
fn an_edit_of_a_hole_naming_no_body_keeps_its_reference_edge_names_on_the_bodies_it_cuts() {
    let mut s = plates_sharing_a_top();
    let reference = json!([{"edge": [10, 0, 10], "distance": 8}]);
    run(&mut s, "solid.hole", json!({"position": [10, 8, 40], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "references": reference.clone()}));
    let name = s.doc.features.last().unwrap().name.clone();
    run(&mut s, "timeline.edit", json!({"feature": name, "set": {"references": reference}}));
    let f = s.doc.find_feature(&name).unwrap();
    assert!(f.participants.is_empty(), "the hole still names no bodies");
    let st = s.model.state();
    let edge = [Vec3::new(10.0, 0.0, 10.0)];
    let on = |body: &str| solidcraft_doc::hole_reference::reference_edge_names(&st, Vec3::new(10.0, 8.0, 10.0), &edge, &[body.to_string()]);
    let (on_a, on_b) = (on("A"), on("B"));
    assert!(on_b.len() == 1 && !on_b[0].is_empty() && on_a != on_b, "the plates' edges have names of their own: {on_a:?} {on_b:?}");
    assert_eq!(f.edge_names, on_b, "after the edit the edge's name is B's, not A's {on_a:?}");
}

/// #40165's rule beside a datum (#34880): a reference edge sent again keeps the edge it was on, though
/// an axis stands before it in the list. On a 100 x 80 x 20 box the hole is 30 mm from the Y axis and
/// 10 mm from the back edge, picked at (50, 80, 20): at (30, 70). With the box then 70 x 130 it is at
/// (30, 120), and the pick lies nearer the right edge, which is parallel to the axis: named by that
/// point, the edit is refused. The axis has no name of its own.
#[test]
fn an_edge_sent_again_beside_an_axis_keeps_the_edge_it_was_on() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "100"}));
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "80"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": "D", "height": 20}));
    let references = json!([{"axis": "y", "distance": 30}, {"edge": [50, 80, 20], "distance": 10}]);
    run(&mut s, "solid.hole", json!({"name": "H", "position": [60, 70, 20], "diameter": 5, "depth": 4, "references": references}));
    bore_at(&s, 30.0, 70.0, 20.0);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "70"}));
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "130"}));
    bore_at(&s, 30.0, 120.0, 20.0);
    let names = s.doc.find_feature("H").unwrap().edge_names.clone();
    assert!(names.len() == 2 && names[0].is_empty() && !names[1].is_empty(), "{names:?}");
    let sent = run(&mut s, "timeline.inspect", json!({"feature": "H"}))["definition"]["references"].clone();
    run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"references": sent}}));
    assert_eq!(s.doc.find_feature("H").unwrap().edge_names, names);
    bore_at(&s, 30.0, 120.0, 20.0);
}

/// #34880 review: a hole on a reference circle measures the circle on a body it names. Discs A
/// (Ø40 × 10 at the origin, made first) and B (the same, 0.3 mm along +x) both have their top at
/// (5, 0, 10), and both rims pass within reach of a pick on B's rim at (20.3, 0, 10). A hole that
/// names B, on that rim moved by (ox, 0), ox = 5 mm, is worked out again with ox = 6 mm: it is
/// drilled into B about B's centre moved, (6.3, 0), so B is empty 2.3 mm either side of it and
/// solid 2.7 mm off. Before, the circle was taken on the first body there, A: its centre (0, 0)
/// put the bore about (6, 0), and B was solid 2.3 mm on the +x side.
#[test]
fn a_hole_naming_its_body_measures_its_reference_circle_on_that_body() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 10, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [0.3, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 10, "operation": "new", "body_name": "B"}));
    run(&mut s, "parameters.add", json!({"name": "ox", "expression": "5 mm"}));
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [5, 0, 10], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "participants": ["B"], "references": [{"circle": [20.3, 0, 10], "offset": ["ox", 0]}]}),
    );
    assert_eq!(r["changed_bodies"], json!(["B"]), "{r}");
    run(&mut s, "parameters.change", json!({"name": "ox", "expression": "6 mm"}));
    let in_b = |x: f64| {
        let st = s.model.state();
        let b = st.bodies.iter().find(|b| b.name == "B").expect("B");
        b.body.classify_point(Vec3::new(x, 0.0, 8.0)).unwrap() == solidcraft_kernel::PointClass::Inside
    };
    assert!(!in_b(6.3 + 2.3) && !in_b(6.3 - 2.3), "B is drilled about (6.3, 0)");
    assert!(in_b(6.3 + 2.7) && in_b(6.3 - 2.7), "B is solid beside the bore");
}

/// #34880 review: `direction: null` on a hole that names no bodies reads the face on the bodies the
/// hole cuts. Part P's block A (20 x 40 x 20, made first) has its side x = 30 through the hole's
/// centre (30, 20, 10) on the top of the root's plate B (50 x 40 x 10). The hole, started in the
/// air and moved there by the origin offset, cuts B; its direction reset, it still drills down
/// into B. Before, every body counted, and the side of A, which the hole does not cut, decided.
#[test]
fn resetting_the_direction_of_a_hole_naming_no_body_reads_the_face_of_the_body_it_cuts() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "P"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 20, "corner": [30, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 8, 40], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "name": "Bore", "references": [{"origin": true, "offset": [30, 20]}]}),
    );
    assert_eq!(r["changed_bodies"], json!(["B"]), "{r}");
    assert!(s.doc.features.last().unwrap().participants.is_empty(), "the hole is stored naming no bodies");
    let reset = s.execute("timeline.edit", &json!({"feature": "Bore", "set": {"direction": null}}));
    assert!(reset.is_ok(), "the reset reads the face of B, the body the hole cuts: {reset:?}");
    let solidcraft_doc::FeatureKind::Hole { direction, .. } = &s.doc.find_feature("Bore").unwrap().kind else { panic!("a hole") };
    let d = solidcraft_doc::literal_dir(direction).unwrap();
    assert!((d - Vec3::new(0.0, 0.0, -1.0)).len() < 1e-9, "the reset reads the face of B, the body the hole cuts: {d:?}");
    // Read on B alone: A stands over half of the bore.
    let b = s.model.state().body("B").unwrap().body.clone();
    let inside = |x: f64| b.classify_point(Vec3::new(x, 20.0, 8.0)).unwrap() == solidcraft_kernel::PointClass::Inside;
    assert!(!inside(30.0) && !inside(28.0) && !inside(32.0) && inside(27.0) && inside(33.0), "the bore still goes down into B at (30, 20)");
}

/// #34880 review: `direction: null` on a hole started in the air reads the face where the hole's
/// component shows it, as evaluation drills it. The plate (50 x 40 x 10) of part P is shown
/// 100 mm along +x, or turned a quarter about X, and the root's hole (25, 20) on its top was
/// started above it on a slant; or the plate is the root's and the hole belongs to a turned part.
/// Reset, the hole drills square into the plate's top. The hole's position is in its component's
/// frame, and was looked for on the bodies where they are modelled: "no face at the hole's
/// position".
#[test]
fn resetting_the_direction_of_a_hole_from_the_air_reads_the_face_where_its_component_shows_it() {
    let across = json!({"translate": [100, 0, 0]});
    let quarter = json!({"axis": [1, 0, 0], "angle": "90 deg"});
    let axis = |d: f64| json!([{"axis": "y", "distance": d}]);
    let edge = |x: f64, y: f64, z: f64| json!([{"edge": [x, y, z], "distance": 25}]);
    let cases = [
        // (the part's place, the hole belongs to the part, start, slanted direction, references, square direction)
        (&across, false, [110.0, 14.0, 40.0], [0.0, 0.2, -1.0], edge(100.0, 20.0, 10.0), Vec3::new(0.0, 0.0, -1.0)),
        (&across, false, [110.0, 14.0, 40.0], [0.0, 0.2, -1.0], axis(125.0), Vec3::new(0.0, 0.0, -1.0)),
        (&quarter, false, [20.0, -40.0, 14.0], [0.0, 1.0, 0.2], edge(0.0, -10.0, 20.0), Vec3::new(0.0, 1.0, 0.0)),
        (&quarter, true, [20.0, 14.0, 40.0], [0.0, 0.2, -1.0], edge(0.0, 20.0, 10.0), Vec3::new(0.0, -1.0, 0.0)),
    ];
    for (moved, own, start, slant, references, square) in cases {
        let case = format!("{moved}, own {own}, {references}");
        let mut s = Session::default();
        let plate = json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"});
        if own {
            run(&mut s, "solid.box", plate.clone());
        }
        run(&mut s, "component.create", json!({"name": "P", "grounded": false}));
        if !own {
            run(&mut s, "solid.box", plate);
        }
        let mut place = moved.clone();
        place["occurrence"] = json!(s.doc.occurrences[0].id);
        run(&mut s, "occurrence.move", place);
        if !own {
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        run(
            &mut s,
            "solid.hole",
            json!({"name": "H", "position": start, "direction": slant, "depth": 4, "diameter": 5, "participants": ["Plate"], "references": references}),
        );
        let reset = s.execute("timeline.edit", &json!({"feature": "H", "set": {"direction": null}}));
        assert!(reset.is_ok(), "{case}: {reset:?}");
        let FeatureKind::Hole { direction, .. } = &s.doc.find_feature("H").unwrap().kind else { panic!("a hole") };
        let d = solidcraft_doc::literal_dir(direction).unwrap();
        assert!((d - square).len() < 1e-9, "{case}: square into the top: {d:?}");
        bore_at(&s, 25.0, 20.0, 10.0);
    }
}

/// A hole's direction reset reads the position as the hole is built from it: in an inch design with `w` a quarter
/// inch, `["1 - w", "3/8", "1/2"]` is (19.05, 9.525, 12.7) mm, on the top of a 2 x 1 x 0.5 in plate, so the hole
/// drills down again and stays where it was. Read in millimetres it lies at (-5.35, 0.375, 0.5), off the plate, and
/// the edit was refused (left over from #34482, noted in the review of #34641).
#[test]
fn resetting_the_direction_of_a_hole_in_an_inch_design_reads_its_position_in_inches() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.25 in"}));
    run(&mut s, "solid.box", json!({"length": "2 in", "width": "1 in", "height": "0.5 in", "corner": [0, 0, 0], "body_name": "Plate"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": ["1 - w", "3/8", "1/2"], "direction": [0, 0, -1], "diameter": "0.25 in", "depth": "0.25 in", "name": "Bore"}),
    );
    let bored = |s: &Session, at: [f64; 3]| {
        let plate = s.model.state().body("Plate").unwrap().body.clone();
        plate.classify_point(Vec3::new(at[0], at[1], at[2])).unwrap() == solidcraft_kernel::PointClass::Outside
    };
    assert!(bored(&s, [19.05, 9.525, 12.0]) && !bored(&s, [19.05, 9.525, 3.0]), "the bore stops above the plate's bottom at (0.75, 0.375) in");
    run(&mut s, "timeline.edit", json!({"feature": "Bore", "set": {"direction": [0.0, 0.6, -0.8]}}));
    let reset = s.execute("timeline.edit", &json!({"feature": "Bore", "set": {"direction": null}}));
    assert!(reset.is_ok(), "the position is on the plate's top: {reset:?}");
    let solidcraft_doc::FeatureKind::Hole { direction, .. } = &s.doc.find_feature("Bore").unwrap().kind else { panic!("a hole") };
    let d = solidcraft_doc::literal_dir(direction).unwrap();
    assert!((d - Vec3::new(0.0, 0.0, -1.0)).len() < 1e-9, "{d:?}");
    assert!(bored(&s, [19.05, 9.525, 12.0]) && bored(&s, [19.05 + 3.0, 9.525, 7.0]) && !bored(&s, [19.05, 9.525, 3.0]), "straight down again");
}

/// The plate A (50 x 40 x 10, from the origin) and the block B (20 x 20 x 5) standing on it from
/// (10, 10, 10), each a body of its own.
fn block_on_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [10, 10, 10], "operation": "new", "body_name": "B"}));
    s
}

/// `x` from the top edge of [`block_on_plate`]'s B at x = 10 and `y` from the one at y = 10: the
/// place (10 + x, 10 + y).
fn from_block(x: f64, y: f64) -> Value {
    json!([{"edge": [10, 20, 15], "distance": x}, {"edge": [20, 10, 15], "distance": y}])
}

fn volume_of(s: &Session, body: &str) -> f64 {
    solidcraft_kernel::measure(&s.model.state().body(body).unwrap().body).unwrap().volume
}

/// Body `body` is empty 0.9 r and solid 1.1 r from (x, y) at height z, each way along X and Y.
fn body_bored_at(s: &Session, body: &str, [x, y, z]: [f64; 3], r: f64) {
    let b = s.model.state().body(body).unwrap().body.clone();
    let inside = |dx: f64, dy: f64| b.classify_point(Vec3::new(x + dx, y + dy, z)).unwrap() == solidcraft_kernel::PointClass::Inside;
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        assert!(!inside(0.9 * r * dx, 0.9 * r * dy), "{body} is empty {r} mm about ({x}, {y})");
        assert!(inside(1.1 * r * dx, 1.1 * r * dy), "{body} is solid past {r} mm from ({x}, {y})");
    }
}

/// #34880 review: a reference edge may lie on a body the feature leaves alone. The cylinder F
/// (Ø4, down from z = 15) stands on the block B and cuts the plate A under it, 8 mm and 7 mm from
/// two edges of B's top: about (18, 17) A loses its 7 mm down to z = 3, 28π mm³, and B stays
/// whole, as in 0.70.0. F keeps the names of B's edges, the same 0.70.0 stores, and is measured
/// from them again after an edit: a radius of 3 mm takes 63π mm³ at the same place, and distances
/// of 5 and 6 mm move it to (15, 16). Before, the edges were looked for on A alone, and the
/// cylinder was refused: "no edge at [10, 20, 15]".
#[test]
fn a_reference_edge_on_a_body_the_feature_leaves_alone_places_it() {
    let mut s = block_on_plate();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [20, 20, 15], "axis": [0, 0, -1], "radius": 2, "height": 12, "operation": "cut", "targets": ["A"], "name": "F",
            "references": from_block(8.0, 7.0)}),
    );
    let cut = |s: &Session, x: f64, y: f64, r: f64| {
        let (a, b) = (volume_of(s, "A"), volume_of(s, "B"));
        assert!((a - (20_000.0 - 7.0 * PI * r * r)).abs() < 1e-6, "A is cut 7 mm deep: {a}");
        assert!((b - 2000.0).abs() < 1e-6, "B is left whole: {b}");
        body_bored_at(s, "A", [x, y, 6.0], r);
        assert_eq!(s.doc.find_feature("F").unwrap().edge_names, ["F2:+z|F2:-x", "F2:+z|F2:-y"], "the names of B's edges");
    };
    cut(&s, 18.0, 17.0, 2.0);
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"radius": 3}}));
    cut(&s, 18.0, 17.0, 3.0);
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"references": from_block(5.0, 6.0)}}));
    cut(&s, 15.0, 16.0, 3.0);
}

/// #34880 review (bherbruck's part): the sheet B, 0.3 mm thick and set in by 0.4 mm, lies on the
/// plate A, so A's own top edges pass 0.5 mm from the points picked on B's, within the 0.65 mm in
/// which an edge without a name is found on A. A cylinder and a hole (Ø4, 3 mm down from B's top,
/// 9.6 mm from two of B's edges) cut A alone: 2.7 mm deep at (10, 10), 10.8π mm³, with B's edges by
/// name. Sent again with 11.6 mm, the references move them to (12, 12). Before, the edges were
/// taken from A: 3 mm deep at (9.6, 9.6), without a message.
#[test]
fn a_reference_edge_on_a_thin_sheet_is_not_taken_from_the_body_under_it() {
    let from_sheet = |d: f64| json!([{"edge": [0.4, 15, 10.3], "distance": d}, {"edge": [20, 0.4, 10.3], "distance": d}]);
    let kinds = [
        ("solid.cylinder", json!({"base": [10, 10, 10.3], "axis": [0, 0, -1], "radius": 2, "height": 3, "operation": "cut"})),
        ("solid.hole", json!({"position": [10, 10, 10.3], "direction": [0, 0, -1], "diameter": 4, "depth": 3})),
    ];
    for (id, mut params) in kinds {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 0.3, "corner": [0.4, 0.4, 10], "operation": "new", "body_name": "B"}));
        params["targets"] = json!(["A"]);
        params["name"] = json!("F");
        params["references"] = from_sheet(9.6);
        run(&mut s, id, params);
        let cut = |s: &Session, at: f64| {
            let (a, b) = (volume_of(s, "A"), volume_of(s, "B"));
            assert!((a - (20_000.0 - 2.7 * PI * 4.0)).abs() < 1e-6, "{id}: A is cut 2.7 mm deep: {a}");
            assert!((b - 360.0).abs() < 1e-6, "{id}: B is left whole: {b}");
            body_bored_at(s, "A", [at, at, 9.0], 2.0);
            assert_eq!(s.doc.find_feature("F").unwrap().edge_names, ["F2:+z|F2:-x", "F2:+z|F2:-y"], "{id}: the names of B's edges");
        };
        cut(&s, 10.0);
        run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"references": from_sheet(11.6)}}));
        cut(&s, 12.0);
    }
}

/// #34880 review: the edge of a pick beside an axis is that of the body it lies on, though the
/// cut body has another within reach of it. C is let into A's top, set in by 0.4 mm, their tops at
/// z = 10 alike. The cylinder cuts A, 9.6 mm from C's edge at x = 0.4 and 10 mm from the X axis:
/// about (10, 10). Taken from A's own edge at x = 0 it stood at x = 9.6.
#[test]
fn a_reference_edge_beside_an_axis_is_the_closer_bodys() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "corner": [0.4, 0.4, 5], "operation": "new", "body_name": "C"}));
    let references = json!([{"edge": [0.4, 15, 10], "distance": 9.6}, {"axis": "x", "distance": 10}]);
    let cylinder =
        json!({"base": [10, 10, 10], "axis": [0, 0, -1], "radius": 2, "height": 3, "operation": "cut", "targets": ["A"], "references": references});
    run(&mut s, "solid.cylinder", cylinder);
    body_bored_at(&s, "A", [10.0, 10.0, 9.0], 2.0);
    let c = volume_of(&s, "C");
    assert!((c - 6000.0).abs() < 1e-6, "C is left whole: {c}");
}

/// Target Bodies given as features (#34980) are the bodies the references are measured on too:
/// those the features make at each rebuild. A narrow plate A and a wide one B lie over each other
/// with one top. A hole and a cylinder 28 mm along x, placed by an offset from the origin or by a
/// distance from the Y axis, are off A's top and on B's; with `target_features` naming the feature
/// of B they are cut there and A stays whole, after the distance and the depth change, after B
/// grows and after saving and opening. Measured on every body they are refused, as off A's face.
#[test]
fn references_are_measured_on_the_bodies_the_target_features_make() {
    let whole = |s: &Session, body: &str, want: f64| {
        let v = volume_of(s, body);
        assert!((v - want).abs() < 1e-6 * want, "{body}: {v}, by hand {want}");
    };
    let features: [(&str, fn(Value) -> Value); 2] = [
        ("solid.hole", |r| json!({"position": [10, 0, 10], "diameter": 4, "depth": 3, "name": "F", "target_features": ["WB"], "references": r})),
        (
            "solid.cylinder",
            |r| json!({"base": [10, 0, 10], "axis": [0, 0, -1], "radius": 2, "height": 3, "operation": "cut", "name": "F", "target_features": ["WB"], "references": r}),
        ),
    ];
    for (command, params) in features {
        for by_axis in [false, true] {
            let references = if by_axis {
                json!([{"axis": "y", "distance": "at"}, {"axis": "x", "distance": 0}])
            } else {
                json!([{"origin": true, "offset": ["at", 0]}])
            };
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "wide", "expression": "80 mm"}));
            run(&mut s, "parameters.add", json!({"name": "at", "expression": "28 mm"}));
            run(
                &mut s,
                "solid.box",
                json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "operation": "new", "body_name": "A", "name": "WA"}),
            );
            run(
                &mut s,
                "solid.box",
                json!({"length": "wide", "width": 40, "height": 10, "corner": [-20, -20, 0], "operation": "new", "body_name": "B", "name": "WB"}),
            );
            run(&mut s, command, params(references));
            let check = |s: &Session, x: f64, wide: f64, deep: f64, when: &str| {
                let f = s.doc.find_feature("F").unwrap();
                assert!(s.model.result(f.id).is_some_and(|r| r.error.is_none()), "{command} {when}: {:?}", s.model.result(f.id).map(|r| &r.error));
                assert!(
                    f.participants.is_empty() && f.participant_features.len() == 1,
                    "{command} {when}: {:?} {:?}",
                    f.participants,
                    f.participant_features
                );
                body_bored_at(s, "B", [x, 0.0, 9.0], 2.0);
                whole(s, "A", 16000.0);
                whole(s, "B", wide * 400.0 - 4.0 * deep * PI);
            };
            check(&s, 28.0, 80.0, 3.0, "made");
            run(&mut s, "parameters.change", json!({"name": "at", "expression": "33 mm"}));
            check(&s, 33.0, 80.0, 3.0, "moved");
            let depth = if command == "solid.hole" { "depth" } else { "height" };
            run(&mut s, "timeline.edit", json!({"feature": "F", "set": {depth: 4}}));
            check(&s, 33.0, 80.0, 4.0, "edited");
            run(&mut s, "parameters.change", json!({"name": "wide", "expression": "90 mm"}));
            check(&s, 33.0, 90.0, 4.0, "rebuilt");
            let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            opened.refresh();
            check(&opened, 33.0, 90.0, 4.0, "opened");
        }
    }
}

/// #34880 review: a feature on an axis leaves it on the side it was picked on when its distance is
/// raised from 0. The plate reaches from (-20, -20) to (30, 20); the feature stands `gap` from the Y
/// axis and 7 mm from the X axis. Picked at (10, 8) with `gap` = 0 it is bored at (0, 7), and `gap`
/// = 12 mm takes it to (12, 7), where it is also made with 12 from the start; picked at (-10, 8) it
/// goes to (-12, 7). A pick on the axis itself has no side and takes the positive one, and one made
/// 5 mm off keeps its side through 0. So for a hole, a cylinder and a cone, on the top and the
/// underside, after the design is saved and opened, after an edit that sends the place on the axis
/// back, and for a pattern's copy once a Move turned the plate a quarter. Before, those at 0 all
/// went to the positive side, and in the first version of this PR to the negative one on a top.
#[test]
fn a_feature_on_an_axis_leaves_it_on_the_side_it_was_picked() {
    let kinds = |[x, y, z]: [f64; 3], down: f64| {
        [
            ("solid.hole", json!({"position": [x, y, z], "direction": [0, 0, down], "diameter": 4, "depth": 4})),
            ("solid.cylinder", json!({"base": [x, y, z], "axis": [0, 0, down], "radius": 2, "height": 4, "operation": "cut"})),
            ("solid.cone", json!({"base": [x, y, z], "axis": [0, 0, down], "radius": 2, "top_radius": 1.9, "height": 4, "operation": "cut"})),
        ]
    };
    let gap = |s: &mut Session, mm: f64| {
        run(s, "parameters.change", json!({"name": "gap", "expression": format!("{mm} mm")}));
    };
    for (z, down) in [(10.0, -1.0), (0.0, 1.0)] {
        for (x, first, want) in
            [(10.0, 0.0_f64, 12.0), (10.0, 12.0, 12.0), (-10.0, 0.0, -12.0), (0.0, 0.0, 12.0), (-5.0, 5.0, -12.0), (5.0, 5.0, 12.0)]
        {
            for (command, mut params) in kinds([x, 8.0, z], down) {
                let case = format!("{command} picked at x = {x}, z = {z}, gap {first} mm");
                println!("{case}");
                let mut s = Session::default();
                run(&mut s, "parameters.add", json!({"name": "gap", "expression": format!("{first} mm")}));
                run(
                    &mut s,
                    "solid.box",
                    json!({"length": 50, "width": 40, "height": 10, "corner": [-20, -20, 0], "operation": "new", "body_name": "A"}),
                );
                let references = json!([{"axis": "y", "distance": "gap"}, {"axis": "x", "distance": 7}]);
                params["references"] = references.clone();
                params["name"] = json!("F");
                run(&mut s, command, params.clone());
                let mid = z + down;
                body_bored_at(&s, "A", [first.copysign(want), 7.0, mid], 2.0);
                gap(&mut s, 0.0);
                body_bored_at(&s, "A", [0.0, 7.0, mid], 2.0);
                let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                gap(&mut s, 12.0);
                body_bored_at(&s, "A", [want, 7.0, mid], 2.0);
                gap(&mut s, 0.0);
                // The window sends back the place it shows, which is on the axis.
                params[if command == "solid.hole" { "position" } else { "base" }] = json!([0, 7, z]);
                run(&mut s, "timeline.redefine", json!({"feature": "F", "command": command, "params": params}));
                gap(&mut s, 12.0);
                body_bored_at(&s, "A", [want, 7.0, mid], 2.0);
                // A quarter about Z takes (x, 7) to (-7, x); the copy lies 8 mm further along X.
                run(&mut s, "solid.move", json!({"bodies": ["A"], "axis": [0, 0, 1], "angle": 90}));
                run(&mut s, "solid.pattern.rectangular", json!({"features": ["F"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 8}));
                for at in [-7.0, 1.0] {
                    body_bored_at(&s, "A", [at, want, mid], 2.0);
                }
            }
        }
    }
}

/// #34880 review: the same for whatever else takes references, each as 0.70.0 builds it on
/// [`block_on_plate`]: a hole and a cone that cut A from B's edges, a cylinder on B joined to A,
/// upwards (a lump of A's own) and down through A, and a cylinder that names no body where B is
/// another component's. A changes by the closed-form volume, B stays whole, and a new size is
/// taken at the same place. Before, each was refused, its edges looked for on A alone.
#[test]
fn whatever_is_placed_from_a_body_it_leaves_alone_builds_as_in_0_70() {
    // the cone's 7 mm in A, from radius `r` at its top down to 1 mm
    let frustum = |r: f64| 7.0 * PI / 3.0 * (r * r + r + 1.0);
    let parts = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
        run(&mut s, "component.create", json!({"name": "P"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [10, 10, 10], "operation": "new", "body_name": "B"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        s
    };
    let kinds: [(&str, Session, &str, Value, f64, Value, f64); 5] = [
        (
            "a hole",
            block_on_plate(),
            "solid.hole",
            json!({"position": [20, 20, 15], "direction": [0, 0, -1], "depth": 12, "diameter": 4, "targets": ["A"]}),
            -28.0 * PI,
            json!({"diameter": 6}),
            -63.0 * PI,
        ),
        (
            "a cone",
            block_on_plate(),
            "solid.cone",
            json!({"base": [20, 20, 15], "axis": [0, 0, -1], "radius": 3, "top_radius": 1, "height": 12, "operation": "cut", "targets": ["A"]}),
            -frustum(3.0 - 2.0 * 5.0 / 12.0),
            json!({"radius": 4}),
            -frustum(4.0 - 3.0 * 5.0 / 12.0),
        ),
        (
            "a cylinder joined upwards",
            block_on_plate(),
            "solid.cylinder",
            json!({"base": [20, 20, 15], "axis": [0, 0, 1], "radius": 2, "height": 12, "operation": "join", "targets": ["A"]}),
            48.0 * PI,
            json!({"radius": 3}),
            108.0 * PI,
        ),
        (
            "a cylinder joined through the plate",
            block_on_plate(),
            "solid.cylinder",
            json!({"base": [20, 20, 15], "axis": [0, 0, -1], "radius": 2, "height": 20, "operation": "join", "targets": ["A"]}),
            40.0 * PI,
            json!({"radius": 3}),
            90.0 * PI,
        ),
        (
            "a cylinder that names no body, B in another component",
            parts(),
            "solid.cylinder",
            json!({"base": [20, 20, 15], "axis": [0, 0, -1], "radius": 2, "height": 12, "operation": "cut"}),
            -28.0 * PI,
            json!({"radius": 3}),
            -63.0 * PI,
        ),
    ];
    for (what, mut s, command, mut params, change, set, changed) in kinds {
        params["name"] = json!("F");
        params["references"] = from_block(8.0, 7.0);
        let as_asked = |s: &Session, change: f64| {
            let (a, b) = (volume_of(s, "A") - 20_000.0, volume_of(s, "B"));
            assert!((a - change).abs() < 1e-6, "{what}: A changes by {a}, not {change}");
            assert!((b - 2000.0).abs() < 1e-6, "{what}: B is left whole: {b}");
            let at = s.model.state().body("A").unwrap().body.classify_point(Vec3::new(18.0, 17.0, 6.0)).unwrap();
            assert_eq!(at == solidcraft_kernel::PointClass::Inside, change > 0.0, "{what}: about (18, 17)");
        };
        run(&mut s, command, params);
        as_asked(&s, change);
        run(&mut s, "timeline.edit", json!({"feature": "F", "set": set}));
        as_asked(&s, changed);
    }
}

/// #34880 review: a hole where two bodies meet, placed from the edges only the other one has. The
/// plates A (50 x 40 x 10, from the origin) and C (50 x 20 x 10, from (20, 5, 0)) have their tops
/// at z = 10; a hole that names A, picked at (35, 15, 10) where both are, 12 mm and 9 mm from C's
/// edges at x = 20 and y = 5, is drilled into A alone, about (32, 14). A pick on edges both
/// bodies have there still takes the body that is cut
/// (`a_hole_naming_its_body_measures_its_reference_circle_on_that_body`). And on a boss R of its
/// own on A's top, a cylinder that cuts down into A goes on the centre of R's rim, (20, 20), moved
/// by (1.5, -2.5) in the rim's frame seen along the cut, whose second axis is -Y: about
/// (21.5, 22.5), where 0.70.0 puts it. Before, both were refused.
#[test]
fn a_hole_and_a_rim_on_the_body_left_alone_where_two_bodies_meet() {
    let plate = json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "A"});
    let mut s = Session::default();
    run(&mut s, "solid.box", plate.clone());
    run(&mut s, "solid.box", json!({"length": 50, "width": 20, "height": 10, "corner": [20, 5, 0], "operation": "new", "body_name": "C"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [35, 15, 10], "direction": [0, 0, -1], "depth": 4, "diameter": 5, "targets": ["A"],
            "references": [{"edge": [20, 15, 10], "distance": 12}, {"edge": [45, 5, 10], "distance": 9}]}),
    );
    let (a, c) = (volume_of(&s, "A"), volume_of(&s, "C"));
    assert!((a - (20_000.0 - 25.0 * PI)).abs() < 1e-6 && (c - 10_000.0).abs() < 1e-6, "A {a}, C {c}");
    body_bored_at(&s, "A", [32.0, 14.0, 8.0], 2.5);

    let mut s = Session::default();
    run(&mut s, "solid.box", plate);
    run(&mut s, "solid.cylinder", json!({"base": [20, 20, 10], "axis": [0, 0, 1], "radius": 8, "height": 5, "operation": "new", "body_name": "R"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [21, 21, 15], "axis": [0, 0, -1], "radius": 2, "height": 12, "operation": "cut", "targets": ["A"], "name": "F",
            "references": [{"circle": [28, 20, 15], "offset": [1.5, -2.5]}]}),
    );
    for r in [2.0, 3.0] {
        run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"radius": r}}));
        let (a, boss) = (volume_of(&s, "A"), volume_of(&s, "R"));
        assert!((a - (20_000.0 - 7.0 * PI * r * r)).abs() < 1e-6 && (boss - 320.0 * PI).abs() < 1e-6, "A {a}, R {boss}");
        body_bored_at(&s, "A", [21.5, 22.5, 6.0], r);
    }
}

/// `references-on-a-body-left-alone-0.70.0.sc` was saved by SolidCraft 0.70.0 (#34880 review).
/// Four features in it cut a plate from the edges of a body standing on it, which they leave
/// alone: the cylinder F of `a_reference_edge_on_a_body_the_feature_leaves_alone_places_it`, the
/// hole H (Ø4) in A2 likewise, the cylinder C in A4 on the rim of the boss R4, and the cone K in
/// A5 (Ø6 to Ø2 over 12 mm). The cylinder P stands on A3 by A3's own edges, and an edit gave its
/// base the formula `["bx", "15", "10"]`. Opened now, all come out as saved with nothing said,
/// also worked out from scratch, and each takes a new size where it is. Before, the four plates
/// came out without their cuts, and P refused every edit.
#[test]
fn references_saved_by_0_70_on_a_body_left_alone_open_as_they_were() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/references-on-a-body-left-alone-0.70.0.sc");
    let mut s = Session::default();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    let opened = run(&mut s, "doc.open", json!({"path": path}));
    assert!(opened.get("note").is_none(), "{opened}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    // the cone's 7 mm in A5, from radius `r` at its top down to 1 mm
    let frustum = |r: f64| 7.0 * PI / 3.0 * (r * r + r + 1.0);
    let volumes = |s: &Session, cut: f64, cone: f64, pin: f64| {
        let want = [
            ("A", 20_000.0 - cut),
            ("B", 2000.0),
            ("A2", 20_000.0 - cut),
            ("B2", 2000.0),
            ("A3", 20_000.0 + pin),
            ("A4", 20_000.0 - cut),
            ("R4", 320.0 * PI),
            ("A5", 20_000.0 - cone),
            ("B5", 2000.0),
        ];
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        for (body, want) in want {
            let got = volume_of(s, body);
            assert!((got - want).abs() < 1e-6, "{body}: {got}, not {want}");
        }
    };
    volumes(&s, 28.0 * PI, frustum(3.0 - 2.0 * 5.0 / 12.0), 20.0 * PI);
    run(&mut s, "timeline.compute_all", json!({}));
    volumes(&s, 28.0 * PI, frustum(3.0 - 2.0 * 5.0 / 12.0), 20.0 * PI);
    for (feature, set) in [
        ("F", json!({"radius": 3})),
        ("H", json!({"diameter": 6})),
        ("C", json!({"radius": 3})),
        ("K", json!({"radius": 4})),
        ("P", json!({"radius": 3})),
    ] {
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": set}));
    }
    volumes(&s, 63.0 * PI, frustum(4.0 - 3.0 * 5.0 / 12.0), 45.0 * PI);
}

/// #34880 review: a cylinder's or a cone's base may hold a formula beside reference edges, as
/// `timeline.edit` stores it in 0.70.0. On the plate, C stands 12 mm and 9 mm from the left and
/// the front edge of the top; its base set to `["bx", 15, 10]` leaves it at (12, 9), and it still
/// takes a new radius and new distances. Only an edit that puts the origin or an axis beside such
/// a base is refused, as making one is, and it leaves C as it was. Before, every edit of C was
/// refused once its base held a formula, the new radius too.
#[test]
fn a_cylinder_whose_base_holds_a_formula_beside_edges_can_be_edited() {
    let from = |x: f64, y: f64| json!([{"edge": [0, 20, 10], "distance": x}, {"edge": [25, 0, 10], "distance": y}]);
    // the cone narrows to 1 mm over its 5 mm
    let cone = |r: f64| 5.0 * PI / 3.0 * (r * r + r + 1.0);
    let pin = |r: f64| 5.0 * PI * r * r;
    for (command, volume) in [("solid.cylinder", &pin as &dyn Fn(f64) -> f64), ("solid.cone", &cone)] {
        let mut s = plate();
        run(&mut s, "parameters.add", json!({"name": "bx", "expression": "15 mm"}));
        let mut params = json!({"name": "C", "base": [10, 8, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": from(12.0, 9.0)});
        if command == "solid.cone" {
            params["top_radius"] = json!(1);
        }
        run(&mut s, command, params);
        let stands = |s: &Session, [x, y]: [f64; 2], r: f64| {
            let body = &s.model.state().bodies[0].body.clone();
            let got = solidcraft_kernel::measure(body).unwrap().volume - 20_000.0;
            assert!((got - volume(r)).abs() < 1e-6, "{command}: {got}, not {}", volume(r));
            let inside = |dx: f64| body.classify_point(Vec3::new(x + dx, y, 10.0 + 1e-3)).unwrap() == solidcraft_kernel::PointClass::Inside;
            assert!(inside(0.95 * r) && inside(-0.95 * r) && !inside(1.05 * r) && !inside(-1.05 * r), "{command} about ({x}, {y})");
        };
        stands(&s, [12.0, 9.0], 2.0);
        run(&mut s, "timeline.edit", json!({"feature": "C", "set": {"base": ["bx", 15, 10]}}));
        stands(&s, [12.0, 9.0], 2.0);
        run(&mut s, "timeline.edit", json!({"feature": "C", "set": {"radius": 3}}));
        stands(&s, [12.0, 9.0], 3.0);
        run(&mut s, "timeline.edit", json!({"feature": "C", "set": {"references": from(20.0, 11.0)}}));
        stands(&s, [20.0, 11.0], 3.0);
        // the stored form of the origin, 30 and 20 mm off, and of the X axis at 8 mm
        let origin = json!([{"edge": [0, 0, 0], "distance": "0", "circle": {"x": "30", "y": "20"}, "datum": "origin"}]);
        let axis = json!([{"edge": [0, 0, 0], "distance": "8", "datum": "x"}]);
        for references in [origin, axis] {
            let refused = s.execute("timeline.edit", &json!({"feature": "C", "set": {"references": references}}));
            let err = refused.expect_err("a datum beside a base of formulas is refused").to_string();
            assert!(err.contains("given as numbers, not length expressions"), "{err}");
            stands(&s, [20.0, 11.0], 3.0);
        }
    }
}

/// #34880 review: a reference to the origin or an axis is saved without an `edge`, so a version
/// from before them can't take the origin's point for a picked edge: its reader, which needs the
/// `edge` (`Before`, the 0.70.0 fields), refuses the reference, and with it the whole feature,
/// which it keeps as it is in the file. Opened by 0.70.0 with the `edge` written, the hole was
/// built from the edge that runs through the origin. Read here, with the point an earlier build of
/// this change wrote or without it, the reference is the same; an edge still needs its point.
#[test]
fn an_older_version_never_reads_a_datum_reference_as_an_edge() {
    #[derive(Debug, serde::Deserialize)]
    struct Before {
        edge: solidcraft_doc::Position,
        distance: solidcraft_doc::Expr,
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    for references in [json!([{"origin": true, "offset": [25, 20]}]), json!([{"edge": [50, 20, 10], "distance": 25}, {"axis": "x", "distance": 20}])]
    {
        run(&mut s, "solid.hole", json!({"name": "H", "position": [10, 10, 10], "diameter": 5, "depth": 4, "references": references}));
        let (_, stored) = hole(&s);
        let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let written = saved["features"].as_array().unwrap().last().unwrap()["references"].clone();
        let datum = written.as_array().unwrap().last().unwrap().clone();
        assert!(datum.get("edge").is_none() && datum["datum"].is_string(), "{datum}");
        let before = serde_json::from_value::<Before>(datum.clone()).unwrap_err().to_string();
        assert!(before.contains("missing field `edge`"), "{before}");
        // a picked edge beside it is saved, and read by an older version, with its point as before
        if let [edge, _] = written.as_array().unwrap().as_slice() {
            let edge: Before = serde_json::from_value(edge.clone()).unwrap();
            assert!(edge.edge.0 == Vec3::new(50.0, 20.0, 10.0) && edge.distance.as_str() == "25", "{edge:?}");
        }
        let again: Vec<solidcraft_doc::HoleReference> = serde_json::from_value(written).unwrap();
        assert_eq!(again, stored);
        let mut pointed = datum;
        pointed["edge"] = json!([0.0, 0.0, 0.0]);
        assert_eq!(&serde_json::from_value::<solidcraft_doc::HoleReference>(pointed).unwrap(), stored.last().unwrap());
        run(&mut s, "edit.undo", json!({}));
    }
    let bare = serde_json::from_value::<solidcraft_doc::HoleReference>(json!({"distance": "5"})).unwrap_err().to_string();
    assert!(bare.contains("missing field `edge`"), "{bare}");
}

/// #34880 review: a hole started in the air over a plate whose component is moved, placed from
/// the origin or from an edge of the plate and the X axis, is drilled where the plate is shown.
/// The plate (50 x 40 x 10) stands 100 mm along +x: a start at (110, 8, 20) goes onto its top and
/// to (125, 20), its own (25, 20), by an origin offset of (125, 20) or by 25 mm from its left edge
/// and 20 mm from the axis. Turned a quarter about the origin instead, its (25, 20) is shown at
/// (-20, 25). The start was looked for where the plate is modelled, and the hole was refused.
#[test]
fn a_hole_from_the_air_over_a_moved_component_is_placed_from_its_references() {
    let origin = |x: f64, y: f64| json!([{"origin": true, "offset": [x, y]}]);
    let edge = json!([{"edge": [100, 20, 10], "distance": 25}, {"axis": "x", "distance": 20}]);
    let across = json!({"translate": [100, 0, 0]});
    let turned = json!({"axis": [0, 0, 1], "angle": "90 deg"});
    for (moved, start, references) in
        [(&across, [110, 8, 20], origin(125.0, 20.0)), (&across, [110, 8, 20], edge), (&turned, [-8, 10, 20], origin(-20.0, 25.0))]
    {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "body_name": "Plate"}));
        let occurrence = s.doc.occurrences[0].id;
        let mut place = moved.clone();
        place["occurrence"] = json!(occurrence);
        run(&mut s, "occurrence.move", place);
        run(&mut s, "component.activate", json!({"component": 0}));
        run(
            &mut s,
            "solid.hole",
            json!({"name": "H", "position": start, "direction": [0, 0, -1], "depth": 4, "diameter": 5, "participants": ["Plate"], "references": references}),
        );
        let named = |s: &Session| s.doc.features.last().unwrap().edge_names.iter().filter(|n| !n.is_empty()).count();
        let edges = usize::from(references[0]["edge"].is_array());
        assert_eq!(named(&s), edges, "a reference edge is named on the plate");
        bore_at(&s, 25.0, 20.0, 10.0);
        // a new size keeps its place; the references stored again find the same edge
        run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"depth": 5}}));
        bore_at(&s, 25.0, 20.0, 10.0);
        let (_, stored) = hole(&s);
        run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"references": stored}}));
        assert_eq!(named(&s), edges, "the edge is named again after an edit");
        bore_at(&s, 25.0, 20.0, 10.0);
    }
}

/// A new body in a component moved by 100 mm, placed by position and by two edges: the marker of its
/// pattern's copy is where the copy stands, moved once with the component.
#[test]
fn a_new_body_in_a_placed_component_shows_its_markers_where_the_copies_stand() {
    let mut wrong = Vec::new();
    for refs in [None, Some(json!([{"edge": [50, 20, 10], "distance": 25}, {"edge": [25, 0, 10], "distance": 20}]))] {
        for layout in [json!({"count1": 2, "spacing1": 8}), json!({"count1": 2, "distance1": "count_total", "extent1": 12})] {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "P", "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
            let mut source =
                json!({"base": [25, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "new_body", "name": "C", "body_name": "Peg"});
            if let Some(refs) = &refs {
                source["references"] = refs.clone();
            }
            run(&mut s, "solid.cylinder", source);
            let occurrence = s.doc.occurrences[0].id;
            run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let mut pattern = json!({"features": ["C"], "dir1": [1, 0, 0], "name": "Pat"});
            for (key, value) in layout.as_object().unwrap() {
                pattern[key] = value.clone();
            }
            let middle = Vec3::new(133.0, 20.0, 12.5);
            let markers = s.pattern_markers("solid.pattern.rectangular", &pattern).expect("markers");
            run(&mut s, "solid.pattern.rectangular", pattern);
            let stands = |b: &solidcraft_doc::ModelBody| {
                let bounds = solidcraft_kernel::measure(&b.body).unwrap().bbox;
                ((bounds.min + bounds.max) * 0.5 - middle).len() < 1e-6
            };
            assert!(s.world_state().unwrap().bodies.iter().any(stands), "refs {} {layout}: no copy at {middle:?}", refs.is_some());
            if !markers.iter().any(|m| m.positions.iter().any(|p| (*p - middle).len() < 1e-6)) {
                wrong.push(format!("refs {} {layout}", refs.is_some()));
            }
        }
    }
    assert!(wrong.is_empty(), "no marker at (133, 20, 12.5): {wrong:?}");
}
