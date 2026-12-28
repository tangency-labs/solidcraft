//! `surface.edit_face`: control points of one spline face moved and kept as an offset field.
//! The field is made at the face's own degrees and knots, so the edited net is the old net with
//! each moved point displaced exactly: every expectation here is that sum, read off the nets.

use super::*;
use crate::Session;
use serde_json::json;

fn run(s: &mut Session, c: &str, p: Value) -> Value {
    s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("surface.edit_face", &p) {
        Ok(r) => panic!("surface.edit_face {p} was not refused: {r}"),
        Err(e) => e.to_string(),
    }
}

/// A control-point cubic through (0,0), (10,10), (20,-10), (30,0) in a sketch on `plane`.
fn cubic(s: &mut Session, plane: &str, name: &str) -> Value {
    run(s, "sketch.create", json!({"plane": plane, "name": name}));
    let r = run(s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}));
    run(s, "sketch.finish", json!({}));
    r["curves"][0].clone()
}

/// The panel: the cubic at z = 0, 10 and 20 lofted into one open sheet, `Panel`, whose net has
/// a point inside it each way (four points along the cubic, three sections across).
fn panel(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"}));
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    let a = cubic(s, "XY", "S0");
    let b = cubic(s, "Mid", "S1");
    let c = cubic(s, "Upper", "S2");
    run(
        s,
        "surface.loft",
        json!({"sections": [{"sketch": "S0", "curves": [a]}, {"sketch": "S1", "curves": [b]}, {"sketch": "S2", "curves": [c]}], "body_name": "Panel"}),
    );
}

/// A point on the panel: where the cubic starts, on the lowest section.
const ON_PANEL: [f64; 3] = [0.0, 0.0, 0.0];

/// The panel's net: its counts and its points, row i holding u index i, read with the loft's
/// sections along v. The loft's face has its sections along u, so the net read is turned over: it
/// is the same points either way.
fn net(s: &mut Session) -> ((usize, usize), Vec<Vec<[f64; 3]>>) {
    let r = run(s, "model.control_net", json!({"body": "Panel", "face": {"index": 0}}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    // the sections lie at z = 0, 10 and 20: along v, the first column is all at z = 0
    let along_v = rows.iter().all(|row| row.first().is_some_and(|p| p[2].abs() < 1e-9));
    let rows = if along_v {
        rows
    } else {
        let cols = rows.first().map_or(0, Vec::len);
        (0..cols).map(|j| rows.iter().map(|row| row[j]).collect()).collect()
    };
    ((rows.len(), rows.first().map_or(0, Vec::len)), rows)
}

fn moved(by: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    [p[0] + by[0], p[1] + by[1], p[2] + by[2]]
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9)
}

/// A loft of two control-point splines offset by 0.5 mm: nothing cuts the offset, so its face
/// is its surface's whole box and reads as untrimmed. One side of it is a fit to the offset that
/// lies 10^-8 off the surface's side, which is no trim.
#[test]
fn an_offset_of_a_loft_of_two_splines_is_not_trimmed() {
    let mut s = Session::default();
    let spline = |s: &mut Session, plane: &str, name: &str, points: Value| {
        run(s, "sketch.create", json!({"plane": plane, "name": name}));
        let r = run(s, "sketch.spline.control_point", json!({"points": points}));
        run(s, "sketch.finish", json!({}));
        r["curves"][0].clone()
    };
    let a = spline(&mut s, "XY", "S1", json!([[0, 0], [10, 7.76], [20, 2.06], [30, 0]]));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Up"}));
    let b = spline(&mut s, "Up", "S2", json!([[0, 1.78], [10, 8.87], [20, 5.39], [30, 2.29]]));
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "S1", "curves": [a]}, {"sketch": "S2", "curves": [b]}], "body_name": "Skin"}));
    run(&mut s, "surface.offset", json!({"body": "Skin", "faces": [[0, 0, 0]], "distance": 0.5, "body_name": "Off"}));
    let r = run(&mut s, "model.control_net", json!({"body": "Off", "face": {"index": 0}}));
    assert_eq!(r["trimmed"], json!(false));
}

/// `ruled-far-on-offset-0.70.0.sc` was saved by the 0.70.0 release CLI from these commands: a
/// control-point spline through (0,0), (8,6), (22,3), (32,0) in sketch `S1` on XY, another
/// through (0,2), (9,9), (21,6), (32,3) in sketch `S2` on a plane `Up` 25 mm above it,
/// `surface.loft` of the two (`Skin`), `surface.offset` of its face by 0.5 (`Off`), and
/// `surface.ruled` 4 mm wide on the edge of `Off` at (13.09, 2.98, 0.06), its far curve's 42
/// handles (`far`) moved to ((60 + 13 i) / 20, -6, 1) for i from 0 to 41 (`Strip`).
///
/// The strip's far curve takes as many points as its edge's curve, so it rebuilds only while the
/// offset's edge is the curve it was saved on: every step builds again, the handles are where
/// they were put, and the strip's area is the one it opened with.
#[test]
fn a_ruled_strip_with_moved_handles_on_an_offset_saved_by_0_70_0_rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ruled-far-on-offset-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let area = |s: &mut Session| {
        let r = run(s, "inspect.measure", json!({}));
        let strip = r["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == "Strip"));
        strip.and_then(|b| b["area_mm2"].as_f64()).unwrap_or_else(|| panic!("no Strip: {r}"))
    };
    let saved = area(&mut s);
    let r = run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(r["errors"], json!(0), "{r}");
    let rebuilt = area(&mut s);
    assert!((rebuilt - saved).abs() < 1e-6, "{saved} mm² saved, {rebuilt} mm² rebuilt");
    let r = run(&mut s, "model.control_net", json!({"body": "Strip", "face": {"index": 0}}));
    let net: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    for i in 0..42 {
        let handle = [f64::from(60 + 13 * i) / 20.0, -6.0, 1.0];
        assert!(net.iter().flatten().any(|&p| near(p, handle)), "no point at {handle:?}: {r}");
    }
}

/// #40675: `ruled-strips-on-a-wave-0.72.0.sc` was saved by the 0.72.0 release CLI: the spline
/// through (0, 2.99), (15.733, 3.45), (31.467, -1.16) and (47.2, 2.75) extruded 20.62 (`P`), and
/// three `surface.ruled` strips 0.5 wide at 70 degrees off its top edge: `Plain`, which came out
/// 71.502 mm² there, `Six` and `Eight`, with 6 and 8 handles (`far`) on the line from (0, 1, 24) to
/// (47.2, 1, 24), the two numbers 0.72.0 takes for that edge.
///
/// Opened, `Plain` is kept as saved and said to have come out differently, and Undo shows it
/// rebuilt: the strip asked for, 0.5 times the edge's 48.627, more or less 0.5² / 2 · cos 70° times
/// the edge's turn from end to end, less than a right angle: within 0.07 of 24.314 mm². `Six` and
/// `Eight` find their handles and keep their area all along.
#[test]
fn ruled_strips_saved_by_0_72_0_are_as_wide_as_asked_and_keep_their_handles() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ruled-strips-on-a-wave-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plain came out differently"), "{said}");
    assert!(!said.contains("Six") && !said.contains("Eight"), "{said}");
    let areas = |s: &mut Session| {
        let r = run(s, "inspect.measure", json!({}));
        ["Plain", "Six", "Eight"].map(|name| {
            let strip = r["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == name));
            strip.and_then(|b| b["area_mm2"].as_f64()).unwrap_or_else(|| panic!("no {name}: {r}"))
        })
    };
    let shaped = |areas: [f64; 3]| areas[1..].iter().all(|a| (a - 160.962_689).abs() < 1e-4);
    let kept = areas(&mut s);
    assert!((kept[0] - 71.502_126).abs() < 1e-4 && shaped(kept), "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = areas(&mut s);
    assert!((rebuilt[0] - 0.5 * 48.627).abs() < 0.07 && shaped(rebuilt), "rebuilt: {rebuilt:?}");
    let r = run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(r["errors"], json!(0), "{r}");
}

/// #40675: a flat strip 6 wide inside a spline bent like a horseshoe, 10 wide at its neck. Its
/// tightest bend on that side has a radius of 8.06, so no ruling reaches another beside it, but at
/// the neck the strip's two arms would run over each other: its far edge would cross itself, which
/// the kernel's check lets pass. The strip keeps the smoother far edge it always had, and the
/// area 0.72.0 gave it: one face whose boundary crosses nothing.
#[cfg(feature = "solidcore")]
#[test]
fn a_ruled_strip_that_would_cross_itself_keeps_a_smoother_far_edge() {
    let mut s = Session::default();
    let horseshoe = json!([[-12, 27.8], [-5, 14.6], [-7.7, 9.2], [-11.3, -4.1], [0, -12], [11.3, -4.1], [7.7, 9.2], [5, 14.6], [12, 27.8]]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": horseshoe}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "K", "curves": ["s1"], "distance": 20, "body_name": "Shoe"}));
    run(&mut s, "surface.ruled", json!({"body": "Shoe", "edges": [[0, -12, 20]], "distance": 6, "flip": true, "body_name": "Lip"}));
    let st = s.world_state().unwrap();
    let lip = st.body("Lip").unwrap();
    assert_eq!((lip.body.face_count(), lip.body.crossed_face_loops().unwrap()), (1, 0));
    let area = lip.measure().unwrap().area;
    assert!((area - 489.780).abs() < 1e-2, "{area} mm²");
}

/// An inner point moved: the edited net is the old one with that point displaced and every other
/// point (each side's row with it) where it was, one face as before, and undo takes it back.
#[test]
fn an_inner_point_moves_by_exactly_its_move_and_the_sides_stay() {
    let mut s = Session::default();
    panel(&mut s);
    let (counts, before) = net(&mut s);
    assert!(counts.0 >= 3 && counts.1 >= 3, "a point inside the net each way: {counts:?}");
    let by = [0.0, 4.0, 3.0];
    let r = run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": by}]}));
    assert_eq!(r["body"], json!("Panel"), "{r}");
    // the field is the face's own net, read the face's way round
    let field = (r["count"]["u"].as_u64(), r["count"]["v"].as_u64());
    let (a, b) = (u64::try_from(counts.0).unwrap_or(0), u64::try_from(counts.1).unwrap_or(0));
    assert!(field == (Some(a), Some(b)) || field == (Some(b), Some(a)), "{r}");
    assert!((r["largest_move_mm"].as_f64().unwrap_or(f64::NAN) - 5.0).abs() <= 1e-12, "|(0, 4, 3)| = 5: {r}");
    let (after_counts, after) = net(&mut s);
    assert_eq!(after_counts, counts, "the same net");
    for (i, row) in before.iter().enumerate() {
        for (j, &p) in row.iter().enumerate() {
            let want = if (i, j) == (1, 1) { moved(by, p) } else { p };
            assert!(near(after[i][j], want), "point ({i}, {j}): {:?}, want {want:?}", after[i][j]);
        }
    }
    assert_eq!(s.world_state().unwrap().body("Panel").unwrap().body.face_count(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(net(&mut s).1, before, "undo takes the edit back");
}

/// The edit is live: the top section moved up after the edit, the panel is lofted again and the
/// same displacement is added to the new net, as it is to the panel built that way from the start.
#[test]
fn the_edit_follows_its_face_through_an_upstream_change() {
    let by = [0.0, -6.0, 0.0];
    let mut plain = Session::default();
    panel(&mut plain);
    run(&mut plain, "timeline.edit", json!({"feature": "Upper", "set": {"plane.distance": "35"}}));
    let (counts, base) = net(&mut plain);

    let mut s = Session::default();
    panel(&mut s);
    run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": by}]}));
    run(&mut s, "timeline.edit", json!({"feature": "Upper", "set": {"plane.distance": "35"}}));
    let (now_counts, now) = net(&mut s);
    assert_eq!(now_counts, counts);
    for (i, row) in base.iter().enumerate() {
        for (j, &p) in row.iter().enumerate() {
            let want = if (i, j) == (1, 1) { moved(by, p) } else { p };
            assert!(near(now[i][j], want), "point ({i}, {j}) after the change: {:?}, want {want:?}", now[i][j]);
        }
    }
}

/// The points of `body`'s face at `at` that Edit Face moves, analytic faces on their exact NURBS
/// form (`model.control_net` with `edit`), each with its `[i, j]` index.
fn edit_points(s: &mut Session, body: &str, at: [f64; 3]) -> Vec<([usize; 2], [f64; 3])> {
    let r = run(s, "model.control_net", json!({"body": body, "face": at, "edit": true}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    rows.iter().enumerate().flat_map(|(i, row)| row.iter().enumerate().map(move |(j, p)| ([i, j], *p))).collect()
}

/// The panel's world net, read off the placed body (in a component, in the world's frame).
fn world_net(s: &Session) -> Vec<[f64; 3]> {
    let world = s.world_state().unwrap();
    let panel = world.bodies.iter().find(|b| b.name == "Panel").expect("the panel");
    crate::kernel::nets::face_net(&panel.body, 0, usize::MAX).unwrap().points
}

/// The panel and its Edit Face moved into a component turned a quarter turn about X keep their
/// place in the world: the edited net is where it was, so the edit's displacements turned with
/// the frame (moved unturned, (0, 4, 3) would be added along the component's own axes).
#[test]
fn an_edit_moved_into_a_turned_component_keeps_its_shape() {
    let mut s = Session::default();
    panel(&mut s);
    run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0.0, 4.0, 3.0]}]}));
    let before = world_net(&s);
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": placed, "translate": [0, 50, 0], "axis": [1, 0, 0], "angle": "90 deg", "capture": true, "move_grounded": true}),
    );
    run(&mut s, "component.move_features", json!({"features": features, "component": part}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "every feature still builds");
    let after = world_net(&s);
    assert_eq!(after.len(), before.len());
    for (k, (a, b)) in after.iter().zip(&before).enumerate() {
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9), "net point {k}: {a:?}, was {b:?}");
    }
}

/// Two placements of the panel, the copy 10 mm lower: both have a face through (0, 0, 5). Named,
/// the copy is the one picked, so the edit is made at the copy's point in the panel's own frame
/// (0, 0, 15), never at the first placement's (0, 0, 5).
#[test]
fn a_named_occurrence_keeps_the_pick_where_another_occurrence_coincides() {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
    panel(&mut s);
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [0, 0, -10]}))["occurrence"].as_u64().unwrap();
    let copy = s.occurrence_placement(&[second]).unwrap().bodies[0].world.clone();
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 5], "body": copy, "moves": [{"at": [1, 1], "by": [0.0, 4.0, 3.0]}]}));
    let pick = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::EditFace { face, .. } => Some(face.0),
        _ => None,
    });
    let pick = pick.expect("the Edit Face");
    assert!(pick.x.abs() < 1e-9 && pick.y.abs() < 1e-9 && (pick.z - 15.0).abs() < 1e-9, "picked on the copy: {pick:?}");
}

/// As above whichever placement is hidden, and in Form mode: at (0, 0, 5) `Panel` is picked at
/// (0, 0, 5) of its own frame and the copy, 10 lower, at (0, 0, 15). The Form's cage lies on the
/// placement named, which starts at z = 0 or at z = -10.
#[test]
fn a_named_occurrence_keeps_the_pick_whichever_is_hidden() {
    let (first, copy) = ("Panel", "Panel (Part:2)");
    let cases: [&[&str]; 3] = [&[first], &[copy], &[first, copy]];
    for hidden in cases {
        for (name, own, lowest) in [(first, 5.0, 0.0), (copy, 15.0, -10.0)] {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "Part"}));
            panel(&mut s);
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "occurrence.copy", json!({"occurrence": "Part:1", "translate": [0, 0, -10]}));
            run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
            let opened = run(&mut s, "form.edit_face", json!({"face": [0, 0, 5], "body": name}));
            let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
            let low = points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
            assert!((low - lowest).abs() < 1e-9, "{name} named, {hidden:?} hidden: the cage starts at {low}");
            let face = s.forms_prototype.as_ref().and_then(|f| f.edit_face.as_ref()).unwrap().face;
            assert!(near(face, [0.0, 0.0, own]), "{name} named, {hidden:?} hidden: {face:?}");
            run(&mut s, "form.prototype.close", json!({}));

            run(&mut s, "surface.edit_face", json!({"face": [0, 0, 5], "body": name, "moves": [{"at": [1, 1], "by": [0.0, 4.0, 3.0]}]}));
            let pick = s.doc.features.iter().find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::EditFace { face, .. } => Some([face.0.x, face.0.y, face.0.z]),
                _ => None,
            });
            let pick = pick.expect("the Edit Face");
            assert!(near(pick, [0.0, 0.0, own]), "{name} named, {hidden:?} hidden: {pick:?}");
        }
    }
}

/// A 10 mm cube at x = 20 in a part placed twice, the copy turned 90 degrees about Z (at x -10 to 0,
/// y 20 to 30). Form mode given the name of one placement and a point on the other's top refuses it and
/// opens nothing, whichever of the two are hidden: the name stands for one placement.
#[test]
fn form_mode_refuses_a_pick_off_the_placement_named() {
    let (first, copy) = ("Box", "Box (Part:2)");
    let cases: [&[&str]; 4] = [&[], &[first], &[copy], &[first, copy]];
    for hidden in cases {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Box"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"occurrence": "Part:1"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "space": "world", "axis": [0, 0, 1], "angle": "90 deg"}));
        if !hidden.is_empty() {
            run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
        }
        for (named, at) in [(first, [-5, 25, 10]), (copy, [25, 5, 10])] {
            let why = format!("{named} named, {hidden:?} hidden");
            let e = s.execute("form.edit_face", &json!({"face": at, "body": named, "freeform": true})).expect_err(&why).to_string();
            assert!(e.contains("no face of `Box`"), "{why}: {e}");
            assert!(s.forms_prototype.is_none(), "{why}: no Form is open");
        }
    }
}

/// The panel's part placed three times: as made, turned 90 degrees about Z and standing at x = 100,
/// and 40 along -Y. With `without_first` the active configuration leaves the first placement out, so
/// that no body shown has the panel's own name.
fn three_panels(s: &mut Session, without_first: bool) {
    let first = run(s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    panel(s);
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "occurrence.copy", json!({"occurrence": "Part:1"}));
    run(s, "occurrence.move", json!({"occurrence": "Part:2", "space": "world", "axis": [0, 0, 1], "angle": "90 deg"}));
    run(s, "occurrence.move", json!({"occurrence": "Part:2", "space": "world", "translate": [100, 0, 0]}));
    run(s, "occurrence.copy", json!({"occurrence": "Part:1", "translate": [0, -40, 0]}));
    if without_first {
        run(s, "config.configure", json!({"occurrences": [first]}));
        run(s, "config.row", json!({"name": "Without first", "values": {format!("suppress_occurrence:{first}"): true}}));
        run(s, "config.activate", json!({"row": "Without first"}));
    }
}

/// The three placements of [`three_panels`] without the first. The panel's end (30, 0, 5) is at
/// (100, 30, 5) on the second and at (30, -40, 5) on the third.
///
/// Form mode named one placement and picked on the other finds the other's face, and its cage is
/// drawn there: over y 0 to 30 on the second, over x 0 to 30 on the third. Every point dragged 3 along
/// the world's Y and finished is (3, 0, 0) in the frame of the second, (0, 3, 0) in the third's, so
/// the sheet picked on is moved 3 along Y as drawn. Where both are hidden the one named is the only
/// one it is found on: a pick on the other is refused and opens nothing.
#[test]
fn form_mode_draws_the_cage_on_the_placement_the_face_was_found_on() {
    let (second, third) = ("Panel (Part:2)", "Panel (Part:3)");
    // the axis along which the sheet's 30 lies, and the move kept
    let on_second = (second, [100.0, 30.0, 5.0], 1, [3.0, 0.0, 0.0]);
    let on_third = (third, [30.0, -40.0, 5.0], 0, [0.0, 3.0, 0.0]);
    let cases: [&[&str]; 2] = [&[], &[second, third]];
    for hidden in cases {
        for (stands, at, along, kept) in [on_second, on_third] {
            for named in [second, third] {
                let mut s = Session::default();
                three_panels(&mut s, true);
                if !hidden.is_empty() {
                    run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
                }
                let why = format!("{named} named, picked on {stands}, {hidden:?} hidden");
                if named != stands && !hidden.is_empty() {
                    let e = s.execute("form.edit_face", &json!({"face": at, "body": named})).expect_err(&why).to_string();
                    assert!(e.contains(&format!("no face of `{named}`")), "{why}: {e}");
                    assert!(s.forms_prototype.is_none(), "{why}: no Form is open");
                    continue;
                }
                let opened = run(&mut s, "form.edit_face", json!({"face": at, "body": named}));
                let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
                let low = points.iter().map(|p| p[along]).fold(f64::INFINITY, f64::min);
                let high = points.iter().map(|p| p[along]).fold(f64::NEG_INFINITY, f64::max);
                assert!(low.abs() < 1e-9 && (high - 30.0).abs() < 1e-9, "{why}: the cage runs from {low} to {high}");
                let ids: Vec<usize> = (0..points.len()).collect();
                let dragged: Vec<[f64; 3]> = points.iter().map(|&p| moved([0.0, 3.0, 0.0], p)).collect();
                run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": dragged}));
                run(&mut s, "form.prototype.commit", json!({}));

                let vectors = s.doc.features.iter().find_map(|f| match &f.kind {
                    solidcraft_doc::FeatureKind::EditFace { field, .. } => Some(field.vectors.clone()),
                    _ => None,
                });
                let vectors = vectors.expect("the Edit Face");
                assert!(!vectors.is_empty() && vectors.iter().all(|&v| near(v, kept)), "{why}: {vectors:?}");
                let bounds = s.world_state().unwrap().body(stands).unwrap().body.exact_bounds().unwrap();
                let (low, high) = if along == 1 { (bounds.min.y - 3.0, bounds.max.y - 3.0) } else { (bounds.min.x, bounds.max.x) };
                assert!(low.abs() < 1e-6 && (high - 30.0).abs() < 1e-6, "{why}: the sheet runs from {low} to {high}");
            }
        }
    }
}

