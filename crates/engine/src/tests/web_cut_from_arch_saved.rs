use super::*;

/// #37154: `web-cut-from-arch-0.70.0.sc`, saved by SolidCraft 0.70.0: a sheet lofted through five
/// arched splines, thickened by 6 away from a web that was trimmed at it and thickened by 2, then
/// the web (Rib) cut from the arch (Pad). The web crosses the crest at a slant, so its foot meets
/// the arch along two curves that nearly cross there. 0.70.0 built this cut with curves that change
/// from one to the other at the crest; this build follows each on its own, which moves an edge of
/// the result by a rounding of its volume.
///
/// Opened, Pad is shown as 0.70.0 saved it, the rebuild says it came out differently and keeps the
/// saved one, and Undo shows the rebuilt one: the same volume, in eleven faces where ten were saved.
///
/// The eleventh, by hand: the floor of the cut stands at the arch's height over the web's middle plane,
/// so it meets the arch where the arch is as high as there: on that plane, y = 0.16 x, and on its
/// mirror image across the crest. Both lines go through the crest at (0, 0, 12.7), so they cross, and
/// the floor is two faces that meet in that one point. The saved edges change from one line to the
/// other and pass the crest 0.024 to either side of it: the gap between them joins the two halves of
/// the floor into one face. The rebuilt edges lie within 0.0072 of the lines, the saved ones within
/// 0.0237.
///
/// By hand: the arch's section is the cubic spline through (y, z) = (-50, -1.3), (-25, 9.2),
/// (0, 12.7), (25, 9.2), (50, -1.3), of length L = 105.0144959 and turning by T = 1.0431911, so
/// the pad is `100 (6 L - 18 T)` = 61130.953576. The web's foot stands square to its middle plane
/// at the arch's height there, so it dips into the arch between that plane and its mirror image
/// across the crest; the height between the two, integrated, is 2.102729. Pad less that is
/// 61128.850847. The thickened walls are fitted within 2e-5 of that over 22,800 mm², both ways, so
/// the volume is held to 1e-6 of itself.
#[test]
fn a_web_cut_from_the_arch_it_was_trimmed_at_saved_by_0_70_0_opens_as_saved() {
    let want = 61_128.850_847;
    let pad = |s: &mut Session, when: &str, count: u64| {
        let m = run(s, "inspect.measure", json!({}));
        let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Pad").unwrap();
        let (volume, faces) = (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap());
        assert!((volume - want).abs() < 1e-6 * want && faces == count, "{when}: {volume} in {faces} faces, want {want} in {count}");
        assert_eq!(b["closed"], true, "{when}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    };
    // Whether a corner of Pad stands at the crest, where the two lines cross.
    let corner_at_crest = |s: &mut Session| {
        let edges = run(s, "model.edges", json!({"body": "Pad"}));
        let at_crest = |p: &Value| [0.0, 0.0, 12.7].iter().enumerate().all(|(i, c)| (p[i].as_f64().unwrap() - c).abs() < 0.01);
        edges["edges"].as_array().unwrap().iter().any(|e| at_crest(&e["start"]) || at_crest(&e["end"]))
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/web-cut-from-arch-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    pad(&mut opened, "shown as saved", 10);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Pad came out differently"), "{said}");
    pad(&mut opened, "kept as saved", 10);
    assert!(!corner_at_crest(&mut opened), "the saved floor is one face");
    run(&mut opened, "edit.undo", json!({}));
    pad(&mut opened, "rebuilt", 11);
    assert!(corner_at_crest(&mut opened), "the two halves of the floor meet at the crest");
}
