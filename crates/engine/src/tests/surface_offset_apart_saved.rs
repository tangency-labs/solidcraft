use super::*;

/// The design of `surface-offset-welded-l-0.69.0.sc` (#33587): an L sheet 40 high (Sheet), its legs
/// 50 long at 45 degrees and 80 long along x, and its two faces offset by -20.7107, into the wedge
/// between them, once with the default corners (Joined) and once with the corners apart (Apart).
fn l_offset_into_its_wedge(s: &mut Session) {
    let h = 50.0 / 2f64.sqrt();
    run(s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(s, "sketch.line", json!({"points": [[h, h], [0, 0], [80, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "L", "curves": ["l1", "l2"], "distance": 40, "body_name": "Sheet"}));
    let faces = json!([[h / 2.0, h / 2.0, 20], [40, 0, 20]]);
    run(s, "surface.offset", json!({"faces": faces, "distance": -20.7107, "body_name": "Joined"}));
    run(s, "surface.offset", json!({"faces": faces, "distance": -20.7107, "corners": "apart", "body_name": "Apart"}));
}

/// Checks each offset body: `edges` edges in `shells` shells, two faces, and the closed-form area
/// and place. A face keeps its size when it moves, 40 (50 + 80) = 5200. The long leg goes to
/// y = 20.7107, the greatest y (the short leg's far end is within 0.01 below it), and the short
/// leg's near end to y = -20.7107 / sqrt 2, the least.
fn check(s: &mut Session, edges: u64, shells: u64, what: &str) {
    let m = run(s, "inspect.measure", json!({"bodies": ["Joined", "Apart"]}));
    assert_eq!(m["body_count"], 2, "{what}: {m}");
    for b in m["bodies"].as_array().unwrap() {
        let kernel = &b["kernel"];
        assert_eq!(
            (kernel["faces"].as_u64(), kernel["edges"].as_u64(), kernel["shells"].as_u64()),
            (Some(2), Some(edges), Some(shells)),
            "{what}: {b}"
        );
        assert!(rel(b["area_mm2"].as_f64().unwrap(), 5200.0) < 1e-9, "{what}: {b}");
        let y = |end: &str| b["bbox"][end][1].as_f64().unwrap();
        assert!((y("max") - 20.7107).abs() < 1e-6 && (y("min") + 20.7107 / 2f64.sqrt()).abs() < 1e-6, "{what}: {b}");
    }
}

/// #33587: SolidCraft 0.69.0 saved `surface-offset-welded-l-0.69.0.sc` from the design above. The
/// short leg's far end lands within 0.01 of the long leg's moved plane (both at y = 20.7107, as
/// 50 tan 22.5 = 20.7107), and 0.69.0 welded the two there though they share no edge: one shell of
/// 10 edges, the long leg's top and bottom edges cut. This build leaves them apart (the offset
/// family's pending result version, `offset-apart-never-welds-unjoined-faces.txt`): two shells of 4
/// free edges each. So opened, both bodies are shown as saved, the rebuild says they came out
/// differently and keeps them, and Undo shows the faces apart, as the design built fresh here.
#[test]
fn faces_welded_by_a_surface_offset_saved_by_0_69_0_say_they_came_out_differently() {
    let mut fresh = Session::default();
    l_offset_into_its_wedge(&mut fresh);
    check(&mut fresh, 8, 2, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-offset-welded-l-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    check(&mut opened, 10, 1, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Joined") && said.contains("Apart") && said.contains("Undo"), "{said}");
    check(&mut opened, 10, 1, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    check(&mut opened, 8, 2, "rebuilt");
}

/// #37149: SolidCraft 0.71.0 saved `surface-offset-slanted-corner-0.71.0.sc`: a floor 60 wide,
/// stitched along the line from (0, 20) to (60, 80) to a wall 50 high, and both faces offset by -3
/// into the corner (Moved). 0.71.0 could not prove that a side of the small triangle at the
/// corner's end lies on its plane, and kept the faces apart: two shells of 4 edges, the floor
/// 60 (20 + 80) / 2 = 3000 and the wall 50 L with L = 60 sqrt 2, their sizes before the offset. This
/// build joins them: one shell of 9 edges, as 0.71.0 joins the same sheet at a slope of 1 in 10.
/// By hand the floor ends at the wall's moved face, 3 L less, and the wall at the floor's, 47 high.
#[test]
fn a_slanted_corner_a_surface_offset_saved_by_0_71_0_left_apart_says_it_came_out_differently() {
    let moved = |s: &mut Session, edges: u64, shells: u64, area: f64, what: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Moved"]}));
        let b = &m["bodies"][0];
        let kernel = &b["kernel"];
        assert_eq!(
            (kernel["faces"].as_u64(), kernel["edges"].as_u64(), kernel["shells"].as_u64()),
            (Some(2), Some(edges), Some(shells)),
            "{what}: {b}"
        );
        assert!(rel(b["area_mm2"].as_f64().unwrap(), area) < 1e-9, "{what}: {b}");
    };
    let long = 60.0 * 2f64.sqrt();
    let (apart, joined) = (3000.0 + 50.0 * long, 3000.0 - 3.0 * long + 47.0 * long);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-offset-slanted-corner-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    moved(&mut opened, 8, 2, apart, "shown as 0.71.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Moved"), "{said}");
    moved(&mut opened, 8, 2, apart, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    moved(&mut opened, 9, 1, joined, "rebuilt");
}

/// #40106: SolidCraft 0.72.0 saved `surface-offset-walls-crossing-0.72.0.sc`: a round of radius 10
/// and a wall 45 long tangent to each of its ends, each leaning 10 degrees in, 10 high (P), moved in
/// by 3 (O), where the two walls pass through each other. 0.72.0 said nothing. The sheet opens and
/// rebuilds as it was saved, three faces of 2 (45) 10 + 7 (200 degrees in radians) 10 in all, with
/// nothing to say of a difference and nothing unsaved, and the step now has the warning.
#[test]
fn walls_that_cross_in_a_surface_offset_saved_by_0_72_0_keep_their_shape_and_are_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-offset-walls-crossing-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": ["O"]}));
        let b = &m["bodies"][0];
        let want = 900.0 + 70.0 * 200f64.to_radians();
        assert_eq!((b["kernel"]["faces"].as_u64(), b["kernel"]["shells"].as_u64()), (Some(3), Some(1)), "{when}: {b}");
        assert!(rel(b["area_mm2"].as_f64().unwrap(), want) < 1e-8, "{when}: {b}");
    };
    holds(&mut opened, "as saved");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    holds(&mut opened, "rebuilt");
    let warnings: Vec<String> = opened.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    let [warning] = warnings.as_slice() else { panic!("one step warns: {warnings:?}") };
    // the two flat walls on the body the step was picked on, by the index a script reads
    let faces = run(&mut opened, "model.faces", json!({"body": "P"}))["faces"].as_array().unwrap().clone();
    let lean = |f: &Value| f["plane_normal"][0].as_f64();
    let walls: Vec<&Value> = faces.iter().filter(|f| lean(f).is_some()).collect();
    let [one, other] = walls.as_slice() else { panic!("two flat walls: {faces:?}") };
    assert!(lean(one).unwrap() * lean(other).unwrap() < -0.9, "they lean to either side: {faces:?}");
    let (a, b) = (one["index"].as_u64().unwrap(), other["index"].as_u64().unwrap());
    let named = format!("the offsets of faces {}, {} (indices {a}, {b}) of `P` cross each other at [0, 40.311, ", a + 1, b + 1);
    assert!(warning.contains(&named), "{warning}, not {named}");
}

/// #44078: SolidCraft 0.77.0 saved `surface-offset-tangent-chain-0.77.0.sc`: a loft (Block) whose two
/// front walls are flush at half height only and 53 degrees apart at both ends, and the left one
/// offset by 2 with its Tangent Chain (Off). 0.77.0 looked at the middle of the edge between them
/// and took both walls, two sheets of one area as the walls are mirror images (x to 40 - x). This
/// build takes the picked wall alone (the offset family's pending result version,
/// `offset-tangent-chain-whole-edge.txt`), and says that Off came out differently.
#[test]
fn a_tangent_chain_across_a_corner_saved_by_0_77_0_says_it_came_out_differently() {
    let off = |s: &mut Session, walls: u64, what: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Off"]}));
        let b = &m["bodies"][0];
        let kernel = &b["kernel"];
        assert_eq!(
            ["faces", "edges", "vertices", "shells"].map(|k| kernel[k].as_u64()),
            [walls, 4 * walls, 4 * walls, walls].map(Some),
            "{what}: {b}"
        );
        b["area_mm2"].as_f64().unwrap()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-offset-tangent-chain-0.77.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let both = off(&mut opened, 2, "shown as 0.77.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Off") && said.contains("Undo"), "{said}");
    off(&mut opened, 2, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let one = off(&mut opened, 1, "rebuilt");
    assert!(rel(2.0 * one, both) < 1e-9, "one wall of two alike: {one}, {both}");
}