/// The panel's face given by its name, which says nothing of the placement. The net spans x 0 to 30
/// and y -10 to 10 in the panel's frame, so the cage's lowest x and y are (0, -10) on the first
/// placement of [`three_panels`], (90, 0) on the second and (0, -50) on the third. It lies on the
/// placement named, hidden or not; else on the first of the shown ones, or the first of all where
/// none is shown. Every point dragged 3 along the world's Y is saved as (3, 0, 0) from the second,
/// turned one, and as (0, 3, 0) from the others.
#[test]
fn form_mode_given_a_face_by_name_draws_the_cage_on_a_shown_placement() {
    let (first, second, third) = ("Panel", "Panel (Part:2)", "Panel (Part:3)");
    let on_first = ([0.0, -10.0], [0.0, 3.0, 0.0]);
    let on_second = ([90.0, 0.0], [3.0, 0.0, 0.0]);
    let on_third = ([0.0, -50.0], [0.0, 3.0, 0.0]);
    type Case<'a> = (bool, &'a [&'a str], Option<&'a str>, ([f64; 2], [f64; 3]));
    let cases: [Case; 15] = [
        // the first placement left out: the panel's own name is no placement's
        (true, &[], None, on_second),
        (true, &[], Some(first), on_second),
        (true, &[], Some(second), on_second),
        (true, &[], Some(third), on_third),
        (true, &[second], None, on_third),
        (true, &[second], Some(first), on_third),
        (true, &[second], Some(second), on_second),
        (true, &[second, third], None, on_second),
        (true, &[second, third], Some(third), on_third),
        // all three there
        (false, &[], None, on_first),
        (false, &[], Some(first), on_first),
        (false, &[], Some(second), on_second),
        (false, &[first], None, on_second),
        (false, &[first], Some(first), on_first),
        (false, &[first, second, third], None, on_first),
    ];
    for (without_first, hidden, named, (corner, kept)) in cases {
        let why = format!("first left out {without_first}, {hidden:?} hidden, {named:?} named");
        let mut s = Session::default();
        three_panels(&mut s, without_first);
        if !hidden.is_empty() {
            run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
        }
        let name = solidcraft_doc::naming::face_names(s.model.state().body(first).unwrap())[0].clone();
        let mut asked = json!({"face": {"name": name}});
        if let Some(named) = named {
            asked["body"] = json!(named);
        }
        let opened = run(&mut s, "form.edit_face", asked);
        let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
        for (axis, low) in corner.into_iter().enumerate() {
            let lowest = points.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
            assert!((lowest - low).abs() < 1e-9, "{why}: the cage starts at {lowest} along axis {axis}, not {low}");
        }
        let ids: Vec<usize> = (0..points.len()).collect();
        let dragged: Vec<[f64; 3]> = points.iter().map(|&p| moved([0.0, 3.0, 0.0], p)).collect();
        run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": dragged}));
        run(&mut s, "form.prototype.commit", json!({}));
        let vectors = s.doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::EditFace { field, .. } => Some(field.vectors.clone()),
            _ => None,
        });
        let vectors = vectors.expect("the Edit Face");
        assert!(!vectors.is_empty() && vectors.iter().all(|&v| near(v, kept)), "{why}: {vectors:?}");
    }
}

/// A hidden body given by name has its face edited, on the model and in Form mode, as one on a
/// moved part already did: a 10 cube's top raised by 2 makes 10 x 10 x 12 = 1200 mm^3. Without the
/// name the pick is one on screen, and is refused.
#[test]
fn a_face_of_a_hidden_body_given_by_name_is_edited() {
    for in_form in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Box"}));
        run(&mut s, "browser.visibility", json!({"items": ["Box"], "visible": false}));
        let top = [5, 5, 10];
        if in_form {
            let e = s.execute("form.edit_face", &json!({"face": top, "freeform": true})).unwrap_err().to_string();
            assert!(e.contains("no face of a shown body"), "{e}");
            let opened = run(&mut s, "form.edit_face", json!({"face": top, "body": "Box", "freeform": true}));
            let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
            let ids: Vec<usize> = (0..points.len()).collect();
            let raised: Vec<[f64; 3]> = points.iter().map(|&p| moved([0.0, 0.0, 2.0], p)).collect();
            run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": raised}));
            run(&mut s, "form.prototype.commit", json!({}));
        } else {
            let points = edit_points(&mut s, "Box", [5.0, 5.0, 10.0]);
            let moves: Vec<Value> = points.into_iter().map(|(at, _)| json!({"at": at, "by": [0, 0, 2]})).collect();
            let mut asked = json!({"face": top, "freeform": true, "moves": moves});
            let e = refused(&mut s, asked.clone());
            assert!(e.contains("no face of a shown body"), "{e}");
            asked["body"] = json!("Box");
            run(&mut s, "surface.edit_face", asked);
        }
        let v = volume(&s, "Box");
        assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "in Form mode {in_form}: {v}");
        assert!(!s.body_visible("Box"), "in Form mode {in_form}: still hidden");
    }
}

/// A hidden placement takes a pick by its name and never without one, side by side. A box 10 x 20
/// centred on the Z axis is placed twice, the copy turned 90 degrees about Z: the middle of the top,
/// (0, 0, 10), is on both and is the same point in either frame, so only the frame the cage is drawn in
/// tells them apart: its lowest x is -5 on the first and -10 on the copy. Named, each is taken
/// whichever is hidden. Without a name it is the shown one, and with both hidden the pick is refused.
#[test]
fn a_hidden_placement_takes_a_pick_only_by_its_name() {
    let (first, copy) = ("Box", "Box (Part:2)");
    let (on_first, on_copy) = (Some(-5.0), Some(-10.0));
    type Case<'a> = (&'a [&'a str], Option<&'a str>, Option<f64>);
    let cases: [Case; 9] = [
        (&[first], None, on_copy),
        (&[first], Some(first), on_first),
        (&[first], Some(copy), on_copy),
        (&[copy], None, on_first),
        (&[copy], Some(first), on_first),
        (&[copy], Some(copy), on_copy),
        (&[first, copy], None, None),
        (&[first, copy], Some(first), on_first),
        (&[first, copy], Some(copy), on_copy),
    ];
    for (hidden, named, lowest) in cases {
        let why = format!("{hidden:?} hidden, {named:?} named");
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": [-5, -10, 0], "length": 10, "width": 20, "height": 10, "body_name": "Box"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"occurrence": "Part:1"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "space": "world", "axis": [0, 0, 1], "angle": "90 deg"}));
        run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
        let mut asked = json!({"face": [0, 0, 10], "freeform": true});
        if let Some(named) = named {
            asked["body"] = json!(named);
        }
        let Some(lowest) = lowest else {
            let e = s.execute("form.edit_face", &asked).expect_err(&why).to_string();
            assert!(e.contains("no face of a shown body"), "{why}: {e}");
            assert!(s.forms_prototype.is_none(), "{why}: no Form is open");
            continue;
        };
        let opened = run(&mut s, "form.edit_face", asked);
        let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
        let low = points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
        assert!((low - lowest).abs() < 1e-9, "{why}: the cage starts at x = {low}, not {lowest}");
    }
}

/// #41753: without `body` a pick takes a face of a shown body, also where the part is placed more
/// than once. The panel and its copy, 10 mm lower, both have a face through (0, 0, 5): the one shown
/// is picked, at (0, 0, 5) of the panel's own frame on the first placement and (0, 0, 15) on the
/// copy, on the model and in Form mode. With both hidden, or the only one there, nothing is picked.
#[test]
fn a_hidden_occurrence_does_not_take_a_pick_that_names_no_body() {
    let (first, copy) = ("Panel", "Panel (Part:2)");
    let placed = |hidden: &[&str]| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part"}));
        panel(&mut s);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"occurrence": "Part:1", "translate": [0, 0, -10]}));
        run(&mut s, "browser.visibility", json!({"items": hidden, "visible": false}));
        s
    };
    let edit = json!({"face": [0, 0, 5], "moves": [{"at": [1, 1], "by": [0.0, 4.0, 3.0]}]});
    for (hidden, own) in [(first, 15.0), (copy, 5.0)] {
        let mut s = placed(&[hidden]);
        run(&mut s, "form.edit_face", json!({"face": [0, 0, 5]}));
        let source = s.forms_prototype.as_ref().and_then(|f| f.edit_face.as_ref()).unwrap();
        assert!(near(source.face, [0.0, 0.0, own]), "Form mode, {hidden} hidden: {:?}", source.face);
        // The cage is placed where the shown one is.
        let at = source.frame.origin;
        assert!(near([at.x, at.y, at.z], [0.0, 0.0, 5.0 - own]), "Form mode, {hidden} hidden: the cage at {at:?}");
        run(&mut s, "form.prototype.close", json!({}));
        run(&mut s, "surface.edit_face", edit.clone());
        let pick = s.doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::EditFace { face, .. } => Some([face.0.x, face.0.y, face.0.z]),
            _ => None,
        });
        let pick = pick.expect("the Edit Face");
        assert!(near(pick, [0.0, 0.0, own]), "{hidden} hidden: {pick:?}");
    }
    // (0, 0, 15) is on the first placement alone, (0, 0, -5) on the copy alone.
    for (hidden, at) in [(vec![first, copy], [0, 0, 5]), (vec![first], [0, 0, 15]), (vec![copy], [0, 0, -5])] {
        let mut s = placed(&hidden);
        for (command, params) in [("surface.edit_face", edit.clone()), ("form.edit_face", json!({}))] {
            let mut params = params;
            params["face"] = json!(at);
            let e = s.execute(command, &params).expect_err(command).to_string();
            assert!(e.contains("no face of a shown body"), "{command}, {hidden:?} hidden: {e}");
        }
    }
}

fn volume(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().volume
}

/// Edit Face on a cylinder, asked for: its side (radius 10, height 20) on its exact rational
/// form, every point of its top row moved out from the axis by half the radius. The side is a
/// cone's frustum to radius 15 and the top cap follows it in its plane: the volume is
/// pi h (r^2 + r R + R^2) / 3. The plain net read still refuses the analytic face, and undo
/// takes the edit back.
#[test]
fn a_cylinder_widened_at_its_top_is_a_frustum_with_its_cap_following() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let side = [10.0, 0.0, 10.0];
    let plain = s.execute("model.control_net", &json!({"body": "Can", "face": side}));
    assert!(plain.is_err(), "the plain read keeps refusing an analytic face");
    let moves: Vec<Value> = edit_points(&mut s, "Can", side)
        .into_iter()
        .filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9)
        .map(|(at, p)| json!({"at": at, "by": [0.5 * p[0], 0.5 * p[1], 0.0]}))
        .collect();
    assert!(moves.len() >= 3, "{moves:?}");
    let before = volume(&s, "Can");
    assert!((before - PI * 100.0 * 20.0).abs() < 1e-6 * before);
    run(&mut s, "surface.edit_face", json!({"face": side, "body": "Can", "moves": moves, "freeform": true}));
    let frustum = PI * 20.0 * (100.0 + 150.0 + 225.0) / 3.0;
    let v = volume(&s, "Can");
    assert!((v - frustum).abs() <= 1e-6 * frustum, "{v} {frustum}");
    assert_eq!(s.world_state().unwrap().body("Can").unwrap().body.face_count(), 3, "the same three faces");
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&s, "Can") - before).abs() < 1e-9 * before);
}

/// A box's flat top on its exact form, all its points raised by 2: the walls follow the top's
/// edges up in their own planes, and the box is 2 taller. The same top row of a cylinder lifted
/// off its flat cap is refused naming the plane that can't follow.
#[test]
fn a_box_top_raised_takes_its_walls_along_and_a_lifted_rim_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    let top = [5.0, 5.0, 10.0];
    let moves: Vec<Value> = edit_points(&mut s, "Box", top).into_iter().map(|(at, _)| json!({"at": at, "by": [0, 0, 2]})).collect();
    // Never converted behind the user's back: without Convert to freeform the plane is refused.
    let asked = refused(&mut s, json!({"face": top, "body": "Box", "moves": moves.clone()}));
    assert!(asked.contains("Convert to freeform") && asked.contains("not_spline"), "{asked}");
    run(&mut s, "surface.edit_face", json!({"face": top, "body": "Box", "moves": moves, "freeform": true}));
    let v = volume(&s, "Box");
    assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "{v}");

    let mut can = Session::default();
    run(&mut can, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let side = [10.0, 0.0, 10.0];
    let moves: Vec<Value> = edit_points(&mut can, "Can", side)
        .into_iter()
        .filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9 && p[1] > 5.0)
        .map(|(at, _)| json!({"at": at, "by": [0, 0, 3]}))
        .collect();
    let lifted = refused(&mut can, json!({"face": side, "body": "Can", "moves": moves, "freeform": true}));
    assert!(lifted.contains("plane"), "{lifted}");
}

/// #37917: the bottom of a prism 8 tall on the triangle (0, 0), (20, 0), (10, 15) has a net of two by
/// two points whose first two are both the corner (0, 0). With one of the other corners raised by `t`
/// it is still flat, `z = t (x/20 - y/30)` or `z = t y/15`, and a shell of 1 open at the top is the
/// one a plane bottom gives.
///
/// The section's area is 150, its centroid (10, 5) and its inradius `r = 300 / (20 + 2 sqrt(325))`.
/// Moved in by 1 it is itself scaled by `k = 1 - 1/r` about its incentre (10, r), so its centroid
/// goes to `(10, 6 - 5/r)`. The bottom moved in by 1 lies `sqrt(1 + |grad z|^2)` higher. A prism cut
/// by a plane is its area times its height at the centroid: the body is `150 (8 - t/3)` less a
/// hollow of `150 k^2` times its own height, 505.7293 for the smallest move.
#[test]
fn a_flat_triangle_on_a_net_drawn_to_a_point_is_shelled_as_a_plane() {
    let r = 300.0 / (20.0 + 2.0 * 325.0_f64.sqrt());
    let (k, y) = (1.0 - 1.0 / r, 6.0 - 5.0 / r);
    for t in [1e-7, 1.0] {
        for (at, slope2, z) in [([1, 1], 13.0 * t * t / 3600.0, t * (0.5 - y / 30.0)), ([1, 0], t * t / 225.0, t * y / 15.0)] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [10, 15]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 8, "body_name": "P"}));
            run(&mut s, "surface.edit_face", json!({"face": [6, 4, 0], "body": "P", "moves": [{"at": at, "by": [0, 0, t]}], "freeform": true}));
            run(&mut s, "solid.shell", json!({"body": "P", "faces": [[6, 4, 8]], "thickness": 1}));
            let want = 150.0 * (8.0 - t / 3.0) - 150.0 * k * k * (8.0 - (1.0 + slope2).sqrt() - z);
            let v = volume(&s, "P");
            assert!((v - want).abs() < 1e-6, "{at:?} raised by {t}: {v}, not {want}");
            assert_eq!(s.world_state().unwrap().body("P").unwrap().body.face_count(), 9, "{at:?} raised by {t}");
        }
    }
}

/// The same in a closed shell: a 50 x 50 x 10 block with a triangular pocket 4 deep from below,
/// whose ceiling is a net. The wall of 1 leaves a hollow of 48 x 48 x 8, less the pocket grown by 1
/// from the floor at 1 to the ceiling at 5. A triangle of area `a` and perimeter `p` has the
/// inradius `r = 2a / p`; grown by 1 with sharp corners its area is `a (1 + 1/r)^2`, or
/// `a + p + p^2 / 4a`. So the shell is `25000 - 4a - (18432 - 4 (a + p + p^2 / 4a))`, or
/// `6568 + 4 (p + p^2 / 4a)`: 6794.7070 for the first triangle (`a` 95) and 6824.1889 for the
/// second (`a` 153). The raise of 1e-7 changes them by less than 1e-5. Each of the two bodies has
/// six faces of the block and four of the pocket.
#[test]
fn a_closed_shell_round_a_flat_triangle_on_a_net_has_a_wall_of_one_thickness() {
    let first = [[-10.0, -12.0], [11.0, -7.0], [-6.0, -2.0]];
    let second = [[-13.0, -4.0], [4.0, 12.0], [4.0, -6.0]];
    for (corners, at, area) in [(first, [1, 0], 95.0), (second, [1, 1], 153.0)] {
        let [a, b, c] = corners;
        let side = |m: [f64; 2], n: [f64; 2]| ((n[0] - m[0]) * (n[0] - m[0]) + (n[1] - m[1]) * (n[1] - m[1])).sqrt();
        let p = side(a, b) + side(b, c) + side(c, a);
        let centre = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0, 4.0];
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-25, -25, 0], "length": 50, "width": 50, "height": 10, "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": corners, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 4, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "surface.edit_face", json!({"face": centre, "body": "P", "moves": [{"at": at, "by": [0, 0, 1e-7]}], "freeform": true}));
        run(&mut s, "solid.shell", json!({"body": "P", "faces": [], "thickness": 1}));
        let want = 6568.0 + 4.0 * (p + p * p / (4.0 * area));
        let v = volume(&s, "P");
        assert!((v - want).abs() < 1e-4, "{corners:?}: {v}, not {want}");
        assert_eq!(s.world_state().unwrap().body("P").unwrap().body.face_count(), 20, "{corners:?}");
    }
}

/// A point a lock holds, a point past the net, moves that move nothing, and hostile parameters
/// are refused. Nothing is changed.
#[test]
fn locked_points_and_hostile_moves_are_refused() {
    let mut s = Session::default();
    panel(&mut s);
    let (_, before) = net(&mut s);
    let held = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"v_min": "g1", "u_min": "g1"}}));
    assert!(held.contains("lock"), "{held}");
    let past = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [40, 1], "by": [0, 1, 0]}]}));
    assert!(past.contains("outside the net"), "{past}");
    let still = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 0, 0]}]}));
    assert!(still.contains("move nothing"), "{still}");
    for p in [
        json!({"face": ON_PANEL}),
        json!({"face": ON_PANEL, "moves": []}),
        json!({"face": ON_PANEL, "moves": [{"at": [1], "by": [0, 1, 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, "x", 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [-1, 1], "by": [0, 1, 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"w_min": "g0"}}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"u_min": "g3"}}),
        json!({"face": "top", "moves": [{"at": [1, 1], "by": [0, 1, 0]}]}),
        json!({"moves": [{"at": [1, 1], "by": [0, 1, 0]}]}),
    ] {
        let _ = refused(&mut s, p);
    }
    assert_eq!(net(&mut s).1, before, "nothing changed");
}

/// A row, a column and a region move exactly the points that would be named one by one: the panel's
/// net has 4 points along one way and 3 along the other, read here with the kernel's own indices.
#[test]
fn a_row_a_column_and_a_region_move_the_points_they_name() {
    let mut s = Session::default();
    panel(&mut s);
    let r = run(&mut s, "model.control_net", json!({"body": "Panel", "face": {"index": 0}}));
    let points = r["control_points"].as_array().unwrap();
    let (rows, cols) = (points.len(), points[0].as_array().unwrap().len());
    assert_eq!(rows * cols, 12);
    let before = world_net(&s);
    let features = s.doc.features.len();
    let picks: [(Value, Vec<[usize; 2]>); 3] = [
        (json!({"row": 1}), (0..cols).map(|j| [1, j]).collect()),
        (json!({"column": 1}), (0..rows).map(|i| [i, 1]).collect()),
        (json!({"region": [[2, 1], [1, 0]]}), vec![[1, 0], [1, 1], [2, 0], [2, 1]]),
    ];
    for by in [json!([0, 0, 2]), json!([0, 0, "1 mm + 1 mm"])] {
        for (pick, named) in &picks {
            let mut whole = pick.clone();
            whole["by"] = by.clone();
            let made = run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [whole]}));
            assert_eq!(made["largest_move_mm"], 2.0, "{pick}: {made}");
            let by_pick = world_net(&s);
            run(&mut s, "edit.undo", json!({}));
            let moves: Vec<Value> = named.iter().map(|at| json!({"at": at, "by": by})).collect();
            run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": moves}));
            assert_eq!(by_pick, world_net(&s), "{pick} by {by}");
            // Told apart by where they are: the rebuilt face can list its net the other way round.
            let moved: Vec<_> = by_pick.iter().filter(|p| !before.iter().any(|q| near(**p, *q))).collect();
            assert_eq!(moved.len(), named.len(), "{pick} by {by}");
            assert!(moved.iter().all(|p| before.iter().any(|q| near(**p, [q[0], q[1], q[2] + 2.0]))), "{pick} by {by}: {moved:?}");
            run(&mut s, "edit.undo", json!({}));
        }
    }
    for outside in [json!({"row": rows}), json!({"column": cols}), json!({"region": [[0, 0], [rows, 0]]})] {
        let mut whole = outside.clone();
        whole["by"] = json!([0, 0, 1]);
        let said = refused(&mut s, json!({"face": ON_PANEL, "moves": [whole]}));
        assert!(said.contains(&format!("{rows} rows and {cols} columns")), "{outside}: {said}");
    }
    for wrong in [json!({"row": 1, "at": [0, 0], "by": [0, 0, 1]}), json!({"row": -1, "by": [0, 0, 1]}), json!({"region": [[0, 0]], "by": [0, 0, 1]})]
    {
        assert!(refused(&mut s, json!({"face": ON_PANEL, "moves": [wrong]})).contains("`moves` must list"), "{wrong}");
    }
    assert_eq!((s.doc.features.len(), world_net(&s)), (features, before), "nothing was changed");
}

