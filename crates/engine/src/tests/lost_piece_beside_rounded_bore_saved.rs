use super::*;
use solidcraft_derive::json;

/// The volumes of the design's bodies, by name.
fn volumes(s: &mut Session) -> Vec<(String, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap())).collect()
}

/// Whether `op` of `A` and `B` gives `pieces` bodies of `want` mm3 in all, or is refused with the
/// design left as it was: never another volume without a message.
fn right_or_refused(s: &mut Session, op: &str, pieces: usize, want: f64) {
    let before = volumes(s);
    let done = s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": op}));
    let after = volumes(s);
    match done {
        Ok(_) => {
            let total: f64 = after.iter().map(|(_, v)| v).sum();
            assert!(after.len() == pieces && (total - want).abs() < 1e-5, "{op}: {after:?}, not {want} in {pieces}");
        }
        Err(e) => {
            assert_eq!(after, before, "{op}: the design is as it was: {e}");
            assert!(e.to_string().contains("a separate piece of one body was put on the wrong side"), "{op}: says what is wrong: {e}");
        }
    }
}

/// tangency-labs/solidcraft#39067: a tube with both rims of its bore rounded by 0.3 and a box whose
/// side stops 1.7e-7 short of the bore's wall. The box covers a piece of the tube on either side of
/// the bore's nearest point, and 0.71.0 kept only one of them in the intersection, 207.554 of
/// 354.256211008 (worked out by integrating the exact sections), without a message.
///
/// Test change (r45): both pieces are there, as two bodies. The box's side at 7.499999829 meets the bore of
/// 7.5 at 0.0016 mm to either side of its nearest point (the root of 7.5^2 - 7.499999829^2), so
/// 0.0032 mm part them, far over the resolution of 0.00001 mm.
#[test]
fn an_intersection_beside_a_rounded_bore_never_loses_a_piece() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 13.982509917284993, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -5], "axis": "Z", "radius": 7.5, "height": 30, "operation": "cut", "targets": ["A"]}));
    let rims = [[-4.284303031468855, 6.1558709809861005, 20.0], [-4.284303031468855, 6.1558709809861005, 0.0]];
    run(&mut s, "solid.fillet", json!({"edges": rims, "radius": 0.3}));
    let plane =
        json!({"origin": [0, 0, -1], "x_dir": [0.5712404041958473, -0.8207827974648134, 0], "y_dir": [0.8207827974648134, 0.5712404041958473, 0]});
    run(&mut s, "sketch.create", json!({"name": "S", "plane": plane}));
    let (x0, x1, y0, y1) = (-8.58282430714188, 10.104739546618422, 3.1024231381745526, 7.499999828891064);
    run(&mut s, "sketch.line", json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10.092232172290965, "operation": "new", "body_name": "B"}));
    right_or_refused(&mut s, "intersect", 2, 354.256211008);
}

/// The same with a bore of radius 12 rounded by 1.541 and a box side 1.5e-7 past its wall. The
/// intersection kept 39.402 of 216.818147621 and the cut left 18848.539 for 18671.123700403 (both
/// worked out by integrating the exact sections), each without a message.
#[test]
fn a_cut_and_an_intersection_past_a_rounded_bore_never_lose_a_piece() {
    for (op, want) in [("cut", 18671.123700403), ("intersect", 216.818147621)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 19.06675507115564, "height": 27.5, "body_name": "A"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -5], "axis": "Z", "radius": 12, "height": 37.5, "operation": "cut", "targets": ["A"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[-12, 0, 27.5], [-12, 0, 0]], "radius": 1.541}));
        let plane = json!({"origin": [0, 0, 16.71377737392017], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        run(&mut s, "sketch.create", json!({"name": "S", "plane": plane}));
        let (x0, x1, y0, y1) = (-6.417227076070317, 10.764743664234437, 8.696142507294066, 12.000000151942773);
        run(&mut s, "sketch.line", json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 11.78622262607983, "operation": "new", "body_name": "B"}));
        right_or_refused(&mut s, op, 1, want);
    }
}

/// A cylinder of radius 7.006 cut by one 0.00003 thinner that crosses it at 70 degrees: the two
/// curves they cross in all but meet, and an edge of the cut runs back over another. A step off it
/// crosses both, which is no sign of a lost piece: the cut is right, and stays built.
/// The volume is 2 * 3650.194647, the two pieces left.
#[test]
fn a_cut_whose_edges_run_over_each_other_is_not_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 30], "axis": [0, 0, -1], "radius": 7.006, "height": 60, "body_name": "A"}));
    let (base, axis) =
        ([-27.762491621559832, 4.895309833651904, 10.260604299770065], [0.9254165783983233, -0.16317591116653518, -0.3420201433256688]);
    run(&mut s, "solid.cylinder", json!({"base": base, "axis": axis, "radius": 7.0059700000000005, "height": 60, "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"}));
    let after = volumes(&mut s);
    assert!(after.len() == 1 && (after[0].1 - 7300.389295).abs() < 1e-4, "{after:?}");
}

/// `lost-piece-beside-rounded-bore-0.71.0.sc`: the intersection above, saved by the 0.71.0 release
/// CLI with the one piece it kept. Opened, that is shown and kept, and the rebuild says the step
/// does not give it any more.
///
/// Test change (r45, behaviour decision 97): scx builds both pieces, so the step does not fail. The saved
/// piece is kept with the words that it could not be verified, and Undo shows the rebuild, whole.
#[test]
fn an_intersection_0_71_0_saved_with_a_lost_piece_is_shown_as_saved_and_reported() {
    let saved = 207.55407385067633;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/lost-piece-beside-rounded-bore-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({ "path": path }));
    let shown = volumes(&mut s);
    assert!(shown.len() == 1 && (shown[0].1 - saved).abs() < 1e-6, "shown as 0.71.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    let kept = volumes(&mut s);
    assert!(kept.iter().any(|(_, v)| (v - saved).abs() < 1e-6), "the saved body is kept: {kept:?}, {said}");
    assert!(said.contains("Kept A Saved Model") && said.contains("could not be verified") && said.contains("Undo shows the rebuild"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volumes(&mut s);
    assert!(rebuilt.len() == 2 && (rebuilt.iter().map(|(_, v)| v).sum::<f64>() - 354.256211008).abs() < 1e-5, "both pieces: {rebuilt:?}");
}
