//! solidcore#3328: a chamfer refused as too large whose search for a smaller size builds
//! nothing, the smallest size failing in SMLib, was still refused as "larger than the faces
//! beside its edges allow", which sends users after smaller sizes that fail too.
//!
//! The part: a 20 mm cube with r 2 rounds on two top edges meeting at a corner, and a chamfer on
//! the upright edge below that corner, ending in the rounds' corner patch.
use serde_json::{Value, json};
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: Value) {
    if let Err(e) = s.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

fn cube_with_a_rounded_corner() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 20], [20, 10, 20]], "radius": 2}));
    s
}

#[test]
fn a_chamfer_no_size_of_which_builds_says_why_not_too_large() {
    let mut s = cube_with_a_rounded_corner();
    let e = s.execute("solid.chamfer", &json!({"edges": [[20, 0, 10]], "distance": 4})).expect_err("built").to_string();
    assert!(!e.contains("larger than the faces"), "{e}");
    assert!(!e.contains("not supported yet"), "{e}");
    assert!(e.contains("no distance tried builds ("), "{e}");
    assert!(e.contains("(status 1001)"), "{e}");
}

/// #40597. The same edge picks as the command reproductions, including the
/// reporter's off-centre pick. At height z the retained rectangle has sides
/// clamp(L + H - d - z, 0, L) and clamp(W + z - d, 0, W).
#[test]
fn overlapping_chamfers_keep_the_requested_distance() {
    for ([l, w, h], d, pick_x, want) in [
        ([8.381257916254212, 4.295635576592742, 5.389496438210969], 4.850861365972431, 3.7715660623143954, 59.54443339503133),
        ([12.0, 5.0, 6.0], 5.5, 6.0, 3005.0 / 24.0),
        ([10.0, 6.0, 7.0], 6.5, 5.0, 477.0 / 4.0),
        ([12.0, 9.0, 8.0], 5.0, 6.0, 3617.0 / 6.0),
        ([14.0, 12.0, 8.0], 10.0, 7.0, 1024.0 / 3.0),
        ([12.18, 7.569, 11.245], 10.17, 6.09, 181.3686694065),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":l, "width":w, "height":h, "corner":[0,0,0], "operation":"new"}));
        let out = s.execute("solid.chamfer", &json!({"edges":[[0,w/2.0,h],[pick_x,w,0]], "distance":d})).unwrap();
        assert_eq!(out["picks"][0]["edge"], "F1:+z|F1:-x");
        assert_eq!(out["picks"][1]["edge"], "F1:+y|F1:-z");
        assert!(out["warning"].is_null(), "{out}");
        let part = s.execute("inspect.measure", &json!({})).unwrap();
        assert_eq!(part["body_count"], 1);
        assert_eq!(part["bodies"][0]["closed"], true);
        let got = part["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-9, "d={d}: {got} vs {want}");
    }
}

#[test]
fn overlapping_chamfers_that_remove_the_solid_say_so_without_a_fit_search() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":5.603, "width":8.25, "height":8.817, "corner":[0,0,0], "operation":"new"}));
    let before = s.execute("inspect.measure", &json!({})).unwrap();
    let features = s.doc.features.len();
    let e = s.execute("solid.chamfer", &json!({"edges":[[0,0,4.4085],[5.603,8.25,4.4085]], "distance":7.138})).unwrap_err().to_string();
    assert!(e.contains("remove the entire solid"), "{e}");
    assert!(!e.contains("largest distance"), "{e}");
    let after = s.execute("inspect.measure", &json!({})).unwrap();
    assert_eq!(after["bodies"], before["bodies"]);
    assert_eq!(s.doc.features.len(), features);
}