/// A net that closes to a point (a sphere, a cone with its tip) has a line of points tied into one,
/// which lies on every column. Edit Face doesn't open it as a cage, so the window's Row, Column and
/// Region never meet one.
#[test]
fn a_face_whose_net_closes_to_a_point_does_not_open_in_form_mode() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 10, "body_name": "Ball"}));
    run(&mut s, "solid.cone", json!({"base": [50, 0, 0], "radius": 10, "height": 10, "body_name": "Tip"}));
    for (body, at) in [("Ball", [10.0, 0.0, 0.0]), ("Tip", [55.0, 0.0, 5.0])] {
        let points = edit_points(&mut s, body, at);
        let (_, tip) = points.iter().find(|(_, p)| points.iter().filter(|(_, q)| near(*p, *q)).count() > 2).unwrap();
        assert!(near(*tip, [if body == "Tip" { 50.0 } else { 0.0 }, 0.0, tip[2]]) && (tip[2].abs() - 10.0).abs() < 1e-9, "{body}: {tip:?}");
        let opened = s.execute("form.edit_face", &json!({"face": at, "body": body, "freeform": true}));
        assert!(opened.is_err_and(|e| e.to_string().contains("closes to a point")) && s.forms_prototype.is_none(), "{body}");
    }
}

/// The line round the top of a cylinder's side moves with one pick, its seam's two points as one:
/// pushed 3 mm over, the volume stays pi r^2 h and the centroid goes over by half of that.
#[test]
fn a_line_round_a_closed_face_moves_as_one() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let points = edit_points(&mut s, "Can", [10.0, 0.0, 10.0]);
    let top: Vec<[usize; 2]> = points.iter().filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9).map(|(at, _)| *at).collect();
    let pick = if top.iter().all(|at| at[0] == top[0][0]) {
        json!({"row": top[0][0], "by": [3, 0, 0]})
    } else {
        json!({"column": top[0][1], "by": [3, 0, 0]})
    };
    run(&mut s, "surface.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true, "moves": [pick]}));
    let state = s.model.state();
    let mass = solidcraft_kernel::measure(&state.body("Can").unwrap().body).unwrap();
    let cylinder = std::f64::consts::PI * 100.0 * 20.0;
    assert!((mass.volume - cylinder).abs() <= 1e-6 * cylinder && (mass.centroid.x - 1.5).abs() < 1e-5, "{} {}", mass.volume, mass.centroid.x);
}

/// Edit Face in Form mode: a box's top opens as a cage of its net; its points dragged up by 2
/// with Form mode's own drag, Finish adds the Edit Face (the walls follow: 1200 mm^3) and closes
/// the Form. The cage's topology stays the net's: a topology tool is refused. Cancel changes
/// nothing.
#[test]
fn form_mode_opens_a_face_s_net_and_finish_adds_the_edit() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    let top = [5.0, 5.0, 10.0];
    let asked = s.execute("form.edit_face", &json!({"face": top, "body": "Box"}));
    assert!(asked.is_err_and(|e| e.to_string().contains("Convert to freeform")), "a plane opens only through Convert to freeform");
    let opened = run(&mut s, "form.edit_face", json!({"face": top, "body": "Box", "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    assert!(points.len() >= 4 && points.iter().all(|p| (p[2] - 10.0).abs() < 1e-9), "{points:?}");
    let refused_tool = s.execute("form.prototype.topology", &json!({"tool": "subdivide", "faces": [0]}));
    assert!(refused_tool.is_err_and(|e| e.to_string().contains("control net")));
    // Make Circular repeats the cage round an axis: refused like Make Symmetric, straight away
    // and as a tool preview.
    let circular = s.execute("form.prototype.make_circular", &json!({"axis": 2, "sectors": 8}));
    assert!(circular.is_err_and(|e| e.to_string().contains("control net")));
    run(&mut s, "form.prototype.tool.begin", json!({}));
    let previewed = s.execute("form.prototype.tool.preview", &json!({"make_circular": {"axis": 2, "sectors": 8}}));
    assert!(previewed.is_err_and(|e| e.to_string().contains("control net")));
    // Finish with a tool preview open is refused, as Finish Form is, and leaves the session open.
    let finished = s.execute("form.prototype.commit", &json!({}));
    assert!(finished.is_err_and(|e| e.to_string().contains("apply or cancel the active Form tool")));
    assert!(s.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some()));
    run(&mut s, "form.prototype.tool.cancel", json!({}));
    let ids: Vec<usize> = (0..points.len()).collect();
    let raised: Vec<[f64; 3]> = points.iter().map(|p| [p[0], p[1], p[2] + 2.0]).collect();
    run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": raised}));
    run(&mut s, "form.prototype.commit", json!({}));
    assert!(s.forms_prototype.is_none(), "Finish closes the Form");
    let v = volume(&s, "Box");
    assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "{v}");
    assert!(s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::EditFace { .. })));

    let mut c = Session::default();
    run(&mut c, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    run(&mut c, "form.edit_face", json!({"face": top, "body": "Box", "freeform": true}));
    run(&mut c, "form.prototype.close", json!({}));
    assert_eq!(c.doc.features.len(), 1, "Cancel adds nothing");
    assert!((volume(&c, "Box") - 1000.0).abs() < 1e-9);
}

/// Edit Face in Form mode on a box inside a component whose placement is moved 50 mm along X and
/// turned 30 degrees about Z: opened from a world point on its shown top, the cage lies on the
/// shown top; its points raised 2 and Finish adds the Edit Face to that body (1200 mm^3), the
/// root body beside it unchanged.
#[test]
fn form_mode_edits_a_face_of_a_moved_and_turned_occurrence() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-40, -40, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
    let occurrence = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "space": "world", "translate": [50, 0, 0], "move_grounded": true}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": occurrence, "space": "world", "axis": [0, 0, 1], "angle": "30 deg", "origin": [50, 0, 0], "move_grounded": true}),
    );
    let frames = s.body_frames();
    let (shown, _, frame) = frames.iter().find(|(_, own, _)| own == "Box").expect("the placed box").clone();
    let top = solidcraft_doc::apply_point(&frame, solidcraft_kernel::api::record::Vec3::new(5.0, 5.0, 10.0));
    assert!((top.x - 50.0).abs() > 1.0, "the box is shown away from its own frame: {top:?}");
    let opened = run(&mut s, "form.edit_face", json!({"face": [top.x, top.y, top.z], "body": shown, "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    // The cage is on the shown top: each point is a corner of it, in the world.
    let corners: Vec<_> = [[0.0, 0.0], [10.0, 0.0], [0.0, 10.0], [10.0, 10.0]]
        .iter()
        .map(|[x, y]| solidcraft_doc::apply_point(&frame, solidcraft_kernel::api::record::Vec3::new(*x, *y, 10.0)))
        .collect();
    assert!(points.iter().all(|p| (p[2] - 10.0).abs() < 1e-9), "on the top's plane: {points:?}");
    let near_corner = points.iter().filter(|p| corners.iter().any(|c| (c.x - p[0]).abs() < 1e-9 && (c.y - p[1]).abs() < 1e-9)).count();
    assert_eq!(near_corner, 4, "the net's corners are the shown top's corners: {points:?}");
    let ids: Vec<usize> = (0..points.len()).collect();
    let raised: Vec<[f64; 3]> = points.iter().map(|p| [p[0], p[1], p[2] + 2.0]).collect();
    run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": raised}));
    run(&mut s, "form.prototype.commit", json!({}));
    assert!(s.forms_prototype.is_none(), "Finish closes the Form");
    let v = volume(&s, &shown);
    assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "{v}");
    assert!((volume(&s, "Other") - 1000.0).abs() < 1e-9, "the root body is unchanged");
}

/// Edit Face in Form mode on the second placement of a part placed twice, the copy 30 mm along X:
/// opened at the copy's top (named, and again unnamed), the cage lies on the copy's top (x 30 to
/// 40), not on the first placement's; its points raised 2 and Finish edits the part (1200 mm^3 in
/// both placements).
#[test]
fn form_mode_places_the_cage_on_the_placement_picked() {
    for named in [true, false] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [30, 0, 0]}));
        let copy = "Box (Part:2)";
        let mut p = json!({"face": [35, 5, 10], "freeform": true});
        if named {
            p["body"] = json!(copy);
        }
        let opened = run(&mut s, "form.edit_face", p);
        let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
        assert!(!points.is_empty());
        assert!(
            points.iter().all(|p| (30.0 - 1e-9..=40.0 + 1e-9).contains(&p[0]) && (p[2] - 10.0).abs() < 1e-9),
            "named={named}: the cage is on the copy's top: {points:?}"
        );
        for x in [30.0, 40.0] {
            assert!(points.iter().any(|p| (p[0] - x).abs() < 1e-9), "named={named}: a cage point at x {x}: {points:?}");
        }
        let ids: Vec<usize> = (0..points.len()).collect();
        let raised: Vec<[f64; 3]> = points.iter().map(|p| [p[0], p[1], p[2] + 2.0]).collect();
        run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": raised}));
        run(&mut s, "form.prototype.commit", json!({}));
        assert!(s.forms_prototype.is_none(), "Finish closes the Form");
        for body in ["Box", copy] {
            let v = volume(&s, body);
            assert!((v - 1200.0).abs() <= 1e-6 * 1200.0, "named={named} {body}: {v}");
        }
    }
}

/// A cylinder's side in Form mode: its seam twins are one cage point each, so the cage closes
/// round; the top row's points dragged out from the axis by half the radius make the frustum
/// (pi h (r^2 + r R + R^2) / 3), the cap following.
#[test]
fn form_mode_widens_a_cylinder_s_top_into_a_frustum() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let net_points = edit_points(&mut s, "Can", [10.0, 0.0, 10.0]).len();
    let opened = run(&mut s, "form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    assert!(points.len() < net_points, "the seam twins are one point: {} of {net_points}", points.len());
    let (ids, out): (Vec<usize>, Vec<[f64; 3]>) =
        points.iter().enumerate().filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9).map(|(i, p)| (i, [1.5 * p[0], 1.5 * p[1], p[2]])).unzip();
    run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": out}));
    run(&mut s, "form.prototype.commit", json!({}));
    let frustum = PI * 20.0 * (100.0 + 150.0 + 225.0) / 3.0;
    let v = volume(&s, "Can");
    assert!((v - frustum).abs() <= 1e-6 * frustum, "{v} {frustum}");
}

/// A cylinder's side in Form mode, every point scaled 1.5x out from the axis: a move of the whole
/// cage that is not rigid, kept as the Form's placement. The session stays an Edit Face through
/// it and through Undo and Redo, and Finish adds one Edit Face (no Form): the side at radius 15,
/// the caps following, pi 15^2 20.
#[test]
fn form_mode_keeps_the_edit_face_through_a_whole_cage_scale_and_its_undo() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
    let opened = run(&mut s, "form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    let ids: Vec<usize> = (0..points.len()).collect();
    let out: Vec<[f64; 3]> = points.iter().map(|p| [1.5 * p[0], 1.5 * p[1], p[2]]).collect();
    run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": out}));
    let editing = |s: &Session| s.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some());
    assert!(editing(&s), "a whole-cage scale keeps the Edit Face");
    run(&mut s, "form.prototype.undo", json!({}));
    assert!(editing(&s), "Undo keeps the Edit Face");
    run(&mut s, "form.prototype.redo", json!({}));
    assert!(editing(&s), "Redo keeps the Edit Face");
    run(&mut s, "form.prototype.commit", json!({}));
    assert!(s.forms_prototype.is_none(), "Finish closes the Form");
    assert!(s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::EditFace { .. })));
    assert!(!s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Form { .. })), "no ordinary Form");
    let cylinder = PI * 225.0 * 20.0;
    let v = volume(&s, "Can");
    assert!((v - cylinder).abs() <= 1e-6 * cylinder, "{v} {cylinder}");
}

/// A sheet lofted between two control-point cubics, `Skin`: the first at z = 0, the second at
/// z = 30, so its net is the two splines' points as given, 2 (u, the sections) x 4 (v).
fn skin(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Up"}));
    let a = cubic(s, "XY", "S1");
    run(s, "sketch.create", json!({"plane": "Up", "name": "S2"}));
    let b = run(s, "sketch.spline.control_point", json!({"points": [[0, 5], [10, -3], [20, 7], [30, 0]]}))["curves"][0].clone();
    run(s, "sketch.finish", json!({}));
    run(s, "surface.loft", json!({"sections": [{"sketch": "S1", "curves": [a]}, {"sketch": "S2", "curves": [b]}], "body_name": "Skin"}));
}

/// `Skin`'s net is `want`, point for point and in that order, its face's sense `same_sense`.
fn skin_is(s: &mut Session, want: &[Vec<[f64; 3]>], same_sense: bool) {
    let r = run(s, "model.control_net", json!({"body": "Skin", "face": {"index": 0}}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    assert_eq!(rows.len(), want.len(), "{r}");
    for (row, wanted) in rows.iter().zip(want) {
        assert_eq!(row.len(), wanted.len(), "{r}");
        assert!(row.iter().zip(wanted).all(|(&p, &w)| near(p, w)), "{row:?}, want {wanted:?}");
    }
    assert_eq!(r["same_sense"], json!(same_sense), "{r}");
}

/// #36719: an Edit Face leaves its face's u, v, and sense as they were, so a later one still
/// follows its face with the earlier one suppressed. The loft's net is the two splines; First
/// moves point (1, 1), (10, -3, 30), by 4 in y, Second point (0, 2), (20, -10, 0), by 1 in y.
#[test]
fn an_edit_face_keeps_the_face_s_directions_so_an_earlier_one_can_be_suppressed() {
    let mut s = Session::default();
    skin(&mut s);
    let mut low = vec![[0.0, 0.0, 0.0], [10.0, 10.0, 0.0], [20.0, -10.0, 0.0], [30.0, 0.0, 0.0]];
    let mut high = vec![[0.0, 5.0, 30.0], [10.0, -3.0, 30.0], [20.0, 7.0, 30.0], [30.0, 0.0, 30.0]];
    skin_is(&mut s, &[low.clone(), high.clone()], false);
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 0], "body": "Skin", "moves": [{"at": [1, 1], "by": [0, 4, 0]}], "name": "First"}));
    high[1] = [10.0, 1.0, 30.0];
    skin_is(&mut s, &[low.clone(), high.clone()], false);
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 0], "body": "Skin", "moves": [{"at": [0, 2], "by": [0, 1, 0]}], "name": "Second"}));
    low[2] = [20.0, -9.0, 0.0];
    skin_is(&mut s, &[low.clone(), high.clone()], false);
    run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
    high[1] = [10.0, -3.0, 30.0];
    skin_is(&mut s, &[low, high], false);
}

/// #36719: a move given as an expression keeps its lofted face's u, v, and sense too, as it is made
/// and as its parameter changes: point (1, 1), (10, -3, 30), goes 2 x `lift` along y.
#[test]
fn a_move_given_as_an_expression_keeps_a_lofted_face_s_directions() {
    let mut s = Session::default();
    skin(&mut s);
    run(&mut s, "parameters.add", json!({"name": "lift", "expression": "2 mm"}));
    let low = vec![[0.0, 0.0, 0.0], [10.0, 10.0, 0.0], [20.0, -10.0, 0.0], [30.0, 0.0, 0.0]];
    let high = |y: f64| vec![[0.0, 5.0, 30.0], [10.0, y, 30.0], [20.0, 7.0, 30.0], [30.0, 0.0, 30.0]];
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 0], "body": "Skin", "moves": [{"at": [1, 1], "by": [0, "lift * 2", 0]}]}));
    skin_is(&mut s, &[low.clone(), high(1.0)], false);
    set_lift(&mut s, "3 mm");
    skin_is(&mut s, &[low, high(3.0)], false);
}

/// SolidCraft 0.69.0 saved `net-edits-lofted-0.69.0.sc` from [`skin`] with two Edit Faces and a
/// Rebuild Surface, made as its edits were: the first Edit Face handed the face back with u along
/// the splines, so the second moved point (2, 0), (20, -10, 0), by 1 in y, and the rebuild asked
/// for 2 cubic spans along u, the splines. None says it keeps the directions, so each rebuilds as
/// saved. One knot at 0.5 in a cubic with points P0..P3 makes P0, (P0 + P1) / 2, (P1 + P2) / 2,
/// (P2 + P3) / 2, P3: of (0, 0), (10, 10), (20, -9), (30, 0) at z = 0, and of (0, 5), (10, 1),
/// (20, 7), (30, 0) on the upper section.
#[test]
fn net_edits_saved_by_0_69_0_rebuild_in_the_directions_they_were_made_in() {
    let at = |z: f64| {
        [([0.0, 0.0], [0.0, 5.0]), ([5.0, 5.0], [5.0, 3.0]), ([15.0, 0.5], [15.0, 4.0]), ([25.0, -4.5], [25.0, 3.5]), ([30.0, 0.0], [30.0, 0.0])]
            .iter()
            .map(|(low, high)| vec![[low[0], low[1], 0.0], [high[0], high[1], z]])
            .collect::<Vec<_>>()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/net-edits-lofted-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    skin_is(&mut s, &at(30.0), true);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    // the upper section raised: the loft and the three edits are all built again
    run(&mut s, "timeline.edit", json!({"feature": "Up", "set": {"plane.distance": "35"}}));
    skin_is(&mut s, &at(35.0), true);
}

/// SolidCraft 0.69.0 saved `rebuild-then-edit-lofted-0.69.0.sc`: [`skin`], a Rebuild Surface to 2
/// cubic spans along the splines, which handed the face back with u along them, and an Edit Face
/// made on that face, moving point (2, 0), (15, 0, 0), by 1 in y. A redefine of the rebuild's
/// tolerance keeps the way it hands the face back, so the Edit Face still follows it.
/// One knot at 0.5 makes (0, 0), (5, 5), (15, 0), (25, -5), (30, 0) of the
/// lower spline and (0, 5), (5, 1), (15, 2), (25, 3.5), (30, 0) of the upper.
#[test]
fn a_rebuild_saved_by_0_69_0_keeps_its_directions_when_it_is_redefined() {
    let net: Vec<_> =
        [([0.0, 0.0], [0.0, 5.0]), ([5.0, 5.0], [5.0, 1.0]), ([15.0, 1.0], [15.0, 2.0]), ([25.0, -5.0], [25.0, 3.5]), ([30.0, 0.0], [30.0, 0.0])]
            .iter()
            .map(|(low, high)| vec![[low[0], low[1], 0.0], [high[0], high[1], 30.0]])
            .collect();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rebuild-then-edit-lofted-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    skin_is(&mut s, &net, true);
    let rebuild = json!({"body": "Skin", "faces": [[0, 0, 0]], "degree": {"u": 1, "v": 3}, "spans": {"u": 1, "v": 2}, "tolerance": 0.02});
    run(&mut s, "timeline.redefine", json!({"feature": "Rebuild", "command": "surface.rebuild", "params": rebuild}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    skin_is(&mut s, &net, true);
}

/// The net points of `body`'s face at `at`, sorted, to compare nets as sets of points.
fn sorted_points(s: &mut Session, body: &str, at: [f64; 3]) -> Vec<[f64; 3]> {
    let mut points: Vec<[f64; 3]> = edit_points(s, body, at).into_iter().map(|(_, p)| p).collect();
    sort_points(&mut points);
    points
}

fn sort_points(points: &mut [[f64; 3]]) {
    // Rounded first, so that rounding noise cannot change the order.
    // (adding 0.0 turns -0.0 into 0.0, which `total_cmp` orders apart)
    let key = |p: &[f64; 3]| p.map(|c| (c * 1e6).round() + 0.0);
    points.sort_by(|a, b| {
        let (a, b) = (key(a), key(b));
        a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])).then(a[2].total_cmp(&b[2]))
    });
}

fn face_area(s: &mut Session, body: &str, face: &str) -> f64 {
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"].as_array().and_then(|f| f.iter().find(|f| f["name"] == face)).and_then(|f| f["area"].as_f64()).unwrap_or_else(|| panic!("{face}: {r}"))
}

/// A surface extruded 20 from the lines through `points` on XY, as body `Wall`.
fn extruded_wall(s: &mut Session, points: Value, curves: Value) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(s, "sketch.line", json!({"points": points}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "S1", "curves": curves, "distance": 20, "body_name": "Wall"}));
}

/// Each corner of a flat 10 by 20 wall moved 1 along x, y and z, before and after Reverse
/// Normal: the edges are recorded one way round or the other, and both take the edit. The moved
/// point goes where asked and the others stay. In the wall's plane (x or z) the face is still a
/// quadrilateral. Along z the two upright sides are 20 and 21 (or 19) long, 10 apart: area 205
/// with a top corner raised, 195 with a bottom one. Along x the two level sides are 10 and 11
/// (or 9) long, 20 apart: area 210 at x = 10, 190 at x = 0.
#[test]
fn a_flat_wall_takes_a_moved_corner_either_way_round() {
    let on_wall = [5.0, 0.0, 10.0];
    for reversed in [false, true] {
        for corner in 0..4 {
            for axis in 0..3 {
                let mut s = Session::default();
                extruded_wall(&mut s, json!([[0, 0], [10, 0]]), json!(["l1"]));
                if reversed {
                    run(&mut s, "surface.reverse_normal", json!({"body": "Wall"}));
                }
                let (at, p) = edit_points(&mut s, "Wall", on_wall)[corner];
                let mut want = sorted_points(&mut s, "Wall", on_wall);
                let mut by = [0.0; 3];
                by[axis] = 1.0;
                for q in &mut want {
                    if near(*q, p) {
                        *q = moved(by, p);
                    }
                }
                sort_points(&mut want);
                run(&mut s, "surface.edit_face", json!({"body": "Wall", "face": on_wall, "moves": [{"at": at, "by": by}], "freeform": true}));
                let got: Vec<[f64; 3]> = world_points(&s, "Wall", 0);
                assert!(got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| near(*a, *b)), "{reversed} {p:?} {by:?}: {got:?}");
                let area = match axis {
                    0 => Some(if p[0] > 5.0 { 210.0 } else { 190.0 }),
                    2 => Some(if p[2] > 10.0 { 205.0 } else { 195.0 }),
                    _ => None,
                };
                if let Some(area) = area {
                    let a = face_area(&mut s, "Wall", "F2:side:l1");
                    assert!((a - area).abs() <= 1e-6, "{reversed} {p:?} {by:?}: {a} {area}");
                }
            }
        }
    }
}

