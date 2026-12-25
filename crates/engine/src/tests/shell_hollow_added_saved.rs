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

/// `file` opened, once it is seen to show the block and its hollow added up, as 0.71.0 saved it, and
/// rebuilt: with what was said about it.
#[track_caller]
fn rebuilt(file: &str, block: f64, hollow: f64) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - (block + hollow)).abs() < 1e-3, "{file}, shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// #39525: a block with a variable fillet whose middle radius stands exactly over the hollow's end
/// wall, closed and hollowed. 0.71.0 took the hollow for material and the wall for empty, so the
/// part weighed the block and the hollow together. The block weighs what it does before the shell.
/// The design opens as saved, the note says the part came out differently, and Undo shows it right.
#[test]
fn a_hollow_added_by_0_71_0_is_taken_off_when_its_design_is_opened() {
    let (block, hollow) = (47_960.854_400_190_16, hollow(1.52, 1.02));
    let (mut s, said) = rebuilt("shell-hollow-added-0.71.0.sc", block, hollow);
    assert!(said.contains("A came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = volume(&mut s);
    assert!((got - (block - hollow)).abs() < 1e-3, "{got} against {}", block - hollow);
}

/// The same with the radius falling to 1.303 over the end wall and 1.28 at the end. The hollow's
/// sliver there is too thin to be stored: the shell is right or refused, and a refusal names a wall
/// that builds. It is never the block and the hollow added up again.
#[test]
fn a_hollow_added_by_0_71_0_beside_a_falling_radius_is_right_or_refused() {
    let (block, hollow) = (47_966.292_286_994_445, hollow(1.303, 1.08));
    let (mut s, said) = rebuilt("shell-hollow-added-narrowing-0.71.0.sc", block, hollow);
    assert!(!said.is_empty(), "the part changed");
    run(&mut s, "edit.undo", json!({}));
    let shell = s.model.results.last().unwrap();
    if let Some(e) = &shell.error {
        assert!(e.contains("refused a wall of 1.08 mm") && e.contains("mm builds"), "{e}");
        return;
    }
    let got = volume(&mut s);
    assert!((got - (block - hollow)).abs() < 1e-3, "{got} against {}", block - hollow);
}
