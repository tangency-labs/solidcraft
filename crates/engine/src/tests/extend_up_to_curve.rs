use super::*;

/// The 20 x 20 sheet `Sheet` on XY from the origin, and the parameter `L`, 27 mm.
fn sheet(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "L", "expression": "27 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
}

/// A 3D sketch `Curve` with the line `L` out along x, `z` up, past both sides of the sheet.
fn line_at_l(s: &mut Session, z: f64) {
    run(s, "sketch.create3d", json!({"name": "Curve"}));
    run(s, "sketch.line3d", json!({"points": [["L", -5, z], ["L", 25, z]]}));
    run(s, "sketch.finish", json!({}));
}

fn area(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area
}

fn is(s: &Session, want: f64, what: &str) {
    let got = area(s, "Sheet");
    assert!((got - want).abs() < 1e-6, "{what}: {got}, not {want}");
}

fn extend(more: Value) -> Value {
    let mut p = json!({"body": "Sheet", "edges": [[20, 10, 0]], "up_to": {"sketch": "Curve"}});
    for (k, v) in more.as_object().unwrap() {
        p[k.as_str()] = v.clone();
    }
    p
}

/// The new edge follows the curve: x = L, 27 (540), then 35 (700), then 24 (480), through Undo and Redo, and
/// saved and opened. Moved back across the sheet, to x = 15, the extension fails and says why, and it comes
/// back with the curve.
#[test]
fn an_extension_up_to_a_curve_follows_it() {
    for mode in ["natural", "tangent", "curvature"] {
        let mut s = Session::default();
        sheet(&mut s);
        line_at_l(&mut s, 0.0);
        let made = run(&mut s, "surface.extend", extend(json!({"mode": mode})));
        let id = made["feature"].as_u64().unwrap();
        assert!(made["warning"].is_null(), "{mode}: {made}");
        is(&s, 540.0, mode);
        for (l, want) in [("35 mm", 700.0), ("24 mm", 480.0)] {
            run(&mut s, "parameters.change", json!({"name": "L", "expression": l}));
            is(&s, want, l);
        }
        run(&mut s, "edit.undo", json!({}));
        is(&s, 700.0, "undone");
        run(&mut s, "edit.redo", json!({}));
        is(&s, 480.0, "redone");
        let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        is(&opened, 480.0, "opened");
        run(&mut opened, "parameters.change", json!({"name": "L", "expression": "30 mm"}));
        is(&opened, 600.0, "opened and changed");
        // A change that breaks a feature is kept or refused as any other is; either way it says why and the
        // sheet is not cut.
        match s.execute("parameters.change", &json!({"name": "L", "expression": "15 mm"})) {
            Ok(_) => {
                let said = s.model.result(id).unwrap().error.clone().unwrap_or_default();
                assert!(said.contains("crosses the sheet itself"), "{mode}: {said:?}, {}", area(&s, "Sheet"));
                run(&mut s, "parameters.change", json!({"name": "L", "expression": "27 mm"}));
                is(&s, 540.0, "back past the edge");
            }
            Err(e) => {
                assert!(e.to_string().contains("crosses the sheet itself"), "{mode}: {e}");
                is(&s, 480.0, "refused, so as it was");
            }
        }
    }
}

/// A curve 3 mm above the sheet's plane: the sheet stays flat, 540, and the feature warns of the 3 mm.
#[test]
fn a_curve_off_the_extension_is_said_with_its_gap() {
    let mut s = Session::default();
    sheet(&mut s);
    line_at_l(&mut s, 3.0);
    let made = run(&mut s, "surface.extend", extend(json!({})));
    let said = made["warning"].as_str().unwrap_or_default();
    assert!(said.contains("does not lie on the extended surface") && said.contains("up to 3 mm"), "{made}");
    assert!(said.contains("] in the sheet's own frame"), "{made}");
    is(&s, 540.0, "flat");
}

