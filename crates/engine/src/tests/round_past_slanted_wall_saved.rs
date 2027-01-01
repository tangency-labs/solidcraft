//! An inside round that ends on a slanted wall where it bends away: in a design saved by 0.69.0, and
//! what is said where a hole or a boss in its band is in the way.

use super::*;

/// The one body's volume and face count.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// The round's radius was changed from 3 to 8 mm, which 0.69.0 refused: it saved the part without
/// the round. The volume with it is the one 0.69.0 gives where the round is made before the wall
/// is cut. Opened, it is shown as saved; the rebuild shows the round, naming it as a step that
/// builds now, Undo shows the part as saved, and Redo with the round again.
#[test]
fn a_round_past_a_slanted_wall_refused_by_0_69_0_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-past-slanted-wall-seam-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "when opened", 33891.1479385595, 10);
    let said = s.settle_recheck(true).join(" ");
    holds(&mut s, "rebuilt", 33963.69072113101, 11);
    crate::tests::rebuilt_then_undone(&mut s, &said, "Body1");
    holds(&mut s, "as saved after Undo", 33891.1479385595, 10);
    run(&mut s, "edit.redo", json!({}));
    holds(&mut s, "rebuilt again", 33963.69072113101, 11);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// The wall bends away just past the round's end, and a hole or a boss lies across the round's band:
/// no piece of the round is left there. The refusal says what is in the way, as it does where the
/// wall is straight, not that the result is empty. Beside a smaller hole the round builds, and the
/// part is the one with the hole cut after the round: the hole 1.3 high ends at z -3.7, and a round
/// of 6.7 comes down to z -2.775 (6.7 tan 22.5 deg). The one 2.2 high, up to z -2.8, reaches 0.06 into
/// the band of a round of 6.9.
#[test]
fn a_round_past_a_slanted_wall_with_a_feature_across_its_band_says_what_is_in_the_way() {
    let too_large = "the fillet is larger than the faces beside its edges allow";
    // where the wall starts, bends and ends, its bend's radius; the feature and the round's radius
    let hole = |corner: [f64; 3], length: f64, height: f64| json!({"corner": corner, "length": length, "width": 14, "height": height, "operation": "cut", "targets": ["Part"]});
    let boss = json!({"corner": [3.5, -3.8, -6.2], "length": 2, "width": 5, "height": 1, "operation": "join", "targets": ["Part"]});
    for (wall, bend, feature, radius, expected) in [
        ([-15.0, -1.7, 13.0], 0.7, hole([4.2, -1.0, -5.0], 1.0, 1.3), 6.7, Ok(59745.280036)),
        ([-15.0, -1.7, 13.0], 0.7, hole([4.2, -1.0, -5.0], 1.0, 2.2), 6.9, Err(too_large)),
        ([-15.0, -1.7, 13.0], 0.7, hole([4.0, -1.0, -5.0], 1.0, 1.0), 6.5, Ok(59745.74495023247)),
        ([10.0, -0.5, -4.0], 2.0, hole([-3.5, -1.0, -3.4], 2.0, 3.0), 1.2, Err(too_large)),
        ([40.0, -0.7, -3.7], 0.8, boss, 10.0, Err("the blend failed")),
    ] {
        let mut s = Session::default();
        let [low, at, up] = wall;
        let notch = [[-12, 12], [0, 0], [0, -20], [12, -20], [12, 30], [-12, 30]];
        run(&mut s, "sketch.create", json!({"name": "Notch", "plane": {"origin": [-70, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": notch, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Notch", "distance": 140, "operation": "new", "body_name": "Part"}));
        let outline = json!([[-80, -25], [low, -25], [10, at], [up, 15], [-80, 15]]);
        run(&mut s, "sketch.create", json!({"name": "Wall", "plane": {"origin": [0, 0, -40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Wall", "distance": 90, "operation": "new", "body_name": "Wall"}));
        run(&mut s, "solid.fillet", json!({"edges": [[10, at, 0]], "radius": bend}));
        run(&mut s, "solid.combine", json!({"target": "Part", "tools": ["Wall"], "operation": "intersect"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-75, -18, -25], "length": 30, "width": 21, "height": 60, "operation": "cut", "targets": ["Part"]}),
        );
        run(&mut s, "solid.box", feature);
        let round = json!({"edges": [[-14, 0, 0]], "radius": radius});
        match expected {
            Ok(volume) => {
                run(&mut s, "solid.fillet", round);
                holds(&mut s, "beside the smaller hole", volume, 17);
            }
            Err(says) => {
                let refused = s.execute("solid.fillet", &round).unwrap_err().to_string();
                assert!(refused.contains(says) && !refused.contains("empty body"), "{radius}: {refused}");
            }
        }
    }
}
