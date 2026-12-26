use super::*;

/// #40680: the trace of a shell's rim leaves straight across a wall's side, and the wall has a knot line a millionth
/// of a millimetre after it, where its speed jumps by 40 %. #37196 runs the first step over such a line. The edge
/// still started with the speed from before it, which put a kink into it, and the shell was refused.
///
/// `drafted-octagon-round-shell-0.71.0.sc`, saved by the SolidCraft 0.71.0 release CLI, is a regular eight-sided block
/// `T`, 29.25 from the middle to its sides at the bottom and 11.85 high, leaning in by 1.75 degrees, its uprights
/// rounded 6.61, its bottom rim chamfered 0.78 and the edge between the chamfer and the bottom rounded 0.382, shelled
/// 1.7 with its bottom open.
///
/// The room is 11.85 - 1.7 high with its walls 1.7 from the block's and corners of 6.61 - 1.7: 25_198.5 mm³ over its
/// height. The chamfer's offset takes 0.78 + (sqrt(2) - 1) 1.7 off its rim both ways, 199.2 mm³ round the rim of
/// 180.9 mm: 24_999.3 mm³ in all, within 0.1 % for the small round's own offset. The block and the shell are 0.71.0's
/// own.
///
/// "Certify geometry" is off, as in the design and by default in the app.
#[test]
fn a_shell_of_a_drafted_octagon_saved_by_0_71_0_rebuilds() {
    solidcraft_kernel::rigor::following_designs(rebuilds);
}

fn rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/drafted-octagon-round-shell-0.71.0.sc");
    let (block, shell) = (33_034.204, 8_021.727);
    assert!(rel(block - shell, 24_999.3) < 0.001, "the room by hand");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let (volume, faces) = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
        assert!(rel(volume, shell) < 1e-6 && faces == 83, "{when}: {volume}, {faces} faces");
    };
    holds(&mut s, "shown as saved");
    // (rebuilt here: the recheck beside the open design would certify in a test)
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
}
