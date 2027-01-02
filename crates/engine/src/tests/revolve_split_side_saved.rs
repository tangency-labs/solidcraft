use super::*;

/// #44585: `ring-split-top-0.76.0.sc`, saved by SolidCraft 0.76.0, is a sketch of a 20 by 20
/// square from 10 to 30 off the y axis with a 10 by 10 square standing on its top side between
/// x = 15 and 25, and the first square revolved a full turn about y. The second square's sides
/// split the top side where they meet it, and 0.76.0 turned each piece into a face of its own: the
/// flat top ring is three faces, `F2:side:l3` between two pieces named after their neighbours. A
/// fillet of 2 on the outer top rim and one of 1 on the inner were picked on the outer and inner
/// pieces, and a hole of diameter 3 and depth 5 on the outer piece.
///
/// The design is first shown as saved, its body of 10 faces. Rebuilt, the top ring is one face
/// `F2:side:l3`, and the fillets and the hole still find their edges and face: the same solid in 8
/// faces. Nothing the design names is lost with the pieces, so the rebuild is shown without a word.
/// By Pappus the ring holds π (30² − 10²) 20. A fillet of radius ρ on a rim at radius R takes the
/// corner's area ρ² (1 − π/4) round the axis, its centroid ρ (10 − 3π) / (12 − 3π) in from the
/// corner along the top; the hole takes π 1.5² 5.
#[test]
fn a_ring_0_76_0_whose_top_another_profile_split_is_rebuilt_with_one_top_face() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ring-split-top-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let ring = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "Ring" && bodies[0]["closed"] == true, "{m}");
        (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["kernel"]["faces"].as_u64().unwrap())
    };
    let corner = (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let rim = |radius: f64, rho: f64| 2.0 * PI * radius * rho * rho * (1.0 - PI / 4.0);
    let want = PI * (900.0 - 100.0) * 20.0 - rim(30.0 - 2.0 * corner, 2.0) - rim(10.0 + corner, 1.0) - PI * 1.5 * 1.5 * 5.0;
    let (saved, faces) = ring(&mut s);
    assert!(rel(saved, want) < 1e-6 && faces == 10, "shown as saved: {saved} in {faces} faces against {want}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let (rebuilt, faces) = ring(&mut s);
    assert!(rel(rebuilt, want) < 1e-6 && faces == 8, "rebuilt: {rebuilt} in {faces} faces against {want}");
    let listed = run(&mut s, "model.faces", json!({"body": "Ring"}));
    let names: Vec<&str> = listed["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"F2:side:l3") && !names.iter().any(|n| n.starts_with("F2:side:l3#")), "{names:?}");
}
