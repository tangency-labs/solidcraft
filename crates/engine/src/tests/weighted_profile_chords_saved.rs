//! Picks on the chord walls that a weighted cubic profile gave before its spans had exact pieces
//! (#34064), in designs saved then.

use super::*;

/// The point at `t` of the rational cubic with these control points and weights.
fn weighted(p: [[f64; 2]; 4], w: [f64; 4], t: f64) -> [f64; 2] {
    let s = 1.0 - t;
    let b = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    let sum = |f: &dyn Fn(usize) -> f64| (0..4).map(|i| b[i] * w[i] * f(i)).sum::<f64>();
    let over = sum(&|_| 1.0);
    [sum(&|i| p[i][0]) / over, sum(&|i| p[i][1]) / over]
}

/// The volume 10 high over the area between the x axis and the curve of the projected face, the
/// control points (0, 0), (10, 14), (25, 18), (40, 0) with weights 1, 2, 2.5, 1, drawn in `chords`
/// chords even in its parameter (the shoelace formula).
fn under_chords(chords: u32) -> f64 {
    let at = |k: u32| weighted([[0.0, 0.0], [10.0, 14.0], [25.0, 18.0], [40.0, 0.0]], [1.0, 2.0, 2.5, 1.0], f64::from(k) / f64::from(chords));
    let twice: f64 = (0..chords).map(|k| (at(k), at(k + 1))).map(|(a, b)| a[1] * b[0] - a[0] * b[1]).sum();
    twice / 2.0 * 10.0
}

