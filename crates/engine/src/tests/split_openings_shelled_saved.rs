use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #33991: `split-openings-shelled-0.69.0.sc`, saved by SolidCraft 0.69.0, holds two shells open
/// at a face that is split in two.
/// - Capsule: a cylinder of radius 5 and height 10 with a half ball on top, the ball split at
///   z = 12, wall 1. The inner side of the wall meets the ball at z = 13, so the ball is kept up
///   to there: base `25 pi`, wall `9 pi 9`, ring of the ball `18 pi`, together `124 pi`. 0.69.0 cut the
///   rim flat at z = 10, `106 pi`.
/// - Block: 30 x 16 x 14, one long top edge rounded 5 and the round split along its middle, wall 2.
///   The insides of the two walls beside the round meet before they reach it, so both walls end
///   square: a cavity 26 long, of section `12 x 10 + 25 pi / 4 - 9`. 0.69.0 built it so.
///
/// The design opens as saved, the note names the Capsule and not the Block, and Undo shows the
/// Capsule with its rim and the Block as it was.
#[test]
fn shells_open_at_split_faces_saved_by_0_69_0_keep_the_block_and_mend_the_capsule() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-openings-shelled-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let quarter = 25.0 * PI / 4.0;
    let block = 30.0 * (16.0 * 14.0 - 25.0 + quarter) - 26.0 * (12.0 * 10.0 + quarter - 9.0);
    let saved = [("Capsule", 106.0 * PI, 5), ("Block", block, 18)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Capsule came out differently") && !said.contains("Block"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Capsule", 124.0 * PI, 6), ("Block", block, 18)]);
}

/// The one body's volume and face count.
#[track_caller]
fn plate_holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// #37406: `tapered-plate-shell-0.70.0.sc`, saved by SolidCraft 0.70.0, holds a plate 20 high
/// that narrows at 45 degrees from 20 wide at x = 60 to 8 wide at x = 66 and ends flat at
/// x = 67, shelled 3 with the top open. Its section is `60 x 20 + 14 x 6 + 8 = 1292`, so 25840
/// with no shell. The cavity is 17 deep, and its section is the plate's moved in by 3: with
/// `r = sqrt 2`, `(60 - 3 r) x 14` to x = 63 - 3 r, then narrowing along the taper to x = 64,
/// `(1 + 3 r) (13 - 3 r)`, in 7 faces inside the outside's 9 and the rim. 0.70.0 kept the
/// insets `y = -+1` of the flat's sides as two more faces, which meet the taper's at
/// x = 69 - 3 r: a pocket past x = 64 on each side, a right triangle with two legs of
/// `5 - 3 r`, so `(5 - 3 r)^2` more section.
///
/// The design opens as saved, the rebuild says it came out differently and keeps it, and Undo
/// shows the square end.
#[test]
fn a_shell_past_a_short_flat_saved_by_0_70_0_is_kept_and_mends_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tapered-plate-shell-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let r = std::f64::consts::SQRT_2;
    let square = 25840.0 - 17.0 * ((60.0 - 3.0 * r) * 14.0 + (1.0 + 3.0 * r) * (13.0 - 3.0 * r));
    let pockets = square - 17.0 * (5.0 - 3.0 * r) * (5.0 - 3.0 * r);
    plate_holds(&mut s, "shown as saved", pockets, 19);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    plate_holds(&mut s, "kept as saved", pockets, 19);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    plate_holds(&mut s, "rebuilt", square, 17);
}

/// #36820: `shell-split-dome-pick-order-0.70.0.sc`, saved by SolidCraft 0.70.0, is a cylinder of
/// radius 4 and height 10 with a half ball on top, the ball split upright through the axis at 45
/// degrees and shelled 2 inward, open at both halves. 0.70.0 cut the rim flat at z = 10 for this
/// pick order, `128 pi`; the inner side of the wall meets the ball `sqrt 12` higher, so the part
/// holds `pi (128 + 16 sqrt 3)`.
///
/// The design opens as saved, the note names the part, and Undo shows it with its rim.
#[test]
fn a_shell_open_at_a_split_dome_saved_by_0_70_0_gets_its_rim_back() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-split-dome-pick-order-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", &[("P", 128.0 * PI, 5)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &[("P", 128.0 * PI, 5)]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", PI * (128.0 + 16.0 * 3f64.sqrt()), 6)]);
}

/// #38184: `shell-loft-seam-at-start-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a loft
/// 7.4 high through two closed splines, shelled 1.56 inward and open at its top. A connector put
/// the loft's seam at 5/6 of both splines, where 0.69.0 built the shell; it was then moved to
/// their start, where 0.69.0 refused the shell for a vertex beside the seam. So the design holds
/// the solid loft and the refusal on the Hollow step.
///
/// Both volumes are integrated apart from the kernel, from the ruled wall between the splines and
/// its exact offset (see solidcore's `a_loft_of_closed_splines_shells_wherever_its_seam_starts`):
/// the loft holds 4900.211660 and the cavity 2521.401571, so the shell 2378.810089. It has 5
/// faces: the wall, its offset, the bottom, the cavity's floor and the ring at the top.
///
/// The design opens as saved, then shelled, the note naming the shell and the Dish, and Undo shows it
/// as saved.
#[test]
fn a_loft_shell_with_its_seam_at_the_start_refused_by_0_69_0_builds_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-loft-seam-at-start-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused: Vec<&str> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(refused.len() == 1 && refused[0].contains("Face Near missing Seam"), "0.69.0 refused the shell: {refused:?}");
    let solid = [("Dish", 4_900.211_660, 3)];
    holds(&mut s, "shown as saved", &solid);
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Dish");
    holds(&mut s, "kept as saved", &solid);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (got, want) = (volume(&mut s), 2_378.810_089);
    assert!(rel(got, want) < 1e-6, "rebuilt: {got} against {want}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!((&m["body_count"], &m["bodies"][0]["faces"]), (&json!(1), &json!(5)), "{m}");
}
