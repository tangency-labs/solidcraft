//! A shelled spiral pipe saved by 0.69.0, which 0.72.0 could no longer rebuild: the cut at one of its
//! open ends runs once round and meets itself at a corner, beside a scrap 3e-4 mm long (#39719).

use super::*;

/// The pipe winds 320 degrees round the Z axis, its radius growing from 8 to 18 mm, with a 1.9 mm
/// wall and both ends open. It opens and rebuilds as saved with nothing said, and builds with a
/// 1.8 mm wall, to 0.69.0's volume.
#[test]
fn a_spiral_pipe_shell_saved_by_0_69_0_rebuilds_as_saved() {
    let holds = |s: &mut Session, want: f64| {
        let m = run(s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        let got = body["volume_mm3"].as_f64().unwrap();
        assert!(body["faces"] == 4 && rel(got, want) < 1e-6, "{got} against {want}: {m}");
    };
    solidcraft_kernel::rigor::following_designs(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-spiral-shell-0.69.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, 48_019.063_823);
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
        holds(&mut s, 48_019.063_823);
        run(&mut s, "timeline.edit", json!({"feature": "Shell", "set": {"thickness": 1.8}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        holds(&mut s, 45_678.398_927);
    });
}
