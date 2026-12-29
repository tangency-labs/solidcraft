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

/// A plate 20 x 20 x 5 with a box on it whose side x = 19.5 stands 0.5 in from the plate's, placed
/// by `row` (the motion [`Body::transform`] takes). The box is `x` to 19.5 by `y` and 10 high.
fn plate_with_box(x: f64, y: [f64; 2], row: &[[f64; 4]; 4]) -> Body {
    let plate = make_box([0.0; 3], [20.0, 20.0, 5.0]).unwrap();
    let on_it = make_box([x, y[0], 5.0], [19.5 - x, y[1] - y[0], 10.0]).unwrap();
    let b = boolean(plate, on_it, BooleanOp::Union).unwrap().unwrap();
    b.transform(row).unwrap();
    b
}

/// Where `row` takes the point `p`.
fn moved([x, y, z]: [f64; 3], &[u, v, w, to]: &[[f64; 4]; 4]) -> [f64; 3] {
    let at = |[u, v, w, to]: [f64; 4]| x * u + y * v + z * w + to;
    let ([ux, uy, uz, _], [vx, vy, vz, _]) = (u, v);
    let ([wx, wy, wz, _], [tx, ty, tz, _]) = (w, to);
    [
        at([ux, vx, wx, tx]),
        at([uy, vy, wy, ty]),
        at([uz, vz, wz, tz]),
    ]
}

/// A wall exactly as thick as the ledge beside the open side is wide
/// (tangency-labs/solidcraft#40879). The inset of the plate's side then lies in the plane of the
/// open side, and the ledge's inset has no width there. All of these were refused, though a wall
/// a thousandth thinner built. A ten-millionth to either side the ledge's inset is far narrower than
/// the body's tolerance, and it is the same case.
///
/// The body less the plate moved in by the wall `t`, and less the box moved in at its other sides
/// and top and carried down to the plate's cavity at z = 5 - t. The issue's fin (the whole of y,
/// 2.5 thick) at 0.5: 2500 - 19 x 19 x 4 - 2 x 19 x 10 = 676.
#[test]
fn a_shell_as_thick_as_the_ledge_beside_its_open_side_builds() {
    let still = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    // turned 3-4-5 about z, then tipped 5-12-13 about x, and moved away
    let (c, s, f, g) = (0.8, 0.6, 12.0 / 13.0, 5.0 / 13.0);
    let turned = [
        [c, s * f, s * g, 0.0],
        [-s, c * f, c * g, 0.0],
        [0.0, -g, f, 0.0],
        [300.0, -200.0, 100.0, 1.0],
    ];
    let mut failed = Vec::new();
    for (name, x, y) in [
        ("the issue's fin", 17.0, [0.0, 20.0]),
        ("a box clear of the other sides", 12.0, [4.0, 16.0]),
        ("a box flush with one side", 12.0, [0.0, 13.0]),
        ("a box over the whole plate", 0.0, [0.0, 20.0]),
    ] {
        for (row, t) in [
            (&still, 0.5_f64),
            (&turned, 0.5),
            (&still, 0.499_999_9),
            (&still, 0.500_000_1),
        ] {
            let b = plate_with_box(x, y, row);
            let order = b.to_record().unwrap().1;
            let on_side = moved([19.5, f64::midpoint(y[0], y[1]), 10.0], row);
            let open = b.face_at(&order, on_side, 1e-3).unwrap().expect("the side");
            let long = y[1] - y[0];
            let side = 20.0 - 2.0 * t;
            let want = 2000.0 + (19.5 - x) * long * 10.0
                - side * side * (5.0 - 2.0 * t)
                - (19.5 - x - t) * (long - 2.0 * t) * 10.0;
            let made = shell(&b, &order, &[open], -t).map(|()| b.volume(1e-10).unwrap());
            match made {
                Ok(got) => {
                    let report = b.check(CheckLevel::All).unwrap();
                    if (got - want).abs() > 1e-6 || !report.is_valid() {
                        failed.push(format!(
                            "{name}, {t}: {got} against {want}; {}",
                            report.text
                        ));
                    }
                }
                Err(e) => failed.push(format!("{name}, {t}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The same with two sides of a box open that both stand 0.5 in from the plate's, so the ledge
/// closes round a corner (tangency-labs/solidcraft#40879):
/// 2000 + 7.5 x 7.5 x 10 - 1444 - 7 x 7 x 10 = 628.5.
#[test]
fn a_ledge_that_closes_round_a_corner_is_left_out() {
    let plate = make_box([0.0; 3], [20.0, 20.0, 5.0]).unwrap();
    let on_it = make_box([12.0, 12.0, 5.0], [7.5, 7.5, 10.0]).unwrap();
    let b = boolean(plate, on_it, BooleanOp::Union).unwrap().unwrap();
    let order = b.to_record().unwrap().1;
    let open = [[19.5, 15.0, 10.0], [15.0, 19.5, 10.0]]
        .map(|at| b.face_at(&order, at, 1e-3).unwrap().expect("a side"));
    shell(&b, &order, &open, -0.5).unwrap_or_else(|e| panic!("{e}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = b.volume(1e-10).unwrap();
    assert!((got - 628.5).abs() < 1e-6, "{got} against 628.5");
}