/// Each body with its faces, edges and volume, as 0.69.0 and 0.69.2 both measure the design as they
/// saved it. The Drilled body's hole and the Boss stand where they were picked, so `Shift` moves
/// their wall under them.
type Bodies = [(&'static str, u64, u64, f64); 10];

const SAVED: Bodies = [
    ("Side", 27, 75, 3717.266804024299),
    ("End upright", 28, 78, 3715.005191909161),
    ("Inner upright", 28, 78, 3717.2653963710504),
    ("Top edge", 30, 82, 3717.2156655896238),
    ("Bottom edge", 30, 82, 3717.166665251628),
    ("Shelled", 53, 147, 908.9059021217083),
    ("Pushed", 27, 75, 3717.458179061847),
    ("Drilled", 29, 78, 3714.9106095341062),
    ("Boss", 29, 78, 3718.837600351091),
    ("Two spans", 58, 164, 4361.286899203411),
];

/// The same once `Shift` is 0.5 mm (the source moves, so the projection is renewed) and the point
/// p6 of Drawn has moved from (32, 76) to (32, 78), as 0.69.0 and 0.69.2 both measure it after
/// those two commands.
const EDITED: Bodies = [
    ("Side", 27, 75, 3717.266804024298),
    ("End upright", 28, 78, 3715.0051919091625),
    ("Inner upright", 28, 78, 3717.26539637105),
    ("Top edge", 30, 82, 3717.2156655896215),
    ("Bottom edge", 30, 82, 3717.1666652516287),
    ("Shelled", 53, 147, 908.9059021217103),
    ("Pushed", 27, 75, 3717.4581790618413),
    ("Drilled", 29, 81, 3714.914969867601),
    ("Boss", 30, 78, 3718.837600351091),
    ("Two spans", 58, 164, 4526.752411487486),
];

#[track_caller]
fn is(s: &mut Session, when: &str, want: &Bodies) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
    assert!(errors.is_empty(), "{when}: every feature finds its pick: {errors:?}");
    let m = run(s, "inspect.measure", json!({}));
    for (name, faces, edges, volume) in want {
        let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == *name).unwrap_or_else(|| panic!("{when}: no {name}"));
        assert_eq!((b["faces"].as_u64(), b["edges"].as_u64()), (Some(*faces), Some(*edges)), "{when}: {name}");
        let got = b["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, *volume) < 1e-9, "{when}: {name} {got} against {volume}");
    }
}

/// `weighted-profile-chord-picks-<release>.sc`, saved by the 0.69.0 and by the 0.69.2 release CLI:
/// an imported 10 mm high solid whose curved wall is a weighted cubic, its end face projected into
/// the sketch Projected, and that sketch extruded 10 nine times. The releases drew the projected
/// cubic in 24 chords, so each solid has 24 flat walls for it, and all but the first have a feature
/// picked on one of them:
/// - End upright: a round on the upright edge where the curve meets its closing line;
/// - Inner upright: a round on the upright edge between two chord walls;
/// - Top edge, Bottom edge: a round and a chamfer on one chord wall's top and bottom edge;
/// - Shelled: a shell open at one chord wall;
/// - Pushed: one chord wall moved out with Offset Face;
/// - Drilled: a hole square to one chord wall;
/// - Boss: a pin joined from a sketch placed on one chord wall.
///
/// Two spans is the same for a drawn cubic of two knot spans, the first a conic raised in degree:
/// a round on a chord wall's top edge in the first span, and a chamfer on a bottom edge and a round
/// on an upright edge in the second.
///
/// This build draws such a cubic made now as one exact wall a span. The saved ones keep their
/// chords, so every pick is still there and no body comes out differently: opened, edited, and
/// saved by this build and opened again.
#[test]
fn picks_on_a_weighted_profiles_chord_walls_saved_by_0_69_stay() {
    assert!(rel(SAVED[0].3, under_chords(24)) < 1e-9, "24 chords: {} against {}", SAVED[0].3, under_chords(24));
    for release in ["0.69.0", "0.69.2"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/weighted-profile-chord-picks-{release}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        is(&mut s, &format!("{release}, shown at first"), &SAVED);
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{release}: nothing came out differently: {said:?}");
        run(&mut s, "timeline.compute_all", json!({}));
        is(&mut s, &format!("{release}, computed again"), &SAVED);

        run(&mut s, "parameters.change", json!({"name": "Shift", "expression": "0.5 mm"}));
        run(&mut s, "sketch.edit", json!({"sketch": "Drawn"}));
        run(&mut s, "sketch.move_point", json!({"point": "p6", "to": [32, 78]}));
        run(&mut s, "sketch.finish", json!({}));
        is(&mut s, &format!("{release}, edited"), &EDITED);

        let dir = tempfile::tempdir().unwrap();
        let again = dir.path().join("again.sc");
        run(&mut s, "file.save", json!({"path": again}));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": again}));
        let said = s.settle_recheck(true);
        assert!(said.is_empty(), "{release}: saved by this build: {said:?}");
        run(&mut s, "timeline.compute_all", json!({}));
        is(&mut s, &format!("{release}, saved by this build"), &EDITED);
    }
}

/// The same saved design while its imported solid has equal weights for a time, and a notch in its
/// straight side, and the sketch Projected is edited then, which saves its curve without weights.
/// Side then has one exact wall for the curve, as 0.74.0 gives it: 8 faces, and 10 times the plain
/// cubic's area, 325.5, less the notch's 4. With the weights as they were and the notch suppressed,
/// every pick on a chord wall is found again and every body is the saved one, as 0.74.0 gives them
/// after the same steps.
#[test]
fn picks_on_chord_walls_come_back_when_the_weights_were_equal_for_a_time() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/weighted-profile-chord-picks-0.69.2.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    let read_from = |s: &mut Session, text: &str| {
        let import = s.doc_mut().features.iter_mut().find_map(|f| match &mut f.kind {
            solidcraft_doc::FeatureKind::Import { step, .. } => Some(step),
            _ => None,
        });
        *import.unwrap() = text.into();
        run(s, "timeline.compute_all", json!({}));
    };
    let weighted = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Import { step, .. } => Some(step.to_string()),
        _ => None,
    });
    let weighted = weighted.unwrap();
    // The curved wall's two rows of control points, and its edges.
    let (wall, edge) = ("((1.0,1.0),(2.5,2.5),(2.0,2.0),(1.0,1.0))", "(1.0,2.5,2.0,1.0)");
    assert!(weighted.contains(wall) && weighted.contains(edge));
    let equal = weighted.replace(wall, "((1.0,1.0),(1.0,1.0),(1.0,1.0),(1.0,1.0))").replace(edge, "(1.0,1.0,1.0,1.0)");

    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    let notch = json!({"length": 4, "width": 2, "height": 10, "center": [30, 0, 5], "operation": "cut", "targets": ["weighted"], "name": "Notch"});
    run(&mut s, "solid.box", notch);
    run(&mut s, "timeline.roll_to", json!({}));
    read_from(&mut s, &equal);
    run(&mut s, "sketch.edit", json!({"sketch": "Projected"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 3], "radius": 1, "construction": true}));
    run(&mut s, "sketch.finish", json!({}));
    let saved = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Sketch { sketch, .. } if f.name == "Projected" => sketch.curves.iter().find(|c| c.id == "s1").cloned(),
        _ => None,
    });
    let saved = saved.unwrap();
    // Its knots may be saved, but no weights.
    let solidcraft_sketch::CurveKind::Spline { nurbs, .. } = &saved.kind else { panic!("{saved:?}") };
    assert!(nurbs.as_ref().is_none_or(|n| n.weights.is_empty()) && saved.chords, "{saved:?}");
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Side"]}));
    let side = &m["bodies"][0];
    assert!(side["faces"] == 8 && rel(side["volume_mm3"].as_f64().unwrap(), 3215.0) < 1e-9, "{m}");

    read_from(&mut s, &weighted);
    run(&mut s, "timeline.suppress", json!({"feature": "Notch"}));
    is(&mut s, "weighted again", &SAVED);
}

