//! A rib's two roots on a block, rounded, in designs saved by 0.69.0 and 0.70.0 (#32426). The block is 20 x 20
//! x 10 with its top at z = 0, the rib a triangle 5 tall on it, 12 out from the block's side x = 0.

use super::*;

/// Opens the design as saved, checks it again as the app does, and rebuilds it from its rounds on:
/// one body of `volume` and `faces` each time, with nothing said.
#[track_caller]
fn stays(file: &str, rounds: &str, volume: f64, faces: u64) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{file} {when}: {m}");
        let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
        assert!(rel(v, volume) < 1e-8 && f == faces, "{file} {when}: {v}, {f} faces");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file} {when}: {:?}", s.model.results);
    };
    holds(&mut s, "when opened");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{file}: {said}");
    holds(&mut s, "checked again");
    for suppressed in [true, false] {
        run(&mut s, "timeline.suppress", json!({"features": [rounds], "suppressed": suppressed}));
    }
    holds(&mut s, "rebuilt");
}

/// The rib runs from the block's corner (0, 0) by (12, 8) to (0, 18). Its roots are rounded by 1 mm
/// in two steps, the one from (0, 18) first, so the second ends on the corner; then the block's top
/// is offset by 0.3 mm, which rounds both roots again. The block, the rib and the two rounds, each
/// cut off by the block's side, are 4546.543659 mm³, and the offset adds the top's 400 - 108 mm².
#[test]
fn an_offset_beside_a_round_ending_on_the_corner_keeps_the_shape_0_69_0_saved() {
    stays("rib-roots-offset-face-0.69.0.sc", "F1", 4546.543659 + 0.3 * (400.0 - 0.5 * 18.0 * 12.0), 11);
}

/// The rib starts 0.2 mm in from the block's corners. 0.69.0 refused 1.4 mm there, and with Reduce
/// to fit it made and saved 0.142 mm. 1.4 mm builds now, but the design keeps the size it was saved
/// with: 4588 mm³ of block and rib, and rounds of 0.142 mm along both roots.
#[test]
fn a_round_reduced_by_0_69_0_keeps_its_size() {
    stays("rib-roots-reduced-0.69.0.sc", "F", 4588.135324448, 11);
}

/// The rib runs from (0, 1) by (8, 10) to (0, 19), and only its root from (8, 10) to (0, 19) is
/// rounded, by 1 mm; then the solid is shelled to 0.5 mm, open at the bottom. SMLib refuses that
/// round as asked, and the application builds it by carrying the block's top on. A Shell takes the
/// round built so, and refuses the one trimmed by the block's side: so that trim is tried only
/// where every other way is refused.
#[test]
fn a_shell_after_one_rounded_root_keeps_the_shape_0_70_0_saved() {
    stays("rib-one-root-shell-0.70.0.sc", "F", 665.525487571, 19);
}

/// A pad on a block with a 1 mm hole down through the block's top beside it: the pad's root there is
/// rounded by 1 mm, and Delete Face takes the round off again. That leaves the block and the pad as
/// they were before the round, 6000.547451810 mm³ and 10 faces.
#[test]
fn deleting_a_root_round_beside_a_hole_keeps_the_shape_0_69_0_saved() {
    stays("rib-round-over-a-hole-delete-face-0.69.0.sc", "F", 6000.547451810, 10);
}
