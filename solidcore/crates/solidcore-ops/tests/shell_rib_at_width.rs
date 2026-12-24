//! A rib shelled with one side open by exactly its own width (tangency-labs/solidcraft#34025,
//! SCX's truth catalogue entry 17): the wall's inset lands on the open side's plane, the rib
//! holds no cavity, and the shell builds with the rib solid, as it does for any wall thicker
//! than the rib.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::{make_box, shell, Body, BooleanOp, CheckLevel};

/// A 20 x 20 x 14 block with a rib 1 wide (x 0..1), 6 high and 20 long on its top, flush with
/// its side x = 0, the rib's top corner at x = 0 cut off by the plane z - x = 19 (a triangle
/// 1 x 1 along the rib's 20): 5600 + 120 - 10 = 5710.
fn ribbed() -> Body {
    let base = make_box([0.0; 3], [20.0, 20.0, 14.0]).unwrap();
    let rib = make_box([0.0, 0.0, 14.0], [1.0, 20.0, 6.0]).unwrap();
    let b = boolean(base, rib, BooleanOp::Union).unwrap().unwrap();
    // a box turned 45 degrees about y and raised to z = 19: everything above z - x = 19
    let cut = make_box([-5.0, -1.0, 0.0], [10.0, 22.0, 10.0]).unwrap();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    cut.transform(&[
        [s, 0.0, s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-s, 0.0, s, 0.0],
        [0.0, 0.0, 19.0, 1.0],
    ])
    .unwrap();
    boolean(b, cut, BooleanOp::Subtract).unwrap().unwrap()
}

/// Shelled by `t` with the side x = 0 open: the block's cavity is x 0..20-t, y t..20-t,
/// z t..14-t, and a rib no wider than `t` is solid. At t = 1 the rib wall's inset lands on
/// the open plane x = 0 (refused before as not a manifold solid); at 1.1 and 2 it passes it
/// (built before too). 5710 - (20 - t)(20 - 2t)(14 - 2t).
#[test]
fn a_rib_shelled_by_its_own_width_is_solid() {
    for t in [1.0, 1.1, 2.0] {
        let b = ribbed();
        assert!((b.volume(1e-10).unwrap() - 5710.0).abs() < 1e-8);
        let order = b.to_record().unwrap().1;
        let open = b
            .face_at(&order, [0.0, 10.0, 5.0], 1e-3)
            .unwrap()
            .expect("the side x = 0");
        shell(&b, &order, &[open], -t).unwrap_or_else(|e| panic!("t {t}: {e}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);
        let want = 5710.0 - (20.0 - t) * (20.0 - 2.0 * t) * (14.0 - 2.0 * t);
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-7, "t {t}: {got} against {want}");
    }
}

/// Walls thinner than the rib leave it hollow, as on main: the shell's volumes at t = 0.5 and
/// 0.9 stay main's (845.592514421 and 1460.523481815), the regularizer taking nothing off
/// there.
#[test]
fn walls_thinner_than_the_rib_keep_main_s_volumes() {
    for (t, main) in [(0.5, 845.592514421), (0.9, 1460.523481815)] {
        let b = ribbed();
        let order = b.to_record().unwrap().1;
        let open = b
            .face_at(&order, [0.0, 10.0, 5.0], 1e-3)
            .unwrap()
            .expect("the side x = 0");
        shell(&b, &order, &[open], -t).unwrap_or_else(|e| panic!("t {t}: {e}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - main).abs() < 1e-6,
            "t {t}: {got} against main's {main}"
        );
    }
}

/// The mirror case (tangency-labs/solidcraft#34359): the rib's own side x = 1 open, shelled by
/// its width t = 1. The inset of the other wall, x = 0 (the block's whole side, flush with
/// the rib), lands on the open plane x = 1, so the rib holds no cavity and is solid; the
/// opening was the rib's own wall and goes with it. The block's cavity is closed: x 1..19,
/// y 1..19, z 1..13, 18 x 18 x 12 = 3888, and 5710 - 3888 = 1822 (SCX's truth). Refused
/// before as not a manifold solid: the regularizer took an open face only as the opposing
/// wall, and the seed wall x = 0 has no concave shoulder.
#[test]
fn a_rib_shelled_by_its_width_with_its_own_side_open_is_solid() {
    let b = ribbed();
    let order = b.to_record().unwrap().1;
    let open = b
        .face_at(&order, [1.0, 10.0, 17.0], 1e-3)
        .unwrap()
        .expect("the rib's side x = 1");
    shell(&b, &order, &[open], -1.0).unwrap_or_else(|e| panic!("{e}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = b.volume(1e-10).unwrap();
    assert!((got - 1822.0).abs() < 1e-7, "{got} against 1822");
}