/// `linked-weights-gone-for-a-time-<release>.sc`, saved by the 0.75.0 and by the 0.76.0 release CLI
/// (the review): three sheets of one face on a net, cubic along the curve of [`under_chords`], each
/// with an edge projected into a sketch, that closed by a line and extruded 10, and the top edge of
/// the curve's twelfth chord wall rounded by 0.2. Then each net was edited and its sketch saved once
/// more, so that sketch no longer holds the weights:
/// - Evened: weights 1, so the file has a cubic without weights, one wall, and a round that fails;
/// - Straightened: a straight net too, so the file has a line `s1`, and no solid;
/// - Restored: weights 1 for a time, and the net as it was when the design was saved, so nothing
///   fails in it, though its sketch still holds the cubic without weights.
///
/// With their nets as they were, both releases find every round again: each solid has its 24 chord
/// walls, its line's, two ends, the round and the two ends of the walls beside it that it leaves,
/// 30 faces as before, and the volume is that under 24 chords less the round's (1 - π/4) 0.2² times the
/// chord's length, near 1.2: 3717.2565.
#[test]
fn chord_wall_picks_come_back_where_the_saved_sketch_has_no_weights() {
    let net = |dy: f64| {
        let row = |x: f64, y: f64| json!([[x, y + dy, 0], [x, y + dy, -10]]);
        json!({"control_points": [row(0.0, 0.0), row(10.0, 14.0), row(25.0, 18.0), row(40.0, 0.0)], "degree": {"u": 3, "v": 1},
            "weights": [[1, 1], [2, 2], [2.5, 2.5], [1, 1]], "knots": {"u": [0, 0, 0, 0, 1, 1, 1, 1], "v": [0, 0, 1, 1]}})
    };
    let is = |s: &mut Session, when: &str, names: &[&str]| {
        let m = run(s, "inspect.measure", json!({}));
        for name in names {
            let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == *name).unwrap_or_else(|| panic!("{when}: no {name}: {m}"));
            assert_eq!((b["faces"].as_u64(), b["edges"].as_u64()), (Some(30), Some(82)), "{when}: {name}");
            let got = b["volume_mm3"].as_f64().unwrap();
            assert!(rel(got, 3717.256452135958) < 1e-9 && got < under_chords(24) && under_chords(24) - got < 0.011, "{when}: {name} {got}");
        }
    };
    let failing =
        |s: &Session| -> Vec<String> { s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect() };
    for release in ["0.75.0", "0.76.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/linked-weights-gone-for-a-time-{release}.sc"));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{release}: nothing came out differently: {said:?}");
        run(&mut s, "timeline.compute_all", json!({}));
        assert_eq!(failing(&s).len(), 3, "{release}, as saved: {:?}", failing(&s));
        is(&mut s, &format!("{release}, as saved"), &["Restored"]);

        run(&mut s, "timeline.edit", json!({"feature": "Wall Evened", "set": {"net": net(0.0)}}));
        run(&mut s, "timeline.edit", json!({"feature": "Wall Straightened", "set": {"net": net(50.0)}}));
        assert!(failing(&s).is_empty(), "{release}: every pick is found again: {:?}", failing(&s));
        let all = ["Evened", "Straightened", "Restored"];
        is(&mut s, &format!("{release}, weighted again"), &all);

        let dir = tempfile::tempdir().unwrap();
        let again = dir.path().join("again.sc");
        run(&mut s, "file.save", json!({"path": again}));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": again}));
        s.settle_recheck(true);
        run(&mut s, "timeline.compute_all", json!({}));
        assert!(failing(&s).is_empty(), "{release}, saved by this build: {:?}", failing(&s));
        is(&mut s, &format!("{release}, saved by this build"), &all);
    }
}

