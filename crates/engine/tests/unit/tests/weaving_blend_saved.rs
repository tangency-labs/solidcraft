use super::*;

/// #39766: a stitched Blend Surface from a round body's rim to a slot's above it, in two parts.
/// `weaving-blend-a-0.71.0.sc` and `weaving-blend-b-0.71.0.sc` were saved by the 0.71.0 release.
///
/// The blend is fitted to the slot's edges within the tolerance and weaves across the slot's floor
/// along them. The middle of one such edge showed the right side, a point near its end the other
/// one, and the blend was refused. The designs open as saved, and every feature rebuilt gives one
/// closed body: in the first the same, without a note that something came out differently. The
/// second's blend now pairs its edges square across (the make family's pending result version,
/// `make-blend-surface-square-pairing.txt`), so a note says it came out differently, and Undo shows
/// the rebuilt one.
#[test]
fn a_blend_whose_edges_weave_across_the_next_face_builds_as_saved_by_0_71_0() {
    for (file, saved, rebuilt) in [("weaving-blend-a-0.71.0.sc", 3658.908987, None), ("weaving-blend-b-0.71.0.sc", 4.394552, Some(4.407141))] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let holds = |s: &mut Session, what: &str, expected: f64| {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}, {what}: {:?}", s.model.results);
            let bodies = s.model.state().bodies.clone();
            assert!(bodies.len() == 1 && bodies[0].is_closed(), "{file}, {what}: {} bodies", bodies.len());
            let made = volume(s);
            assert!(rel(made, expected) < 1e-6, "{file}, {what}: {made} against {expected}");
        };
        let said = opened.settle_recheck(true).join(" ");
        assert_eq!(said.contains("Body1 came out differently"), rebuilt.is_some(), "{file}: {said}");
        holds(&mut opened, "opened", saved);
        if rebuilt.is_some() {
            run(&mut opened, "edit.undo", json!({}));
        }
        let mut again = crate::session_new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
        holds(&mut opened, "after Undo, if it came out differently", rebuilt.unwrap_or(saved));
        holds(&mut again, "every feature rebuilt", rebuilt.unwrap_or(saved));
    }
}