/// Planar curves of a sketch: the line named, or both pieces of a corner line with none named (the edge goes to
/// x = 25 at y = 0, to 30 at y = 10, and back to 25 at y = 20: 20 · 27.5 = 550); construction geometry is
/// left out. A curve the sketch does not have, an Angle extension and an unknown key are refused.
#[test]
fn planar_curves_of_a_sketch_are_picked_by_id() {
    let mut s = Session::default();
    sheet(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
    run(&mut s, "sketch.line", json!({"points": [[25, 0], [30, 10], [25, 20]], "ids": ["low", "high"]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.features.len();
    for (more, says) in [
        (json!({"up_to": {"sketch": "Curve", "curves": ["none"]}}), "curve `none`"),
        (json!({"up_to": {"sketch": "Curve", "curves": "low"}}), "must list curve ids"),
        (json!({"up_to": {"sketch": "Curve", "curves": []}}), "names no curve"),
        (json!({"up_to": {"sketch": "Curve", "point": [1, 2, 3]}}), "not `point`"),
        (json!({"mode": "law"}), "not supported yet"),
    ] {
        let e = s.execute("surface.extend", &extend(more.clone())).unwrap_err().to_string();
        assert!(e.contains(says), "{more}: {e}");
    }
    assert_eq!(s.doc.features.len(), before);
    run(&mut s, "surface.extend", extend(json!({})));
    is(&s, 550.0, "both pieces");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "surface.extend", extend(json!({"up_to": {"sketch": "Curve", "curves": ["high", "low"]}})));
    is(&s, 550.0, "named, the other way round");
}

/// The curves named follow what is drawn on them. The corner of 550 above rounded by 10, the round joins the
/// list: it takes 10² (tan φ − φ) from the corner, φ = atan ½ half the turn there, 3.635. One line broken in two
/// is listed by both pieces: the same edge. Undo gives each back.
#[test]
fn curves_named_follow_a_fillet_and_a_break_of_them() {
    let mut s = Session::default();
    sheet(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
    run(&mut s, "sketch.line", json!({"points": [[25, 0], [30, 10], [25, 20]], "ids": ["low", "high"]}));
    run(&mut s, "sketch.finish", json!({}));
    let made = run(&mut s, "surface.extend", extend(json!({"up_to": {"sketch": "Curve", "curves": ["low", "high"]}})));
    let id = made["feature"].as_u64().unwrap();
    let as_it_should = |s: &Session, want: f64, what: &str| {
        let r = s.model.result(id).unwrap();
        assert!(r.error.is_none() && r.warning.is_none(), "{what}: {:?} {:?}", r.error, r.warning);
        let got = area(s, "Sheet");
        assert!((got - want).abs() < 0.3, "{what}: {got}, not {want}"); // (measured on meshes)
    };
    as_it_should(&s, 550.0, "as drawn");
    let rounded = 550.0 - 100.0 * (0.5 - cad_geom::det::atan(0.5f64));
    for (command, params) in
        [("sketch.fillet", json!({"a": "low", "b": "high", "radius": 10})), ("sketch.break", json!({"curve": "low", "points": [[26.25, 2.5]]}))]
    {
        run(&mut s, "sketch.edit", json!({"sketch": "Curve"}));
        run(&mut s, command, params);
        run(&mut s, "sketch.finish", json!({}));
        as_it_should(&s, rounded, command);
    }
    run(&mut s, "edit.undo", json!({}));
    as_it_should(&s, rounded, "the break undone");
    run(&mut s, "edit.undo", json!({}));
    as_it_should(&s, 550.0, "the fillet undone");
}

/// The curves the extension `id` is saved with, `None` for all of its sketch's.
fn named(doc: &solidcraft_doc::Document, id: u64) -> Option<Vec<String>> {
    match &doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::SurfaceExtend { up_to: Some(solidcraft_doc::ExtendTo::Curves(c)), .. } => c.curves.clone(),
        kind => panic!("no extension up to curves: {kind:?}"),
    }
}

/// The sheet and a sketch `Curve` with the spline `s1`, straight along x = 30 from y = -5 to 25, and the line
/// `other` from (24, -5) to (34, 25), which crosses it at y = 13: the sheet up to `s1` is 30 · 20 = 600, and up to
/// `other`, x = 29 half way along, 29 · 20 = 580.
fn spline_and_line(s: &mut Session) {
    sheet(s);
    run(s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
    let made = run(s, "sketch.spline.fit_point", json!({"points": [[30, -5], [30, 5], [30, 15], [30, 25]]}));
    assert_eq!(made["curves"], json!(["s1"]));
    run(s, "sketch.line", json!({"points": [[24, -5], [34, 25]], "ids": ["other"]}));
    run(s, "sketch.finish", json!({}));
}

/// One stroke of Trim takes both parts of the only curve named ([`spline_and_line`]), below and above the line
/// that crosses it. The extension doesn't go to that line, 580, in its place: it fails and says that its curves
/// are gone, also saved and opened, and with all of the sketch's curves asked for it goes there. Undo gives the
/// curve and its 600 back.
#[test]
fn an_extension_whose_curves_are_all_trimmed_away_takes_no_other() {
    let mut s = Session::default();
    spline_and_line(&mut s);
    let made = run(&mut s, "surface.extend", extend(json!({"up_to": {"sketch": "Curve", "curves": ["s1"]}})));
    let id = made["feature"].as_u64().unwrap();
    is(&s, 600.0, "up to the spline");
    // Across the spline at y = 0, then round the line's upper end, and across the spline at y = 20.
    let stroke = json!({"sketch": "Curve", "points": [[29, 0], [35, 0], [35, 30], [29, 30], [29, 20], [31, 20]]});
    let trimmed = run(&mut s, "sketch.trim.path", stroke);
    assert_eq!(trimmed["trimmed"].as_array().map(Vec::len), Some(2), "{trimmed}");
    let gone = |s: &Session, what: &str| {
        assert_eq!(named(&s.doc, id), Some(Vec::new()), "{what}: named, and none left");
        let said = s.model.result(id).unwrap().error.clone().unwrap_or_default();
        assert!(said.contains("the curves of sketch `Curve` it extended up to are gone"), "{what}: {said:?}");
        let got = area(s, "Sheet");
        assert!((got - 400.0).abs() < 1e-6, "{what}: not extended, not {got}");
    };
    gone(&s, "trimmed");
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    gone(&opened, "opened");
    run(&mut opened, "timeline.redefine", json!({"feature": id, "command": "surface.extend", "params": extend(json!({}))}));
    assert_eq!(named(&opened.doc, id), None, "all of the sketch's");
    is(&opened, 580.0, "up to the line, asked for");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(named(&s.doc, id), Some(vec!["s1".to_string()]));
    assert!(s.model.result(id).unwrap().error.is_none(), "undone");
    is(&s, 600.0, "undone");
}

/// The named curve deleted from the sketch ([`spline_and_line`]) stays named: the extension fails by its name,
/// and doesn't go to the line that is left. Undo gives it back.
#[test]
fn an_extension_whose_curve_is_deleted_takes_no_other() {
    let mut s = Session::default();
    spline_and_line(&mut s);
    let made = run(&mut s, "surface.extend", extend(json!({"up_to": {"sketch": "Curve", "curves": ["s1"]}})));
    let id = made["feature"].as_u64().unwrap();
    run(&mut s, "sketch.delete", json!({"sketch": "Curve", "entities": ["s1"]}));
    assert_eq!(named(&s.doc, id), Some(vec!["s1".to_string()]));
    let said = s.model.result(id).unwrap().error.clone().unwrap_or_default();
    assert!(said.contains("curve `s1` in sketch `Curve`"), "{said:?}");
    is(&s, 400.0, "not extended");
    run(&mut s, "edit.undo", json!({}));
    is(&s, 600.0, "undone");
}

/// A design saved with no list of curves goes up to all of the sketch's, as it did, and is saved without one.
#[test]
fn an_extension_saved_with_no_list_of_curves_goes_up_to_all() {
    let mut s = Session::default();
    sheet(&mut s);
    line_at_l(&mut s, 0.0);
    let id = run(&mut s, "surface.extend", extend(json!({})))["feature"].as_u64().unwrap();
    let curve = s.doc.features.iter().find(|f| f.name == "Curve").unwrap().id;
    let saved = serde_json::to_value(&s.doc.feature(id).unwrap().kind).unwrap();
    assert_eq!(saved["up_to"], json!({"curves": {"sketch": curve}}));
    let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(named(&opened.doc, id), None);
    is(&opened, 540.0, "opened");
}

/// `{origin, normal}` is a plane whatever else it holds, a sketch's name too, as before a curve could be given.
#[test]
fn a_plane_with_a_sketch_beside_it_is_still_a_plane() {
    let mut s = Session::default();
    sheet(&mut s);
    line_at_l(&mut s, 0.0);
    let plane = json!({"origin": [24, 0, 0], "normal": [1, 0, 0], "sketch": "Curve"});
    run(&mut s, "surface.extend", extend(json!({"up_to": plane})));
    is(&s, 480.0, "up to the plane x = 24, not the line x = 27");
}

/// How the seam of [`sheets_up_to_one_curve_stitch`] is given.
#[derive(Clone, Copy, Debug)]
enum Seam {
    Line,
    Arc,
    Spline,
    /// The spline again, as the curve where a floor and a wall drawn through it meet.
    Intersection,
}

/// Draws `seam` in the open sketch, from y = 0 to y = 20 beyond the sheet's edge x = 20, and gives the id
/// of its curve and its middle point. The arc is of radius 30 about (0, 10).
fn draw(s: &mut Session, seam: Seam) -> (&'static str, [f64; 2]) {
    match seam {
        Seam::Line => {
            run(s, "sketch.line", json!({"points": [[25, 0], [30, 20]], "ids": ["l1"]}));
            ("l1", [27.5, 10.0])
        }
        Seam::Arc => {
            let sweep = 2.0 * cad_geom::det::asin(1.0f64 / 3.0).to_degrees();
            run(s, "sketch.arc.center_point", json!({"center": [0, 10], "start": [800f64.sqrt(), 0], "sweep": sweep}));
            ("a1", [30.0, 10.0])
        }
        Seam::Spline | Seam::Intersection => {
            run(s, "sketch.spline.fit_point", json!({"points": [[26, 0], [29, 8], [27, 14], [31, 20]]}));
            ("s1", [29.0, 8.0])
        }
    }
}

/// A wall 5 high upright on `seam` from the height `z`, named `name`; the middle point of its foot.
fn wall(s: &mut Session, seam: Seam, z: f64, name: &str) -> [f64; 3] {
    let sketch = format!("{name} foot");
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": sketch}));
    let (id, [x, y]) = draw(s, seam);
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": sketch, "curves": [id], "distance": 5, "body_name": name}));
    [x, y, z]
}

/// What the option is for: the floor and a wall 5 above it, each extended up to the one curve they are to meet
/// on, then stitched with no tolerance given, are one sheet of two faces with no open edge along the curve.
/// Each open edge left is on a side the two had: x = 0, y = 0, y = 20 or the wall's top. For a straight seam, an
/// arc, a spline, and the curve an Intersection Curve gives.
#[test]
fn sheets_up_to_one_curve_stitch() {
    for seam in [Seam::Line, Seam::Arc, Seam::Spline, Seam::Intersection] {
        let mut s = Session::default();
        sheet(&mut s);
        let foot = wall(&mut s, seam, 5.0, "Wall");
        if let Seam::Intersection = seam {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wide"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": "Wide", "body_name": "Floor"}));
            wall(&mut s, seam, -2.0, "Tall");
            run(&mut s, "sketch.create3d", json!({"name": "Curve"}));
            run(&mut s, "sketch.intersection_curve", json!({"a": {"body": "Floor"}, "b": {"body": "Tall"}}));
        } else {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
            draw(&mut s, seam);
        }
        run(&mut s, "sketch.finish", json!({}));
        for up in [extend(json!({})), extend(json!({"body": "Wall", "edges": [foot]}))] {
            let made = run(&mut s, "surface.extend", up);
            assert!(made["warning"].is_null(), "{seam:?}: {made}");
        }
        run(&mut s, "surface.stitch", json!({"bodies": ["Sheet", "Wall"]}));
        let world = s.world_state().unwrap();
        assert!(world.body("Wall").is_none(), "{seam:?}: one body");
        let joined = &world.body("Sheet").unwrap().body;
        assert_eq!(joined.face_count(), 2, "{seam:?}");
        let r = joined.try_record().unwrap();
        for e in joined.edges(1e-3).unwrap().iter().filter(|e| r.edges[e.index].uses.len() == 1) {
            let p = e.mid;
            let side = p.x.abs() < 1e-3 || p.y.abs() < 1e-3 || (p.y - 20.0).abs() < 1e-3 || (p.z - 10.0).abs() < 1e-3;
            assert!(side, "{seam:?}: an open edge through {p}");
        }
    }
}

/// A sheet picked on the second placement of its part is refused, as it is up to a body, and nothing is
/// made; picked on the first it extends, 540 in both.
#[test]
fn a_sheet_on_a_second_placement_is_refused() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "component.activate", json!({"component": "Part"}));
    sheet(&mut s);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"occurrence": "Part:1", "translate": [0, 100, 0]}));
    line_at_l(&mut s, 0.0);
    let before = s.doc.features.len();
    let second = extend(json!({"body": "Sheet (Part:2)", "edges": [[20, 110, 0]]}));
    let e = s.execute("surface.extend", &second).unwrap_err().to_string();
    assert!(e.contains("only from the first placement"), "{e}");
    assert_eq!(s.doc.features.len(), before);
    run(&mut s, "surface.extend", extend(json!({})));
    is(&s, 540.0, "the first");
    let second = area(&s, "Sheet (Part:2)");
    assert!((second - 540.0).abs() < 1e-6, "the second is the same part: {second}");
}

