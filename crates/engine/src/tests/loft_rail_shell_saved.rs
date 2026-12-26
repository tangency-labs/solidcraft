//! A shelled loft along three rails saved by 0.69.0, which later releases could no longer rebuild:
//! the inside of its closed end cuts the wall in a ring, traced from 1e-4 mm beside it, so it never
//! closed (#39719).

use super::*;

/// The loft runs through three ellipses along three rails, with a 1.12 mm wall and its first
/// end open. It opens and rebuilds as saved with nothing said, and builds with a 1.14 mm wall, to
/// 0.69.0's volume.
#[test]
fn a_rail_loft_shell_saved_by_0_69_0_rebuilds_as_saved() {
    let holds = |s: &mut Session, want: f64| {
        let m = run(s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        let got = body["volume_mm3"].as_f64().unwrap();
        assert!(body["faces"] == 5 && rel(got, want) < 1e-6, "{got} against {want}: {m}");
    };
    solidcraft_kernel::rigor::following_designs(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-rail-shell-0.69.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, 10_002.653_081);
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
        holds(&mut s, 10_002.653_081);
        run(&mut s, "timeline.edit", json!({"feature": "Shell", "set": {"thickness": 1.14}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        holds(&mut s, 10_172.891_540);
    });
}
