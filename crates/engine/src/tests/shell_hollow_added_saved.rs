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
/// together. The block weighs what it does before the shell. The design opens as saved, the note says
/// the part came out differently, and Undo shows it right. Where the saved part cannot be kept, it is
/// shown right at once.
#[test]
fn a_hollow_added_by_0_71_0_is_taken_off_when_its_design_is_opened() {
    for (file, block, hollow) in [
        ("shell-hollow-added-0.71.0.sc", 47_960.854_400_190_16, hollow(1.52, 1.02)),
        ("shell-hollow-added-narrowing-0.71.0.sc", 47_966.292_286_994_445, hollow(1.303, 1.08)),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let saved = volume(&mut s);
        assert!((saved - (block + hollow)).abs() < 1e-3, "{file}, shown as saved: {saved}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("A came out differently"), "{file}: {said}");
        if !said.contains("its saved shape could not be kept") {
            run(&mut s, "edit.undo", json!({}));
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
        let got = volume(&mut s);
        assert!((got - (block - hollow)).abs() < 1e-3, "{file}: {got} against {}", block - hollow);
    }
}

/// The hollow of a block 30 x 80 x 20 with the wall `t`, closed, whose edge along Y at the top has a
/// round of radius 1.5 at one end, 1.303 the share `at` of the way along and 1.28 at the other end.
///
/// It is the box `(30 - 2t)(80 - 2t)(20 - 2t)` less its rounded edge, whose radius is the round's less
/// `t`: over a stretch `l` where it goes evenly from `a` to `c`, that takes
/// `(1 - π/4) l (a² + ac + c²) / 3` off.
fn hollow_under_a_narrowing_round(at: f64, t: f64) -> f64 {
    let middle = 80.0 * at;
    let radius = |y: f64| {
        if y <= middle { 1.5 - 0.197 * y / middle } else { 1.303 - 0.023 * (y - middle) / (80.0 - middle) }
    };
    let taken = |from: f64, to: f64| {
        let (a, c) = (radius(from) - t, radius(to) - t);
        (1.0 - PI / 4.0) * (to - from) * (a * a + a * c + c * c) / 3.0
    };
    let bend = middle.clamp(t, 80.0 - t);
    (30.0 - 2.0 * t) * (80.0 - 2.0 * t) * (20.0 - 2.0 * t) - taken(t, bend) - taken(bend, 80.0 - t)
}

/// #38616: a round that narrows to little more than the wall's thickness, bent over the hollow's end
/// wall or a hair beside it, shelled closed with walls about as thick, from either end. The volumes
/// are the block's less the hollow's, by hand; 0.75.0 builds every one of these. A rule for the free
/// edges of a surface body, applied to every offset, refused the first of them.
#[test]
fn a_block_shells_under_a_round_that_narrows_to_its_wall() {
    // (where the round bends, the wall, whether it narrows towards y = 0)
    for (at, t, back) in [
        (0.9865, 1.08, false),
        (0.9865, 1.079, false),
        (0.9865, 1.079, true),
        (0.9865, 1.07, false),
        (0.9865, 1.081, true),
        (0.986, 1.08, false),
        (0.987, 1.08, false),
        (0.986_25, 1.1, false),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 80, "height": 20, "corner": [0, 0, 0]}));
        let start = if back { 80 } else { 0 };
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0, 40, 20]], "radius": 1.5, "type": "variable", "radius2": 1.28, "start": [0, start, 20], "mid": [[at, 1.303]], "smooth": false}),
        );
        let block = volume(&mut s);
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": t}));
        let (got, hollow) = (volume(&mut s), hollow_under_a_narrowing_round(at, t));
        assert!((got - (block - hollow)).abs() < 1e-3, "bent at {at}, wall {t}, back {back}: {got} against {}", block - hollow);
    }
}
