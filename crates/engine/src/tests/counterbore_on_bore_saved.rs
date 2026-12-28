use super::*;
use solidcraft_math::det::DetMath;

/// The part of a drill of radius 2.5 between the top of the bore of radius 5 it goes down into and the plane that
/// touches the bore there: `5 - sqrt(25 - y²)` high, over the drill's circle.
fn over_the_bore() -> f64 {
    let n = 20_000;
    let half = PI / 2.0;
    (0..n)
        .map(|i| {
            let (sin, cos) = (f64::from(i).mul_add(PI / f64::from(n), PI / f64::from(2 * n)) - half).det_sin_cos();
            let y = 2.5 * sin;
            2.0 * (2.5 * cos).det_powi(2) * (5.0 - (25.0 - y * y).sqrt()) * PI / f64::from(n)
        })
        .sum()
}

/// The volume of Block, the only body.
#[track_caller]
fn block(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "Block" && bodies[0]["closed"] == true, "{m}");
    bodies[0]["volume_mm3"].as_f64().unwrap()
}

fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// #40935: `counterbore-touches-bore-0.74.0.sc`, saved by SolidCraft 0.74.0, is a block of 60 x 40 x 40 with a bore of
/// diameter 10 through its length and a counterbored hole into it from the top: 9 wide and 15 deep, so its floor
/// touches the bore, then 5 wide to 22. 0.74.0 left the drill's walls standing in the bore as a peg, whose volume
/// counted as cut away: the block less the bore, the counterbore and all 7 of the drill below it.
///
/// The design opens like that and says that Block came out differently. After Undo the drill only takes what is
/// left above the bore.
#[test]
fn a_peg_0_74_0_left_in_a_bore_is_shown_as_saved_and_gone_with_undo() {
    let mut s = opened("counterbore-touches-bore-0.74.0.sc");
    let cut = 96_000.0 - 1_500.0 * PI - 15.0 * 20.25 * PI;
    let saved = cut - 7.0 * 6.25 * PI;
    let now = block(&mut s);
    assert!(rel(now, saved) < 1e-9, "shown as saved: {now} against {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    let now = block(&mut s);
    assert!(rel(now, saved) < 1e-9, "kept as saved: {now} against {saved}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (now, right) = (block(&mut s), cut - over_the_bore());
    assert!(rel(now, right) < 1e-7, "rebuilt: {now} against {right}");
}

/// The same block saved by 0.74.0 with a counterbore only 12 deep, its floor 3 above the bore. That was right already,
/// so it opens without a word.
#[test]
fn a_counterbore_above_a_bore_saved_by_0_74_0_opens_without_a_note() {
    let mut s = opened("counterbore-above-bore-0.74.0.sc");
    let right = 96_000.0 - 1_500.0 * PI - 12.0 * 20.25 * PI - 3.0 * 6.25 * PI - over_the_bore();
    let now = block(&mut s);
    assert!(rel(now, right) < 1e-7, "shown as saved: {now} against {right}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    let now = block(&mut s);
    assert!(rel(now, right) < 1e-7, "after the check: {now} against {right}");
}
