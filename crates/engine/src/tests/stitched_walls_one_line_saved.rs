use super::*;

/// #40112: `stitched-walls-one-line-0.72.1.sc`, saved by SolidCraft 0.72.1: three walls 40 long and 20
/// high from one line, the z axis, to (40, 0), (0, 40) and (-24, -32), stitched into the body `A`,
/// then the free side of the wall to (40, 0) extended by 5. The stitch shares the edge on the axis
/// between two of the walls and holds the third by that edge's two vertices. 0.72.1's Extend sewed
/// the held wall back apart from the other two: the design holds two shells, with 11 edges and 10
/// vertices.
///
/// The design is first shown as saved, and kept so where the rebuild differs. Rebuilt (Undo), the
/// walls are one shell again, with the stitch's 12 - 1 = 11 edges and 2 + 3 × 2 = 8 vertices, and
/// 45 × 20 + 2 × 40 × 20 = 2500 mm² either way.
#[test]
fn walls_stitched_on_one_line_0_72_1_extended_apart_are_rebuilt_as_one_shell() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitched-walls-one-line-0.72.1.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let walls = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "A", "{m}");
        let k = &bodies[0]["kernel"];
        let count = |key: &str| k[key].as_u64().unwrap();
        ((count("shells"), count("faces"), count("edges"), count("vertices")), bodies[0]["area_mm2"].as_f64().unwrap())
    };
    let (saved, area) = walls(&mut s);
    assert_eq!(saved, (2, 3, 11, 10), "shown as saved");
    assert!(rel(area, 2500.0) < 1e-9, "{area}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("Undo"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // The saved body is kept; Undo shows the rebuilt one.
    assert_eq!(walls(&mut s).0, (2, 3, 11, 10), "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let (rebuilt, area) = walls(&mut s);
    assert_eq!(rebuilt, (1, 3, 11, 8));
    assert!(rel(area, 2500.0) < 1e-9, "{area}");
}
