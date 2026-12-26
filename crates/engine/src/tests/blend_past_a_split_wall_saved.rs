use super::*;

/// #40403: two designs saved by SolidCraft 0.72.0. Each is an L-shaped plate 6 thick, 70 by 40 with
/// a corner of 30 by 20 left out, whose wall beside the inside corner is split 0.91 (and again 1.18)
/// or 2.77 from the corner, with a chamfer of 3 or a fillet of 4.5 in the corner. 0.72.0 ended the
/// blend's material at the first split.
///
/// The plate without the blend holds (30 x 20 + 40 x 40) x 6 = 13200. The chamfer adds
/// 3 x 3 / 2 x 6 = 27, the fillet (1 - pi / 4) x 4.5 x 4.5 x 6. The kernel's result version makes the
/// open rebuild the design; it says what changed and keeps the saved body, and Undo shows the
/// rebuilt one.
#[test]
fn a_corner_blend_cut_short_at_a_split_wall_in_0_72_0_is_kept_as_saved_and_whole_when_rebuilt() {
    let fillet = 13200.0 + (1.0 - std::f64::consts::FRAC_PI_4) * 4.5 * 4.5 * 6.0;
    for (name, saved, whole) in [("chamfer", (13213.8957, 13), (13227.0, 9)), ("fillet", (13224.89656, 12), (fillet, 9))] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}-corner-past-a-split-wall-0.72.0.sc"));
        solidcraft_kernel::rigor::following_designs(|| {
            let mut s = Session::default();
            let reply = run(&mut s, "doc.open", json!({"path": path})).to_string();
            assert!(reply.contains("A came out differently"), "{name}: {reply}");
            // the saved volumes are as 0.72.0 measured them, to the digits it gave
            // (the faces are the kernel's: the pieces of a split wall count one by one)
            for (when, (want, faces), within) in [("kept as saved", saved, 1e-4), ("after Undo", whole, 1e-6)] {
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}, {when}: a step failed");
                let m = run(&mut s, "inspect.measure", json!({}));
                let volume = m["total"]["volume_mm3"].as_f64().unwrap();
                assert!((volume - want).abs() < within, "{name}, {when}: {m}");
                assert_eq!(m["bodies"][0]["kernel"]["faces"].as_u64(), Some(faces), "{name}, {when}: {m}");
                if when == "kept as saved" {
                    run(&mut s, "edit.undo", json!({}));
                }
            }
        });
    }
}