/// The net points of face `face` of `body`, sorted.
fn world_points(s: &Session, body: &str, face: usize) -> Vec<[f64; 3]> {
    let world = s.world_state().unwrap();
    let body = world.bodies.iter().find(|b| b.name == body).expect("the body");
    let mut points = crate::kernel::nets::edit_net(&body.body, face, usize::MAX).unwrap().points;
    sort_points(&mut points);
    points
}

/// The same on either wall of two joined lines: each corner raised by 1. The edited wall's area
/// is 205 for a top corner and 195 for a bottom one. The other wall shares the upright edge at
/// x = 10, y = 0: a corner on it takes that wall's corner along, so it has the same area, and a
/// corner off it leaves the other wall at 200.
#[test]
fn either_wall_of_two_joined_lines_takes_a_raised_corner() {
    let walls = [([5.0, 0.0, 10.0], "F2:side:l1", "F2:side:l2"), ([10.0, 5.0, 10.0], "F2:side:l2", "F2:side:l1")];
    for (on, edited, other) in walls {
        for corner in 0..4 {
            let mut s = Session::default();
            extruded_wall(&mut s, json!([[0, 0], [10, 0], [10, 10]]), json!(["l1", "l2"]));
            let (at, p) = edit_points(&mut s, "Wall", on)[corner];
            run(&mut s, "surface.edit_face", json!({"body": "Wall", "face": on, "moves": [{"at": at, "by": [0, 0, 1]}], "freeform": true}));
            let area = if p[2] > 10.0 { 205.0 } else { 195.0 };
            let shared = (p[0] - 10.0).abs() < 1e-9 && p[1].abs() < 1e-9;
            let a = face_area(&mut s, "Wall", edited);
            assert!((a - area).abs() <= 1e-6, "{edited} {p:?}: {a} {area}");
            let (a, want) = (face_area(&mut s, "Wall", other), if shared { area } else { 200.0 });
            assert!((a - want).abs() <= 1e-6, "{other} beside {p:?}: {a} {want}");
        }
    }
}

/// A side wall of a solid box, a top corner moved 1 out square to the wall: the wall is the
/// bilinear face y = -u v over 10 by 10, which adds 100 / 4 = 25 to the box's 1000.
#[test]
fn a_box_wall_corner_moved_square_to_the_wall_adds_its_bilinear_bulge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Box"}));
    let front = [5.0, 0.0, 5.0];
    let (at, _) = edit_points(&mut s, "Box", front).into_iter().find(|(_, p)| p[0] > 5.0 && p[2] > 5.0).expect("a top corner");
    run(&mut s, "surface.edit_face", json!({"body": "Box", "face": front, "moves": [{"at": at, "by": [0, -1, 0]}], "freeform": true}));
    let v = volume(&s, "Box");
    assert!((v - 1025.0).abs() <= 1e-6 * 1025.0, "{v}");
}

/// A prism 40 high on the triangle (0, 0), (60, 0), (0, 60), as body `P`.
fn triangular_prism(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [60, 0], [0, 60]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "P"}));
}

/// The moves of the net points at `corner` (every one of them) of `P`'s face at `on` by `by` up.
fn corner_raised(s: &mut Session, on: [f64; 3], corner: [f64; 3], by: f64) -> Vec<Value> {
    edit_points(s, "P", on).into_iter().filter(|(_, p)| near(*p, corner)).map(|(at, _)| json!({"at": at, "by": [0, 0, by]})).collect()
}

/// The length of the edge of `P` that stands on the origin.
fn upright_at_origin(s: &mut Session) -> f64 {
    let r = run(s, "model.edges", json!({"body": "P"}));
    let on_axis = |p: &Value| p[0].as_f64().is_some_and(|x| x.abs() < 1e-9) && p[1].as_f64().is_some_and(|y| y.abs() < 1e-9);
    let edge = r["edges"].as_array().and_then(|e| e.iter().find(|e| on_axis(&e["start"]) && on_axis(&e["end"])));
    edge.and_then(|e| e["length"].as_f64()).unwrap_or_else(|| panic!("no upright edge at the origin: {r}"))
}

/// #39640: each corner of a prism's flat triangular end moved 1 up or down, and the whole end. Two
/// of the net's four points lie on one corner, and moving it was refused as no closed solid. The
/// end stays flat, so one corner changes the volume, 1800 x 40, by a third of the area, 600, and
/// the whole end by 1800.
#[test]
fn each_corner_of_a_flat_triangle_and_the_whole_of_it_can_be_moved() {
    for z in [0.0, 40.0] {
        let on = [20.0, 20.0, z];
        let corners = [[0.0, 0.0, z], [60.0, 0.0, z], [0.0, 60.0, z]];
        for by in [1.0, -1.0] {
            for picked in [&corners[..1], &corners[1..2], &corners[2..], &corners[..]] {
                let mut s = Session::default();
                triangular_prism(&mut s);
                let mut moves = Vec::new();
                for c in picked {
                    moves.extend(corner_raised(&mut s, on, *c, by));
                }
                run(&mut s, "surface.edit_face", json!({"body": "P", "face": on, "moves": moves, "freeform": true}));
                let added = 600.0 * picked.len() as f64 * if z > 0.0 { by } else { -by };
                let v = volume(&s, "P");
                assert!((v - 72000.0 - added).abs() <= 1e-6 * 72000.0, "{picked:?} by {by}: {v}");
            }
        }
    }
}

/// The same corner on an open surface body, the prism with its wall on y = 0 taken off: no solid
/// is checked there, and the edge standing on the corner kept its old end, 40 long, while the
/// corner had moved up to z = 1. It is 39 long.
#[test]
fn a_flat_triangle_s_corner_takes_its_upright_edge_along_on_an_open_body() {
    let mut s = Session::default();
    triangular_prism(&mut s);
    run(&mut s, "surface.unstitch", json!({"body": "P", "faces": [[30, 0, 20]]}));
    let bottom = [20.0, 20.0, 0.0];
    let moves = corner_raised(&mut s, bottom, [0.0; 3], 1.0);
    run(&mut s, "surface.edit_face", json!({"body": "P", "face": bottom, "moves": moves, "freeform": true}));
    let length = upright_at_origin(&mut s);
    assert!((length - 39.0).abs() <= 1e-9, "{length}");
}

/// A flat triangle stitched along y = 0 to a flat wall under it, whose other edge at the origin,
/// the corner two of the triangle's net points lie on, is an arc. The triangle's other corners
/// move, as they did before #39640, the wall's upright edge at (60, 0), 40 long, with the first
/// of them: the arc's corner stays. That corner itself cannot move: the arc cannot follow it.
#[test]
fn an_arc_on_a_flat_triangle_s_still_corner_does_not_hold_the_other_corners() {
    let bottom = [20.0, 20.0, 0.0];
    let on_the_arc = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [60, 0], [0, 60]], "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "S", "body_name": "P"}));
        run(s, "sketch.create", json!({"plane": "XZ", "name": "W"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 40]]}));
        run(s, "sketch.arc.three_point", json!({"start": [60, 40], "end": [0, 0], "through": [20, 30]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "W", "body_name": "Wall"}));
        run(s, "surface.stitch", json!({"bodies": ["P", "Wall"]}));
    };
    // the wall stands below the triangle (the XZ sketch's y is -Z), so a rise makes the upright longer
    for (corner, upright) in [([60.0, 0.0, 0.0], 41.0), ([0.0, 60.0, 0.0], 40.0)] {
        let mut s = Session::default();
        on_the_arc(&mut s);
        let moves = corner_raised(&mut s, bottom, corner, 1.0);
        assert_eq!(moves.len(), 1, "{moves:?}");
        run(&mut s, "surface.edit_face", json!({"body": "P", "face": bottom, "moves": moves, "freeform": true}));
        let r = run(&mut s, "model.edges", json!({"body": "P"}));
        let at_60 = |p: &Value| p[0].as_f64().is_some_and(|x| (x - 60.0).abs() < 1e-9) && p[1].as_f64().is_some_and(|y| y.abs() < 1e-9);
        let edge = r["edges"].as_array().and_then(|e| e.iter().find(|e| at_60(&e["start"]) && at_60(&e["end"])));
        let length = edge.and_then(|e| e["length"].as_f64()).unwrap_or_else(|| panic!("no upright edge at (60, 0): {r}"));
        assert!((length - upright).abs() <= 1e-9, "{corner:?}: {length}");
    }
    let mut s = Session::default();
    on_the_arc(&mut s);
    let moves = corner_raised(&mut s, bottom, [0.0; 3], 1.0);
    assert_eq!(moves.len(), 2, "{moves:?}");
    let why = refused(&mut s, json!({"body": "P", "face": bottom, "moves": moves, "freeform": true}));
    assert!(why.contains("cannot follow its moved end"), "{why}");
}

/// SolidCraft 0.72.0 saved `edit-face-triangle-corner-open-0.72.0.sc` from the open body above, its
/// upright edge at the moved corner left 40 long. It opens, and built again the edge is 39 long.
#[test]
fn an_open_triangle_edit_saved_by_0_72_0_rebuilds_with_its_upright_edge() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/edit-face-triangle-corner-open-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let r = run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(r["errors"], json!(0), "{r}");
    let length = upright_at_origin(&mut s);
    assert!((length - 39.0).abs() <= 1e-9, "{length}");
}

/// SolidCraft 0.69.0 saved `edit-face-flat-wall-refused-0.69.0.sc` from a flat 10 by 20 loft with
/// an Edit Face raising its net point (1, 1) by 1, the loft then redefined with its sections the
/// other way round, where that release refused the Edit Face (vertices out of canonical order)
/// and left the wall flat, area 200. This build makes the edit: point (1, 1) is now the corner
/// (0, 0, 0), so the left side is 19 long and the right 20, 10 apart: area 195. Opened, the
/// design is shown as saved, its recheck says the wall came out differently, and Undo shows it
/// rebuilt.
#[test]
fn a_refused_wall_edit_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/edit-face-flat-wall-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = face_area(&mut opened, "Wall", "F4:side:l1");
    assert!((saved - 200.0).abs() <= 1e-6, "shown as 0.69.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Wall came out differently"), "{said}");
    // Kept as saved, the wall is a base feature's body, whose one face has that feature's name.
    let faces = run(&mut opened, "model.faces", json!({"body": "Wall"}));
    assert_eq!(faces["faces"].as_array().map(Vec::len), Some(1), "{faces}");
    let kept = faces["faces"][0]["area"].as_f64().unwrap();
    assert!((kept - 200.0).abs() <= 1e-6, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = face_area(&mut opened, "Wall", "F4:side:l1");
    assert!((rebuilt - 195.0).abs() <= 1e-6, "rebuilt with the edit: {rebuilt}");
}

/// A prism 10 mm tall on the closed outline `corners` in the XY plane.
fn prism(s: &mut Session, name: &str, corners: Value) {
    run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name} outline")}));
    run(s, "sketch.line", json!({"points": corners, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": format!("{name} outline"), "distance": 10, "body_name": name}));
}

/// Every number of a `model.control_net` reply that says what the net is and which way it runs:
/// the degrees and counts, then the knots, points and weights.
fn net_numbers(net: &Value) -> Vec<f64> {
    fn gather(v: &Value, out: &mut Vec<f64>) {
        match v {
            Value::Array(a) => a.iter().for_each(|x| gather(x, out)),
            v => out.push(v.as_f64().unwrap_or_else(|| panic!("{v} in a net"))),
        }
    }
    let mut out = Vec::new();
    for key in ["degree", "count", "knots"] {
        gather(&net[key]["u"], &mut out);
        gather(&net[key]["v"], &mut out);
    }
    gather(&net["control_points"], &mut out);
    if !net["weights"].is_null() {
        gather(&net["weights"], &mut out);
    }
    out
}

/// Whether two nets are one, point for point in the same places, within 1e-9 mm.
fn same_net(a: &Value, b: &Value) -> bool {
    let (x, y) = (net_numbers(a), net_numbers(b));
    a["surface"] == b["surface"] && x.len() == y.len() && x.iter().zip(&y).all(|(p, q)| (p - q).abs() <= 1e-9)
}

/// Convert to NURBS puts a face on the net Edit Face moves on it (`model.control_net` with `edit`):
/// the same points at the same indices, weights, knots and direction, untrimmed. A box's six
/// faces, a trapezoid's and a triangle's ends, and the round face of a cylinder, a cone, a sphere
/// and a torus. So an edit saved on the net before the conversion lands on the same points after.
#[test]
fn a_converted_face_has_the_net_edit_face_moved() {
    let boxed = json!({"length": 10, "width": 20, "height": 30, "corner": [1, -2, 3], "body_name": "B"});
    let round = |more: Value| {
        let mut p = json!({"radius": 10, "height": 20, "base": [0, 0, 0], "body_name": "B"});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    };
    let cases: [(&str, Value, Value); 7] = [
        ("solid.box", boxed, json!([[6, 8, 33], [6, 8, 3], [11, 8, 18], [1, 8, 18], [6, 18, 18], [6, -2, 18]])),
        ("trapezoid", json!([[0, 0], [20, 0], [15, 10], [5, 10]]), json!([[10, 5, 10], [10, 5, 0]])),
        ("triangle", json!([[0, 0], [20, 0], [0, 10]]), json!([[3, 3, 10], [3, 3, 0]])),
        ("solid.cylinder", round(json!({"axis": "Z"})), json!([[10, 0, 10]])),
        ("solid.cone", round(json!({"height": 10})), json!([[5, 0, 5]])),
        ("solid.sphere", json!({"radius": 5, "center": [1, 2, 3], "body_name": "B"}), json!([[6, 2, 3]])),
        ("solid.torus", json!({"major": 10, "minor": 2, "body_name": "B"}), json!([[12, 0, 0]])),
    ];
    for (what, made, picks) in cases {
        let mut s = Session::default();
        if what.starts_with("solid.") {
            run(&mut s, what, made);
        } else {
            prism(&mut s, "B", made);
        }
        let read = |s: &mut Session, at: &Value, edit: bool| run(s, "model.control_net", json!({"body": "B", "face": at, "edit": edit}));
        let faces = picks.as_array().unwrap().clone();
        let before: Vec<Value> = faces.iter().map(|at| read(&mut s, at, true)).collect();
        let v = volume(&s, "B");
        run(&mut s, "surface.convert_to_nurbs", json!({"body": "B", "faces": picks}));
        for (at, was) in faces.iter().zip(&before) {
            // the plain read, which takes spline faces only, and the edit's own
            for edit in [false, true] {
                let now = read(&mut s, at, edit);
                assert!(same_net(was, &now), "{what} at {at}, edit {edit}: {was} became {now}");
                assert_eq!((&now["trimmed"], &now["editable"]["ok"]), (&json!(false), &json!(true)), "{what} at {at}: {now}");
            }
        }
        assert!((volume(&s, "B") - v).abs() <= 1e-6 * v, "{what}");
    }
}

/// A saved freeform Edit Face with a Convert to NURBS of the same face put before it keeps its
/// shape: the same net, each point at its place, and the same volume, with no warning. On a flat
/// 2 by 2 net nothing else would tell the wrong corner. One corner of a 10 mm cube's top raised by 2
/// adds the bilinear hat's 2·100/4 = 50 mm³; then a corner of a trapezoid's and of a triangle's top,
/// and a cylinder's side widened at its top.
#[test]
fn a_convert_put_before_a_saved_freeform_edit_keeps_its_shape() {
    let lifted = |at: [usize; 2]| json!([{"at": at, "by": [0, 0, 2]}]);
    for what in ["box", "trapezoid", "triangle", "cylinder"] {
        let mut s = Session::default();
        let (face, moves) = match what {
            "box" => {
                run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "B"}));
                (json!([5, 5, 10]), lifted([0, 0]))
            }
            "trapezoid" => {
                prism(&mut s, "B", json!([[0, 0], [20, 0], [15, 10], [5, 10]]));
                (json!([10, 5, 10]), lifted([0, 0]))
            }
            // the u = 0 side is the corner the triangle's collapsed side lies on
            "triangle" => {
                prism(&mut s, "B", json!([[0, 0], [20, 0], [0, 10]]));
                (json!([3, 3, 10]), lifted([1, 0]))
            }
            _ => {
                run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "B"}));
                let top = edit_points(&mut s, "B", [10.0, 0.0, 10.0]).into_iter().filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9);
                let moves: Vec<Value> = top.map(|(at, p)| json!({"at": at, "by": [0.5 * p[0], 0.5 * p[1], 0.0]})).collect();
                (json!([10, 0, 10]), json!(moves))
            }
        };
        run(&mut s, "surface.edit_face", json!({"face": face, "body": "B", "moves": moves, "freeform": true}));
        // the edited face is the body's one spline: its net
        let edited = |s: &Session| {
            let world = s.world_state().unwrap();
            let b = &world.body("B").unwrap().body;
            let nets: Vec<_> = (0..b.face_count()).filter_map(|f| crate::kernel::nets::face_net(b, f, usize::MAX).ok()).collect();
            assert_eq!(nets.len(), 1, "one spline face");
            nets.into_iter().next().unwrap()
        };
        let (before, v) = (edited(&s), volume(&s, "B"));
        if what == "box" {
            assert!((v - 1050.0).abs() <= 1e-6 * 1050.0, "{v}");
        }
        let edit_at = s.doc.features.len() - 1;
        run(&mut s, "timeline.rollback", json!({"position": edit_at}));
        run(&mut s, "surface.convert_to_nurbs", json!({"body": "B", "faces": [face]}));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        assert_eq!(s.doc.features.len(), edit_at + 2, "{what}: the conversion stands before the edit");
        for r in &s.model.results {
            assert!(r.error.is_none(), "{what}: {:?}", r.error);
        }
        let last = s.model.results.last().unwrap();
        assert!(last.warning.is_none(), "{what}: {:?}", last.warning);
        let after = edited(&s);
        assert_eq!((after.degree, after.count), (before.degree, before.count), "{what}");
        for (k, (a, b)) in after.points.iter().zip(&before.points).enumerate() {
            assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9), "{what}: net point {k} at {a:?}, was {b:?}");
        }
        assert!((volume(&s, "B") - v).abs() <= 1e-6 * v, "{what}: {} was {v}", volume(&s, "B"));
    }
}

/// A plane whose net can't be all of it after a conversion says so, twice. A 60° sector (radius 10,
/// from 30° to 90°) cut from a quarter disc has an arc cut from a longer one: a rational arc of 90°
/// with weights 1, 1/√2, 1 has a smaller weight inside it than at its end, so the cut arc's end
/// weights differ, and the net, which has even ones, runs along the arc at another pace. Edit Face
/// takes the sector's net before (2 by 3 points: the centre's row, then the arc's). Convert to NURBS
/// put before that edit replies `trimmed: true` and keeps the area (π·10²/6 = 52.360 mm²), and the
/// edit then fails, naming the trim and the conversion. (Edit Face refuses the other 60° sector, from
/// 0° to 60°, before any conversion: #36725.)
#[test]
fn a_saved_edit_after_a_conversion_that_trims_its_face_says_so() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [0, 0], [10, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "sweep": 90}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
    let cut = run(&mut s, "sketch.line", json!({"points": [[0, 0], ["20*cos(30)", "20*sin(30)"]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "T", "curves": [cut], "distance": 5, "direction": "symmetric", "body_name": "W"}));
    let face = json!([3, 6, 0]);
    run(&mut s, "surface.trim", json!({"body": "P", "tool": {"body": "W"}, "keep": face}));
    let net = run(&mut s, "model.control_net", json!({"body": "P", "face": face, "edit": true}));
    assert_eq!((&net["count"], &net["trimmed"]), (&json!({"u": 2, "v": 3}), &json!(false)), "{net}");
    run(&mut s, "surface.edit_face", json!({"face": face, "body": "P", "moves": [{"at": [1, 1], "by": [0, 0, 2]}], "freeform": true}));
    let edit_at = s.doc.features.len() - 1;
    run(&mut s, "timeline.rollback", json!({"position": edit_at}));
    let r = run(&mut s, "surface.convert_to_nurbs", json!({"body": "P", "faces": [face]}));
    let f = &r["faces"][0];
    assert_eq!((&f["now"], &f["trimmed"], &f["exact"]), (&json!("spline"), &json!(true), &json!(true)), "{r}");
    let area = std::f64::consts::PI * 100.0 / 6.0;
    assert!((f["area_mm2_after"].as_f64().unwrap() - area).abs() <= 1e-6 * area, "{r}");
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let error = format!("{:?}", s.model.results.last().unwrap().error);
    assert!(error.contains("now trimmed") && error.contains("Convert to NURBS"), "{error}");
}

