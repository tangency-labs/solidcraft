//! A design saved by 0.70.0 with a fillet that ends on an earlier concave round. 0.70.0 lengthened
//! that round by a separate spline face; it is one cylinder now, and the shape is the same.

use super::*;
use cad_geom::det::DetMath;

/// The volume of `Block`, summed over its height by the midpoint rule. It is 40 deep in y and 65 long
/// in x. Its front runs from (y 0, z 9) to (3, 29) and straight up to z 65; the `Cove`, radius 3,
/// rounds the corner between them: with `d = atan(0.15)` the angle they meet at, it touches the
/// upright `3 tan(d / 2)` above the corner, level with its own axis at y = 0. Above z = 29 only the
/// first 30 mm of the length are left, a hole of radius 2 goes through their 37 mm of depth, and
/// `Round`, radius 4, fills the corner behind them as far as the front.
fn block() -> f64 {
    let tan = 0.15_f64;
    // tan(d / 2) = (sqrt(1 + tan² d) - 1) / tan d, and cos d = 1 / sqrt(1 + tan² d)
    let slant = (1.0 + tan * tan).sqrt();
    let touch = 3.0 * (slant - 1.0) / tan;
    let front = |z: f64| {
        let up = z - 29.0 - touch;
        if up >= 0.0 {
            3.0
        } else if z <= 29.0 - touch / slant {
            tan * (z - 9.0)
        } else {
            (9.0 - up * up).sqrt()
        }
    };
    let steps = 200_000;
    let sum = |from: f64, to: f64| {
        let h = (to - from) / f64::from(steps);
        (0..steps).map(|i| 40.0 - front(from + (f64::from(i) + 0.5) * h)).sum::<f64>() * h
    };
    let da = PI / 2.0 / f64::from(steps);
    let round: f64 = (0..steps)
        .map(|i| {
            let (sin, cos) = ((f64::from(i) + 0.5) * da).det_sin_cos();
            (4.0 - 4.0 * cos) * (40.0 - front(33.0 - 4.0 * sin)) * 4.0 * cos * da
        })
        .sum();
    65.0 * sum(9.0, 29.0) + 30.0 * sum(29.0, 65.0) - 4.0 * PI * 37.0 + round
}

/// The block has the volume `want`, and so many faces, `splines` of them neither flat nor round.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: f64, faces: u64, splines: u64) {
    let m = run(s, "inspect.measure", json!({"bodies": ["Block"]}));
    let b = &m["bodies"][0];
    let got = (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap(), b["face_types"]["other"].as_u64().unwrap_or(0));
    assert!(rel(got.0, want) < 1e-7 && (got.1, got.2) == (faces, splines), "{when}: {got:?} against {want}, {faces}, {splines}");
}

/// `fillet-ends-on-round-0.70.0.sc` opens as it was saved, with 13 faces, one a spline. The note says
/// the block came out differently, and Undo shows it with 12 faces, none a spline, and the same volume.
#[test]
fn a_fillet_that_ends_on_a_round_saved_by_0_70_0_opens_as_saved_and_rebuilds_with_one_cylinder() {
    let want = block();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-ends-on-round-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", want, 13, 1);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    holds(&mut s, "kept as saved", want, 13, 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", want, 12, 0);
}
