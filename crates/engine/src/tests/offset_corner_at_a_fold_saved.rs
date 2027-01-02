use super::*;
use solidcraft_derive::json;

/// A part 50 long and 40 deep whose front runs along y = 0 to an inside corner at x = 20 and leans
/// out by a half from there. Its top is 60 high from x = `fold` on and rises by a half before that.
fn part(fold: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [50, -15], [50, 40], [0, 40], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 90, "operation": "new", "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    let high = 60.0 + (fold + 10.0) / 2.0;
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [60, 0], [60, 60], [fold, 60], [-10, high], [-10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 200, "direction": "symmetric", "operation": "intersect", "targets": ["P"]}));
    s
}

/// The part's volume with its front at y = `front`: the depth times the height, which is straight
/// between the front's corner and the fold, so that Simpson's rule gives it whole.
fn by_hand(fold: f64, front: f64) -> f64 {
    let corner = 20.0 - 2.0 * front;
    let slice = |x: f64| (40.0 - front.min(10.0 - x / 2.0)) * (60.0 + (fold - x).max(0.0) / 2.0);
    let mut cuts = [0.0, corner, fold, 50.0];
    cuts.sort_by(f64::total_cmp);
    cuts.windows(2).map(|w| (w[1] - w[0]) / 6.0 * (slice(w[0]) + 4.0 * slice(f64::midpoint(w[0], w[1])) + slice(w[1]))).sum()
}

/// The front moved into the part by `by`: what the command says, and the volume then.
fn moved(s: &mut Session, by: f64, turn: bool) -> (std::result::Result<String, String>, f64) {
    let made = if turn {
        s.execute("solid.transform_face", &json!({"face": [10, 0, 30], "translate": [0, by, 0]}))
    } else {
        s.execute("solid.offset_face", &json!({"faces": [[10, 0, 30]], "distance": -by}))
    };
    (made.map(|v| v["warning"].to_string()).map_err(|e| e.to_string()), volume(s))
}

/// #39608: a wall moved into the part beside a fold of the top that runs through its corner is
/// never built wrong without a word. Moved by 2 the corner comes to x = 16, where the top is 62
/// high; the kernel took it at 60, on the flat half carried on past the fold.
#[test]
fn a_wall_moved_in_beside_a_fold_at_its_corner_is_right_or_refused() {
    for by_transform in [false, true] {
        let mut s = part(20.0);
        let before = volume(&mut s);
        assert!(rel(before, by_hand(20.0, 0.0)) < 1e-9, "the part: {before}, not {}", by_hand(20.0, 0.0));
        match moved(&mut s, 2.0, by_transform) {
            (Ok(_), now) => assert!(rel(now, by_hand(20.0, 2.0)) < 1e-9, "{now}, not {}", by_hand(20.0, 2.0)),
            (Err(why), now) => {
                assert!(why.contains("fold"), "{why}");
                assert!(rel(now, before) < 1e-12, "{now} after the refusal");
            }
        }
        // a corner 0.02 off is told, one 0.0004 off is not
        let mut s = part(20.0);
        let (told, _) = moved(&mut s, 0.02, by_transform);
        assert!(told.as_ref().is_ok_and(|w| w.contains("off the face beside it")), "{told:?}");
        let mut s = part(20.0);
        let (told, now) = moved(&mut s, 0.0004, by_transform);
        assert_eq!(told.as_deref(), Ok("null"));
        assert!(rel(now, by_hand(20.0, 0.0004)) < 1e-9, "{now}");
    }
}

/// With the fold 5 away from the corner, or the wall moved by less than reaches it, the same move
/// is right and says nothing.
#[test]
fn a_wall_moved_in_beside_a_fold_away_from_its_corner_is_right() {
    for (fold, by) in [(25.0, 2.0), (10.0, 2.0), (30.0, 6.0)] {
        for by_transform in [false, true] {
            let mut s = part(fold);
            let (told, now) = moved(&mut s, by, by_transform);
            assert_eq!(told.as_deref(), Ok("null"), "the fold at {fold}, by {by}");
            assert!(rel(now, by_hand(fold, by)) < 1e-9, "the fold at {fold}, by {by}: {now}, not {}", by_hand(fold, by));
        }
    }
}

/// The same where a second solid of the same body lies on the part's end (#41357):
/// `two-touching-boxes-one-body.step`, the box from x = 8.427 to 17.508 cut to such a part, its front at
/// y = 1 up to an inside corner at x = 12 and its top 9 high from there and rising before it. The
/// corner is told of and refused as it is without the second solid.
#[test]
fn a_wall_beside_a_fold_is_told_of_where_another_solid_touches_the_part() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/two-touching-boxes-one-body.step");
    let cut = |s: &mut Session, plane: serde_json::Value, points: serde_json::Value| {
        run(s, "sketch.create", json!({"plane": plane}));
        run(s, "sketch.line", json!({"points": points, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"distance": 60, "direction": "symmetric", "operation": "cut", "targets": ["part"]}));
    };
    for by_transform in [false, true] {
        for (by, refused) in [(0.01, false), (0.5, true)] {
            let mut s = Session::default();
            run(&mut s, "file.insert_step", json!({"path": path}));
            cut(&mut s, json!("XY"), json!([[8.427, 1], [12, 1], [14, 0], [14, -5], [8.427, -5]]));
            let upright = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
            cut(&mut s, upright, json!([[8, 11], [12, 9], [20, 9], [20, 20], [8, 20]]));
            let before = volume(&mut s);
            let made = if by_transform {
                s.execute("solid.transform_face", &json!({"body": "part", "face": [10, 1, 7], "translate": [0, by, 0]}))
            } else {
                s.execute("solid.offset_face", &json!({"body": "part", "faces": [[10, 1, 7]], "distance": -by}))
            };
            match made {
                Ok(v) => assert!(!refused && v["warning"].to_string().contains("off the face beside it"), "by {by}: {v}"),
                Err(why) => assert!(refused && why.to_string().contains("fold"), "by {by}: {why}"),
            }
            assert_eq!(rel(volume(&mut s), before) < 1e-12, refused, "by {by}");
        }
    }
}

/// What 0.80.0 made of the part with its front moved in by 2 (mm³): with the corner at x = 16 taken at
/// 60, the top of the strip moved in runs level from there, 2.67 mm³ under [`by_hand`].
const SAVED: f64 = 135_140.0;

/// `offset-corner-at-a-fold-0.80.0.sc` and `transform-corner-at-a-fold-0.80.0.sc`, saved by SolidCraft
/// 0.80.0 (`solidcraft-cli run --save`): the part with its front moved in by 2, by Offset Face and by
/// Transform Face. 0.80.0 made and saved the wrong body, with no message. Opened, it is shown as
/// saved; the rebuild keeps it and says that the move can't be rebuilt, and why.
#[test]
fn a_design_0_80_0_saved_with_the_wrong_corner_keeps_its_body_and_says_why() {
    for name in ["offset", "transform"] {
        let file = format!("src/tests/fixtures/{name}-corner-at-a-fold-0.80.0.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let saved = volume(&mut s);
        assert!(rel(saved, SAVED) < 1e-9 && rel(saved, by_hand(20.0, 2.0)) > 1e-5, "{name}: {saved}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("can't be rebuilt") && said.contains("wrong side of the fold"), "{name}: {said}");
        assert!(rel(volume(&mut s), saved) < 1e-9, "{name}, rebuilt: {}", volume(&mut s));
    }
}
