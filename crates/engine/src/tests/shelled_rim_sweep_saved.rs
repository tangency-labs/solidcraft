use super::*;

/// The volume and the number of faces of the block and of the ring swept along its rim.
fn measured(s: &mut Session) -> [(f64, u64); 2] {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2, "{m}");
    ["Body1", "Body2"].map(|name| {
        let b = bodies.iter().find(|b| b["name"] == name).unwrap();
        (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
    })
}

/// #36175: `shelled-rim-sweep-0.69.0.sc`, saved by SolidCraft 0.69.0, is a block of 52 x 40 with
/// corners of 5, extruded in two steps and shelled 1.2 with its top open, and a rectangle of
/// 1.2 x 4 swept along the rim's inner edges. The straight sides bowed inward: 588.62 mm3.
///
/// By hand the ring is the rim, 4 high: `(52 * 40 - (4 - pi) 5^2) - (49.6 * 37.6 - (4 - pi) 3.8^2)`
/// times 4, 823.900874 mm3. The design opens as saved, the note says that body came out
/// differently, and Undo shows the whole ring. The block stays as it was.
#[test]
fn a_sweep_along_a_shelled_rim_that_0_69_0_bowed_inward_comes_out_whole() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-rim-sweep-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let block = 15_098.951_724_624_4;
    let holds = |s: &mut Session, when: &str, ring: f64, faces: u64| {
        let [b, r] = measured(s);
        assert!(rel(b.0, block) < 1e-7 && b.1 == 29, "{when}: the block {b:?}");
        assert!(rel(r.0, ring) < 1e-5 && r.1 == faces, "{when}: the ring {r:?}, not {ring}");
    };
    holds(&mut s, "shown as saved", 588.616_758_785_233_5, 16);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body2 came out differently") && !said.contains("Body1"), "{said}");
    holds(&mut s, "kept as saved", 588.616_758_785_233_5, 16);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let corners = 4.0 - PI;
    let ring = 4.0 * ((52.0 * 40.0 - corners * 25.0) - (49.6 * 37.6 - corners * 3.8 * 3.8));
    holds(&mut s, "rebuilt", ring, 36);
}

/// #15031: `sweep-lines-hardly-bent-0.72.0.sc`, saved by SolidCraft 0.72.0, is a 10 x 10 square
/// swept along two lines of 500 from the origin, the second to (1000, 0.0005), 1e-6 of a radian
/// off the first. The sweep ran straight on along the first line, one wall a side, and ended at
/// y = -5 to 5, beside the path's end.
///
/// By hand the end is the square about (1000, 0.0005): y up to 5.0005, two walls a side and two
/// caps, 10 faces, 20 edges (three squares and eight lengths) and 12 corners in the kernel's body
/// (the counts shown take the two halves of the top, in one plane, for one face, and the
/// bottom's). Every section square to x is the square: 100 x 1000 mm3. The design opens as saved, and Undo shows the
/// sweep that ends with its path.
#[test]
fn a_sweep_along_hardly_bent_lines_that_0_72_0_ended_beside_its_path_ends_on_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-lines-hardly-bent-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str, top: f64, counts: [u64; 3]| {
        let m = run(s, "inspect.measure", json!({}));
        let b = &m["bodies"][0];
        assert_eq!(["faces", "edges", "vertices"].map(|k| b["kernel"][k].as_u64().unwrap()), counts, "{when}: {b}");
        let y = b["bbox"]["max"][1].as_f64().unwrap();
        assert!((y - top).abs() < 1e-7, "{when}: up to y = {y}, not {top}");
        assert!(rel(b["volume_mm3"].as_f64().unwrap(), 100_000.0) < 1e-9, "{when}: {b}");
    };
    holds(&mut s, "shown as saved", 5.0, [6, 12, 8]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    holds(&mut s, "kept as saved", 5.0, [6, 12, 8]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 5.0005, [10, 20, 12]);
}