/// The curve is read where it is shown. The sketch lies in the part `Tool`, moved 5 mm along x after the sheet
/// was extended up to it: 540, then 640, and the same opened.
#[test]
fn an_extension_follows_a_curve_in_a_moved_part() {
    let mut s = Session::default();
    sheet(&mut s);
    run(&mut s, "component.create", json!({"name": "Tool", "grounded": false}));
    line_at_l(&mut s, 0.0);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let curve = s.doc.features.iter().find(|f| f.name == "Curve").unwrap().id;
    run(&mut s, "surface.extend", extend(json!({"up_to": {"sketch": curve}})));
    is(&s, 540.0, "as made");
    run(&mut s, "occurrence.move", json!({"occurrence": "Tool:1", "space": "world", "translate": [5, 0, 0]}));
    is(&s, 640.0, "the part moved");
    let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    is(&opened, 640.0, "opened");
}

/// The other way about: the sheet lies in the part `Part`, moved after it was extended from the root up to the
/// curve there. Its edge stays the one picked and its new edge stays on the curve, x = 27: 540, then with the
/// sheet from x = -3 on 30 x 20 = 600, and from x = 2 on 25 x 20 = 500, and the same opened.
#[test]
fn an_extension_stays_up_to_the_curve_as_its_sheets_part_moves() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    sheet(&mut s);
    run(&mut s, "component.activate", json!({"component": "root"}));
    line_at_l(&mut s, 0.0);
    run(&mut s, "surface.extend", extend(json!({})));
    is(&s, 540.0, "as made");
    for (by, want) in [(-3, 600.0), (5, 500.0)] {
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [by, 0, 0]}));
        is(&s, want, "the part moved");
        let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        is(&opened, want, "opened");
    }
}