/// `edit-face-triangle-0.70.0.sc`, saved by the 0.70.0 release CLI: a prism 8 mm tall on the
/// triangle with two sides of 20 at 60° (100√3 mm²), one corner of its top raised by 2 by a freeform
/// Edit Face (its area by 2/3 on average: 200/√3 mm³ more), then a hole of radius 1 and
/// 3 mm deep in its bottom (3π mm³). The top's net has a side in the triangle's first corner, whose
/// two points 0.70.0 left 8e-10 mm apart and the edit put on the second; they are one point now, the
/// first. The design is evaluated again on open and gives the same body, its points moved by no more
/// than that gap.
#[cfg(feature = "solidcore")]
#[test]
fn an_edit_face_of_a_triangle_saved_by_0_70_0_opens_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/edit-face-triangle-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let net = |s: &Session| {
        let world = s.world_state().unwrap();
        let b = &world.body("P").unwrap().body;
        let nets: Vec<_> = (0..b.face_count()).filter_map(|f| crate::kernel::nets::face_net(b, f, usize::MAX).ok()).collect();
        assert_eq!(nets.len(), 1, "one spline face");
        nets.into_iter().next().unwrap()
    };
    let saved = net(&s);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the rebuild evaluates the design again");
    assert!(!said.contains("failed") && !said.contains("refused"), "{said}");
    // where the rebuild came out differently the saved body is shown again: Undo gives the rebuilt
    // one, so what is checked below is always the rebuild
    if said.contains("came out differently") {
        run(&mut s, "edit.undo", json!({}));
    }
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "the rebuild fails: {errors:?}");
    let now = net(&s);
    assert_eq!((now.degree, now.count, &now.ties), (saved.degree, saved.count, &saved.ties));
    assert_eq!(now.point(0, 0), now.point(0, 1), "the side in the corner is one point");
    for (a, b) in now.points.iter().zip(&saved.points) {
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9), "{a:?} was {b:?}");
    }
    let area = 100.0 * 3.0_f64.sqrt();
    let want = 8.0 * area + 2.0 * area / 3.0 - 3.0 * std::f64::consts::PI;
    assert!((volume(&s, "P") - want).abs() <= 1e-6 * want, "{} not {want}", volume(&s, "P"));
}

/// A 10 x 10 x 10 box and the parameter `lift` (2 mm), with the four corner points of the box's
/// top, on its exact form, as `[i, j]`.
fn box_and_lift(s: &mut Session) -> Vec<[usize; 2]> {
    run(s, "parameters.add", json!({"name": "lift", "expression": "2 mm"}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    edit_points(s, "Box", TOP).into_iter().map(|(at, _)| at).collect()
}

const TOP: [f64; 3] = [5.0, 5.0, 10.0];

fn set_lift(s: &mut Session, expression: &str) {
    run(s, "parameters.change", json!({"name": "lift", "expression": expression}));
}

#[track_caller]
fn box_is(s: &Session, when: &str, want: f64) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    let v = volume(s, "Box");
    assert!((v - want).abs() <= 1e-6 * want, "{when}: {v}, want {want}");
}

/// The top of a box raised by a parameter is a box as tall as the parameter says, 100 mm² times
/// 10 mm and the lift, whatever the parameter is changed to: zero gives the box back. A move given
/// as numbers beside it stays as it was, and the expression is saved and opened again.
#[test]
fn a_move_given_as_an_expression_follows_its_parameter() {
    let mut s = Session::default();
    let top = box_and_lift(&mut s);
    let mut moves: Vec<Value> = top.iter().map(|at| json!({"at": at, "by": [0, 0, "lift * 2"]})).collect();
    moves.extend(top.iter().map(|at| json!({"at": at, "by": [0, 0, 1]})));
    let r = run(&mut s, "surface.edit_face", json!({"face": TOP, "body": "Box", "moves": moves, "freeform": true}));
    assert!((r["largest_move_mm"].as_f64().unwrap_or(f64::NAN) - 5.0).abs() < 1e-12, "2 x 2 + 1: {r}");
    box_is(&s, "lift 2", 1500.0);
    set_lift(&mut s, "7 mm");
    box_is(&s, "lift 7", 2500.0);
    set_lift(&mut s, "0 mm");
    box_is(&s, "lift 0", 1100.0);
    let kept = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::EditFace { driven, .. } => Some(driven.clone()),
        _ => None,
    });
    let kept = kept.expect("the Edit Face");
    assert_eq!(kept.len(), 1, "one expression, one entry: {kept:?}");
    assert_eq!((kept[0].by[2].as_str(), kept[0].points.len()), ("lift * 2", 4), "{kept:?}");

    let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
    let doc: solidcraft_doc::Document = serde_json::from_value(saved).unwrap();
    assert!(doc.features.iter().any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::EditFace { driven, .. } if *driven == kept)));
}

/// A move given as an expression names a point of the net the edit was made on, and Convert to
/// NURBS puts a face on that net: with the conversion before the edit, there from the start or put
/// there later, the same corner of a 10 mm cube's top follows the parameter. A corner raised by h
/// raises the top by a quarter of it on average: 100·h/4 mm³ more.
#[test]
fn a_move_given_as_an_expression_keeps_its_point_over_a_conversion() {
    for later in [false, true] {
        let mut s = Session::default();
        let top = box_and_lift(&mut s);
        let at = top[1];
        let (_, corner) = edit_points(&mut s, "Box", TOP)[1];
        let convert = |s: &mut Session| run(s, "surface.convert_to_nurbs", json!({"body": "Box", "faces": [TOP]}));
        if !later {
            convert(&mut s);
        }
        // a converted face is a spline, so its edit needs no `freeform`
        let moves = json!([{"at": at, "by": [0, 0, "2 * lift"]}]);
        run(&mut s, "surface.edit_face", json!({"face": TOP, "body": "Box", "moves": moves, "freeform": later}));
        if later {
            let edit_at = s.doc.features.len() - 1;
            run(&mut s, "timeline.rollback", json!({"position": edit_at}));
            convert(&mut s);
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
        }
        for (lift, rise) in [("2 mm", 4.0), ("3 mm", 6.0), ("-1 mm", -2.0)] {
            set_lift(&mut s, lift);
            let when = format!("later {later}, lift {lift}");
            box_is(&s, &when, 1000.0 + 25.0 * rise);
            let world = s.world_state().unwrap();
            let b = &world.body("Box").unwrap().body;
            let nets: Vec<_> = (0..b.face_count()).filter_map(|f| crate::kernel::nets::face_net(b, f, usize::MAX).ok()).collect();
            let [net] = nets.as_slice() else { panic!("{when}: {} spline faces", nets.len()) };
            let off: Vec<_> = net.points.iter().filter(|p| (p[2] - 10.0).abs() > 1e-9).collect();
            assert!(matches!(off.as_slice(), [p] if near(**p, moved([0.0, 0.0, rise], corner))), "{when}: {off:?}, from {corner:?}");
        }
    }
}

/// In an inch design a number in a move is in mm, as it always was, beside an expression too; text
/// without a unit is in inches, as in every other length.
#[test]
fn a_number_beside_an_expression_stays_in_mm_in_an_inch_design() {
    for (by, rise) in [(json!([0, 0, 2]), 2.0), (json!([0, 0, "2"]), 50.8), (json!([0, 0, "lift"]), 2.0)] {
        let mut s = Session::default();
        let top = box_and_lift(&mut s);
        run(&mut s, "document.units", json!({"units": "in"}));
        let moves: Vec<Value> = top.iter().map(|at| json!({"at": at, "by": by})).collect();
        run(&mut s, "surface.edit_face", json!({"face": TOP, "body": "Box", "moves": moves, "freeform": true}));
        box_is(&s, &by.to_string(), 100.0 * (10.0 + rise));
    }
    // Along the top by 3 mm and up by the lift: each wall leans, the volume is the box's height.
    let mut s = Session::default();
    let top = box_and_lift(&mut s);
    run(&mut s, "document.units", json!({"units": "in"}));
    let moves: Vec<Value> =
        top.iter().map(|at| json!({"at": at, "by": [0, 0, "lift"]})).chain(top.iter().map(|at| json!({"at": at, "by": [0, 0, 3]}))).collect();
    run(&mut s, "surface.edit_face", json!({"face": TOP, "body": "Box", "moves": moves, "freeform": true}));
    box_is(&s, "3 mm and the lift", 1500.0);
}

/// An expression is checked like a number, whatever it comes to now: a point a lock holds and one
/// past the net are refused though the move is zero, and so is a name the design doesn't have.
#[test]
fn an_expression_is_refused_where_a_number_is() {
    let mut s = Session::default();
    panel(&mut s);
    run(&mut s, "parameters.add", json!({"name": "lift", "expression": "0 mm"}));
    let (_, before) = net(&mut s);
    let one = |at: [u64; 2], by: &str| json!({"face": ON_PANEL, "moves": [{"at": at, "by": [0, by, 0]}], "locks": {"v_min": "g1", "u_min": "g1"}});
    assert!(refused(&mut s, one([1, 1], "lift")).contains("lock"));
    assert!(refused(&mut s, one([40, 1], "lift")).contains("outside the net"));
    assert!(refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, "missing", 0]}]})).contains("missing"));
    assert_eq!(net(&mut s).1, before, "nothing was changed");
}

/// An edit given as an expression, moved with its panel into a component turned a quarter turn
/// about X, keeps its place in the world, and still follows its parameter along the direction it
/// was given: the moved point goes on along the world's Y and Z, not the component's.
#[test]
fn an_expression_moved_into_a_turned_component_keeps_its_direction() {
    let mut s = Session::default();
    panel(&mut s);
    run(&mut s, "parameters.add", json!({"name": "lift", "expression": "2 mm"}));
    let plain = world_net(&s);
    run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, "2 * lift", 3]}]}));
    let before = world_net(&s);
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": placed, "translate": [0, 50, 0], "axis": [1, 0, 0], "angle": "90 deg", "capture": true, "move_grounded": true}),
    );
    run(&mut s, "component.move_features", json!({"features": features, "component": part}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "every feature still builds");
    let apart = |a: &[[f64; 3]], b: &[[f64; 3]]| {
        a.iter().zip(b).map(|(a, b)| [a[0] - b[0], a[1] - b[1], a[2] - b[2]]).filter(|d| d.iter().any(|c| c.abs() > 1e-9)).collect::<Vec<_>>()
    };
    assert_eq!(apart(&world_net(&s), &before), Vec::<[f64; 3]>::new(), "the edit is where it was");
    set_lift(&mut s, "5 mm");
    // The rebuilt face can list the same net with u and v the other way round: points are told
    // apart by where they are, not by their place in the list.
    let after = world_net(&s);
    let only_in = |a: &[[f64; 3]], b: &[[f64; 3]]| a.iter().copied().filter(|p| !b.iter().any(|q| near(*p, *q))).collect::<Vec<_>>();
    let (left, came) = (only_in(&plain, &after), only_in(&after, &plain));
    let ([from], [to]) = (left.as_slice(), came.as_slice()) else { panic!("one point moved: {left:?} to {came:?}") };
    let by = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    assert!(near(by, [0.0, 10.0, 3.0]), "by (0, 2 x 5, 3): {by:?}");
}

/// Form mode: the whole top raised by an expression, then by a number. Undo and Redo take the
/// expression with them, and Finish keeps it: the box is 10 mm, the lift and 1 mm tall.
#[test]
fn form_mode_keeps_a_move_s_expression_through_undo_and_finish() {
    for points in ["surface", "control"] {
        let mut s = Session::default();
        box_and_lift(&mut s);
        let opened = run(&mut s, "form.edit_face", json!({"face": TOP, "body": "Box", "freeform": true}));
        let ids: Vec<usize> = (0..opened["points"].as_array().unwrap().len()).collect();
        let kept = |s: &Session| s.forms_prototype.as_ref().map_or(0, |f| f.driven.len());
        run(&mut s, "form.edit_face.move", json!({"vertices": ids, "by": [0, 0, "lift"], "points": points}));
        assert_eq!(kept(&s), 1);
        run(&mut s, "form.prototype.undo", json!({}));
        assert_eq!(kept(&s), 0, "Undo takes the expression back");
        let r = run(&mut s, "form.prototype.redo", json!({}));
        assert_eq!(kept(&s), 1, "Redo brings it again");
        let up: Vec<[f64; 3]> =
            serde_json::from_value::<Vec<[f64; 3]>>(r["points"].clone()).unwrap().iter().map(|p| [p[0], p[1], p[2] + 1.0]).collect();
        assert!(up.iter().all(|p| (p[2] - 13.0).abs() < 1e-9), "the cage shows the lift: {up:?}");
        run(&mut s, "form.prototype.set_vertices", json!({"vertices": ids, "positions": up}));
        run(&mut s, "form.prototype.commit", json!({}));
        box_is(&s, points, 1300.0);
        set_lift(&mut s, "5 mm");
        box_is(&s, points, 1600.0);
    }
}

/// Form mode, weights: two corners of the top take all of the lift and two take half, so the top
/// leans and the box is on average 10 mm and three quarters of the lift tall. A Form that edits no
/// face keeps no expressions.
#[test]
fn form_mode_moves_points_by_their_share_of_an_expression() {
    let mut s = Session::default();
    box_and_lift(&mut s);
    let opened = run(&mut s, "form.edit_face", json!({"face": TOP, "body": "Box", "freeform": true}));
    let points: Vec<[f64; 3]> = serde_json::from_value(opened["points"].clone()).unwrap();
    let ids: Vec<usize> = (0..points.len()).collect();
    let weights: Vec<f64> = points.iter().map(|p| if p[0] < 5.0 { 1.0 } else { 0.5 }).collect();
    run(&mut s, "form.edit_face.move", json!({"vertices": ids, "weights": weights, "by": [0, 0, "lift"], "points": "control"}));
    run(&mut s, "form.prototype.commit", json!({}));
    box_is(&s, "lift 2", 1150.0);
    set_lift(&mut s, "4 mm");
    box_is(&s, "lift 4", 1300.0);

    let mut form = Session::default();
    run(&mut form, "form.prototype.create", json!({"primitive": "box"}));
    let other = form.execute("form.edit_face.move", &json!({"vertices": [0], "by": [0, 0, "1 mm"]}));
    assert!(other.is_err_and(|e| e.to_string().contains("only Edit Face")));
}

/// A box whose top an Edit Face raised by 2 mm, saved by 0.69.0 and by 0.70.0, before moves could
/// be expressions: it opens as it was saved (100 mm² x 12 mm), and rebuilds the same way when the
/// box's height changes from 10 to 14 mm.
#[test]
fn an_edit_face_saved_by_a_release_opens_and_rebuilds_as_before() {
    for file in ["edit-face-raised-0.69.0.sc", "edit-face-raised-0.70.0.sc"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        box_is(&s, file, 1200.0);
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{file}: {said}");
        box_is(&s, file, 1200.0);
        run(&mut s, "parameters.change", json!({"name": "h", "expression": "14 mm"}));
        box_is(&s, file, 1600.0);
    }
}

/// The open Edit Face of [`box_and_lift`]'s top, all its points up by `lift`.
fn lift_in_form(s: &mut Session) -> Vec<usize> {
    box_and_lift(s);
    let opened = run(s, "form.edit_face", json!({"face": TOP, "body": "Box", "freeform": true}));
    let ids: Vec<usize> = (0..opened["points"].as_array().unwrap().len()).collect();
    run(s, "form.edit_face.move", json!({"vertices": ids, "by": [0, 0, "lift"], "points": "control"}));
    ids
}

/// An autosave of an open Edit Face brings back the face it edits and its expressions, those Undo
/// and Redo bring back too: Finish makes the Edit Face (100 mm² x 12 mm), which follows. A saved
/// source whose net or moves don't fit its cage is refused.
#[test]
fn an_autosaved_edit_face_comes_back_with_its_expressions() {
    let mut s = Session::default();
    let ids = lift_in_form(&mut s);
    run(&mut s, "form.edit_face.move", json!({"vertices": ids, "by": [0, 0, "2 * lift"], "points": "control"}));
    run(&mut s, "form.prototype.undo", json!({}));
    let bytes = crate::recovery::capture_bytes(&s).unwrap();
    let mut back = crate::recovery::restore_bytes(&bytes, None).unwrap();
    let kept = |s: &Session| s.forms_prototype.as_ref().unwrap().driven.clone();
    assert_eq!(kept(&back), kept(&s));
    assert_eq!(back.forms_prototype.as_ref().unwrap().edit_face, s.forms_prototype.as_ref().unwrap().edit_face);
    run(&mut back, "form.prototype.redo", json!({}));
    assert_eq!(kept(&back).len(), 2);
    run(&mut back, "form.prototype.undo", json!({}));
    run(&mut back, "form.prototype.commit", json!({}));
    box_is(&back, "lift 2", 1200.0);
    set_lift(&mut back, "5 mm");
    box_is(&back, "lift 5", 1500.0);

    use crate::forms_prototype::draft::Draft;
    let draft = Draft::capture(s.forms_prototype.as_ref().unwrap(), false).encode().unwrap();
    let draft: Value = serde_json::from_slice(&draft).unwrap();
    assert!(Draft::restore(&s, &serde_json::to_vec(&draft).unwrap()).is_ok());
    for (at, wrong) in [
        ("/edit_face/count/0", json!(9)),
        ("/edit_face/point_of/0", json!(999)),
        ("/edit_face/start", json!([])),
        ("/edit_face", Value::Null),
        ("/source/driven/0/shares/0/0", json!(999)),
        ("/source/driven/0/by/0", json!("1".repeat(5000))),
    ] {
        let mut bad = draft.clone();
        *bad.pointer_mut(at).unwrap() = wrong;
        assert!(Draft::restore(&s, &serde_json::to_vec(&bad).unwrap()).is_err(), "{at}");
    }
}

/// A parameter renamed while Edit Face is open is renamed in its moves, undone ones too; a rename
/// refused with the rest of its command is not; and it can't be deleted from under them.
#[test]
fn an_open_edit_face_follows_its_parameters_name() {
    let mut s = Session::default();
    lift_in_form(&mut s);
    let named = |s: &Session| s.forms_prototype.as_ref().unwrap().driven[0].by[2].to_string();
    let refused = s.execute("parameters.change", &json!({"name": "lift", "new_name": "up", "expression": "no_such_name + 1"}));
    assert!(refused.is_err());
    assert_eq!(named(&s), "lift");
    let deleted = s.execute("parameters.delete", &json!({"name": "lift"}));
    assert!(deleted.is_err_and(|e| e.to_string().contains("the open Edit Face")));
    run(&mut s, "form.prototype.undo", json!({}));
    run(&mut s, "parameters.rename", json!({"name": "lift", "new_name": "rise"}));
    run(&mut s, "form.prototype.redo", json!({}));
    assert_eq!(named(&s), "rise");
    // Undo of the rename would leave the moves with a name nothing has: refused, nothing changed.
    let undone = s.execute("edit.undo", &json!({}));
    assert!(undone.is_err_and(|e| e.to_string().contains("`rise`")));
    assert!(named(&s) == "rise" && s.doc.has_parameter("rise"));
    run(&mut s, "form.prototype.commit", json!({}));
    box_is(&s, "rise 2", 1200.0);
    run(&mut s, "parameters.change", json!({"name": "rise", "expression": "5 mm"}));
    box_is(&s, "rise 5", 1500.0);
}

/// The design's unit changed while Edit Face is open: a kept number keeps the size it had, in a
/// move Undo took back and on a turned body too. The box's top goes up by `lift + 1`: 2 mm and 1
/// mm (1300 mm3), or 2 mm and 1 inch (100 mm2 x 37.4 mm); with `lift` at 5 mm later, 3 more.
#[test]
fn an_open_edit_face_keeps_its_size_when_the_design_units_change() {
    for (from, to, tall) in [("mm", "in", 13.0), ("mm", "cm", 13.0), ("in", "mm", 37.4), ("in", "ft", 37.4)] {
        for undone in [false, true] {
            let mut s = Session::default();
            box_and_lift(&mut s);
            run(&mut s, "document.units", json!({"units": from}));
            run(&mut s, "form.edit_face", json!({"face": TOP, "body": "Box", "freeform": true}));
            run(&mut s, "form.edit_face.move", json!({"vertices": [0, 1, 2, 3], "by": [0, 0, "lift + 1"], "points": "control"}));
            if undone {
                run(&mut s, "form.prototype.undo", json!({}));
            }
            run(&mut s, "document.units", json!({"units": to}));
            if undone {
                run(&mut s, "form.prototype.redo", json!({}));
            }
            let when = format!("{from} to {to}, undone {undone}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().driven[0].by[2].to_string(), format!("lift + 1 {from}"), "{when}");
            run(&mut s, "form.prototype.commit", json!({}));
            box_is(&s, &when, 100.0 * tall);
            set_lift(&mut s, "5 mm");
            box_is(&s, &when, 100.0 * (tall + 3.0));
        }
    }
}

/// A count is a length in the design's unit too. A number whose unit can't be written in refuses
/// the change of units, and so does an Undo or Redo over one: nothing is changed by it.
#[test]
fn a_change_of_units_that_would_resize_an_open_edit_face_is_refused() {
    let open = |s: &mut Session, by: &str| {
        run(s, "form.edit_face", json!({"face": TOP, "body": "Box", "freeform": true}));
        run(s, "form.edit_face.move", json!({"vertices": [0, 1, 2, 3], "by": [0, 0, by], "points": "control"}));
    };
    let kept = |s: &Session| s.forms_prototype.as_ref().unwrap().driven[0].by[2].to_string();
    let mut s = Session::default();
    box_and_lift(&mut s);
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    open(&mut s, "n");
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "form.prototype.commit", json!({}));
    box_is(&s, "n", 1300.0);

    let mut s = Session::default();
    box_and_lift(&mut s);
    open(&mut s, "max(lift, 1)");
    let changed = s.execute("document.units", &json!({"units": "in"}));
    assert!(changed.is_err_and(|e| e.to_string().contains("`max(lift, 1)`")));
    assert_eq!((s.doc.units.as_str(), kept(&s).as_str()), ("mm", "max(lift, 1)"));

    // mm, then inches, then Edit Face: Undo would make the inch a millimetre.
    let mut s = Session::default();
    box_and_lift(&mut s);
    run(&mut s, "document.units", json!({"units": "in"}));
    open(&mut s, "lift + 1");
    let undone = s.execute("edit.undo", &json!({}));
    assert!(undone.is_err_and(|e| e.to_string().contains("`lift + 1`")));
    assert_eq!((s.doc.units.as_str(), kept(&s).as_str()), ("in", "lift + 1"));
    // With its unit written it reads the same either way, so Undo goes on.
    run(&mut s, "form.prototype.close", json!({}));
    open(&mut s, "lift + 1 in");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.units, "mm");
    run(&mut s, "form.prototype.commit", json!({}));
    box_is(&s, "undone", 3740.0);
}

