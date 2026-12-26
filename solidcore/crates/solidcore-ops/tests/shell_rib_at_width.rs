//! A rib shelled with one side open by exactly its own width (tangency-labs/solidcraft#34025,
//! SCX's truth catalogue entry 17): the wall's inset lands on the open side's plane, the rib
//! holds no cavity, and the shell builds with the rib solid, as it does for any wall thicker
//! than the rib. And a tab on the side of a block no wider than two walls (#38443), solid
//! wherever it stands on that side.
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

/// The 40 x 30 x 15 block of tangency-labs/solidcraft#38443 with a tab on its side for each of
/// `tabs` (its corner and its size).
fn tabbed(tabs: &[([f64; 3], [f64; 3])]) -> Body {
    let mut b = make_box([0.0; 3], [40.0, 30.0, 15.0]).unwrap();
    for &(corner, size) in tabs {
        let tab = make_box(corner, size).unwrap();
        b = boolean(b, tab, BooleanOp::Union).unwrap().unwrap();
    }
    b
}

/// `b` shelled by `t` with the face at `at` open, sound and of the volume `want`.
fn shells_to(b: &Body, at: [f64; 3], t: f64, want: f64, what: &str) {
    let order = b.to_record().unwrap().1;
    let open = b.face_at(&order, at, 1e-3).unwrap().expect("an open face");
    let refused = shell(b, &order, &[open], -t).err();
    assert!(refused.is_none(), "{what}, t {t}: {refused:?}");
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}, t {t}: {}", report.text);
    let got = b.volume(1e-10).unwrap();
    assert!(
        (got - want).abs() < 1e-7,
        "{what}, t {t}: {got} against {want}"
    );
}

/// The middle of the block's top, and of its bottom.
const TOP: [f64; 3] = [20.0, 15.0, 15.0];
const BOTTOM: [f64; 3] = [20.0, 15.0, 0.0];

/// A tab 4 wide, 10 long and 10 high (400) on the side x = 40 of the block (18000).
const LEVEL: ([f64; 3], [f64; 3]) = ([40.0, 12.0, 0.0], [10.0, 4.0, 10.0]);

/// tangency-labs/solidcraft#38443: a wall of half the tab's width or more leaves no cavity in
/// it, so the block is hollowed by (40 - 2t)(30 - 2t)(15 - t) and the tab stays solid, wherever
/// it stands on the side: 6232 at t = 2, 6485.044 at 2.1, 7462.5 at 2.5 and 8608 at 3. Level
/// with the block's bottom it has one face with it, and its foot is no hole in the side it
/// stands on; every one of these was refused. 2 higher they built before too.
#[test]
fn a_tab_level_with_the_bottom_shells_as_one_higher_up() {
    let higher = ([40.0, 12.0, 2.0], LEVEL.1);
    for (t, want) in [(2.0, 6232.0), (2.1, 6485.044), (2.5, 7462.5), (3.0, 8608.0)] {
        shells_to(&tabbed(&[LEVEL]), TOP, t, want, "level");
        shells_to(&tabbed(&[higher]), TOP, t, want, "2 higher");
        // open at the bottom instead, the tab's own bottom part of the opening's face
        shells_to(&tabbed(&[LEVEL]), BOTTOM, t, want, "level, bottom open");
    }
}

