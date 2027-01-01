use super::*;

/// #37415: `plate-flush-side-shallow-rise-0.70.0.sc`, saved by SolidCraft 0.70.0, is a plate 2 high
/// whose lower side is a spline of degree 4 that starts flush with the flat top of a box, rises
/// from it by 0.0016 up to x = 3.13 and then dips into it by 0.24, with the box cut from it. 0.70.0
/// read the start as lying on the box's top and filled the rise, so the plate held 48: its 8 by 3
/// above y = 0, 2 high.
///
/// The spline is above y = 0 only over that rise, whose area is half of `48 - 47.997739853`, the
/// integral of its positive part (by Gauss's rule over 1500 pieces of each span). The kernel's
/// result version makes the open rebuild the design; it says what changed and keeps the saved
/// body, and Undo shows the rebuilt one.
#[test]
fn a_cut_that_filled_a_shallow_rise_in_0_70_0_is_kept_as_saved_and_right_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-flush-side-shallow-rise-0.70.0.sc");
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        let reply = run(&mut s, "doc.open", json!({"path": path})).to_string();
        assert!(reply.contains("Plate came out differently"), "{reply}");
        for (when, want, faces) in [("kept as saved", 48.0, 6), ("after Undo", 47.997739853, 7)] {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: a step failed");
            let m = run(&mut s, "inspect.measure", json!({}));
            let volume = m["total"]["volume_mm3"].as_f64().unwrap();
            assert!((volume - want).abs() < 1e-6, "{when}: {m}");
            assert_eq!(m["bodies"][0]["faces"].as_u64(), Some(faces), "{when}: {m}");
            if faces == 6 {
                run(&mut s, "edit.undo", json!({}));
            }
        }
    });
}