/// A cage point half a millimetre from the farthest place one may be still moves back in by an
/// expression, and a move past it is refused.
#[test]
fn a_move_by_an_expression_is_limited_only_where_it_goes() {
    for points in ["control", "surface"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
        let opened = run(&mut s, "form.edit_face", json!({"face": TOP, "body": "Box", "freeform": true}));
        let far = json!([99_999.5, 0, 0]);
        assert!(opened["points"].as_array().unwrap().len() > 1);
        run(&mut s, "form.prototype.set_vertices", json!({"vertices": [0], "positions": [far]}));
        run(&mut s, "form.edit_face.move", json!({"vertices": [0], "by": ["-0.1 mm", 0, 0], "points": points}));
        let x = s.forms_prototype.as_ref().unwrap().control_positions()[0].x;
        assert!(x < 99_999.5, "{points}: {x}");
        assert!(s.execute("form.edit_face.move", &json!({"vertices": [0], "by": ["9 mm", 0, 0], "points": points})).is_err());
    }
}

/// #38985: a face picked on a mesh body is refused by Edit Face, on the model and in Form mode, and
/// by Rebuild Surface as one of a mesh, naming the body and Convert Mesh. Beside the body the pick
/// still finds nothing.
#[test]
fn a_face_picked_on_a_mesh_body_is_refused_as_a_mesh() {
    let dir = std::env::temp_dir().join(format!("solidcraft-38985-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("block.stl");
    let mut made = Session::default();
    run(&mut made, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]}));
    run(&mut made, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap();
    let asks = |at: Value| {
        [
            ("form.edit_face", json!({"face": at, "freeform": true})),
            ("surface.edit_face", json!({"face": at, "freeform": true, "moves": [{"at": [1, 1], "by": [0, 0, 1]}]})),
            ("surface.rebuild", json!({"faces": [at], "degree": {"u": 3, "v": 3}, "spans": {"u": 4, "v": 4}, "tolerance": 0.01})),
        ]
    };
    for (command, params) in asks(json!([10, 10, 10])) {
        let e = s.execute(command, &params).unwrap_err().to_string();
        assert!(e.contains(&format!("`{mesh}` is a mesh body")) && e.contains("Convert Mesh"), "{command}: {e}");
    }
    for (command, params) in asks(json!([10, 10, 60])) {
        let e = s.execute(command, &params).unwrap_err().to_string();
        assert!(e.contains("no face of a shown body"), "{command}: {e}");
    }
}

/// The control-point cubic of [`cubic`] on XY, its start at (0, `y`), extruded 20 mm up: the sheet
/// `name`, its net the cubic's points at z = 0 and 20. Its curve is 32.748039594 mm long (the
/// integral of its speed, by Simpson's rule).
fn wall(s: &mut Session, name: &str, y: i32) {
    let sketch = format!("{name} sketch");
    run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
    let r = run(s, "sketch.spline.control_point", json!({"points": [[0, y], [10, y + 10], [20, y - 10], [30, y]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": sketch, "curves": [r["curves"][0]], "distance": 20, "body_name": name}));
}

/// The length of a [`wall`]'s curve, mm.
const WAVE: f64 = 32.748_039_594_318_76;

/// `surface.trim` of `Wall` by the plane through `origin` square to `normal`, keeping the corner at
/// (0, 0, 0), with or without a surface of its own for the face left.
fn trim_wall(s: &mut Session, origin: [f64; 3], normal: [f64; 3], shrink: bool) -> Value {
    let plane = json!({"origin": origin, "normal": normal});
    run(s, "surface.trim", json!({"body": "Wall", "plane": plane, "keep": [0, 0, 0], "shrink_surface": shrink}))
}

/// Whether face `index` of `body` reads as trimmed, and the points of its net.
fn net_of(s: &mut Session, body: &str, index: usize) -> (bool, Vec<[f64; 3]>) {
    let r = run(s, "model.control_net", json!({"body": body, "face": {"index": index}}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    (r["trimmed"] == json!(true), rows.concat())
}

/// The net of a face of `Wall`, untrimmed, is the cubic's four points at each of `heights`.
fn is_the_wall_at(points: &[[f64; 3]], heights: &[f64]) {
    assert_eq!(points.len(), 4 * heights.len(), "{points:?}");
    for [x, y] in [[0.0, 0.0], [10.0, 10.0], [20.0, -10.0], [30.0, 0.0]] {
        for &z in heights {
            assert!(points.iter().any(|&p| near(p, [x, y, z])), "no point at {:?}: {points:?}", [x, y, z]);
        }
    }
}

fn area(s: &mut Session, body: &str) -> f64 {
    let r = run(s, "inspect.measure", json!({"bodies": [body]}));
    r["bodies"][0]["area_mm2"].as_f64().unwrap_or_else(|| panic!("no area: {r}"))
}

/// #36722: a wall trimmed level at z = 15 is cut along a parameter line. With `shrink_surface` its
/// net is the cubic's points at z = 0 and 15 (linear in z: the new row lies three quarters of the
/// way up), which Edit Face moves; without, it is a trim of the whole wall, which Edit Face
/// refuses, as before. The sheet is the same either way: 15 times the curve.
#[test]
fn a_wall_trimmed_level_with_a_surface_of_its_own_is_edited() {
    let edit = json!({"face": [0, 0, 0], "moves": [{"at": [1, 0], "by": [0, 1, 0]}]});
    for shrink in [false, true] {
        let mut s = Session::default();
        wall(&mut s, "Wall", 0);
        let r = trim_wall(&mut s, [0.0, 0.0, 15.0], [0.0, 0.0, 1.0], shrink);
        assert_eq!(r["warning"], Value::Null, "{r}");
        assert!((area(&mut s, "Wall") - 15.0 * WAVE).abs() < 1e-6);
        let (trimmed, points) = net_of(&mut s, "Wall", 0);
        assert_eq!(trimmed, !shrink);
        if shrink {
            is_the_wall_at(&points, &[0.0, 15.0]);
            run(&mut s, "surface.edit_face", edit.clone());
        } else {
            is_the_wall_at(&points, &[0.0, 20.0]);
            assert!(refused(&mut s, edit.clone()).contains("trimmed"));
        }
    }
}

/// #36722: a wall extended up to the plane z = 25 lies on a surface that runs past it. With
/// `shrink_surface` its net ends on the plane: rows at z = 0, 20 (the old end's knot) and 25.
#[test]
fn a_wall_extended_up_to_a_plane_ends_its_surface_there() {
    let up_to = json!({"origin": [0, 0, 25], "normal": [0, 0, 1]});
    for shrink in [false, true] {
        let mut s = Session::default();
        wall(&mut s, "Wall", 0);
        run(&mut s, "surface.extend", json!({"body": "Wall", "edges": [[15, 0, 20]], "up_to": up_to, "shrink_surface": shrink}));
        assert!((area(&mut s, "Wall") - 25.0 * WAVE).abs() < 1e-6);
        let (trimmed, points) = net_of(&mut s, "Wall", 0);
        assert_eq!(trimmed, !shrink);
        if shrink {
            is_the_wall_at(&points, &[0.0, 20.0, 25.0]);
        }
    }
}

/// #36722: both pieces of a wall split level at z = 15 get their own nets, and keep the names the
/// split gives them without it.
#[test]
fn the_pieces_of_a_split_wall_get_their_own_nets_and_keep_their_names() {
    let mut names = Vec::new();
    for shrink in [false, true] {
        let mut s = Session::default();
        wall(&mut s, "Wall", 0);
        let plane = json!({"origin": [0, 0, 15], "normal": [0, 0, 1]});
        run(&mut s, "solid.split_face", json!({"body": "Wall", "faces": [[0, 0, 0]], "plane": plane, "shrink_surface": shrink}));
        assert!((area(&mut s, "Wall") - 20.0 * WAVE).abs() < 1e-6);
        let r = run(&mut s, "model.faces", json!({"body": "Wall"}));
        let faces = r[0]["faces"].as_array().or_else(|| r["faces"].as_array()).unwrap_or_else(|| panic!("no faces: {r}")).clone();
        assert_eq!(faces.len(), 2, "{r}");
        names.push(faces.iter().map(|f| f["name"].clone()).collect::<Vec<_>>());
        if shrink {
            let mut nets: Vec<Vec<[f64; 3]>> = (0..2)
                .map(|i| {
                    let (trimmed, points) = net_of(&mut s, "Wall", i);
                    assert!(!trimmed);
                    points
                })
                .collect();
            let lowest = |net: &[[f64; 3]]| net.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
            nets.sort_by(|a, b| lowest(a).total_cmp(&lowest(b)));
            is_the_wall_at(&nets[0], &[0.0, 15.0]);
            is_the_wall_at(&nets[1], &[15.0, 20.0]);
        }
    }
    assert_eq!(names[0], names[1]);
}

/// #36722: a half turn of a cubic is a rational surface. Trimmed at half the cubic's height, its
/// own net has the radii of de Casteljau's half of 10, 20, 5, 12: 10, 15, 13.75 and 12.125, at
/// z = 0, -5, -10 and -15, along the side the turn starts on.
#[test]
fn a_trimmed_half_turn_gets_a_rational_net_of_its_own() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S1"}));
    let r = run(&mut s, "sketch.spline.control_point", json!({"points": [[10, 0], [20, 10], [5, 20], [12, 30]]}));
    run(&mut s, "sketch.finish", json!({}));
    let axis = json!({"origin": [0, 0, 0], "dir": [0, 0, 1]});
    run(&mut s, "surface.revolve", json!({"sketch": "S1", "curves": [r["curves"][0]], "axis": axis, "angle": 180, "body_name": "Turn"}));
    let plane = json!({"origin": [0, 0, -15], "normal": [0, 0, 1]});
    run(&mut s, "surface.trim", json!({"body": "Turn", "plane": plane, "keep": [13, 0, -2], "shrink_surface": true}));
    let r = run(&mut s, "model.control_net", json!({"body": "Turn", "face": {"index": 0}}));
    assert_eq!(r["trimmed"], json!(false), "{r}");
    assert!(r["weights"].is_array(), "rational: {r}");
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    for (x, z) in [(10.0, 0.0), (15.0, -5.0), (13.75, -10.0), (12.125, -15.0)] {
        assert!(rows.iter().flatten().any(|&p| near(p, [x, 0.0, z])), "no point at ({x}, 0, {z}): {r}");
    }
}

/// #36722: a solid's spline wall split level at z = 15 gets two nets of four sides, and Match Surface
/// still refuses the solid. The help and the schema of Split Face, Trim and Extend say that, and name
/// Edit Face and Rebuild Surface alone as taking a piece.
#[test]
fn match_surface_refuses_the_solid_a_split_wall_is_on_and_the_help_says_so() {
    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[60, 0], [70, 8], [80, 0], [70, -8], [60, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "L", "distance": 20, "body_name": "Lens"}));
    let plane = json!({"origin": [0, 0, 15], "normal": [0, 0, 1]});
    let r = run(&mut s, "solid.split_face", json!({"body": "Lens", "faces": [[60, 0, 10]], "plane": plane, "shrink_surface": true}));
    assert_eq!(r["warning"], Value::Null, "{r}");
    for z in [5, 18] {
        let r = run(&mut s, "model.control_net", json!({"body": "Lens", "face": [60, 0, z]}));
        assert_eq!(r["trimmed"], json!(false), "{r}");
    }
    let onto = json!({"body": "Lens", "faces": [[60, 0, 5]], "target": "Wall", "edges": [[15, 0, 20]]});
    let e = s.execute("surface.match", &onto).expect_err("a solid is not matched").to_string();
    assert!(e.contains("match rebuilds a surface body"), "{e}");

    let specs = crate::cmd::command_specs();
    let schemas = [
        ("solid.split_face", crate::schema::input_schema_for::<crate::schema::split::SplitFaceParams>()),
        ("surface.trim", crate::schema::input_schema_for::<crate::schema::surface::SurfaceTrimParams>()),
        ("surface.extend", crate::schema::input_schema_for::<crate::schema::surface::SurfaceExtendParams>()),
    ];
    for (id, schema) in schemas {
        let help = specs.iter().find(|c| c.id == id).map_or("", |c| c.params);
        // the schema's words run over the lines of the comment they come from
        let schema = serde_json::to_string(&schema).unwrap().replace("\\n", " ").replace('`', "");
        for words in [help, schema.as_str()] {
            assert!(words.contains("whole surface body: it refuses a solid, and of a sheet it leaves only the matched face"), "{id}: {words}");
            assert!(!words.contains("surface.rebuild and surface.match take"), "{id}: {words}");
        }
    }
}

/// #36722: a slanted cut follows no parameter line: the face keeps the whole surface, and the
/// feature says so.
#[test]
fn a_slanted_trim_keeps_the_whole_surface_and_says_so() {
    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    let r = trim_wall(&mut s, [0.0, 0.0, 15.0], [0.1, 0.0, 1.0], true);
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("the surface is not shrunk to 1 face")), "{r}");
    let (trimmed, points) = net_of(&mut s, "Wall", 0);
    assert!(trimmed);
    is_the_wall_at(&points, &[0.0, 20.0]);
}

/// #36722: a cut face that still reaches as far each way as the wall did was cut all the same. A
/// corner cut off (z = 25 - x / 2, from (10, 20) to (30, 10)), the wall split corner to corner
/// (z = 2 x / 3), and one with a round hole trimmed level: each keeps the whole surface, and the
/// feature says how many do.
#[test]
fn a_cut_face_that_stays_a_trim_is_always_said() {
    let left = |r: &Value, faces: &str| {
        let words = format!("the surface is not shrunk to {faces}:");
        assert!(r["warning"].as_str().is_some_and(|w| w.contains(&words)), "{faces}: {r}");
    };
    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    left(&trim_wall(&mut s, [0.0, 0.0, 25.0], [0.5, 0.0, 1.0], true), "1 face");
    assert!(net_of(&mut s, "Wall", 0).0);

    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    let plane = json!({"origin": [0, 0, 0], "normal": [-2, 0, 3]});
    let r = run(&mut s, "solid.split_face", json!({"body": "Wall", "faces": [[0, 0, 0]], "plane": plane, "shrink_surface": true}));
    left(&r, "2 faces");
    assert!(net_of(&mut s, "Wall", 0).0 && net_of(&mut s, "Wall", 1).0);

    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    // the sketch's y runs down the world's z on this plane: the hole is at z = 6
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "H"}));
    run(&mut s, "sketch.circle.center", json!({"center": [15, -6], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "surface.trim", json!({"body": "Wall", "curves": {"sketch": "H"}, "keep": [0, 0, 0], "shrink_surface": true}));
    left(&r, "1 face");
    left(&trim_wall(&mut s, [0.0, 0.0, 15.0], [0.0, 0.0, 1.0], true), "1 face");
}

/// #36722: a sheet of two walls that meet at a vertical edge, trimmed level: each face gets its own
/// net, and the edge between them stays one. The second wall's curve has the points (30, 0),
/// (40, 20), (50, 20) and (60, 0).
#[test]
fn both_walls_of_a_joined_sheet_get_their_own_nets() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let a = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}));
    let b = run(&mut s, "sketch.spline.control_point", json!({"points": [[30, 0], [40, 20], [50, 20], [60, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let curves = [a["curves"][0].clone(), b["curves"][0].clone()];
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": curves, "distance": 20, "body_name": "Wall"}));
    let whole = area(&mut s, "Wall");
    let r = trim_wall(&mut s, [0.0, 0.0, 15.0], [0.0, 0.0, 1.0], true);
    assert_eq!(r["warning"], Value::Null, "{r}");
    assert!((area(&mut s, "Wall") - 0.75 * whole).abs() < 1e-6);
    for i in 0..2 {
        let (trimmed, points) = net_of(&mut s, "Wall", i);
        assert!(!trimmed && points.len() == 8, "{points:?}");
        assert!(points.iter().all(|p| p[2].abs() < 1e-9 || (p[2] - 15.0).abs() < 1e-9), "{points:?}");
    }
    let r = run(&mut s, "inspect.measure", json!({"bodies": ["Wall"]}));
    let kernel = &r["bodies"][0]["kernel"];
    assert_eq!((&kernel["faces"], &kernel["edges"]), (&json!(2), &json!(7)), "{r}");
}

/// A sheet `Wall` of the two walls of [`both_walls_of_a_joined_sheet_get_their_own_nets`], trimmed
/// level at z = 15 with no surface of its own for either: both are trims of walls 20 mm high.
fn joined_walls_trimmed_level(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let a = run(s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}));
    let b = run(s, "sketch.spline.control_point", json!({"points": [[30, 0], [40, 20], [50, 20], [60, 0]]}));
    run(s, "sketch.finish", json!({}));
    let curves = [a["curves"][0].clone(), b["curves"][0].clone()];
    run(s, "surface.extrude", json!({"sketch": "S", "curves": curves, "distance": 20, "body_name": "Wall"}));
    trim_wall(s, [0.0, 0.0, 15.0], [0.0, 0.0, 1.0], false);
}

/// Each face of the wall `body`, in the body's own frame: whether it is a trim of its surface, and
/// how long that surface's rulings are, shortest first.
fn rulings(s: &Session, body: &str) -> Vec<(bool, f64)> {
    let body = s.model.state().bodies.iter().find(|b| b.name == body).unwrap().body.clone();
    let mut all: Vec<(bool, f64)> = (0..body.face_count())
        .map(|face| {
            let net = crate::kernel::nets::face_net(&body, face, usize::MAX).unwrap();
            let next = match net.count {
                [_, 2] => 1,
                [2, along] => along,
                count => panic!("no wall's net: {count:?}"),
            };
            let long = net.points[0].iter().zip(net.points[next]).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt();
            (net.trimmed, long)
        })
        .collect();
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    all
}

/// Whether the walls read as [`rulings`] says are `want`.
fn walls_are(is: &[(bool, f64)], want: &[(bool, f64)]) {
    let same = is.len() == want.len() && is.iter().zip(want).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-9);
    assert!(same, "{is:?}, not {want:?}");
}

/// #36722: only what the trim cuts gets a surface of its own. A sheet of two walls, both already
/// trims of walls 20 mm high, is cut at x = 45 (u = 1/2 of the second wall) by a box, and by a face
/// of it. The sheet and the box stand in a component turned 30 degrees and moved by a third of a
/// millimetre and the like, and the trim is made at the root: the sheet is taken to where it is
/// shown, cut and taken back, so no number of the first wall is what it was. It keeps the whole
/// wall, 20 mm high, to be untrimmed later; the second ends at the cut and is 15 mm high.
#[test]
fn a_wall_the_trim_does_not_cut_keeps_its_whole_surface_in_a_moved_component() {
    for by_face in [false, true] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
        joined_walls_trimmed_level(&mut s);
        run(&mut s, "solid.box", json!({"corner": [45, -50, -50], "length": 100, "width": 100, "height": 100, "body_name": "Knife"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let motion = json!({"occurrence": "Part:1", "translate": [1.0 / 3.0, 0.1, 0.7], "axis": [0, 0, 1], "angle": "30 deg"});
        run(&mut s, "occurrence.move", motion);
        walls_are(&rulings(&s, "Wall"), &[(true, 20.0), (true, 20.0)]);
        let frame = s.shown_component_transform(part);
        let shown = |x: f64, y: f64, z: f64| {
            let p = solidcraft_doc::apply_point(&frame, Vec3::new(x, y, z));
            json!([p.x, p.y, p.z])
        };
        let tool = if by_face { json!({"body": "Knife", "point": shown(45.0, 0.0, 5.0)}) } else { json!({"body": "Knife"}) };
        let r = run(&mut s, "surface.trim", json!({"body": "Wall", "tool": tool, "keep": shown(0.0, 0.0, 5.0), "shrink_surface": true}));
        assert_eq!(r["warning"], Value::Null, "{r}");
        walls_are(&rulings(&s, "Wall"), &[(false, 15.0), (true, 20.0)]);
    }
}

/// #36722: a wall extended beside one that is not: the second wall of the sheet up to the plane
/// x = 65 past its end at x = 60. It gets a surface of its own, 15 mm high; the first keeps the
/// whole wall.
#[test]
fn a_wall_beside_the_extended_one_keeps_its_whole_surface() {
    let mut s = Session::default();
    joined_walls_trimmed_level(&mut s);
    let up_to = json!({"origin": [65, 0, 0], "normal": [1, 0, 0]});
    let r = run(&mut s, "surface.extend", json!({"body": "Wall", "edges": [[60, 0, 7]], "up_to": up_to, "shrink_surface": true}));
    assert_eq!(r["warning"], Value::Null, "{r}");
    walls_are(&rulings(&s, "Wall"), &[(false, 15.0), (true, 20.0)]);
}

/// #36722: a wall that grows to meet the sheet extended up to it (`extend_target`) gets a surface of
/// its own too. It is 12 mm high on a surface 20 mm high, the sheet across it 14 mm: it grows to 14,
/// still a trim of the old surface. Its part moved or not, it ends up a whole wall 14 mm high.
#[test]
fn a_wall_grown_to_meet_an_extension_gets_its_own_surface_where_its_part_stands() {
    for moved in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        wall(&mut s, "Wall", 0);
        trim_wall(&mut s, [0.0, 0.0, 12.0], [0.0, 0.0, 1.0], false);
        run(&mut s, "component.activate", json!({"component": "root"}));
        if moved {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 5, 0]}));
        }
        walls_are(&rulings(&s, "Wall"), &[(true, 20.0)]);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Across"}));
        let line = run(&mut s, "sketch.line", json!({"points": [[12, -40], [12, -20]]}))["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Across", "curves": [line], "distance": 14, "body_name": "Sheet"}));
        let grow = json!({"body": "Sheet", "edges": [[12, -20, 7]], "up_to": {"body": "Wall"}, "extend_target": true, "shrink_surface": true});
        run(&mut s, "surface.extend", grow);
        walls_are(&rulings(&s, "Wall"), &[(false, 14.0)]);
    }
}

