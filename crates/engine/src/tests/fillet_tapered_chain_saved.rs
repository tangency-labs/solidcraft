use super::*;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "Q" && bodies[0]["closed"] == true && bodies[0]["faces"] == faces, "{when}: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {m}");
}

/// Opens `fillet-tapered-chain-<name>-0.70.0.sc`, looks at the body it shows, and gives the design and
/// what its check says.
fn opened(name: &str, volume: f64, faces: u64) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/fillet-tapered-chain-{name}-0.70.0.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", volume, faces);
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// #37955: a tapered prism with all nine edges of its end rounded by 1 mm, saved by SolidCraft
/// 0.70.0 with 21 faces and then cut by a box inside it. The same solid now has 19 faces.
///
/// The design opens as saved. Only the division of the surface changes, so the recheck uses the
/// rebuilt solid without reporting a change to Q.
#[test]
fn a_tapered_chain_0_70_0_rounded_into_21_faces_opens_as_saved() {
    let volume = 20354.69928;
    let (mut s, said) = opened("21-faces", volume, 21);
    assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", volume, 19);
}

/// #37955: another such prism, rounded by 2.5 mm and then cut by a box, saved by SolidCraft 0.70.0.
/// Its round is one of the few that are refused now.
///
/// The design opens with the round and the cut after it, the note says that Q came out differently,
/// and the round says why it can't be built.
#[test]
fn a_tapered_chain_0_70_0_rounded_and_now_refused_opens_as_saved() {
    let volume = 39170.25702;
    let (mut s, said) = opened("refused", volume, 23);
    assert!(said.contains("Q came out differently"), "{said}");
    holds(&mut s, "kept as saved", volume, 23);
    let round = s.model.results.iter().find(|r| r.name == "Fillet3").expect("the round");
    let why = format!("{:?} {:?}", round.error, round.warning);
    assert!(why.contains("larger than the faces beside its edges allow"), "{why}");
}
