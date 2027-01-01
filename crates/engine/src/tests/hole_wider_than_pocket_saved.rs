use super::*;

/// #42187: `hole-wider-than-pocket-0.74.0.sc`, saved by SolidCraft 0.74.0, is a block 600 x 600 x
/// 68.06 with a round pocket of radius 73.66 cut 42.42 deep into its top, then a hole right through
/// of radius 73.66003 whose axis lies 4e-5 beside the pocket's. The two circles overlap past
/// touching by 4e-5 - 3e-5 = 1e-5, the contact tolerance, so they touch at one point and the
/// pocket lies inside the hole. 0.74.0 left the pocket's rim outside the hole's circle in the top
/// face and kept the pocket's wall and floor: the design holds a closed solid the pocket's volume
/// short, 22618396.79 mm³.
///
/// It opens as saved. The rebuild gives another body, so the saved one is kept and the message says
/// so; undoing that takes the rebuilt one, the block less the hole: `600 · 600 · 68.06 −
/// π 73.66003² · 68.06`, 23341472.824 mm³. The crescent of the pocket outside the hole, at most
/// 1e-5 wide, takes at most 0.0007 mm² times the pocket's depth, 0.03 mm³, off that.
#[test]
fn a_hole_a_hair_wider_than_a_pocket_0_74_0_opens_as_saved_and_rebuilds_without_the_pocket() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hole-wider-than-pocket-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let block = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "A" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let saved = block(&mut s);
    assert!(rel(saved, 22618396.792356234) < 1e-9, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let kept = block(&mut s);
    assert!(rel(kept, saved) < 1e-9, "kept as saved: {kept}, {saved}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = block(&mut s);
    let hole = 73.66003_f64;
    let without = 600.0 * 600.0 * 68.06 - PI * hole * hole * 68.06;
    assert!(rebuilt <= without + 1e-3 && rebuilt >= without - 0.03 - 1e-3, "{rebuilt} against {without}");
}