/// #36722: a face is what its own body's history says, not what another body's face looks like. Two
/// bodies on the same wall, each in its own frame: `Wall`, whole, and `Low`, a trim of it at z = 15
/// shown 5 mm higher. One plane at z = 15 splits both. The lower piece of `Wall` then has every
/// number `Low` had before, and was cut all the same: all four pieces get surfaces of their own,
/// 15 and 5 mm high, and 10 and 5.
#[test]
fn two_bodies_on_one_wall_split_together_are_told_apart() {
    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    wall(&mut s, "Low", 0);
    run(&mut s, "surface.trim", json!({"body": "Low", "plane": {"origin": [0, 0, 15], "normal": [0, 0, 1]}, "keep": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 50, 5]}));
    let cut = json!({"origin": [0, 0, 15], "normal": [0, 0, 1]});
    let r = run(
        &mut s,
        "solid.split_face",
        json!({"faces": [[0, 0, 1], [0, 50, 6]], "face_bodies": ["Wall", "Low"], "plane": cut, "shrink_surface": true}),
    );
    assert_eq!(r["warning"], Value::Null, "{r}");
    walls_are(&rulings(&s, "Wall"), &[(false, 5.0), (false, 15.0)]);
    walls_are(&rulings(&s, "Low"), &[(false, 5.0), (false, 10.0)]);
}

/// #36722: a closed wall trimmed level stays closed on its own net, its 13 points round and the
/// seam's two ends the same.
#[test]
fn a_closed_wall_trimmed_level_stays_closed() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.spline.fit_point", json!({"points": [[60, 0], [70, 8], [80, 0], [70, -8], [60, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": [r["curves"][0]], "distance": 20, "body_name": "Wall"}));
    let whole = area(&mut s, "Wall");
    let plane = json!({"origin": [0, 0, 15], "normal": [0, 0, 1]});
    let r = run(&mut s, "surface.trim", json!({"body": "Wall", "plane": plane, "keep": [60, 0, 0], "shrink_surface": true}));
    assert_eq!(r["warning"], Value::Null, "{r}");
    assert!((area(&mut s, "Wall") - 0.75 * whole).abs() < 1e-6);
    let (trimmed, points) = net_of(&mut s, "Wall", 0);
    assert!(!trimmed && points.len() == 26, "{points:?}");
    for z in [0.0, 15.0] {
        assert_eq!(points.iter().filter(|p| near(**p, [60.0, 0.0, z])).count(), 2);
    }
}

/// #36722: the same trim on a wall a hundredth and a hundred times the size: areas 15 times the
/// curve, by the square of the scale.
#[test]
fn a_small_and_a_large_wall_get_their_own_nets() {
    for k in [0.01, 100.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let points = [[0.0, 0.0], [10.0, 10.0], [20.0, -10.0], [30.0, 0.0]].map(|[x, y]| [x * k, y * k]);
        let r = run(&mut s, "sketch.spline.control_point", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": [r["curves"][0]], "distance": 20.0 * k, "body_name": "Wall"}));
        let r = trim_wall(&mut s, [0.0, 0.0, 15.0 * k], [0.0, 0.0, 1.0], true);
        assert_eq!(r["warning"], Value::Null, "{k}: {r}");
        assert!(!net_of(&mut s, "Wall", 0).0, "{k}");
        let want = 15.0 * WAVE * k * k;
        let is = area(&mut s, "Wall");
        assert!((is - want).abs() < 1e-7 * want, "{k}: {is} mm², not {want}");
    }
}

/// #36722: a trimmed wall with a surface of its own keeps it when its features move into a turned
/// component, and when the design is saved, opened and computed again.
#[test]
fn an_own_surface_is_kept_in_a_moved_component_and_through_a_save() {
    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    trim_wall(&mut s, [0.0, 0.0, 15.0], [0.0, 0.0, 1.0], true);
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": placed, "translate": [0, 50, 0], "axis": [1, 0, 0], "angle": "90 deg", "capture": true, "move_grounded": true}),
    );
    run(&mut s, "component.move_features", json!({"features": features, "component": part}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "every feature still builds");
    let kept = |s: &mut Session| {
        let body = s.model.state().bodies.first().unwrap().body.clone();
        let net = crate::kernel::nets::face_net(&body, 0, usize::MAX).unwrap();
        assert!(!net.trimmed && net.points.len() == 8);
        // the ends of its rulings are 15 mm apart, wherever the component put them
        let long = |p: &[f64; 3], q: &[f64; 3]| (p.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt() - 15.0).abs() < 1e-9;
        assert!(net.points.iter().all(|p| net.points.iter().any(|q| long(p, q))), "{:?}", net.points);
    };
    kept(&mut s);
    let dir = std::env::temp_dir().join(format!("solidcraft-own-surface-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("wall.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    kept(&mut opened);
    let r = run(&mut opened, "timeline.compute_all", json!({}));
    assert_eq!(r["errors"], json!(0), "{r}");
    kept(&mut opened);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #36722: the windows have no box for it, so an edit that names no `shrink_surface` keeps it, and
/// one that says false gives the whole surface back.
#[test]
fn an_edit_that_names_no_shrinking_keeps_it() {
    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    trim_wall(&mut s, [0.0, 0.0, 15.0], [0.0, 0.0, 1.0], true);
    let feature = s.doc.features.last().map(|f| f.id);
    let mut params = json!({"body": "Wall", "plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}, "keep": [0, 0, 0]});
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "surface.trim", "params": params}));
    let (trimmed, points) = net_of(&mut s, "Wall", 0);
    assert!(!trimmed);
    is_the_wall_at(&points, &[0.0, 10.0]);
    params["shrink_surface"] = json!(false);
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "surface.trim", "params": params}));
    let (trimmed, points) = net_of(&mut s, "Wall", 0);
    assert!(trimmed);
    is_the_wall_at(&points, &[0.0, 20.0]);
}

/// The same for Trim, Extend and Split Face, however the command's id is written: an id is found in
/// any case, so what the edit keeps can't depend on it.
#[test]
fn an_edit_keeps_the_shrinking_however_the_command_is_written() {
    let level = |z: i32| json!({"origin": [0, 0, z], "normal": [0, 0, 1]});
    let cases = [
        ("surface.trim", ["Surface.Trim", "SURFACE.TRIM"], json!({"body": "Wall", "plane": level(15), "keep": [0, 0, 0]})),
        ("surface.extend", ["Surface.Extend", "SURFACE.EXTEND"], json!({"body": "Wall", "edges": [[15, 0, 20]], "up_to": level(25)})),
        ("solid.split_face", ["Solid.Split_Face", "SOLID.SPLIT_FACE"], json!({"body": "Wall", "faces": [[0, 0, 0]], "plane": level(15)})),
    ];
    for (id, written, params) in cases {
        let mut s = Session::default();
        wall(&mut s, "Wall", 0);
        let mut first = params.clone();
        first["shrink_surface"] = json!(true);
        run(&mut s, id, first);
        let feature = s.doc.features.last().map(|f| f.id);
        let mut redefine = |command: &str, params: &Value| {
            run(&mut s, "timeline.redefine", json!({"feature": feature, "command": command, "params": params}));
            net_of(&mut s, "Wall", 0).0
        };
        for command in [id].into_iter().chain(written) {
            assert!(!redefine(command, &params), "{command}: the face lost its own surface");
        }
        let mut whole = params.clone();
        whole["shrink_surface"] = json!(false);
        assert!(redefine(written[1], &whole), "{}: false gives the whole surface back", written[1]);
    }
}

/// `trimmed-spline-walls-0.72.0.sc` was saved by the 0.72.0 release CLI: four of [`wall`]'s sheets,
/// their curves starting at y = 0, 40, 80 and 120. `Kept`, `Extended` and `Untrimmed` are trimmed
/// at z = 15; `Extended` is then extended 5 mm at its new edge, `Untrimmed` untrimmed in place;
/// `Split` is split at z = 15. Extend and Untrim find the whole surface under the trim, as they did
/// in 0.72.0: a design saved without the choice builds the same, areas 15, 20, 20 and 20 times the
/// curve, and `Kept` still reads as a trim (#36722).
#[test]
fn trimmed_walls_saved_by_0_72_0_keep_their_whole_surfaces() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/trimmed-spline-walls-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    for rebuilt in [false, true] {
        if rebuilt {
            let r = run(&mut s, "timeline.compute_all", json!({}));
            assert_eq!(r["errors"], json!(0), "{r}");
        }
        for (body, height) in [("Kept", 15.0), ("Extended", 20.0), ("Untrimmed", 20.0), ("Split", 20.0)] {
            let a = area(&mut s, body);
            assert!((a - height * WAVE).abs() < 1e-6, "{body}: {a} mm², rebuilt: {rebuilt}");
        }
        assert!(net_of(&mut s, "Kept", 0).0);
        assert!(!net_of(&mut s, "Extended", 0).0);
        assert!(!net_of(&mut s, "Untrimmed", 0).0);
    }
}

/// The volume of [`lens`], 20 times the area its spline goes round: Green's formula over its four
/// Bezier spans, whose points are (60, 0), (440/7, -4), (460/7, -8), (70, -8), (520/7, -8),
/// (80, -4), (80, 0) and the same mirrored in y back to the start, gives 1576/7.
const LENS_VOLUME: f64 = 31520.0 / 7.0;

/// A solid, `Lens`, 20 mm high: a closed cubic spline through (60, 0), (70, 8), (80, 0) and
/// (70, -8), extruded. Its wall is one closed face of 13 by 2 points with the knots 1, 2 and 3
/// three times each.
fn lens(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(s, "sketch.spline.fit_point", json!({"points": [[60, 0], [70, 8], [80, 0], [70, -8], [60, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "L", "distance": 20, "body_name": "Lens"}));
}

/// What `inspect.measure` says of `body`: its volume in mm³, and how many faces and edges it has in
/// the kernel (the counts beside the volume take the pieces of a split face as one).
fn solid(s: &mut Session, body: &str) -> (f64, Value, Value) {
    let r = run(s, "inspect.measure", json!({"bodies": [body]}));
    let of = &r["bodies"][0];
    (of["volume_mm3"].as_f64().unwrap_or_else(|| panic!("no volume: {r}")), of["kernel"]["faces"].clone(), of["kernel"]["edges"].clone())
}

/// The name of the parameter `body`'s face `face` is cubic along: u, or v where the body came back
/// with the two swapped; and the net's points in its order along it.
fn cubic_way(s: &mut Session, body: &str, face: Value) -> (&'static str, Vec<Vec<[f64; 3]>>) {
    let r = run(s, "model.control_net", json!({"body": body, "face": face}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    if r["degree"]["u"] == json!(3) {
        return ("u", rows);
    }
    let cols = rows.first().map_or(0, Vec::len);
    ("v", (0..cols).map(|j| rows.iter().map(|row| row[j]).collect()).collect())
}

/// #35415: a closed wall split at its middle knot gives two walls of 7 by 2 points, the points of
/// the whole net's halves: nothing is fitted, so the volume and the wall's area stay. The pieces
/// carry the wall's name with the side, `+` the one at the larger values, and Edit Face takes one.
#[test]
fn a_wall_split_at_its_knot_is_two_walls_with_nets_of_their_own() {
    let mut s = Session::default();
    lens(&mut s);
    let (volume, ..) = solid(&mut s, "Lens");
    assert!((volume - LENS_VOLUME).abs() < 1e-6, "{volume}");
    let before = area(&mut s, "Lens");
    let (way, whole) = cubic_way(&mut s, "Lens", json!([60, 0, 10]));
    assert_eq!(whole.len(), 13);
    let r = run(&mut s, "surface.split_at_knot", json!({"body": "Lens", "face": [60, 0, 10], "direction": way, "value": 2}));
    assert!(r["warning"].is_null(), "{r}");
    let pieces = r["faces"].as_array().unwrap_or_else(|| panic!("no pieces: {r}")).clone();
    assert_eq!(pieces.len(), 2, "{r}");
    // two caps and two walls; the seam, the new edge, and two arcs round each cap
    let (volume, faces, edges) = solid(&mut s, "Lens");
    assert!((volume - LENS_VOLUME).abs() < 1e-6, "{volume}");
    assert_eq!((faces, edges), (json!(4), json!(6)));
    assert!((area(&mut s, "Lens") - before).abs() < 1e-6);
    for piece in &pieces {
        assert_eq!(piece["trimmed"], json!(false), "{piece}");
        let name = piece["face_name"].as_str().unwrap_or_else(|| panic!("no name: {piece}"));
        let half = match name.rsplit_once(":split:").map(|(_, side)| side) {
            Some("+]") => &whole[6..],
            Some("-]") => &whole[..7],
            other => panic!("{name}: {other:?}"),
        };
        let (_, own) = cubic_way(&mut s, "Lens", json!({"name": name}));
        assert_eq!(own.len(), 7, "{name}");
        // the same points, whichever way round the piece came back
        for p in half.iter().flatten() {
            assert!(own.iter().flatten().any(|&q| near(q, *p)), "{name}: no point at {p:?}");
        }
    }
    let name = pieces[0]["face_name"].clone();
    let (way, _) = cubic_way(&mut s, "Lens", json!({"name": name}));
    let point = if way == "u" { json!([3, 0]) } else { json!([0, 3]) };
    let r = run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(r["errors"], json!(0), "{r}");
    // the bottom or top point in the middle of the piece, moved in the cap's own plane
    run(&mut s, "surface.edit_face", json!({"body": "Lens", "face": {"name": name}, "moves": [{"at": point, "by": [0, 0.5, 0]}]}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let (_, faces, edges) = solid(&mut s, "Lens");
    assert_eq!((faces, edges), (json!(3), json!(3)));
}

/// #35415: any value splits, not only a knot: the wall, straight in z, split at a quarter of its
/// height is two bands that meet there, their areas a quarter and three quarters.
#[test]
fn a_wall_splits_at_a_value_between_knots() {
    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    let (straight, value) = height(&mut s, 5.0);
    let r = run(&mut s, "surface.split_at_knot", json!({"face": [0, 0, 0], "direction": straight, "value": value}));
    assert_eq!(r["faces"].as_array().map(Vec::len), Some(2), "{r}");
    assert!((area(&mut s, "Wall") - 20.0 * WAVE).abs() < 1e-6);
    let mut heights: Vec<f64> = Vec::new();
    for i in 0..2 {
        let (trimmed, points) = net_of(&mut s, "Wall", i);
        assert!(!trimmed);
        assert_eq!(points.len(), 8);
        heights.extend(points.iter().map(|p| p[2]));
    }
    heights.sort_by(f64::total_cmp);
    heights.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert!(heights.len() == 3 && (heights[1] - 5.0).abs() < 1e-9, "{heights:?}");
}

/// The parameter [`wall`]'s sheet `Wall` is straight along, and its value at the height `z`.
fn height(s: &mut Session, z: f64) -> (&'static str, f64) {
    let (cubic, _) = cubic_way(s, "Wall", json!({"index": 0}));
    let straight = if cubic == "u" { "v" } else { "u" };
    let r = run(s, "model.control_net", json!({"body": "Wall", "face": {"index": 0}}));
    let end = |i: usize| r["domain"][straight][i].as_f64().unwrap_or_else(|| panic!("no domain: {r}"));
    let rising = r["control_points"][0][0][2].as_f64().is_some_and(|z| z < 10.0);
    let share = if rising { z / 20.0 } else { 1.0 - z / 20.0 };
    (straight, end(0) + share * (end(1) - end(0)))
}

/// The heights each of the two faces of `body` reaches from and to by its net, lower first, both
/// their own whole surfaces.
fn bands(s: &mut Session, body: &str) -> [[f64; 2]; 2] {
    let mut bands = [0, 1].map(|i| {
        let (trimmed, points) = net_of(s, body, i);
        assert!(!trimmed, "face {i} of `{body}`");
        let z = |pick: fn(f64, f64) -> f64, from: f64| points.iter().map(|p| p[2]).fold(from, pick);
        [z(f64::min, f64::INFINITY), z(f64::max, f64::NEG_INFINITY)]
    });
    bands.sort_by(|a, b| a[0].total_cmp(&b[0]));
    bands
}

/// Whether the two faces of `body` meet at the height `at`, from 0 up to `top`.
fn bands_meet_at(s: &mut Session, body: &str, at: f64, top: f64) {
    let is = bands(s, body);
    let want = [[0.0, at], [at, top]];
    assert!(is.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6), "{is:?}, not {want:?}");
}

/// The sheet `Skin`, a loft between two cubics at z = 0 and z = 30: straight up, from 0 to 1 both
/// ways, its body using the face backward.
fn skin_straight_up(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Upper"}));
    let mut through = Vec::new();
    for (plane, name, points) in [("XY", "Low", [[0, 0], [10, 10], [20, -10], [30, 0]]), ("Upper", "High", [[0, 6], [10, -4], [20, 12], [30, 2]])] {
        run(s, "sketch.create", json!({"plane": plane, "name": name}));
        let r = run(s, "sketch.spline.control_point", json!({"points": points}));
        run(s, "sketch.finish", json!({}));
        through.push(json!({"sketch": name, "curves": [r["curves"][0]]}));
    }
    run(s, "surface.loft", json!({"sections": through, "body_name": "Skin"}));
}

/// #35415: a Rebuild before the split that is edited to trade its spans, or its degrees, makes a net
/// that reads as the old one with u and v swapped, knots included. Nothing was swapped, and the split
/// stays level at z = 7.5, a quarter of the height, where it would run up the skin for u taken as v.
#[test]
fn a_split_keeps_its_direction_when_a_rebuild_before_it_trades_u_and_v() {
    for (degree, spans) in [([3, 3], [2, 1]), ([3, 2], [2, 2])] {
        let mut s = Session::default();
        skin_straight_up(&mut s);
        let rebuild = |[a, b]: [i32; 2], [m, n]: [i32; 2]| json!({"body": "Skin", "faces": [[0, 0, 0]], "degree": {"u": a, "v": b}, "spans": {"u": m, "v": n}, "tolerance": 20});
        run(&mut s, "surface.rebuild", rebuild(degree, spans));
        let feature = s.doc.features.last().map(|f| f.id);
        let net = |s: &mut Session| run(s, "model.control_net", json!({"body": "Skin", "face": {"index": 0}}));
        let r = net(&mut s);
        let corner = |i: usize, j: usize| r["control_points"][i][j][2].as_f64().unwrap_or_else(|| panic!("no point: {r}"));
        // the way the heights run, whatever its degree is now
        let up = usize::from((corner(0, 0) - corner(1, 0)).abs() < 1e-9);
        let way = ["u", "v"][up];
        let value = if corner(0, 0) < 15.0 { 0.25 } else { 0.75 };
        let traded = |[a, b]: [i32; 2]| [b, a];
        let trade = json!({"feature": feature, "command": "surface.rebuild", "params": rebuild(traded(degree), traded(spans))});
        run(&mut s, "timeline.redefine", trade.clone());
        let now = net(&mut s);
        for what in ["degree", "count", "knots"] {
            assert_eq!([&now[what]["u"], &now[what]["v"]], [&r[what]["v"], &r[what]["u"]], "{what}: the net reads as swapped");
        }
        run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "surface.rebuild", "params": rebuild(degree, spans)}));

        run(&mut s, "surface.split_at_knot", json!({"body": "Skin", "face": [0, 0, 0], "direction": way, "value": value}));
        bands_meet_at(&mut s, "Skin", 7.5, 30.0);
        run(&mut s, "timeline.redefine", trade);
        let r = run(&mut s, "timeline.compute_all", json!({}));
        assert_eq!(r["errors"], json!(0), "{r}");
        bands_meet_at(&mut s, "Skin", 7.5, 30.0);
    }
}

/// #35415: a loft between two cubics at z = 0 and z = 30, its body using the face backward, comes
/// out of a Trim turned over, u and v swapped (#36719). A split made on the loft at 0.4 of the way
/// up stays level at z = 12 when a Trim at z = 25 comes in before it.
#[test]
fn a_split_follows_its_face_when_a_trim_before_it_swaps_u_and_v() {
    let mut s = Session::default();
    skin_straight_up(&mut s);
    let net = |s: &mut Session| run(s, "model.control_net", json!({"body": "Skin", "face": {"index": 0}}));
    let before = net(&mut s);
    let way = if before["degree"]["u"] == json!(1) { "u" } else { "v" };
    let trim = json!({"body": "Skin", "plane": {"origin": [0, 0, 25], "normal": [0, 0, 1]}, "keep": [0, 0, 0]});
    run(&mut s, "surface.trim", trim);
    let feature = s.doc.features.last().map(|f| f.id);
    let after = net(&mut s);
    assert_eq!([&after["degree"]["u"], &after["degree"]["v"]], [&before["degree"]["v"], &before["degree"]["u"]], "the trim turns the face over");
    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));

    let end = |i: usize| before["domain"][way][i].as_f64().unwrap_or_else(|| panic!("no domain: {before}"));
    let share = if before["control_points"][0][0][2].as_f64().is_some_and(|z| z < 15.0) { 0.4 } else { 0.6 };
    let value = end(0) + share * (end(1) - end(0));
    run(&mut s, "surface.split_at_knot", json!({"body": "Skin", "face": [0, 0, 0], "direction": way, "value": value}));
    bands_meet_at(&mut s, "Skin", 12.0, 30.0);
    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": false}));
    let r = run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(r["errors"], json!(0), "{r}");
    bands_meet_at(&mut s, "Skin", 12.0, 25.0);
}