/// The same block shelled closed: the ceiling takes another wall off the cavity's height, and
/// 18400 - 35 * 25 * 10 = 9650 is left at t = 2.5. Refused before too.
#[test]
fn a_level_tab_stays_solid_in_a_closed_shell() {
    let b = tabbed(&[LEVEL]);
    let order = b.to_record().unwrap().1;
    shell(&b, &order, &[], -2.5).unwrap_or_else(|e| panic!("{e}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = b.volume(1e-10).unwrap();
    assert!((got - 9650.0).abs() < 1e-7, "{got} against 9650");
}

/// A wall just under half the tab's width runs a slot into the tab, 4 - 2t wide from the
/// block's cavity to t short of the tab's end (10 long) and t inside its top and bottom:
/// at 1.9, 18400 - 36.2 * 26.2 * 13.1 - 10 * 0.2 * 6.2 = 5963.036, as before.
#[test]
fn a_tab_wider_than_two_walls_keeps_its_slot() {
    shells_to(&tabbed(&[LEVEL]), TOP, 1.9, 5963.036, "level");
}

/// A tab as high as the block (600): its top is part of the open face, and stays, as the wall of
/// the tab's sides fills it. 18600 less the block's cavity.
#[test]
fn a_tab_as_high_as_the_open_block_stays_solid() {
    let tall = ([40.0, 12.0, 0.0], [10.0, 4.0, 15.0]);
    for (t, want) in [(2.0, 6432.0), (2.1, 6685.044), (2.5, 7662.5), (3.0, 8808.0)] {
        shells_to(&tabbed(&[tall]), TOP, t, want, "tall");
    }
}

/// The boxes of `boxes` (corner and size) joined into one body.
fn joined(boxes: &[([f64; 3], [f64; 3])]) -> Body {
    let mut b: Option<Body> = None;
    for &(corner, size) in boxes {
        let next = make_box(corner, size).unwrap();
        b = Some(match b {
            Some(b) => boolean(b, next, BooleanOp::Union).unwrap().unwrap(),
            None => next,
        });
    }
    b.expect("a box")
}

/// A thin tab on the end of a wide ledge, all as high as the open block (tangency-labs/solidcraft
/// #38443, review): the tab is solid, but the ledge, 4.385 wide, keeps its slot of
/// 3.696 * (4.385 - 2t) * (18.205 - t) = 41.654 at t = 1.848. The ledge's near side and the
/// tab's far side are 2.755 apart, less than two walls, but never face each other: the cut
/// once took the whole ledge for it. The bodies' 25210.41627753 less the block's hollow and the
/// slot is 7229.109484168.
#[test]
fn a_wide_ledge_under_a_thin_tab_keeps_its_slot() {
    let b = joined(&[
        ([0.0; 3], [36.535, 37.094, 18.205]),
        ([36.535, 4.757, 0.0], [3.696, 4.385, 18.205]),
        ([40.231, 5.875, 0.0], [8.168, 1.637, 18.205]),
    ]);
    let top = [18.0, 18.0, 18.205];
    shells_to(&b, top, 1.848, 7_229.109_484_168, "ledge and tab");
}

/// A thin level tab beside a wide one that stands 0.976 out, shelled closed by 2.275: the
/// hollow reaches 0.976 * 5.009 * 5.722 = 27.974 into the wide tab, 9287.385439666 in all. It is
/// refused with the body as it was, or it has that volume: never the wide tab left solid.
#[test]
fn a_wide_tab_beside_a_thin_one_is_never_left_solid() {
    let b = joined(&[
        ([0.0; 3], [33.839, 36.432, 15.745]),
        ([33.839, 3.393, 1.277], [0.976, 9.559, 10.272]),
        ([33.839, 15.686, 0.0], [6.113, 4.181, 10.272]),
    ]);
    let whole = b.volume(1e-10).unwrap();
    let order = b.to_record().unwrap().1;
    let want = match shell(&b, &order, &[], -2.275) {
        Ok(()) => 9_287.385_439_666,
        Err(_) => whole,
    };
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-7, "{got} against {want}");
}

/// Two level tabs, on the sides x = 40 and y = 30: 18800 less the block's cavity.
#[test]
fn level_tabs_on_two_sides_stay_solid() {
    let other = ([10.0, 30.0, 0.0], [4.0, 10.0, 10.0]);
    for (t, want) in [(2.0, 6632.0), (2.5, 7862.5), (3.0, 9008.0)] {
        shells_to(&tabbed(&[LEVEL, other]), TOP, t, want, "two tabs");
    }
}

/// A wall as thick as the block is high, or half its width (15 each), leaves the block no
/// cavity: refused, with a level tab as without, and the body is as it was.
#[test]
fn a_wall_that_leaves_the_tabbed_block_no_cavity_is_refused() {
    for t in [15.0, 16.0] {
        for (tabs, volume) in [(vec![], 18000.0), (vec![LEVEL], 18400.0)] {
            let b = tabbed(&tabs);
            let order = b.to_record().unwrap().1;
            let open = b.face_at(&order, TOP, 1e-3).unwrap().expect("the top");
            assert!(shell(&b, &order, &[open], -t).is_err(), "t {t}");
            assert!((b.volume(1e-10).unwrap() - volume).abs() < 1e-7, "t {t}");
        }
    }
}
