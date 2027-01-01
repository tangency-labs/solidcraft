//! Tests for `inspect.undercuts`: bodies built with real commands, the expected areas (mm²)
//! worked out by hand.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_kernel::Stop;

use crate::{EngineError, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn check(s: &mut Session, p: Value) -> Value {
    run(s, "inspect.undercuts", p)
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("inspect.undercuts", &p) {
        Ok(v) => panic!("{p} was taken: {v}"),
        Err(e) => e.to_string(),
    }
}

fn near(x: &Value, want: f64, within: f64) {
    assert!(x.as_f64().is_some_and(|x| (x - want).abs() <= within), "{x}, not {want}");
}

/// A box of 40 × 30 × 20 named `Block`.
fn plain() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    s
}

/// The block with a hole of 6 mm along Y at x 20, z 10.
fn block() -> Session {
    let mut s = plain();
    run(&mut s, "solid.cylinder", json!({"base": [20, -5, 10], "axis": "Y", "radius": 3, "height": 40, "operation": "cut"}));
    s
}

/// A box of 60 × 30 × 20 with a hole of radius 4 at 45° through it.
fn tilted() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"base": [10, 15, -10], "axis": [1, 0, 1], "radius": 4, "height": 60, "operation": "cut"}));
    s
}

/// A box of 40 × 40 × 20 with a ball of radius 10 cut out of its middle, open at the top.
fn round_cavity() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [20, 20, 14], "operation": "cut"}));
    s
}

/// A box with a closed hollow in it.
fn hollow() -> Session {
    let mut s = plain();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 8, "corner": [10, 10, 6], "operation": "cut"}));
    s
}

fn design(s: &Session) -> String {
    s.doc.to_json()
}

#[test]
fn the_issues_block_reports_its_cross_hole() {
    let mut s = block();
    let r = check(&mut s, json!({}));
    assert_eq!((r["body"].clone(), r["pull"].clone()), (json!("Block"), json!([0.0, 0.0, 1.0])), "{r}");
    let areas = &r["areas_mm2"];
    near(&areas["side_a"], 1200.0, 0.3);
    near(&areas["side_b"], 1200.0, 0.3);
    near(&areas["straight"], 2743.45, 0.3);
    near(&areas["undercut"], 565.49, 0.3);
    near(&areas["possible_undercut"], 0.0, 0.0);
    near(&areas["sealed"], 0.0, 0.0);
    near(&areas["unchecked"], 0.0, 0.0);
    let found = r["undercuts"].as_array().cloned().unwrap_or_default();
    assert_eq!(found.len(), 1, "{r}");
    let hole = &found[0];
    assert_eq!(hole["blocked_by"], json!([hole["face"]]), "{r}");
    near(&hole["area_mm2"], 565.49, 0.3);
    near(&hole["face_area_mm2"], 565.49, 0.3);
    assert_eq!((hole["approximate"].clone(), hole["error_estimate_mm2"].clone()), (json!(false), json!(0.0)), "{r}");
    assert_eq!((r["complete"].clone(), r["clear"].clone(), r["limit_reached"].clone()), (json!(true), json!(false), json!(false)), "{r}");
    assert_eq!((r["possible_undercuts"].clone(), r["sealed"].clone(), r["unchecked"].clone()), (json!([]), json!([]), json!([])), "{r}");
    assert!(r["steps"].as_u64().is_some_and(|n| n > 0), "{r}");
}

#[test]
fn a_tilted_hole_is_partly_undercut() {
    let r = check(&mut tilted(), json!({}));
    near(&r["areas_mm2"]["undercut"], 454.86, 0.3);
    let hole = &r["undercuts"][0];
    assert_eq!(hole["approximate"], json!(true), "{r}");
    assert!(hole["error_estimate_mm2"].as_f64().is_some_and(|e| e > 0.0), "{r}");
}

/// The mouth has radius 8, at 6 over the ball's middle. Stuck are the zone of the ball from its middle
/// up to the mouth, 2π × 10 × 6 = 376.99, and as seen from above what lies under it: of the lower half, 2π × 10²,
/// the part outside the mouth, which is the zone from 6 under the middle up to it, as large again.
#[test]
fn a_round_cavity_is_stuck_beside_its_mouth() {
    let r = check(&mut round_cavity(), json!({}));
    // The ball is cut from its lowest point to the mouth, 126.87°, in rows that turn by 10° at most: 16 of
    // 7.93°. It turns over within the row from 2.78° under its middle to 5.15° above, H = 1.382 high, which
    // begins h = 0.485 under it. Its flat piece meets the middle h (H - h) / 2R inside the ball, so of the
    // next row that much less h² / 2R finds nothing across from it. That row leans (2h + H) / 2R, so it loses
    // a height of h (H - 2h) / (2h + H) = 0.0852, or 0.0852 × 2π × 10 = 5.35.
    // What the mouth leaves free of the lower half ends 36.87° under the middle, in the row from 42.43° to
    // 34.50°. There, 5.56° and 2.37° from its ends, the piece lies 10 / 2 × 0.0970 × 0.0414 = 0.0201 beside
    // the ball, on a slope where that is 0.0201 / 0.6 of height: 2.10 more.
    // A cover up to 0.002 wide doesn't count, along both lines, 2π × 10 and 2π × 8: 0.23.
    let stuck = r["areas_mm2"]["undercut"].as_f64().unwrap_or_default();
    assert!((753.98 - 7.68..=753.98 + 1.0).contains(&stuck), "{r}");
    assert_eq!((r["complete"].clone(), r["clear"].clone()), (json!(true), json!(false)), "{r}");
    let entry = &r["undercuts"][0];
    assert_eq!((entry["approximate"].clone(), entry["blocked_by"].clone()), (json!(true), json!([entry["face"]])), "{r}");
    assert_eq!(entry["error_estimate_mm2"], Value::Null, "{r}");
}

