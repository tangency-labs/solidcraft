use super::*;

/// The design of `six-sided-patch-middle-knots-0.71.0.sc`, `width` wide: a block whose top is two
/// splines of five control points, each with a knot at its middle, the two top faces deleted, and a
/// patch `Lid` across the hole they leave, which has six sides.
fn lidded(width: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-24, 14], [-24, 0], [24, 0], [24, 12]], "infer": false}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[-24, 14], [-16.8, 12.6], [-6, 11.6], [4.8, 11.8], [12, 12]]}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[12, 12], [14.4, 15], [18, 16.2], [21.6, 13.8], [24, 12]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [0], "distance": width, "operation": "new", "body_name": "B"}));
    // A point on each spline, at 0.37 of its parameter.
    let on = [[-10.243_636_8, 12.127_385_6], [16.585_454_4, 15.325_116]];
    let tops: Vec<Value> = on.iter().map(|[x, y]| json!([x, y, width / 2.0])).collect();
    run(&mut s, "face.delete", json!({"body": "B", "faces": tops, "heal": false}));
    let mut edges = vec![json!([-24, 14, width / 2.0]), json!([24, 12, width / 2.0])];
    edges.extend(on.iter().flat_map(|[x, y]| [json!([x, y, 0]), json!([x, y, width])]));
    run(&mut s, "surface.patch", json!({"edges": edges, "body": "B", "body_name": "Lid"}));
    s
}

/// The area of `Lid`, which is one body of six pieces, one to each corner of the hole.
#[track_caller]
fn lid(s: &mut Session, when: &str) -> f64 {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
    let m = run(s, "inspect.measure", json!({"bodies": ["Lid"]}));
    assert_eq!(m["bodies"][0]["faces"], 6, "{when}: {m}");
    m["bodies"][0]["area_mm2"].as_f64().unwrap()
}

/// SolidCraft 0.71.0 saved `six-sided-patch-middle-knots-0.71.0.sc` from the design above. A patch
/// over more than four sides cuts each side at its middle, here at the spline's own knot. Since then
/// a cut within rounding of such a knot is made at the knot itself, so the patch is built again when
/// the design opens.
///
/// It must come out as it was saved, without a note, and follow an edit as a new design does.
#[test]
fn a_patch_0_71_0_cut_at_its_sides_middle_knots_stays_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/six-sided-patch-middle-knots-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 814.461_984_785_208_4;
    let got = lid(&mut s, "shown as saved");
    assert!(rel(got, saved) < 1e-9, "shown as saved: {got}");

    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("no longer"), "{said}");
    let got = lid(&mut s, "after the check");
    assert!(rel(got, saved) < 1e-9, "after the check: {got}, {said}");
    // A check that could not run says nothing either: here every step is built again.
    run(&mut s, "timeline.compute_all", json!({}));
    let got = lid(&mut s, "rebuilt");
    assert!(rel(got, saved) < 1e-9, "rebuilt: {got}");
    let got = lid(&mut lidded(16.0), "built fresh");
    assert!(rel(got, saved) < 1e-9, "built fresh: {got}");

    run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": "20"}}));
    let (edited, fresh) = (lid(&mut s, "20 wide"), lid(&mut lidded(20.0), "built 20 wide"));
    assert!(rel(edited, fresh) < 1e-9 && edited > saved, "{edited} against {fresh}");
}
