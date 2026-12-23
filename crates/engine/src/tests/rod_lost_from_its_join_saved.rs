use super::*;

/// #35758: `rod-lost-from-its-join-0.70.0.sc`, saved by a CLI built from the v0.70.0 tag, is a rod
/// of radius 0.711, 690.207 long (Cylinder1, body A), and a stub of the same radius, 0.63 long, its
/// axis 0.967 degrees off the rod's, joined to it (Cylinder2). 0.70.0 returned the stub alone.
///
/// This build refuses that join (the boolean family's pending result version,
/// `boolean-extent-refutes-wrong-union-and-intersection.txt`). The design opens as saved, the note
/// says A came out differently and it stays as saved, and Undo shows the rod, the join refused.
#[test]
fn a_join_that_lost_its_rod_in_0_70_0_is_refused_when_its_design_is_opened() {
    let (rod, stub) = (PI * 0.711 * 0.711 * 690.207, PI * 0.711 * 0.711 * 0.63);
    let holds = |s: &mut Session, when: &str, want: f64| {
        assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["A"], "{when}");
        let got = volume(s);
        assert!(rel(got, want) < 1e-9, "{when}: {got} vs {want}");
    };
    let refusal = |s: &Session| s.model.results.iter().find(|r| r.name == "Cylinder2").expect("the join").error.clone();

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rod-lost-from-its-join-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", stub);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let refused = refusal(&s).expect("this build refuses the join");
    assert!(refused.contains("the union leaves out the operand's vertex"), "{refused}");
    holds(&mut s, "kept as saved", stub);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", rod);
    assert!(refusal(&s).is_some(), "still refused");
}
