//! Shells of a block with a ball cut from it or joined to it, the ball's centre on the middle of
//! the block's top front edge, saved by 0.70.0 and 0.71.0 (`solidcraft-cli run --save`), which
//! put some corners of the wall in different places or could not build it (#38780).
//!
//! The volumes are worked out by hand: the solid less its hollow. With `q(r, w)` the part of a
//! ball of radius `r` that lies more than `w` behind the front and more than `w` below the top,
//! the cut block is `x y z - q(r, 0)` and its hollow, open below, is
//! `(x - 2w)(y - 2w)(z - w) - q(r + w, w)`. The joined one is `x y z + 4/3 pi r^3 - q(r, 0)` and
//! its closed hollow `(x - 2w)(y - 2w)(z - 2w) + 4/3 pi (r - w)^3 - q(r - w, w)`.

use super::*;

/// 36.37 x 33.871 x 19.88 less a ball of radius 9.895, open below, 1 mm thick, then 0.3 mm.
const CUT: [f64; 2] = [3798.26386214824, 1186.7174995499663];
/// 31.232 x 35.713 x 18.024 and a ball of radius 11.804, closed, 0.125 mm thick, then 0.3 mm.
const JOINED: [f64; 2] = [684.4269035506004, 1624.2304267046493];

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

#[track_caller]
fn holds(s: &mut Session, want: f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "{m}");
    let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-9, "{got} against {want}");
}

/// Saved by 0.70.0, they open as saved with nothing said, and the wall still follows its
/// parameter.
#[test]
fn shells_beside_a_ball_saved_by_0_70_0_open_silently_and_follow_the_wall() {
    for (file, [saved, thin]) in [("shelled-block-ball-cut-0.70.0.sc", CUT), ("shelled-block-ball-joined-0.70.0.sc", JOINED)] {
        let mut s = open(file);
        holds(&mut s, saved);
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{file}: {said:?}");
        holds(&mut s, saved);
        run(&mut s, "parameters.change", json!({"name": "wall", "expression": "0.3 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
        holds(&mut s, thin);
    }
}

/// Saved by 0.71.0, which put a corner of the wall elsewhere on the same edge, it opens as saved
/// and has the same volume once it is computed again.
#[test]
fn a_shell_beside_a_ball_saved_by_0_71_0_opens_as_saved() {
    let mut s = open("shelled-block-ball-cut-0.71.0.sc");
    holds(&mut s, CUT[0]);
    s.settle_recheck(true);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, CUT[0]);
}
