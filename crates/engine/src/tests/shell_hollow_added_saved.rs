//! Shells whose hollow SolidCraft 0.71.0 added to the part's volume, in designs it saved.

use super::*;

/// #39525: `shell-hollow-added-0.71.0.sc` and `shell-hollow-added-narrowing-0.71.0.sc`, saved by
/// SolidCraft 0.71.0, are a block 30 x 80 x 20 whose edge along Y at the top has a variable fillet:
/// radius 1.5 at the start, `q` at `y = 80 - t` and `b` at the far end, closed and hollowed with
/// the wall `t`. The middle radius stands exactly over the hollow's end wall. 0.71.0 took the hollow
/// for material and the wall for empty, so the part weighed the block and the hollow together.
///
/// The hollow is the box `(30 - 2t)(80 - 2t)(20 - 2t)` less its rounded edge. That edge's radius goes
/// evenly from `a = 1.5 + (q - 1.5) t / (80 - t) - t` to `c = q - t`, so it takes
/// `(1 - π/4)(80 - 2t)(a² + ac + c²) / 3` off. The block weighs what it does before the shell. A
/// design opens as saved, the note says the part came out differently, and Undo shows it right.
#[test]
fn a_hollow_added_by_0_71_0_is_taken_off_when_its_design_is_opened() {
    for (file, q, t, block) in [
        ("shell-hollow-added-0.71.0.sc", 1.52, 1.02, 47_960.854_400_190_16),
        ("shell-hollow-added-narrowing-0.71.0.sc", 1.303, 1.08, 47_966.292_286_994_445),
    ] {
        let (a, c) = (1.5 + (q - 1.5) * t / (80.0 - t) - t, q - t);
        let long = 80.0 - 2.0 * t;
        let edge = (1.0 - PI / 4.0) * long * (a * a + a * c + c * c) / 3.0;
        let hollow = (30.0 - 2.0 * t) * long * (20.0 - 2.0 * t) - edge;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let saved = volume(&mut s);
        assert!((saved - (block + hollow)).abs() < 1e-3, "{file}, shown as saved: {saved}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("A came out differently"), "{file}: {said}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
        let rebuilt = volume(&mut s);
        assert!((rebuilt - (block - hollow)).abs() < 1e-3, "{file}: {rebuilt} against {}", block - hollow);
    }
}