/// In the same saved design, the same face projected now is the exact curve: one curved wall, and
/// the volume of the solid it is projected from (which 4000 chords come within 1e-6 of). Copies of
/// the saved curve, pasted, patterned and mirrored, are drawn as the saved one is.
#[test]
fn a_weighted_profile_made_now_in_a_saved_design_is_exact() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/weighted-profile-chord-picks-0.69.2.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    let chords = |s: &Session, sketch: &str| -> Vec<bool> {
        let k = s.model.state().sketches.iter().find(|k| k.name == sketch).unwrap().sketch.clone();
        k.curves.iter().filter(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Spline { .. })).map(|c| c.chords).collect()
    };
    assert_eq!((chords(&s, "Projected"), chords(&s, "Drawn")), (vec![true], vec![true]));

    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 300, "name": "New"}));
    run(&mut s, "sketch.project", json!({"refs": {"face": [20, 3, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "New", "distance": 10, "operation": "new", "body_name": "Exact"}));
    assert_eq!(chords(&s, "New"), [false]);
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["Exact"]}));
    let exact = &m["bodies"][0];
    assert_eq!(exact["faces"], 4, "{m}");
    let got = exact["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, under_chords(4000)) < 1e-6, "{got} against {}", under_chords(4000));

    run(&mut s, "sketch.edit", json!({"sketch": "Drawn"}));
    run(&mut s, "sketch.copy", json!({"entities": ["s1"]}));
    run(&mut s, "sketch.paste", json!({"translate": [0, 40]}));
    run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["s1"], "count": 2, "spacing": 80}));
    run(&mut s, "sketch.mirror", json!({"entities": ["s1"], "line": "l1"}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(chords(&s, "Drawn"), [true; 4]);
}

/// `plain-splines-through-themselves-0.73.0.sc`, saved by the 0.73.0 release CLI: designs on splines
/// without weights that cross themselves, pass their own end or only close on themselves in one
/// span. 0.73.0 lost or joined some of their regions (#41751), and these features stand on that:
/// - Lofted through its end, Coil: the closed quartic through its own end at t = 0.3, one profile
///   there, lofted to a circle and coiled a quarter turn;
/// - Lofted crossing: an open cubic that crosses itself, closed by a line, one profile there;
/// - Large round, Small round: two of the rounds of the closed quintic through its own end at 0.3 and
///   0.5, each picked, and saved with as many times its curve as it has chords;
/// - Drop, Rounded drop: a closed cubic with a sharp tip, drawn clockwise, its wall in chords, and
///   the same with the upright edge at the tip rounded;
/// - Both: a drop whose tip is the corner of a rectangle, picked as one region with it;
/// - Plate, Edge: a drop as the hole of a plate whose side its tip touches, and one beside a
///   rectangle whose side its tip touches, which 0.73.0 leaves out.
///
/// Now such a curve bounds each of its regions (#41751), so some of these come out differently, or
/// are refused as a sketch of two regions. All are shown as saved, and the check on opening keeps
/// each body it was saved with and says so. Undo shows them rebuilt, the drop in one or two walls
/// over the cubic's own area: 0.15 · |(60, 50) × (60, 0)| = 450.
#[test]
fn plain_splines_through_themselves_saved_by_0_73_0_are_kept() {
    let saved = [
        ("Lofted through its end", 3, 5338.582067189067),
        ("Lofted crossing", 341, 8318.98403051754),
        ("Coil", 3, 17383.77038918295),
        ("Large round", 1305, 3800.3549535665275),
        ("Small round", 263, 31.722001539832895),
        ("Drop", 298, 4499.743199934283),
        ("Rounded drop", 285, 8875.91063480674),
        ("Both", 9, 8500.0),
        ("Plate", 7, 59500.0),
        ("Edge", 6, 8000.0),
    ];
    // Whether the design has all the bodies it was saved with, whatever a kept one is called.
    let has_saved = |s: &mut Session, when: &str| {
        let got = faces_and_volumes(s);
        for (name, faces, volume) in saved {
            assert!(got.iter().any(|(f, v)| *f == faces && rel(*v, volume) < 1e-9), "{when}: no {name}: {got:?}");
        }
        got.len()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plain-splines-through-themselves-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(has_saved(&mut s, "shown at first"), saved.len());
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Drop came out differently"), "{said}");
    has_saved(&mut s, "after the check");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = faces_and_volumes(&mut s);
    assert!(rebuilt.iter().any(|(faces, volume)| (3..=4).contains(faces) && rel(*volume, 4500.0) < 1e-6), "{rebuilt:?}");
}

/// Draws a sketch of these splines, one span each of its control points, with weights `2ⁱ`, which draw
/// the same curve as weights 1.
fn weighted_spans(s: &mut Session, plane: &str, name: &str, splines: &[&[[f64; 2]]]) {
    run(s, "sketch.create", json!({"plane": plane, "name": name}));
    for ctrl in splines {
        let n = ctrl.len();
        let mut dxf = format!("0\nSECTION\n2\nENTITIES\n0\nSPLINE\n70\n4\n71\n{}\n72\n{}\n73\n{n}\n", n - 1, 2 * n);
        (0..2 * n).for_each(|k| dxf += &format!("40\n{}\n", k / n));
        (0..n).for_each(|i| dxf += &format!("41\n{}\n", 1 << i));
        ctrl.iter().for_each(|[x, y]| dxf += &format!("10\n{x}\n20\n{y}\n30\n0\n"));
        run(s, "sketch.insert_dxf", json!({"text": dxf + "0\nENDSEC\n0\nEOF\n"}));
    }
    run(s, "sketch.finish", json!({}));
}

/// Each body's faces and volume, by volume.
fn faces_and_volumes(s: &mut Session) -> Vec<(u64, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    let body = |b: &Value| (b["faces"].as_u64().unwrap(), b["volume_mm3"].as_f64().unwrap());
    let mut bodies: Vec<(u64, f64)> = m["bodies"].as_array().unwrap().iter().map(body).collect();
    bodies.sort_by(|a, b| a.1.total_cmp(&b.1));
    bodies
}

/// #34064 (review): a closed weighted spline of one span that passes its own end twice extrudes as
/// three solids, one a round, each with two flat ends and the curve's one or two walls, not its
/// chords. The quintic is `(1, 0.2) b + (−0.6, 2.2) t b`, `b = 1500 t (t − ¼)(t − 0.7)(t − 1)`; a round's
/// area is `1.16 ∫ b² dt`: 22.0971135, 57.1146766 and 94.2703528. Two closed cubics that touch at
/// their ends make two solids the same way: (0, 0), (5, −8), (15, 0), (0, 0) has the area
/// `0.15 · |(5, −8) × (15, 0)| = 18`.
#[test]
fn closed_weighted_spans_that_touch_at_a_point_extrude_as_a_solid_each() {
    let quintic = [[0.0, 0.0], [-52.5, -10.5], [79.5, -45.0], [2.25, 209.25], [-27.0, -162.0], [0.0, 0.0]];
    let is = |splines: &[&[[f64; 2]]], want: &[f64]| {
        let mut s = Session::default();
        weighted_spans(&mut s, "XY", "S", splines);
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
        let got = faces_and_volumes(&mut s);
        assert_eq!(got.len(), want.len(), "{got:?}");
        for ((faces, volume), want) in got.iter().zip(want) {
            assert!((3..=4).contains(faces) && rel(*volume, *want) < 1e-6, "{got:?} against {want}");
        }
    };
    let turned = quintic.map(|[x, y]| [-x, -y]);
    let backwards: Vec<[f64; 2]> = quintic.iter().rev().copied().collect();
    for ctrl in [&quintic[..], &turned[..], &backwards[..]] {
        is(&[ctrl], &[220.971135, 571.146766, 942.703528]);
    }
    let tear = [[0.0, 0.0], [5.0, -8.0], [15.0, 0.0], [0.0, 0.0]];
    is(&[&tear[..], &tear.map(|[x, y]| [-x, -y])[..]], &[180.0, 180.0]);
}

/// #34064 (review): the closed weighted quartic through its own end at t = 0.3 is two profiles, so a
/// loft or a coil that takes the sketch as one is refused, as 0.73.0 refuses it with this curve
/// in chords ("the sketch has 3" there, one of them a sliver). One round picked by a point builds. It is
/// `(1, 0.2) b + (−0.6, 2.2) t b`, `b = 300 t (t − 0.3)(t − 1)`, from 0.3 on: its area is `A = 1.16 ∫ b² dt =
/// 257.348784`, its centroid at `x = ½ ∫ x² dy / A = −8.2609979`. Lofted to itself 30 up it is a prism of
/// `30 A`, and coiled a quarter turn about the line `x = −50` it is `A (π/2) (50 − 8.2609979)`, by Pappus,
/// as the pitch moves each slice along itself.
#[test]
fn a_weighted_spline_through_its_own_end_lofts_and_coils_by_a_pick() {
    let quartic = [[0.0, 0.0], [22.5, 4.5], [-29.0, 29.0], [-21.0, -126.0], [0.0, 0.0]];
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Up"}));
    weighted_spans(&mut s, "XY", "S", &[&quartic]);
    weighted_spans(&mut s, "Up", "T", &[&quartic]);
    let refused = |s: &mut Session, id: &str, params: Value| s.execute(id, &params).unwrap_err().to_string();
    let coil = |profiles: Option<Value>| {
        let mut params = json!({"sketch": "S", "base": [-50, 0, 0], "axis": [0, 1, 0], "pitch": 200, "turns": 0.25});
        if let Some(profiles) = profiles {
            params["profiles"] = profiles;
        }
        params
    };
    let said = refused(&mut s, "solid.loft", json!({"sections": [{"sketch": "S"}, {"sketch": "T"}]}));
    assert!(said.contains("each loft section must be one profile"), "{said}");
    let said = refused(&mut s, "solid.coil", coil(None));
    assert!(said.contains("takes one closed profile (the sketch has 2)"), "{said}");

    let round = json!([{"point": [-7, -22]}]);
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S", "profiles": round}, {"sketch": "T", "profiles": round}]}));
    let got = faces_and_volumes(&mut s);
    assert!(got.len() == 1 && got[0].0 <= 4 && rel(got[0].1, 30.0 * 257.348784) < 1e-6, "{got:?}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.coil", coil(Some(round)));
    let got = faces_and_volumes(&mut s);
    assert!(got.len() == 1 && got[0].0 <= 4 && rel(got[0].1, 16872.679570) < 1e-5, "{got:?}");
}
