//! A shelled loft saved by 0.69.0 whose edges were found in pieces more than once. The pieces are
//! joined now, which moves its volume by 0.00014 mm³ with Certify Geometry off (#38839).

use super::*;

/// A decagon with corners 11.04 mm from the axis, lofted 27.7 mm up and 2.8 mm aside to a circle of
/// 11.06, open at both ends, 0.15 mm thick: it opens and rebuilds as saved with nothing said, and
/// builds with a 0.2 mm wall, to 0.71.0's volume.
#[test]
fn a_loft_shell_with_doubled_edge_pieces_saved_by_0_69_0_rebuilds_as_saved() {
    let holds = |s: &mut Session, want: f64| {
        let m = run(s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        let got = body["volume_mm3"].as_f64().unwrap();
        assert!(body["faces"] == 22 && rel(got, want) < 1e-6, "{got} against {want}: {m}");
    };
    solidcraft_kernel::rigor::following_designs(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shell-edge-in-pieces-0.69.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, 284.092_285_703);
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
        holds(&mut s, 284.092_285_703);
        run(&mut s, "timeline.edit", json!({"feature": "S", "set": {"thickness": 0.2}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        holds(&mut s, 377.907_307_468);
    });
}