#[test]
fn at_is_a_point_on_the_undercut_face() {
    for mut s in [block(), tilted(), round_cavity()] {
        let r = check(&mut s, json!({}));
        let entry = r["undercuts"][0].clone();
        let at: [f64; 3] = serde_json::from_value(entry["at"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
        let state = s.world_state().unwrap_or_else(|e| panic!("{e}"));
        let body = state.body("Block").unwrap_or_else(|| panic!("no Block"));
        let picked = solidcraft_doc::appearance::face_index_at(body, Vec3::new(at[0], at[1], at[2]));
        assert_eq!(picked.map(|f| json!(f)), Some(entry["face"].clone()), "{r}");
    }
}

#[test]
fn the_command_changes_nothing() {
    let mut s = block();
    let before = (s.undo.len(), design(&s));
    check(&mut s, json!({}));
    assert_eq!((s.undo.len(), design(&s)), before);
}

#[test]
fn a_body_must_be_named_when_two_are_shown() {
    let mut s = plain();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Other"}));
    let e = refused(&mut s, json!({}));
    assert!(e.contains("`body`"), "{e}");
    assert_eq!(check(&mut s, json!({"body": "Other"}))["body"], json!("Other"));
}

#[test]
fn the_reply_gives_the_pull_as_a_unit_direction() {
    let mut s = plain();
    for (asked, unit) in [([0, 0, 3], [0.0, 0.0, 1.0]), ([3, 0, 4], [0.6, 0.0, 0.8])] {
        let r = check(&mut s, json!({"pull": asked}));
        assert_eq!(r["pull"].as_array().map(Vec::len), Some(3), "{r}");
        for (i, want) in unit.into_iter().enumerate() {
            near(&r["pull"][i], want, 1e-12);
        }
    }
}

#[test]
fn a_hidden_body_counts_only_when_named() {
    let mut s = plain();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Other"}));
    run(&mut s, "browser.visibility", json!({"visible": false, "items": ["Block"]}));
    assert_eq!(check(&mut s, json!({}))["body"], json!("Other"));
    assert_eq!(check(&mut s, json!({"body": "Block"}))["body"], json!("Block"));
}

#[test]
fn bad_calls_are_refused() {
    let mut s = plain();
    for (p, says) in [
        (json!({"pull": [0, 0, 0]}), "`pull`"),
        (json!({"pull": "Z"}), "`pull`"),
        (json!({"max_steps": 0}), "`max_steps`"),
        (json!({"body": 5}), "`body`"),
        (json!({"body": "Nope"}), "no body `Nope`"),
        (json!({"pul": [1, 0, 0]}), "`pul`"),
    ] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(says), "{p}: {e}");
    }
    // No body at all.
    let e = refused(&mut crate::session(), json!({}));
    assert!(e.contains("`body`"), "{e}");

    // A mesh body.
    let dir = std::env::temp_dir().join(format!("solidcraft-undercuts-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let stl = dir.join("block.stl");
    run(&mut s, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut meshed = crate::session();
    run(&mut meshed, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let state = meshed.world_state().unwrap_or_else(|e| panic!("{e}"));
    let name = state.bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap_or_else(|| panic!("no mesh body"));
    let e = refused(&mut meshed, json!({"body": name}));
    assert!(e.contains("`body`") && e.contains("mesh"), "{e}");

    // A surface.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "D"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, -5], [10, 10]], "ids": ["d"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "D", "curves": ["d"], "distance": 10, "direction": "symmetric", "body_name": "Sheet"}));
    let e = refused(&mut s, json!({"body": "Sheet"}));
    assert!(e.contains("`body`") && e.contains("surface"), "{e}");
    // It doesn't count as a second body.
    assert_eq!(check(&mut s, json!({}))["body"], json!("Block"));
}

#[test]
fn clear_needs_everything_to_be_free() {
    let r = check(&mut plain(), json!({}));
    assert_eq!((r["complete"].clone(), r["clear"].clone()), (json!(true), json!(true)), "{r}");
    let r = check(&mut block(), json!({}));
    assert_eq!((r["complete"].clone(), r["clear"].clone()), (json!(true), json!(false)), "{r}");
    let r = check(&mut hollow(), json!({}));
    assert_eq!((r["complete"].clone(), r["clear"].clone()), (json!(true), json!(false)), "{r}");
    assert_eq!(r["sealed"].as_array().map(Vec::len), Some(6), "{r}");
    near(&r["areas_mm2"]["sealed"], 880.0, 0.01);
    near(&r["areas_mm2"]["undercut"], 0.0, 0.0);
}

#[test]
fn a_stopped_command_leaves_the_design_alone() {
    let mut s = block();
    let before = (s.undo.len(), design(&s));
    let stop = Stop::new();
    stop.stop();
    let stopped = stop.within(|| s.execute("inspect.undercuts", &json!({})));
    assert!(matches!(stopped, Err(EngineError::Cancelled(_))), "{stopped:?}");
    assert_eq!((s.undo.len(), design(&s)), before);
}

#[test]
fn a_ball_is_clear() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 8, "center": [0, 0, 0], "body_name": "Ball"}));
    let r = check(&mut s, json!({}));
    assert_eq!((r["complete"].clone(), r["clear"].clone()), (json!(true), json!(true)), "{r}");
    // 2π × 8² each way.
    near(&r["areas_mm2"]["side_a"], 402.12, 4.02);
    near(&r["areas_mm2"]["side_b"], 402.12, 4.02);
    assert_eq!(r["areas_mm2"]["approximate"], json!(true), "{r}");
    assert_eq!(r["free_tolerance_mm"], json!(0.004), "{r}");
    let coarser = r["coarser_faces"].as_array().cloned().unwrap_or_default();
    let [ball] = &coarser[..] else { panic!("{r}") };
    assert_eq!(ball["face"], json!(0), "{r}");
    near(&ball["free_tolerance_mm"], 0.2, 1e-9);
}