/// A face of a body is picked where it is shown, whatever else its target holds: a `sketch` beside the `body`
/// is not read. The box `Stop` is 5 long from x = 27 in its part, moved 5 mm along x: its near face shows at
/// x = 32, 640, where its far face is in the part (740 would be up to that one, shown at 37).
#[test]
fn a_face_of_a_moved_part_is_picked_where_it_shows_with_a_sketch_named_too() {
    for target in [json!({"body": "Stop", "point": [32, 10, 0]}), json!({"body": "Stop", "point": [32, 10, 0], "sketch": "S"})] {
        let mut s = Session::default();
        sheet(&mut s);
        run(&mut s, "component.create", json!({"name": "Tool", "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": [27, -5, -5], "length": 5, "width": 30, "height": 10, "body_name": "Stop"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Tool:1", "space": "world", "translate": [5, 0, 0]}));
        run(&mut s, "surface.extend", extend(json!({"up_to": target})));
        is(&s, 640.0, &target.to_string());
    }
}

/// `extend-up-to-curve-0.72.0.sc` was saved by SolidCraft 0.72.0: the sheet's edge x = 20 extended up to the
/// plane x = 27, 540, and a sketch `Curve` with a line on x = 31, before Extend took a curve. Opened and
/// rebuilt it is that 540 still, and its edge, now at x = 27, extends up to the line: 31 · 20 = 620.
#[test]
fn a_design_saved_by_0_72_0_extends_up_to_a_curve() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extend-up-to-curve-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    is(&s, 540.0, "opened");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "nothing came out differently: {said:?}");
    is(&s, 540.0, "rebuilt");
    run(&mut s, "surface.extend", extend(json!({"edges": [[27, 10, 0]]})));
    is(&s, 620.0, "up to the line");
}
