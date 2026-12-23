//! Shell on a part with a cut tilted by less than half a degree (#37984).

use super::*;
use cad_geom::det::DetMath;

/// `shell-shallow-tilt-0.69.0.sc`, saved by SolidCraft 0.69.0: a 33.239 x 19.4027 x 0.5329 plate
/// with a cut from 15.3613 along x to 29.1785 and 1.5e-5 along y to 11.854915, its floor falling
/// 0.46 degrees from 1.5e-5 above the top; shelled 0.02665, open at the bottom. Rebuilt, that
/// shell was refused.
///
/// The floor lies `s(x)` under the top, 0 at the start and `d` at the far end, so the cut holds
/// `11.8549 d² / (2 tan a)`. Grown by the wall `t` it lies `s + t (1 / cos a - 1)` under the
/// cavity's top over x from `t` before the start to `t` past the end where that is positive, and
/// along y from the cavity's own side to `t` past the end. 0.69.0 took the 1.5e-5 left along y
/// for nothing, which is 1.1e-5 mm³.
#[test]
fn a_shell_of_a_shallow_cut_saved_by_0_69_0_rebuilds() {
    let (t, run_x): (f64, f64) = (0.02665, 29.1785 - 15.3613);
    let tan: f64 = (0.532_915 - 0.421_981_025_130_631_9) / run_x;
    let cos = 1.0 / (1.0 + tan * tan).sqrt();
    let deep = |s: f64| s * s / (2.0 * tan);
    let start = -1.5e-5;
    let plate = 33.239 * 19.4027 * 0.5329 - 11.8549 * deep(start + run_x * tan);
    let grown = 11.854_915 * deep(start + t * (1.0 / cos - 1.0) + (run_x + t) * tan);
    let right = plate - ((33.239 - 2.0 * t) * (19.4027 - 2.0 * t) * (0.5329 - t) - grown);
    assert!((tan.det_atan().to_degrees() - 0.46).abs() < 1e-9);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-shallow-tilt-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - 18.641_504_234_877_8).abs() < 1e-9, "as saved: {saved}");
    let said = s.settle_recheck(true);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    // the 1.5e-5 along y is a face more
    assert!(said.join(" ").contains("(17 faces saved, 18 rebuilt)"), "{said:?}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    assert!((rebuilt - right).abs() < 1e-9, "rebuilt: {rebuilt} against {right}");
}
