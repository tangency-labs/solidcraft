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

/// `spline-crosses-itself-0.73.0.sc`, saved by the 0.73.0 release CLI: the sketch Through is the
/// closed quartic `(1, 0.2) b + (−0.6, 2.2) t b`, `b = 300 t (t − 0.3)(t − 1)`, which passes its own end
/// at t = 0.3, and Crossing the open cubic (0, 0), (80, 40), (−50, 40), (30, 0), which crosses itself,
/// with a line from end to end. Each is extruded 10 whole (Rounds, Loop) and 20 by a pick of its
/// first region (Picked rounds, Picked loop). 0.73.0 found one region in each, the quartic's two
/// rounds as one with one wall, and the cubic's loop alone with its wall in chords.
///
/// This build finds two in each: the rounds of `1.16 · 300² ∫ (t (t − 0.3)(t − 1))² dt = 6.1369303` and
/// `257.3487840` (from 0 to 0.3 and on to 1), and the cubic's loop `(3000/7) √(5/7) = 362.2089663` with
/// the region beside it, 240 less. So each body comes out differently: that is said, the loops
/// are kept as saved, and Undo shows them rebuilt. A pick of the quartic is both of its rounds, with
/// a note; one of the cubic alone is its loop still.
#[test]
fn a_spline_that_crosses_itself_saved_by_0_73_0_says_its_regions_came_out_differently() {
    let volumes = |s: &mut Session| -> Vec<(String, u64, f64)> {
        let m = run(s, "inspect.measure", json!({}));
        let body = |b: &Value| (b["name"].as_str().unwrap().into(), b["faces"].as_u64().unwrap(), b["volume_mm3"].as_f64().unwrap());
        m["bodies"].as_array().unwrap().iter().map(body).collect()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spline-crosses-itself-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved =
        [("Rounds", 3, 2634.857142857), ("Picked rounds", 3, 5269.714285714), ("Loop", 341, 3621.931912280), ("Picked loop", 341, 7243.863824561)];
    let is_saved = |when: &str, got: &[(String, u64, f64)], names: &[&str]| {
        for (name, faces, volume) in saved.iter().filter(|(name, ..)| names.contains(name)) {
            let (_, f, v) = got.iter().find(|b| b.0 == *name).unwrap_or_else(|| panic!("{when}: no {name}: {got:?}"));
            assert!(f == faces && rel(*v, *volume) < 1e-9, "{when}: {name}: {got:?}");
        }
    };
    let shown = volumes(&mut s);
    assert_eq!(shown.len(), 4, "{shown:?}");
    is_saved("shown at first", &shown, &["Rounds", "Picked rounds", "Loop", "Picked loop"]);

    let said = s.settle_recheck(true).join(" ");
    for (name, ..) in saved {
        assert!(said.contains(&format!("{name} came out differently")), "{name}: {said}");
    }
    is_saved("kept", &volumes(&mut s), &["Loop", "Picked loop"]);

    run(&mut s, "edit.undo", json!({}));
    let mut rebuilt = volumes(&mut s);
    rebuilt.sort_by(|a, b| a.2.total_cmp(&b.2));
    let (small, large, round) = (6.136930285714, 257.348784, 3000.0 / 7.0 * (5.0f64 / 7.0).sqrt());
    // Two flat ends, and a wall for each of the loop's pieces: two of the curve, and the line.
    let want = [
        (4, 10.0 * small),
        (4, 20.0 * small),
        (5, 10.0 * (round - 240.0)),
        (4, 10.0 * large),
        (4, 10.0 * round),
        (4, 20.0 * large),
        (4, 20.0 * round),
    ];
    assert_eq!(rebuilt.len(), want.len(), "{rebuilt:?}");
    for (got, (faces, volume)) in rebuilt.iter().zip(want) {
        assert!(got.1 == faces && rel(got.2, volume) < 1e-6, "{got:?} against {faces} faces, {volume}: {rebuilt:?}");
    }
    let warned: Vec<&str> = s.model.results.iter().filter_map(|r| r.warning.as_deref()).filter(|w| w.contains("crosses itself")).collect();
    let note = "`s1` of Through crosses itself, so it bounds 2 regions; using each of them";
    assert!(warned.len() == 1 && warned[0].contains(note), "{warned:?}");
}

/// A new design's sketch with these splines, one span each of its control points, and weights `ratioⁱ`,
/// extruded 10: each body's faces and volume, by volume.
fn extruded_spans(splines: &[&[[f64; 2]]], ratio: f64) -> Vec<(u64, f64)> {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for ctrl in splines {
        let n = ctrl.len();
        let mut dxf =
            format!("0\nSECTION\n2\nENTITIES\n0\nSPLINE\n70\n{}\n71\n{}\n72\n{}\n73\n{n}\n", if ratio == 1.0 { 0 } else { 4 }, n - 1, 2 * n);
        (0..2 * n).for_each(|k| dxf += &format!("40\n{}\n", k / n));
        if ratio != 1.0 {
            (0..n).for_each(|i| dxf += &format!("41\n{}\n", ratio.det_powi(i as i32)));
        }
        ctrl.iter().for_each(|[x, y]| dxf += &format!("10\n{x}\n20\n{y}\n30\n0\n"));
        run(&mut s, "sketch.insert_dxf", json!({"text": dxf + "0\nENDSEC\n0\nEOF\n"}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let body = |b: &Value| (b["faces"].as_u64().unwrap(), b["volume_mm3"].as_f64().unwrap());
    let mut bodies: Vec<(u64, f64)> = m["bodies"].as_array().unwrap().iter().map(body).collect();
    bodies.sort_by(|a, b| a.1.total_cmp(&b.1));
    bodies
}

/// #34064 (review): a closed spline of one span that passes its own end twice extrudes as three
/// solids, one a round, plain and weighted, each with two walls of the curve and two flat ends. The
/// quintic is `(1, 0.2) b + (−0.6, 2.2) t b`, `b = 1500 t (t − ¼)(t − 0.7)(t − 1)`; a round's area is `1.16 ∫ b²
/// dt`: 22.0971135, 57.1146766 and 94.2703528. Two closed cubics that touch at their ends make two solids
/// the same way: (0, 0), (5, −8), (15, 0), (0, 0) has the area `0.15 · |(5, −8) × (15, 0)| = 18`.
#[test]
fn closed_spans_that_touch_at_a_point_extrude_as_a_solid_each() {
    let quintic = [[0.0, 0.0], [-52.5, -10.5], [79.5, -45.0], [2.25, 209.25], [-27.0, -162.0], [0.0, 0.0]];
    let is = |got: Vec<(u64, f64)>, want: &[f64]| {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for ((faces, volume), want) in got.iter().zip(want) {
            assert!(*faces == 4 && rel(*volume, *want) < 1e-6, "{got:?} against {want}");
        }
    };
    let turned = quintic.map(|[x, y]| [-x, -y]);
    let backwards: Vec<[f64; 2]> = quintic.iter().rev().copied().collect();
    for ratio in [1.0, 2.0] {
        for ctrl in [&quintic[..], &turned[..], &backwards[..]] {
            is(extruded_spans(&[ctrl], ratio), &[220.971135, 571.146766, 942.703528]);
        }
        let tear = [[0.0, 0.0], [5.0, -8.0], [15.0, 0.0], [0.0, 0.0]];
        is(extruded_spans(&[&tear[..], &tear.map(|[x, y]| [-x, -y])[..]], ratio), &[180.0, 180.0]);
    }
}
