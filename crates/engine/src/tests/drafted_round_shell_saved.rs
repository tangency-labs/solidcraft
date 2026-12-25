use super::*;

/// #36175's straight joins are only for a sweep's path. Used wherever the kernel joins curves, they moved the edges
/// of rounds and shells by less than a tolerance, and the shell of this design was refused.
///
/// `drafted-pentagon-round-shell-0.71.0.sc`, saved by the SolidCraft 0.71.0 release CLI, is a regular five-sided block
/// `T`, 35 from the middle to its sides at the bottom and 8 high, leaning in by 2 degrees, its uprights rounded 5, its
/// bottom rim chamfered 1.5 and the edge between the chamfer and the wall rounded 0.3, shelled 1.0585 with its bottom
/// open.
///
/// The room is 8 - 1.0585 high with its walls 1.0585 from the block's and corners of 5 - 1.0585: 28_789 mm³ over its
/// height. The chamfer's offset takes 1.5 + (sqrt(2) - 1) 1.0585 off its rim both ways, 456 mm³ round the rim of 243 mm:
/// 28_333 mm³ in all, within 0.1 % for the small round's own offset. The block and the shell are 0.71.0's own.
///
/// "Certify geometry" is off, as in the design and by default in the app. With it on, 0.71.0 refuses this shell too.
#[test]
fn a_shell_of_a_drafted_rounded_block_saved_by_0_71_0_rebuilds() {
    solidcraft_kernel::rigor::following_designs(rebuilds);
}

fn rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/drafted-pentagon-round-shell-0.71.0.sc");
    let (block, shell) = (34_941.547_554_683, 6_588.575_188_479);
    assert!(rel(block - shell, 28_333.0) < 0.001, "the room by hand");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let (volume, faces) = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
        assert!(rel(volume, shell) < 1e-9 && faces == 53, "{when}: {volume}, {faces} faces");
    };
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    holds(&mut s, "after the recheck");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
}
