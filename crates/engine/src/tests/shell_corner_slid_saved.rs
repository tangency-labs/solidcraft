use super::*;

/// `shelled-duct-corner-slid-0.70.0.sc`, saved by SolidCraft 0.70.0: a block, a loft from its side to
/// a circle, a cylinder on from there, and a shell of 0.5 open at the cylinder's end. Inside, the
/// loft's walls run into the cylinder's almost flat, so where they cross is loose along the crossing:
/// built now, two corners there lie 0.0005 and 0.0002 mm from where 0.70.0 put them. Opened as the app
/// does, with "Certify geometry" off: with it on, the shell is refused.
/// Rebuilt before it is shown, so with that setting: with what the open says.
fn opened() -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-duct-corner-slid-0.70.0.sc");
    let mut s = Session::default();
    let said = run(&mut s, "doc.open", json!({"path": path}))["warnings"].to_string();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    (s, said)
}

/// #38479: the corners are still on all the faces that meet there, and that is no other shape: the
/// design opens without a word, and a thicker wall shows.
#[test]
fn a_shell_whose_corners_slid_along_their_faces_opens_as_the_same_shape() {
    solidcraft_kernel::rigor::following_designs(|| {
        let (mut s, said) = opened();
        assert!(!said.contains("came out differently"), "{said}");
        assert!(s.doc.features.iter().all(|f| !f.name.contains("Saved Model")), "no feature keeps the saved body");
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        let before = volume(&mut s);
        run(&mut s, "parameters.change", json!({"name": "p", "expression": "0.53 mm"}));
        let after = volume(&mut s);
        // 6 percent more wall, less a little at the inner corners
        assert!((1.05..1.06).contains(&(after / before)), "{before} {after}");
    });
}

/// The same design with its wall a little thicker or thinner: the corners are as near as those that
/// slid, but off the faces they were on, and that is another shape.
#[test]
fn a_shell_whose_wall_grew_as_little_is_another_shape() {
    solidcraft_kernel::rigor::following_designs(|| {
        let (kept, (mut other, _)) = (opened().0, opened());
        let differs = |s: &Session| crate::cmd::open_saved_model::difference(kept.model.state().body("A").unwrap(), s.model.state().body("A"));
        assert_eq!(differs(&other), None);
        for wall in ["0.4985 mm", "0.4995 mm", "0.4998 mm", "0.5002 mm", "0.5005 mm", "0.5015 mm"] {
            run(&mut other, "parameters.change", json!({"name": "p", "expression": wall}));
            assert!(other.model.results.iter().all(|r| r.error.is_none()), "{wall}: {:?}", other.model.results);
            assert!(differs(&other).is_some(), "a wall of {wall} is said");
        }
    });
}

/// A box 0.0015 mm taller: its top corners are within 0.002 mm of where they were and still on its
/// sides, but off its top, so it is another shape.
///
/// Test change (r45): scx compares faces, so the message names a face that moved, not a corner.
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
    assert!(
        matches!(&said, Some(crate::cmd::open_saved_model::Differs::Changed(w)) if w.contains("its face through") && w.contains("moved")),
        "{said:?}"
    );
}

/// 0.71.0 put such corners elsewhere along the same edges, and since #39070 they are back where
/// 0.70.0 had them: a shell beside a ball saved by 0.71.0 opens without a word too, and its body is
/// not kept as saved.
#[test]
fn a_shell_whose_corners_0_71_0_put_elsewhere_opens_as_the_same_shape() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-block-ball-cut-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(s.doc.features.iter().all(|f| !f.name.contains("Saved Model")), "no feature keeps the saved body");
}
