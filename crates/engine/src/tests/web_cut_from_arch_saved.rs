use super::*;

/// #37154: `web-cut-from-arch-0.70.0.sc`, saved by SolidCraft 0.70.0: a sheet lofted through five
/// arched splines, thickened by 6 away from a web that was trimmed at it and thickened by 2, then
/// the web (Rib) cut from the arch (Pad). The web crosses the crest at a slant, so its foot meets
/// the arch along two curves that nearly cross there. 0.70.0 built this cut with curves that change
/// from one to the other at the crest; this build follows each on its own, which moves an edge of
/// the result by a rounding of its volume.
///
/// Opened, Pad is shown as 0.70.0 saved it, the rebuild says it came out differently and keeps the
/// saved one, and Undo shows the rebuilt one: the same ten faces and volume.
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
    let pad = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Pad").unwrap();
        let (volume, faces) = (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap());
        assert!((volume - want).abs() < 1e-6 * want && faces == 10, "{when}: {volume} in {faces} faces, want {want} in 10");
        assert_eq!(b["closed"], true, "{when}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/web-cut-from-arch-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    pad(&mut opened, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Pad came out differently"), "{said}");
    pad(&mut opened, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    pad(&mut opened, "rebuilt");
}