/// A ball of radius 10 with a post of radius 1 out of its top, and a cap of radius 2 on that.
#[test]
fn a_tiny_undercut_on_a_ball_is_a_possible_one() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 5], "axis": "Z", "radius": 1, "height": 10.5, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 15], "axis": "Z", "radius": 2, "height": 1, "operation": "join"}));
    let r = check(&mut s, json!({}));
    let list = |r: &Value, key: &str| r[key].as_array().cloned().unwrap_or_default();
    // Of the ball the zone between the radii 1 and 2 is under the cap: 2π × 10 (√99 - √96) = 9.545, which
    // is 0.76% of it.
    let [ball] = &list(&r, "possible_undercuts")[..] else { panic!("{r}") };
    near(&ball["area_mm2"], 9.545, 0.1);
    assert!(ball["face_area_mm2"].as_f64().is_some_and(|a| a > 1200.0) && ball["error_estimate_mm2"].is_null(), "{r}");
    // Stuck for sure are the cap's underside, π (2² - 1²), and the post, 2π × (15 - √99) = 31.73.
    let stuck = list(&r, "undercuts");
    assert!(stuck.len() == 2 && stuck.iter().all(|f| f["face"] != ball["face"]), "{r}");
    near(&r["areas_mm2"]["undercut"], 41.16, 0.41);
    assert_eq!((r["complete"].clone(), r["clear"].clone()), (json!(true), json!(false)), "{r}");

    // One step short of all, the limit ends the work on the errors: what was found stays.
    let steps = r["steps"].as_u64().unwrap_or_default();
    let short = check(&mut s, json!({"max_steps": steps - 1}));
    assert_eq!(
        (short["limit_reached"].clone(), short["complete"].clone(), short["clear"].clone()),
        (json!(true), json!(false), json!(false)),
        "{short}"
    );
    assert_eq!((short["unchecked"].clone(), short["areas_mm2"].clone()), (json!([]), r["areas_mm2"].clone()), "{short}");
    let found = [list(&short, "undercuts"), list(&short, "possible_undercuts")].concat();
    assert!(found.len() == 3 && found.iter().all(|f| f["approximate"] == json!(false) || f["error_estimate_mm2"].is_null()), "{short}");
}

#[test]
fn a_spent_limit_is_never_clear() {
    let r = check(&mut plain(), json!({"max_steps": 1}));
    assert_eq!((r["complete"].clone(), r["clear"].clone(), r["limit_reached"].clone()), (json!(false), json!(false), json!(true)), "{r}");
    assert_eq!(r["undercuts"], json!([]), "{r}");
    let left = r["unchecked"].as_array().cloned().unwrap_or_default();
    assert!(left.len() == 6 && left.iter().all(|f| f["reason"] == "work_limit"), "{r}");
}

#[test]
fn the_totals_say_when_they_are_approximate() {
    assert_eq!(check(&mut block(), json!({}))["areas_mm2"]["approximate"], json!(false));
    assert_eq!(check(&mut tilted(), json!({}))["areas_mm2"]["approximate"], json!(true));
}

#[test]
fn the_reply_says_how_fine_free_is() {
    let r = check(&mut block(), json!({}));
    assert_eq!((r["free_tolerance_mm"].clone(), r["coarser_faces"].clone()), (json!(0.004), json!([])), "{r}");
}
