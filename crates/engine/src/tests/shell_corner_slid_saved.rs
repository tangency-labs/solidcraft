use super::*;

/// `shelled-duct-corner-slid-0.70.0.sc`, saved by SolidCraft 0.70.0: a block, a loft from its side to
/// a circle, a cylinder on from there, and a shell of 0.5 open at the cylinder's end. Inside, the
/// loft's walls run into the cylinder's almost flat, so where they cross is loose along the crossing:
/// built now, two corners there lie 0.0005 and 0.0002 mm from where 0.70.0 put them. Opened as the app
/// does, with "Certify geometry" off: with it on, the shell is refused.
fn opened() -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-duct-corner-slid-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// #38479: the corners are still on all the faces that meet there, and that is no other shape: the
/// design opens without a word, and a thicker wall shows..
#[test]
fn a_shell_whose_corners_slid_along_their_faces_opens_as_the_same_shape() {
    solidcraft_kernel::rigor::following_designs(corners_that_slid);
}

fn corners_that_slid() {
    let mut s = opened();
    let features = s.doc.features.len();
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.doc.features.len(), features, "no feature keeps the saved body");
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let before = volume(&mut s);
    run(&mut s, "parameters.change", json!({"name": "p", "expression": "0.53 mm"}));
    let after = volume(&mut s);
    // 6 percent more wall, less a little at the inner corners
    assert!((1.05..1.06).contains(&(after / before)), "{before} {after}");
}

/// The same design with its wall 0.0005 mm thicker: the corners are as near as those that slid, but
/// off the faces they were on, and that is another shape.
#[test]
fn a_shell_whose_wall_grew_as_little_is_another_shape() {
    solidcraft_kernel::rigor::following_designs(a_wall_that_grew);
}

fn a_wall_that_grew() {
    let (mut kept, mut thicker) = (opened(), opened());
    kept.settle_recheck(true);
    thicker.settle_recheck(true);
    let differs = |s: &Session| crate::cmd::open_saved_model::difference(kept.model.state().body("A").unwrap(), s.model.state().body("A"));
    assert_eq!(differs(&thicker), None);
    run(&mut thicker, "parameters.change", json!({"name": "p", "expression": "0.5005 mm"}));
    assert!(thicker.model.results.iter().all(|r| r.error.is_none()), "{:?}", thicker.model.results);
    assert!(differs(&thicker).is_some(), "0.0005 mm more wall is said");
}

/// A box 0.0015 mm taller: its top corners are within 0.002 mm of where they were and still on its
/// sides, but off its top, so it is another shape.
#[test]
fn a_box_taller_by_less_than_a_corner_may_slide_is_another_shape() {
    let made = |height: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": height, "body_name": "Box"}));
        s
    };
    let differs = |a: &Session, b: &Session| {
        let (a, b) = (a.model.state(), b.model.state());
        crate::cmd::open_saved_model::difference(a.body("Box").unwrap(), b.body("Box"))
    };
    assert_eq!(differs(&made(5.0), &made(5.0)), None);
    let said = differs(&made(5.0), &made(5.0015));
    assert!(said.as_ref().is_some_and(|w| w.contains("corner")), "{said:?}");
}
