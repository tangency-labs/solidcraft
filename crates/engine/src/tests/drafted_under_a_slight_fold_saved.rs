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

/// Draws the outline `points` on `plane` and extrudes it `distance` along `direction` as the body `name`.
fn block(s: &mut Session, name: &str, plane: Value, points: Value, distance: f64, direction: &str) {
    run(s, "sketch.create", json!({"plane": plane, "name": name}));
    run(s, "sketch.line", json!({"points": points, "closed": true}));
    run(s, "sketch.finish", json!({}));
    let extrude = json!({"sketch": name, "profiles": "all", "distance": distance, "direction": direction, "operation": "new", "body_name": name});
    run(s, "solid.extrude", extrude);
}

/// How far a line rises over `long` at `degrees`.
fn rise(long: f64, degrees: f64) -> f64 {
    long * degrees.to_radians().det_tan()
}

/// What is wrong with a part whose second wall moved a little, if anything is: it should have the
/// volume `want` and `faces` faces then.
///
/// The part's section, run along y, is the outline `section` drawn from `corner`. In plan it runs from
/// x = -10 to 50 and up to y = 30, from the height `below` on, and its front wall turns outward at
/// x = 20. The wall from there on moves out by `out`, or is drafted 10 degrees about z = 32.003. It is
/// built as a new design is, with Certify Geometry off.
fn wrong(corner: [f64; 3], section: &[[f64; 2]], below: f64, out: Option<f64>, want: f64, faces: u64) -> Option<String> {
    let mut s = Session::default();
    assert!(!s.doc.certify_geometry);
    let upright = json!({"origin": corner, "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    block(&mut s, "Part", upright, json!(section), 120.0, "symmetric");
    let level = json!({"origin": [0, 0, below], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    block(&mut s, "Plan", level, json!([[-10, 0], [20, 0], [50, 7.5], [50, 30], [-10, 30]]), 300.0, "positive");
    run(&mut s, "solid.combine", json!({"target": "Part", "tools": ["Plan"], "operation": "intersect", "keep_tools": false}));
    let wall = json!([[35, 3.75, 12.8]]);
    let made = match out {
        Some(distance) => s.execute("solid.offset_face", &json!({"faces": wall, "distance": distance})),
        None => {
            let neutral = json!({"origin": [0, 0, 32.003], "normal": [0, 0, 1]});
            s.execute("solid.draft", &json!({"faces": wall, "angle": 10, "neutral": neutral}))
        }
    };
    if let Err(e) = made {
        return Some(format!("{section:?}, out by {out:?}: {e}"));
    }
    // (the check first: once some of these are measured, it finds a gap in them, as it did before)
    let check = run(&mut s, "inspect.check_body", json!({}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let (got, n) = (m["total"]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    let sound = check["verdict"] == "usable" || check["verdict"] == "sound";
    let right = sound && n == faces && rel(got, want) < 1e-8;
    (!right).then(|| format!("{section:?}, out by {out:?}: {got}, by hand {want}, {n} faces, {check}"))
}

/// #46116: the second wall moved in by less than a micron, over a flat floor. The top falls 5 degrees up
/// to the corner at x = 20, where it is 32 high, and `bend` less from there on. The edge that the corner
/// would open along is too short for the checks, and the corner stays on the fold, as it did before.
/// The volumes are integrated apart from the kernel.
#[test]
fn a_wall_moved_by_less_than_a_micron_on_a_slight_fold_is_still_moved() {
    let said: Vec<String> = [
        (-0.3, 0.0006, 54_136.898_078),
        (-0.3, 0.0008, 54_136.708_756),
        (-0.1, 0.0006, 54_176.492_293),
        (-0.1, 0.0008, 54_176.302_644),
        (0.3, 0.0006, 54_255.607_722),
        (0.3, 0.0008, 54_255.417_421),
        (0.45, 0.0006, 54_285.252_185),
        (0.45, 0.0008, 54_285.061_639),
    ]
    .into_iter()
    .filter_map(|(bend, by, want)| {
        let section = [[-100.0, rise(100.0, 5.0)], [0.0, 0.0], [100.0, rise(100.0, bend - 5.0)], [100.0, -276.0], [-100.0, -276.0]];
        wrong([20.0, 0.0, 32.0], &section, 0.0, Some(-by), want, 8)
    })
    .collect();
    assert!(said.is_empty(), "{}", said.join("\n"));
}

/// #46116: the second wall moved as little over a folded floor: out by less than a micron, or drafted
/// about a height just above the corner at the top, where it goes out by 0.0005. The top falls 5 degrees
/// up to x = 20 and 5.3 from there on, and the floor rises 2 degrees and then `bend` more, which is more
/// or less than the tangency tolerance (0.5 degrees).
///
/// The corner opens at the top and at the floor, and the part keeps its 9 faces: five walls, two halves
/// of the top and two of the floor. Before, a step stood in front of the wall at the top of all eight, a
/// tenth face of a millionth of a square mm that the volume doesn't show. The last part had one at the
/// floor too, 3.505 too much. The volumes are integrated apart from the kernel.
#[test]
fn a_wall_moved_by_little_at_a_slight_fold_is_still_moved_over_a_folded_floor() {
    let said: Vec<String> = [
        (5.0, Some(0.0006), 53_228.103_802),
        (5.0, Some(0.0008), 53_228.281_695),
        (-3.0, Some(0.0006), 54_805.838_623),
        (-3.0, Some(0.0008), 54_806.029_526),
        (0.8, Some(0.0006), 54_059.233_879),
        (0.8, Some(0.0008), 54_059.418_626),
        (5.0, None, 55_041.016_716),
        (-0.4, None, 56_299.895_614),
    ]
    .into_iter()
    .filter_map(|(bend, out, want)| {
        let section = [
            [-16.0, -rise(36.0, 2.0)],
            [20.0, 0.0],
            [56.0, rise(36.0, 2.0 + bend)],
            [56.0, 32.0 + rise(36.0, -5.3)],
            [20.0, 32.0],
            [-16.0, 32.0 + rise(36.0, 5.0)],
        ];
        wrong([0.0; 3], &section, -60.0, out, want, 9)
    })
    .collect();
    assert!(said.is_empty(), "{}", said.join("\n"));
}
