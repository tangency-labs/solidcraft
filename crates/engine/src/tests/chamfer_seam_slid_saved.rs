use super::*;

/// `chamfer-pieces-meeting-almost-flat-0.70.0.sc`, saved by SolidCraft 0.70.0: a block, a loft on it
/// from an ellipse of 8.919 by 6.689 to a five-sided outline 21.36 above, and a chamfer of 0.3 round
/// the loft's foot. Two pieces of the chamfer meet almost flat near x = -9. Built now, the edge
/// between them lies 0.0004 mm beside where 0.70.0 put it, both within 0.000004 mm of the two faces,
/// which are the same as before. That is no other shape, so the design opens without a word and with
/// no base feature for a kept body.
#[test]
fn a_chamfer_whose_pieces_meet_almost_flat_opens_as_the_same_shape() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-pieces-meeting-almost-flat-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let features = s.doc.features.len();
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.doc.features.len(), features, "no feature keeps the saved body");
}

/// The same design with its chamfer 0.0004 mm wider: there the chamfer's faces themselves are moved by
/// as much as the edge above had slid, and that is another shape.
#[test]
fn a_chamfer_whose_faces_moved_as_little_is_another_shape() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-pieces-meeting-almost-flat-0.70.0.sc");
    let opened = || {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s.settle_recheck(true);
        s
    };
    let (kept, mut wider) = (opened(), opened());
    let differs = |s: &Session| crate::cmd::open_saved_model::difference(kept.model.state().body("A").unwrap(), s.model.state().body("A"));
    assert_eq!(differs(&wider), None);
    run(&mut wider, "timeline.edit", json!({"feature": "F", "set": {"distance": "0.3004 mm"}}));
    assert!(wider.model.results.iter().all(|r| r.error.is_none()), "{:?}", wider.model.results);
    assert!(differs(&wider).is_some(), "0.0004 mm wider is said");
}

/// A hole made 0.0005 mm larger, with its centre moved as much so that one point of its rim stays:
/// the rim is still on the plate's faces and within 0.001 mm of where it was, but off the wall it had,
/// so the plate is another shape.
#[test]
fn a_hole_moved_by_less_than_an_edge_may_slide_is_another_shape() {
    let plate = |grown: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "body_name": "Plate"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [20.0 - grown, 15, -5], "axis": [0, 0, 1], "radius": 5.0 + grown, "height": 20, "operation": "cut", "targets": ["Plate"]}),
        );
        s
    };
    let differs = |a: &Session, b: &Session| {
        let (a, b) = (a.model.state(), b.model.state());
        crate::cmd::open_saved_model::difference(a.body("Plate").unwrap(), b.body("Plate"))
    };
    assert_eq!(differs(&plate(0.0), &plate(0.0)), None);
    let said = differs(&plate(0.0), &plate(0.0005));
    assert!(matches!(&said, Some(crate::cmd::open_saved_model::Differs::Changed(w)) if w.contains("moved")), "a moved hole is said: {said:?}");
}
