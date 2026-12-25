//! Shells whose hollow SolidCraft 0.71.0 added to the part's volume, in designs it saved.

use super::*;

/// The volume of the hollow of a block 30 x 80 x 20 with the wall `t`, closed, whose edge along Y at
/// the top has a round of radius 1.5 at the start and `q` over the hollow's far end wall.
///
/// It is the box `(30 - 2t)(80 - 2t)(20 - 2t)` less its rounded edge. That edge's radius goes evenly
/// from `a = 1.5 + (q - 1.5) t / (80 - t) - t` to `c = q - t`, so it takes
/// `(1 - π/4)(80 - 2t)(a² + ac + c²) / 3` off.
fn hollow(q: f64, t: f64) -> f64 {
    let (a, c) = (1.5 + (q - 1.5) * t / (80.0 - t) - t, q - t);
    let long = 80.0 - 2.0 * t;
    (30.0 - 2.0 * t) * long * (20.0 - 2.0 * t) - (1.0 - PI / 4.0) * long * (a * a + a * c + c * c) / 3.0
}

/// #39525: a block with a variable fillet whose middle radius stands exactly over the hollow's end
/// wall, closed and hollowed: rising to 1.52 there, or falling to 1.303 and 1.28 at the end. 0.71.0
/// took the hollow for material and the wall for empty, so the part weighed the block and the hollow
/// together. The block weighs what it does before the shell. The design opens as saved and the note
/// says the part came out differently. The first design keeps the saved part, and Undo shows it right.
/// The second one's saved part cannot be kept, so it is shown right at once. Its fillet is the saved
/// one, whose bound nobody proved: the shell's check takes it as it is.
#[test]
fn a_hollow_added_by_0_71_0_is_taken_off_when_its_design_is_opened() {
    for (file, block, hollow, kept) in [
        ("shell-hollow-added-0.71.0.sc", 47_960.854_400_190_16, hollow(1.52, 1.02), true),
        ("shell-hollow-added-narrowing-0.71.0.sc", 47_966.292_286_994_445, hollow(1.303, 1.08), false),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let saved = volume(&mut s);
        assert!((saved - (block + hollow)).abs() < 1e-3, "{file}, shown as saved: {saved}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("A came out differently"), "{file}: {said}");
        assert_eq!(said.contains("its saved shape could not be kept"), !kept, "{file}: {said}");
        if kept {
            run(&mut s, "edit.undo", json!({}));
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
        let got = volume(&mut s);
        assert!((got - (block - hollow)).abs() < 1e-3, "{file}: {got} against {}", block - hollow);
    }
}
