use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: [(&str, f64, u64); 2]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == 2 && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-8));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #46116: `drafted-under-a-slight-fold-0.79.0.sc`, saved by SolidCraft 0.79.0, holds two parts 40 x 30
/// whose front wall turns outward at x = 20, drafted 10 degrees from z = 4 to the left of there.
/// Their tops fold on the same line:
/// - Slight: 3 down over 26, then 2.8 down over 26, 0.4 degrees less steep. 0.79.0 left a step in
///   front of the drafted wall, with one more face.
/// - Sharp: 3 down over 26, then 2 down over 26, 2.2 degrees less steep. 0.79.0 built it right.
///
/// The right volumes are integrated apart from the kernel: at each height the part begins at the
/// wall that is farther in.
///
/// The design opens as saved, the note names Slight and not Sharp, and Undo shows Slight without
/// the step and Sharp as it was.
#[test]
fn a_wall_drafted_under_a_slight_fold_saved_by_0_79_0_loses_its_step_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/drafted-under-a-slight-fold-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let sharp = ("Sharp", 35_177.875_554, 8);
    let saved = [("Slight", 35_024.599_821, 9), sharp];
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Slight came out differently") && !said.contains("Sharp"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", [("Slight", 35_022.478_130, 8), sharp]);
}

/// The body `name`: the outline `points` on the plane through the origin whose y runs along `up`, run
/// 60 to either side.
fn run_both_ways(s: &mut Session, name: &str, up: [f64; 3], points: &[[f64; 2]]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": up}, "name": name}));
    run(s, "sketch.line", json!({"points": points, "closed": true}));
    run(s, "sketch.finish", json!({}));
    let extrude = json!({"sketch": name, "profiles": "all", "distance": 120, "direction": "symmetric", "operation": "new", "body_name": name});
    run(s, "solid.extrude", extrude);
}

/// #46116: a wall moved so little at a corner on a slight fold that the edge the corner would open
/// along is too short for the checks. That corner stays on the fold, as it did before.
///
/// The part runs from x = -10 to 50, its front wall turns outward at x = 20, and its top falls 5
/// degrees up to there and 5.3 from there on. Its floor rises 2 degrees and then `bend` more. The
/// second wall moves out by less than a micron, or is drafted about a height just above the corner,
/// where it goes out by 0.0005. Over a floor folded by more than the tangency tolerance (0.5 degrees)
/// the corner opens at the floor, as it did before. Over one folded by less it has to open there while
/// the one at the top stays: the last part came out with 3.505 too much before. The body has a face
/// more than it had.
///
/// Built as a new design is, with Certify Geometry off: with it on these eight are refused, before and
/// now. The right volumes are integrated apart from the kernel, over x with both walls' y linear in z.
#[test]
fn a_wall_moved_by_little_at_a_slight_fold_is_still_moved_over_a_folded_floor() {
    let slope = |degrees: f64| 36.0 * degrees.to_radians().det_tan();
    let mut said = Vec::new();
    for (bend, out, want) in [
        (5.0, Some(0.0006), 53_228.103_802),
        (5.0, Some(0.0008), 53_228.281_695),
        (-3.0, Some(0.0006), 54_805.838_623),
        (-3.0, Some(0.0008), 54_806.029_526),
        (0.8, Some(0.0006), 54_059.233_879),
        (0.8, Some(0.0008), 54_059.418_626),
        (5.0, None, 55_041.016_716),
        (-0.4, None, 56_299.895_614),
    ] {
        let mut s = Session::default();
        assert!(!s.doc.certify_geometry);
        let floor = [[-16.0, -slope(2.0)], [20.0, 0.0], [56.0, slope(2.0 + bend)]];
        let top = [[56.0, 32.0 - slope(5.3)], [20.0, 32.0], [-16.0, 32.0 + slope(5.0)]];
        run_both_ways(&mut s, "Part", [0.0, 0.0, 1.0], &[floor, top].concat());
        let plan = [[-10.0, 0.0], [20.0, 0.0], [50.0, 7.5], [50.0, 30.0], [-10.0, 30.0]];
        run_both_ways(&mut s, "Plan", [0.0, 1.0, 0.0], &plan);
        run(&mut s, "solid.combine", json!({"target": "Part", "tools": ["Plan"], "operation": "intersect", "keep_tools": false}));
        let wall = [30.0, 2.5, 16.0];
        let made = match out {
            Some(distance) => s.execute("solid.offset_face", &json!({"faces": [wall], "distance": distance})),
            None => {
                let neutral = json!({"origin": [0, 0, 32.003], "normal": [0, 0, 1]});
                s.execute("solid.draft", &json!({"faces": [wall], "angle": 10, "neutral": neutral}))
            }
        };
        if let Err(e) = made {
            said.push(format!("floor bent {bend}, {out:?}: {e}"));
            continue;
        }
        // (checked before anything measures it: after a measure the check finds a gap on three of them)
        let check = run(&mut s, "inspect.check_body", json!({}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let (got, faces) = (m["total"]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
        if check["verdict"] != "usable" || faces != 10 || rel(got, want) > 1e-8 {
            said.push(format!("floor bent {bend}, {out:?}: {got}, by hand {want}, {faces} faces, {check}"));
        }
    }
    assert!(said.is_empty(), "{}", said.join("\n"));
}
