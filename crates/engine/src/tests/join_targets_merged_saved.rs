use super::*;

/// #35653: `join-targets-merged-0.70.0.sc`, saved by a CLI built from the v0.70.0 tag, holds a
/// 10 x 10 x 10 box A at x = 100, a cylinder B (radius 20, height 10) round Z, and three rings
/// round Z joined to the targets A and B: radius 20 to 25 and 40 to 45, both 10 high, and 60 to 62,
/// 5 high. Only the first touches a target, B. 0.70.0 took an undecided contact for a real one and
/// merged B into A: one body, the sum of all five.
///
/// This build merges a target into another only on proved contact (the boolean family's pending
/// result version, `boolean-join-targets-undecided-contact.txt`). The design opens as saved, the
/// note says A came out differently, and Undo shows the two bodies apart: B with the ring it
/// touches, A with the two loose ones. An edit of B made before the rebuild ends stays.
#[test]
fn targets_a_join_merged_in_0_70_0_come_apart_when_its_design_is_opened() {
    let a = 1000.0 + PI * ((45.0 * 45.0 - 40.0 * 40.0) * 10.0 + (62.0 * 62.0 - 60.0 * 60.0) * 5.0);
    let b = PI * 25.0 * 25.0 * 10.0;
    let volume = |s: &Session, name: &str| solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume;
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-targets-merged-0.70.0.sc");
    let open = || {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({ "path": path }));
        s
    };
    let mut s = open();
    assert_eq!(names(&s), ["A"], "shown as saved");
    assert!(rel(volume(&s, "A"), a + b) < 1e-9, "shown as saved: {}", volume(&s, "A"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && !said.contains("was not in the design"), "{said}");
    assert_eq!(names(&s), ["A"], "kept as saved, without the rebuilt B beside it");
    assert!(rel(volume(&s, "A"), a + b) < 1e-9, "kept as saved: {}", volume(&s, "A"));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(names(&s), ["A", "B"], "rebuilt");
    assert!(rel(volume(&s, "A"), a) < 1e-9, "rebuilt: A {} vs {a}", volume(&s, "A"));
    assert!(rel(volume(&s, "B"), b) < 1e-9, "rebuilt: B {} vs {b}", volume(&s, "B"));

    // The cylinder of B set 8 high before the rebuild ends. A comes out of the edit as it was, but
    // the saved A holds B as it was before: both are shown as edited.
    let mut s = open();
    run(&mut s, "parameters.change", json!({"name": "d5", "expression": "8 mm"}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("edited before that was known"), "{said}");
    assert_eq!(said.matches("was not in the design when it was saved").count(), 1, "B is shown, and said once: {said}");
    assert_eq!(names(&s), ["A", "B"], "shown as edited");
    assert!(rel(volume(&s, "A"), a) < 1e-9, "edited: A {} vs {a}", volume(&s, "A"));
    let lower = b - PI * 20.0 * 20.0 * 2.0;
    assert!(rel(volume(&s, "B"), lower) < 1e-9, "edited: B {} vs {lower}", volume(&s, "B"));
}
