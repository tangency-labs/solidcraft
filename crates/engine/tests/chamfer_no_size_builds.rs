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
    s.model.set_names_sizes(true);
    let e = s.execute("solid.chamfer", &json!({"edges": [[20, 0, 10]], "distance": 4})).expect_err("built").to_string();
    assert!(!e.contains("larger than the faces"), "{e}");
    assert!(!e.contains("not supported yet"), "{e}");
    assert!(e.contains("no distance tried builds ("), "{e}");
    assert!(e.contains("(status 1001)"), "{e}");
}

/// The same where the refusal comes at once and the search runs beside the design.
#[test]
fn a_search_that_finds_no_size_says_so_in_document_inspect() {
    let mut s = cube_with_a_rounded_corner();
    s.set_answers_sizes(true);
    s.execute("solid.chamfer", &json!({"edges": [[20, 0, 10]], "distance": 4})).expect_err("built");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while s.tick_blend_sizes(Some(std::time::Duration::ZERO)) {
        assert!(std::time::Instant::now() < until, "the search never ended");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let refused = s.execute("document.inspect", &json!({})).expect("inspected")["refused"]["error"].to_string();
    assert!(refused.contains("no distance tried builds ("), "{refused}");
    assert!(!refused.contains("larger than the faces"), "{refused}");
}