/// The sheet `Skin`, a loft through four cubics at z = 0, 10, 20 and 30: one face on a net of 4 x 4
/// points, cubic with one span both ways, from 0 to 1.
fn skin_cubic_both_ways(s: &mut Session) {
    let sections = [
        [[0, 0], [10, 10], [20, -10], [30, 0]],
        [[0, 6], [10, -4], [20, 12], [30, 2]],
        [[0, -3], [10, 9], [20, 1], [30, 8]],
        [[0, 4], [10, 0], [20, -6], [30, -2]],
    ];
    let mut through = Vec::new();
    for (i, points) in sections.iter().enumerate() {
        let sketch = format!("S{i}");
        let plane = if i == 0 { "XY".to_string() } else { format!("P{i}") };
        if i > 0 {
            run(s, "construct.plane.offset", json!({"base": "XY", "offset": 10 * i, "name": plane}));
        }
        run(s, "sketch.create", json!({"plane": plane, "name": sketch}));
        let r = run(s, "sketch.spline.control_point", json!({"points": points}));
        run(s, "sketch.finish", json!({}));
        through.push(json!({"sketch": sketch, "curves": [r["curves"][0]]}));
    }
    run(s, "surface.loft", json!({"sections": through, "body_name": "Skin"}));
}

/// #35415: a net that is the same both ways does not say that its u and v were swapped. A Trim of
/// this loft swaps them and turns the sense; with a Reverse Normal before it or after it the sense
/// is as it was, and the net too. A split made without the Reverse Normal, or with it, is refused
/// where that changes, never run across the skin instead of up it; with the Trim alone put in or
/// taken out, or the Reverse Normal alone, it follows. Made along u and along v.
#[test]
fn a_split_of_a_net_the_same_both_ways_keeps_its_direction_or_is_refused() {
    // On or not: a Reverse Normal before the Trim, the Trim, a Reverse Normal after it.
    let cases = [
        ([false, true, false], [true, true, false], false),
        ([true, true, false], [false, true, false], false),
        ([false, false, false], [false, true, true], false),
        ([false, false, false], [false, true, false], true),
        ([false, true, false], [false, false, false], true),
        ([false, false, false], [true, false, false], true),
    ];
    for way in ["u", "v"] {
        for (made, now, told) in cases {
            let mut s = Session::default();
            skin_cubic_both_ways(&mut s);
            let trim = json!({"body": "Skin", "plane": {"origin": [0, 0, 25], "normal": [0, 0, 1]}, "keep": [0, 0, 0]});
            let reverse = json!({"body": "Skin"});
            let before = [("surface.reverse_normal", reverse.clone()), ("surface.trim", trim), ("surface.reverse_normal", reverse)].map(
                |(command, params)| {
                    run(&mut s, command, params);
                    s.doc.features.last().map(|f| f.id)
                },
            );
            let mut on = [true; 3];
            let mut set = |s: &mut Session, want: [bool; 3]| {
                for (feature, (on, want)) in before.iter().zip(on.iter().zip(want)) {
                    if *on != want {
                        run(s, "timeline.suppress", json!({"feature": feature, "suppressed": !want}));
                    }
                }
                on = want;
            };
            // whether the two pieces lie one above the other, not side by side
            let level = |s: &mut Session| {
                let r = run(s, "model.faces", json!({"body": "Skin"}));
                assert_eq!(r["faces"].as_array().map(Vec::len), Some(2), "{r}");
                let apart = |axis: usize| {
                    let [a, b] = [0, 1].map(|face| r["faces"][face]["centroid"][axis].as_f64().unwrap_or_else(|| panic!("no centroid: {r}")));
                    (a - b).abs()
                };
                apart(2) > apart(0)
            };
            let what = format!("{way}: {made:?} to {now:?}");
            set(&mut s, made);
            run(&mut s, "surface.split_at_knot", json!({"body": "Skin", "face": [0, 0, 0], "direction": way, "value": 0.37}));
            let id = s.doc.features.last().map(|f| f.id).unwrap();
            let was = level(&mut s);
            set(&mut s, now);
            let error = s.model.result(id).unwrap().error.clone();
            if told {
                assert!(error.is_none(), "{what}: {error:?}");
                assert_eq!(level(&mut s), was, "{what}");
            } else {
                assert!(error.as_ref().is_some_and(|why| why.contains("(net_turned)")), "{what}: {error:?}");
            }
            set(&mut s, made);
            let error = s.model.result(id).unwrap().error.clone();
            assert!(error.is_none(), "{what} and back: {error:?}");
            assert_eq!(level(&mut s), was, "{what} and back");
        }
    }
}

/// A Split at Knot and its sheet are shown where they were when either goes into a component turned
/// a quarter turn about Z without the other, or both do: the pieces' points in the world are the same,
/// also after a cold reopen. The net is the same both ways, so directions that turned with the split
/// while the sheet stayed, or stayed while the sheet turned, would read as a swap that can't be told,
/// and the split would be refused.
#[test]
fn a_split_at_knot_and_its_sheet_move_into_a_turned_component_apart_or_together() {
    let world_nets = |s: &Session| {
        let state = s.world_state().unwrap();
        let skin = &state.body("Skin").unwrap().body;
        assert_eq!(skin.face_count(), 2);
        [0, 1].map(|face| crate::kernel::nets::face_net(skin, face, usize::MAX).unwrap().points)
    };
    for moved in ["the split", "the sheet", "both"] {
        let mut s = Session::default();
        skin_cubic_both_ways(&mut s);
        let sheet: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
        run(&mut s, "surface.split_at_knot", json!({"body": "Skin", "face": [0, 0, 0], "direction": "u", "value": 0.37}));
        let split = s.doc.features.last().map(|f| f.id).unwrap();
        let before = world_nets(&s);
        let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
        let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
        let turn =
            json!({"occurrence": placed, "translate": [0, 50, 0], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true});
        run(&mut s, "occurrence.move", turn);
        let features: Vec<u64> = match moved {
            "the split" => vec![split],
            "the sheet" => sheet,
            _ => sheet.into_iter().chain([split]).collect(),
        };
        run(&mut s, "component.move_features", json!({"features": features, "component": part}));
        let cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for s in [&s, &cold] {
            for r in &s.model.results {
                assert!(r.error.is_none(), "{moved}: {:?}", r.error);
            }
            for (after, before) in world_nets(s).iter().zip(&before) {
                assert_eq!(after.len(), before.len(), "{moved}");
                for (a, b) in after.iter().zip(before) {
                    assert!(near(*a, *b), "{moved}: {a:?}, was {b:?}");
                }
            }
        }
    }
}

/// #35415: a loft through four cubics is cubic both ways: every parameter line on it is curved, and
/// those across the sections lie in no plane. Split at 0.37, between knots, along u and along v, both pieces have nets of their own, and what
/// the two nets share is the line's own four points: de Casteljau's at 0.37 of every row of the
/// whole net across it. The area stays, and a saved design opens with the same pieces.
#[test]
fn a_face_cubic_both_ways_splits_along_a_line_that_is_not_flat() {
    let at = 0.37;
    for (axis, way) in ["u", "v"].into_iter().enumerate() {
        let mut s = Session::default();
        skin_cubic_both_ways(&mut s);
        let r = run(&mut s, "model.control_net", json!({"body": "Skin", "face": {"index": 0}}));
        assert_eq!((&r["degree"], &r["count"]), (&json!({"u": 3, "v": 3}), &json!({"u": 4, "v": 4})), "{r}");
        assert_eq!(r["domain"][way], json!([0.0, 1.0]), "{r}");
        let whole: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
        let line: Vec<[f64; 3]> = (0..4)
            .map(|k| {
                let mut row: Vec<[f64; 3]> = (0..4).map(|i| if axis == 0 { whole[i][k] } else { whole[k][i] }).collect();
                while row.len() > 1 {
                    row = row.windows(2).map(|p| std::array::from_fn(|c| (1.0 - at) * p[0][c] + at * p[1][c])).collect();
                }
                row[0]
            })
            .collect();
        let before = area(&mut s, "Skin");
        let r = run(&mut s, "surface.split_at_knot", json!({"body": "Skin", "face": whole[0][0], "direction": way, "value": at}));
        assert!(r["warning"].is_null(), "{way}: {r}");
        assert_eq!(r["faces"].as_array().map(Vec::len), Some(2), "{way}: {r}");
        assert!((area(&mut s, "Skin") - before).abs() < 1e-6, "{way}");
        // a loft's body uses its face backward, so the pieces' nets come back with u and v swapped:
        // `+` is still the piece at the larger values of the net that was split
        let corner = |side: &str, k: usize| match (side, axis) {
            ("+]", 0) => whole[3][3 * k],
            ("+]", _) => whole[3 * k][3],
            ("-]", 0) => whole[0][3 * k],
            ("-]", _) => whole[3 * k][0],
            other => panic!("{way}: {other:?}"),
        };
        let mut sides: Vec<String> = Vec::new();
        for piece in r["faces"].as_array().into_iter().flatten() {
            let name = piece["face_name"].as_str().unwrap_or_else(|| panic!("no name: {piece}"));
            let side = name.rsplit_once(":split:").map(|(_, side)| side.to_string()).unwrap_or_else(|| panic!("no side: {name}"));
            let net = run(&mut s, "model.control_net", json!({"body": "Skin", "face": {"name": name}}));
            let points: Vec<Vec<[f64; 3]>> = serde_json::from_value(net["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {net}"));
            for k in [0, 1] {
                assert!(points.iter().flatten().any(|&q| near(q, corner(&side, k))), "{way}: {name}: {points:?}");
            }
            sides.push(side);
        }
        sides.sort();
        assert_eq!(sides, ["+]", "-]"], "{way}");
        let shared = |s: &mut Session| {
            let nets = [0, 1].map(|i| net_of(s, "Skin", i));
            for (trimmed, points) in &nets {
                assert!(!trimmed && points.len() == 16, "{way}: {points:?}");
                for p in &line {
                    assert!(points.iter().any(|&q| near(q, *p)), "{way}: no point at {p:?}: {points:?}");
                }
            }
            assert_eq!(nets[0].1.iter().filter(|p| nets[1].1.iter().any(|&q| near(q, **p))).count(), 4, "{way}");
        };
        shared(&mut s);
        let dir = std::env::temp_dir().join(format!("solidcraft-split-at-knot-{way}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("skin.sc");
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        shared(&mut opened);
        let r = run(&mut opened, "timeline.compute_all", json!({}));
        assert_eq!(r["errors"], json!(0), "{r}");
        shared(&mut opened);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// #35415: a half turn of a cubic is a rational face, quadratic round the turn. Split round the turn
/// at the middle of the cubic, and along a meridian at 0.3 of the turn, both pieces are untrimmed
/// rational nets and the area stays. The circle's points at half height are at the radius 12.125
/// and z = -15 where the turn starts, de Casteljau's middle of the cubic.
#[test]
fn a_half_turn_splits_into_rational_pieces() {
    for (degree, value) in [(3, 0.5), (2, 0.3)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S1"}));
        let r = run(&mut s, "sketch.spline.control_point", json!({"points": [[10, 0], [20, 10], [5, 20], [12, 30]]}));
        run(&mut s, "sketch.finish", json!({}));
        let axis = json!({"origin": [0, 0, 0], "dir": [0, 0, 1]});
        run(&mut s, "surface.revolve", json!({"sketch": "S1", "curves": [r["curves"][0]], "axis": axis, "angle": 180, "body_name": "Turn"}));
        let before = area(&mut s, "Turn");
        let r = run(&mut s, "model.control_net", json!({"body": "Turn", "face": {"index": 0}}));
        let way = if r["degree"]["u"] == json!(degree) { "u" } else { "v" };
        assert_eq!(r["degree"][way], json!(degree), "{r}");
        assert_eq!(r["domain"][way], json!([0.0, 1.0]), "{r}");
        let r = run(&mut s, "surface.split_at_knot", json!({"body": "Turn", "face": [10, 0, 0], "direction": way, "value": value}));
        assert!(r["warning"].is_null(), "{r}");
        assert_eq!(r["faces"].as_array().map(Vec::len), Some(2), "{r}");
        assert!((area(&mut s, "Turn") - before).abs() < 1e-6);
        for i in 0..2 {
            let r = run(&mut s, "model.control_net", json!({"body": "Turn", "face": {"index": i}}));
            assert!(r["trimmed"] == json!(false) && r["weights"].is_array(), "{r}");
            if degree == 3 {
                let (_, points) = net_of(&mut s, "Turn", i);
                assert!(points.iter().any(|&p| near(p, [12.125, 0.0, -15.0])), "{points:?}");
            }
        }
    }
}

/// #35415: a wall with a round hole between z = 4 and 8 is split like any other. Above the hole, at
/// z = 15, the piece without it gets its own net and the one with it stays a trim; through the
/// hole, at z = 6, both stay trims. The feature says how many, and the reply which.
#[test]
fn a_wall_with_a_hole_is_split_and_says_what_stays_a_trim() {
    for (z, left) in [(15.0, 1), (6.0, 2)] {
        let mut s = Session::default();
        wall(&mut s, "Wall", 0);
        // the sketch's y runs down the world's z on this plane
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "H"}));
        run(&mut s, "sketch.circle.center", json!({"center": [15, -6], "radius": 2}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({"body": "Wall", "curves": {"sketch": "H"}, "keep": [0, 0, 0]}));
        let before = area(&mut s, "Wall");
        let (way, value) = height(&mut s, z);
        let r = run(&mut s, "surface.split_at_knot", json!({"face": [0, 0, 0], "direction": way, "value": value}));
        let words = if left == 1 { "1 piece stays a trim" } else { "2 pieces stay trims" };
        assert!(r["warning"].as_str().is_some_and(|w| w.contains(words) && !w.contains("shrunk")), "{r}");
        let pieces = r["faces"].as_array().unwrap_or_else(|| panic!("no pieces: {r}"));
        assert_eq!(pieces.len(), 2, "{r}");
        assert_eq!(pieces.iter().filter(|p| p["trimmed"] == json!(true)).count(), left, "{r}");
        assert!((area(&mut s, "Wall") - before).abs() < 1e-6);
    }
}

/// #35415: a value 5e-6 mm off the wall's bottom is inside its ends, but the line there is the
/// bottom edge within the kernel's tolerance: nothing is cut off, and the split says so.
#[test]
fn a_line_on_the_face_s_own_edge_cuts_nothing_off() {
    let mut s = Session::default();
    wall(&mut s, "Wall", 0);
    let (way, value) = height(&mut s, 5e-6);
    let features = s.doc.features.len();
    match s.execute("surface.split_at_knot", &json!({"face": [0, 0, 0], "direction": way, "value": value})) {
        Ok(r) => panic!("not refused: {r}"),
        Err(e) => assert!(e.to_string().contains("no_cut"), "{e}"),
    }
    assert_eq!(s.doc.features.len(), features);
}

/// #35415: a value at an end or past it, a face with no net and parameters that do not read are
/// refused, each saying why, and the design stays as it was.
#[test]
fn a_split_with_no_line_to_follow_is_refused() {
    let mut s = Session::default();
    lens(&mut s);
    let (way, _) = cubic_way(&mut s, "Lens", json!([60, 0, 10]));
    let features = s.doc.features.len();
    let mut refused = |p: Value| match s.execute("surface.split_at_knot", &p) {
        Ok(r) => panic!("{p} was not refused: {r}"),
        Err(e) => e.to_string(),
    };
    for value in [0, 4, 9] {
        let e = refused(json!({"body": "Lens", "face": [60, 0, 10], "direction": way, "value": value}));
        assert!(e.contains("strictly between 0 and 4") && e.contains("knot_outside"), "{e}");
    }
    let e = refused(json!({"body": "Lens", "face": [70, 0, 20], "direction": "u", "value": 1}));
    assert!(e.contains("not_spline"), "{e}");
    let e = refused(json!({"body": "Lens", "face": [60, 0, 10], "direction": "w", "value": 1}));
    assert!(e.contains("`direction` must be"), "{e}");
    let e = refused(json!({"body": "Lens", "face": [60, 0, 10], "direction": way, "value": "1"}));
    assert!(e.contains("`value` must be"), "{e}");
    assert_eq!(s.doc.features.len(), features);
}

/// A falloff on a cylinder's side, from the line round its top: the net has two points down the
/// side, so with a linear radius of 1 the base goes half as far as the top. Pushed 4 mm over at
/// the top and 2 at the base, every section stays the circle: the volume is pi r^2 h, and the
/// centroid is over by their mean. Given as an expression, it follows the parameter.
#[test]
fn a_falloff_moves_the_next_line_by_its_weight() {
    for by in [json!([4, 0, 0]), json!(["push", 0, 0])] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "push", "expression": "4 mm"}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
        let points = edit_points(&mut s, "Can", [10.0, 0.0, 10.0]);
        let top: Vec<[usize; 2]> = points.iter().filter(|(_, p)| (p[2] - 20.0).abs() < 1e-9).map(|(at, _)| *at).collect();
        let mut pick = json!({"by": by, "falloff": {"radius": 1, "shape": "linear"}});
        if top.iter().all(|at| at[0] == top[0][0]) {
            pick["row"] = json!(top[0][0]);
        } else {
            pick["column"] = json!(top[0][1]);
        }
        run(&mut s, "surface.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true, "moves": [pick]}));
        let over = |s: &Session, want: f64| {
            let state = s.model.state();
            let mass = solidcraft_kernel::measure(&state.body("Can").unwrap().body).unwrap();
            let cylinder = std::f64::consts::PI * 100.0 * 20.0;
            assert!((mass.volume - cylinder).abs() <= 1e-6 * cylinder, "{by}: {}", mass.volume);
            assert!((mass.centroid.x - want).abs() < 1e-5, "{by}: {}, want {want}", mass.centroid.x);
        };
        over(&s, 3.0);
        run(&mut s, "parameters.change", json!({"name": "push", "expression": "8 mm"}));
        over(&s, if by[0] == "push" { 6.0 } else { 3.0 });
    }
}

/// A lock on one side of a cylinder's seam holds the seam, both its ends, against a falloff that
/// reaches it. The side's net is a ring of four quarter arcs at the top and one at the base. With
/// X taken through the seam, the corner at (10, -10) of the top goes 4 mm along -Y, and by the
/// linear weight one step out (1/2) the base's corner and both ends of the line at (0, -10) go 2
/// mm. An arc of fixed weight cuts off its chord k = pi/2 - 1 of its corner triangle (as for the
/// circle), so with the corner a mean of 3 mm out over the height the mean section is the
/// quadrilateral of the joints, 220 mm2, and k times the triangles, 50 + 50 + 50 + 65 mm2.
#[test]
fn a_lock_on_one_side_of_a_seam_holds_the_whole_seam_against_a_falloff() {
    let k = std::f64::consts::FRAC_PI_2 - 1.0;
    let want = 20.0 * (220.0 + 215.0 * k);
    for end in ["min", "max"] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"}));
        let points = edit_points(&mut s, "Can", [10.0, 0.0, 10.0]);
        let index = |p: [f64; 3]| points.iter().filter(|(_, q)| near(p, *q)).map(|(at, _)| *at).collect::<Vec<_>>();
        let start = points.iter().map(|(_, p)| *p).find(|p| p[2] > 10.0 && index(*p).len() == 2).unwrap();
        let (x, y) = ([start[0] / 10.0, start[1] / 10.0], [-start[1] / 10.0, start[0] / 10.0]);
        let (seam, corner) = (index(start), index([10.0 * (x[0] - y[0]), 10.0 * (x[1] - y[1]), 20.0]));
        assert_eq!((seam.len(), corner.len()), (2, 1), "{points:?}");
        let along = if seam[0][0] == seam[1][0] { "v" } else { "u" };
        let locks = json!({format!("{along}_{end}"): "g0"});
        let moves = json!([{"at": corner[0], "by": [-4.0 * y[0], -4.0 * y[1], 0], "falloff": {"radius": 1, "shape": "linear"}}]);
        run(&mut s, "surface.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true, "locks": locks, "moves": moves}));
        let got = volume(&s, "Can");
        assert!((got - want).abs() <= 1e-6 * want, "{locks}: {got}, want {want}");
    }
}

/// A falloff leaves a locked side where it is, though it reaches it; a wrong one is refused.
#[test]
fn a_falloff_stops_at_a_locked_side_and_a_wrong_one_is_refused() {
    let mut s = Session::default();
    panel(&mut s);
    let locks = json!({"u_min": "g0", "u_max": "g0", "v_min": "g0", "v_max": "g0"});
    let lift = |falloff: Value| json!({"face": ON_PANEL, "locks": locks, "moves": [{"at": [1, 1], "by": [0, 0, 3], "falloff": falloff}]});
    let before = world_net(&s);
    run(&mut s, "surface.edit_face", lift(json!({"radius": 5})));
    // Inside its sides the panel's net has two points: the picked one goes all the way, the next
    // one by the smooth weight one step out of a radius of 5, 1 - (3 / 36 - 2 / 216).
    let after = world_net(&s);
    let mut moved: Vec<f64> = after.iter().filter(|p| !before.iter().any(|q| near(**p, *q))).map(|p| p[2]).collect();
    moved.sort_by(f64::total_cmp);
    assert_eq!(moved.len(), 2, "{moved:?}");
    let weight = 1.0 - (3.0 / 36.0 - 2.0 / 216.0);
    assert!((moved[1] - 13.0).abs() < 1e-9 && (moved[0] - (10.0 + 3.0 * weight)).abs() < 1e-9, "{moved:?}");
    for wrong in
        [json!({}), json!({"radius": -1}), json!({"radius": 4097}), json!({"radius": 1, "shape": "sharp"}), json!({"radius": 1, "x": 1}), json!(2)]
    {
        assert!(refused(&mut s, lift(wrong.clone())).contains("`moves` must list"), "{wrong}");
    }
}
