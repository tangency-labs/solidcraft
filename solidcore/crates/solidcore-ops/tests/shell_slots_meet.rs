//! Shelled blocks with slots that overlap (tangency-labs/solidcraft#37129): the inset of a
//! slot's floor or wall crosses an outer wall's inset beside the edge the two share too, and the
//! hollow behind that crossing is made as well. Every volume is by hand: the bodies are boxes
//! less boxes, whose sharp inset is the box moved in by the wall, less each cut moved out by it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, shell, Body, BooleanOp, CheckLevel};

/// A box: its lowest corner and its sizes.
type Block = ([f64; 3], [f64; 3]);

/// `block` with its axes reordered by `axes` and mirrored where `sign` is -1.
fn turned(block: Block, axes: [usize; 3], sign: [f64; 3]) -> Block {
    let (at, size) = block;
    let size_of = axes.map(|a| size[a]);
    let mut from = [0.0; 3];
    for i in 0..3 {
        let a = at[axes[i]];
        from[i] = if sign[i] < 0.0 { -a - size_of[i] } else { a };
    }
    (from, size_of)
}

/// A 24 x 16 x 14 block with a slot 20 x 15 x 2 from one side and a slot 19 x 10 x 3 from the
/// next, on one floor at 8, shelled 1.9 with the top open. The body is 5376 - 600 - 570 + 324 =
/// 4530 (the slots share 18 x 9 x 2). The hollow is two: 20.2 x 12.2 x 4.2 = 1035.048 under the
/// slots, and 20.2 x 12.2 x 2.1 - 19 x 10 x 1 = 327.524 over them, so 3167.428 is left. The
/// lower one stayed solid (4202.476), without a word. Turned and mirrored every way.
#[test]
fn a_block_with_two_slots_that_meet_is_hollowed_on_both_sides_of_them() {
    let block = ([0.0, 0.0, 0.0], [24.0, 16.0, 14.0]);
    let slots = [
        ([1.0, 0.0, 8.0], [20.0, 15.0, 2.0]),
        ([0.0, 6.0, 8.0], [19.0, 10.0, 3.0]),
    ];
    let mut failed = Vec::new();
    for axes in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        for bits in 0..8 {
            let sign = [1, 2, 4].map(|bit| if bits & bit == 0 { 1.0 } else { -1.0 });
            let (at, size) = turned(block, axes, sign);
            let mut b = make_box(at, size).unwrap();
            for slot in slots {
                let (at, size) = turned(slot, axes, sign);
                let tool = make_box(at, size).unwrap();
                b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
            }
            let order = b.to_record().unwrap().1;
            let top = turned(([12.0, 8.0, 14.0], [0.0; 3]), axes, sign).0;
            let open = b.face_at(&order, top, 1e-3).unwrap().expect("the top");
            let got = shell(&b, &order, &[open], -1.9).map(|()| b.volume(1e-10).unwrap());
            match got {
                Ok(v) if (v - 3167.428).abs() < 1e-7 => {
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{axes:?} {sign:?}: {}", report.text);
                }
                got => failed.push(format!("{axes:?} {sign:?}: {got:?}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The prism of the convex outline `corners`, counterclockwise, from `z` up by `height`.
fn prism(corners: &[[f64; 2]], z: f64, height: f64) -> Body {
    let n = corners.len();
    let sides: Vec<Curve> = (0..n)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % n]);
            Curve::Line {
                start: [a[0], a[1], z],
                end: [b[0], b[1], z],
            }
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    extrude(&sides, up, height, 0.0, DraftCorner::Curvature, true).unwrap()
}

/// The convex outline `corners`, counterclockwise, with every side moved in by `d`.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn moved_in(corners: &[[f64; 2]], d: f64) -> Vec<[f64; 2]> {
    let n = corners.len();
    // each side as its unit direction, and its height along the normal to the left of it
    let side = |i: usize| {
        let (a, b) = (corners[i % n], corners[(i + 1) % n]);
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let l = (x * x + y * y).sqrt();
        ([x / l, y / l], (x * a[1] - y * a[0]) / l + d)
    };
    (0..n)
        .map(|i| {
            let ((u, h), (v, g)) = (side(i + n - 1), side(i));
            let cross = u[0] * v[1] - u[1] * v[0];
            [(h * v[0] - g * u[0]) / cross, (h * v[1] - g * u[1]) / cross]
        })
        .collect()
}

/// `body` shelled `wall` with the face at `top` open: its volume, or the refusal.
fn shelled(body: &Body, top: [f64; 3], wall: f64) -> Result<f64, String> {
    let order = body.to_record().unwrap().1;
    let open = body.face_at(&order, top, 1e-3).unwrap().expect("the top");
    shell(body, &order, &[open], -wall).map_err(|e| e.to_string())?;
    Ok(body.volume(1e-10).unwrap())
}

/// A block with four slanted sides and one slanted slot, right before the insets were cut where
/// they cross again: the cut there does not close, so the shell is made without it. What is left
/// is the body less its hollow, and the hollow is the block's outline moved in by the wall, from
/// the wall up, less the slot moved out by it.
#[test]
fn a_slanted_block_with_a_slanted_slot_is_still_hollowed() {
    let outline = [[0.0, 0.0], [34.0, -4.0], [35.0, 27.0], [-3.0, 28.0]];
    let slot = [[12.0, -8.0], [25.0, -1.0], [21.0, 8.0], [8.0, 2.0]];
    let (h, wall) = (14.0, 1.6);
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let body = less(prism(&outline, 0.0, h), prism(&slot, 4.6, 3.9));
    let hollow = less(
        prism(&moved_in(&outline, wall), wall, h - wall),
        prism(&moved_in(&slot, -wall), 4.6 - wall, 3.9 + 2.0 * wall),
    );
    let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap();
    assert!((want - 4686.416139).abs() < 1e-5, "{want}");
    let got = shelled(&body, [16.5, 12.75, h], wall).unwrap();
    assert!((got - want).abs() < 1e-7 * want, "{got}, not {want}");
}

/// A 24 x 26 x 16.5 block with a slot and two bosses, the top open. Its walls do not close at 1.9,
/// and once came out as the whole block with a sound but tiny change (10327.482 of 10340.25), the
/// open top still there. By hand 5024.358 is left. A shell may be refused, but never so.
#[test]
fn a_shell_that_leaves_its_open_face_closed_is_refused() {
    let add = |a: Body, b: Body| boolean(a, b, BooleanOp::Union).unwrap().unwrap();
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    for wall in [1.8, 1.9, 2.0, 2.2] {
        let mut b = make_box([0.0; 3], [24.0, 26.0, 16.5]).unwrap();
        b = add(b, make_box([23.0, 18.0, 6.0], [7.0, 7.0, 4.5]).unwrap());
        b = less(b, make_box([11.0, 9.5, 7.0], [9.5, 17.5, 2.0]).unwrap());
        b = add(b, make_box([23.0, 4.5, 5.0], [6.0, 13.5, 2.5]).unwrap());
        if let Ok(v) = shelled(&b, [2.0, 3.0, 16.5], wall) {
            assert!(v < 7000.0, "{wall}: {v}, the hollow is lost");
        }
    }
}

/// A 16 x 16 x 12 block with one V notch 4 deep right through it, the top open, walls of 2. The
/// wall keeps a sharp corner behind the notch's tip, `2 / sin(a / 2)` long at the tip angle `a`:
/// 4 at 60 degrees, 11.5 at 20. A point of the top there is far from every face of the block and
/// still on the wall, which was taken for a closed top. By hand: the notch takes `16 tan(a / 2)`
/// off the block's 256 and the hollow is the 12 x 12 square less the notch moved out by the wall,
/// 10 high.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_block_with_a_sharp_notch_is_hollowed() {
    let (side, h, wall, deep) = (16.0, 12.0, 2.0, 4.0);
    for angle in [20.0_f64, 40.0, 60.0, 75.0, 90.0] {
        let half = 0.5 * angle.to_radians();
        let (slope, tip) = (half.tan(), deep + wall / half.sin());
        let out = (deep + 5.0) * slope;
        let notch = [[8.0 - out, -5.0], [8.0 + out, -5.0], [8.0, deep]];
        let block = make_box([0.0; 3], [side, side, h]).unwrap();
        let b = boolean(block, prism(&notch, -1.0, h + 2.0), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        // the moved notch over the hollow's near side, 14 deep at most: a triangle, its tip cut
        // off by the far side and its corners by the hollow's sides
        let wide = |y: f64| (2.0 * (tip - y).max(0.0) * slope).min(side - 2.0 * wall);
        let steps = 200_000;
        let dy = (side - 2.0 * wall) / f64::from(steps);
        let gone: f64 = (0..steps)
            .map(|i| wide(wall + (f64::from(i) + 0.5) * dy) * dy)
            .sum();
        let hollow = ((side - 2.0 * wall) * (side - 2.0 * wall) - gone) * (h - wall);
        let want = (side * side - deep * deep * slope) * h - hollow;
        if angle == 60.0 {
            assert!((want - 1728.995).abs() < 1e-3, "{want}");
        }
        let got = shelled(&b, [0.6, 15.4, h], wall);
        assert!(
            got.as_ref().is_ok_and(|v| (v - want).abs() < 1e-3),
            "{angle}: {got:?}, not {want}"
        );
    }
}

/// A 14.2 x 21.2 x 15.8 block with a leaning V notch that ends inside it, about 3 below the open
/// top. The hollow runs on over the notch's end, so the wall's corner behind the notch does not
/// reach the top there: with the insets cut where they cross again the whole block came back, and
/// has to be seen as closed for the shell to be made without the cuts. By hand (the block's
/// planes moved in by the wall, the notch's five moved out by it) 2431.98 of 4636.11 is left.
#[test]
fn a_block_with_a_leaning_notch_that_ends_under_the_top_is_hollowed() {
    let x = [0.997_093_744_872_770_4, 0.0, 0.076_184_407_430_882_5];
    let y = [
        -0.010_891_962_872_214_408,
        0.989_727_253_571_936,
        0.142_552_897_837_058_55,
    ];
    let up = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    let outline = [
        [3.573_975_785_273_600_3, 5.44],
        [-2.127_126_753_779_362_6, -5.0],
        [7.609_377_148_497_01, -5.0],
    ];
    let at = |i: usize| {
        let [u, v] = outline[i % 3];
        [0, 1, 2].map(|a| u * x[a] + v * y[a] - if a == 2 { 1.0 } else { 0.0 })
    };
    let sides = [0, 1, 2].map(|i| Curve::Line {
        start: at(i),
        end: at(i + 1),
    });
    let notch = extrude(&sides, up, 13.41, 0.0, DraftCorner::Curvature, true).unwrap();
    let block = make_box([0.0; 3], [14.2, 21.2, 15.8]).unwrap();
    let b = boolean(block, notch, BooleanOp::Subtract).unwrap().unwrap();
    assert!((b.volume(1e-10).unwrap() - 4_636.105_881).abs() < 1e-4);
    let got = shelled(&b, [0.3, 20.9, 15.8], 2.0).unwrap();
    assert!((got - 2431.98).abs() < 0.01, "{got}");
}

/// A block 20 high with two slots, given by their outlines, floors and heights, and its hollow for
/// the wall, the top open or the bottom.
#[allow(clippy::type_complexity)] // a row of the tests below
fn turned_slots(
    &(l, w, wall, ref slots, top): &(f64, f64, f64, [([[f64; 2]; 4], f64, f64); 2], bool),
) -> (Body, Body, [f64; 3]) {
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let outline = [[0.0, 0.0], [l, 0.0], [l, w], [0.0, w]];
    let mut body = prism(&outline, 0.0, 20.0);
    let from = if top { wall } else { 0.0 };
    let mut hollow = prism(&moved_in(&outline, wall), from, 20.0 - wall);
    for (slot, z, h) in slots {
        body = less(body, prism(slot, *z, *h));
        hollow = less(
            hollow,
            prism(&moved_in(slot, -wall), z - wall, h + 2.0 * wall),
        );
    }
    (
        body,
        hollow,
        [l / 2.0, w / 2.0, if top { 20.0 } else { 0.0 }],
    )
}

/// Blocks with two turned slots whose walls leave two pieces beside each other that both close up
/// in the hollow (2 mm walls, pieces of 0.15 to 2 mm): taking one of them out on its own joins
/// walls that do not meet, and the shell was refused. What is left is the block less its hollow,
/// the outline moved in by the wall less each slot moved out by it.
#[test]
fn two_short_walls_beside_each_other_are_hollowed() {
    let rows = [
        (
            (
                30.0,
                24.0,
                2.0,
                [
                    (
                        [
                            [36.485_281_374_238_57, 8.585_786_437_626_904],
                            [26.585_786_437_626_908, 18.485_281_374_238_57],
                            [19.514_718_625_761_432, 11.414_213_562_373_096],
                            [29.414_213_562_373_092, 1.514_718_625_761_43],
                        ],
                        8.0,
                        2.0,
                    ),
                    (
                        [
                            [37.178_971_916_400_32, 3.971_154_365_443_589_5],
                            [30.338_569_049_886_95, 22.765_006_781_161_76],
                            [22.821_028_083_599_68, 20.028_845_634_556_41],
                            [29.661_430_950_113_05, 1.234_993_218_838_24],
                        ],
                        8.0,
                        2.0,
                    ),
                ],
                true,
            ),
            5651.458,
        ),
        (
            (
                28.0,
                28.0,
                2.0,
                [
                    (
                        [[-10.0, 2.0], [10.0, 2.0], [10.0, 12.0], [-10.0, 12.0]],
                        6.0,
                        2.0,
                    ),
                    (
                        [
                            [25.1311, -1.048152],
                            [8.159862, 9.533771],
                            [2.8689, 1.048152],
                            [19.840138, -9.533771],
                        ],
                        6.0,
                        2.0,
                    ),
                ],
                true,
            ),
            5963.378,
        ),
    ];
    for (row, by_hand) in rows {
        let (body, hollow, at) = turned_slots(&row);
        let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap();
        assert!((want - by_hand).abs() < 1e-3, "{want}, not {by_hand}");
        let got = shelled(&body, at, row.2);
        assert!(
            got.as_ref().is_ok_and(|v| (v - want).abs() < 1e-7 * want),
            "{got:?}, not {want}"
        );
    }
}

/// The three turned slots of tangency-labs/solidcraft#38871 in a 30 x 24 x 20 block open at the
/// bottom. The first slot's side is 0.3 mm long before it runs into the lower slot, over that
/// slot's height, and goes on above it. Its inset closes up there, and the hollow ran on past the
/// lower slot's inset: 5660.8336 mm3 with a wall of 1.635 mm. What is left is the body less its
/// hollow, the block moved in by the wall less each slot moved out by it. The lower slot is tried
/// at the bottom, in the middle and at the top of the others' height, and turned upside down.
#[test]
fn a_wall_short_over_a_part_of_its_height_keeps_the_wall_beside_it() {
    let outline = [[0.0, 0.0], [30.0, 0.0], [30.0, 24.0], [0.0, 24.0]];
    let slots = [
        [[35.0, 2.0], [35.0, 22.0], [25.0, 22.0], [25.0, 2.0]],
        [
            [41.16025403784439, 11.330127018922195],
            [23.83974596215561, 21.330127018922195],
            [18.83974596215561, 12.669872981077805],
            [36.16025403784439, 2.6698729810778072],
        ],
        [
            [39.96450507425709, 6.0958562414130455],
            [27.28595722203611, 33.28508985251255],
            [20.03549492574291, 29.904143758586955],
            [32.7140427779639, 2.7149101474874513],
        ],
    ];
    let (h, wall) = (20.0, 2.0);
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    for (low, height) in [(9.0, 2.0), (9.5, 2.0), (10.0, 2.0)] {
        for flipped in [false, true] {
            let spans = [(9.0, 3.0), (9.0, 3.0), (low, height)];
            let up = |z: f64, tall: f64| if flipped { h - z - tall } else { z };
            let mut body = prism(&outline, 0.0, h);
            let mut hollow = prism(&moved_in(&outline, wall), up(0.0, h - wall), h - wall);
            for (slot, (z, tall)) in slots.iter().zip(spans) {
                body = less(body, prism(slot, up(z, tall), tall));
                let (z, tall) = (z - wall, tall + 2.0 * wall);
                hollow = less(hollow, prism(&moved_in(slot, -wall), up(z, tall), tall));
            }
            let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap();
            if low == 9.0 {
                assert!((want - 5661.2995).abs() < 1e-4, "{want}");
            }
            let open = [15.0, 12.0, if flipped { h } else { 0.0 }];
            let got = shelled(&body, open, wall).unwrap();
            assert!(
                (got - want).abs() < 1e-7 * want,
                "from {low}, flipped {flipped}: {got}, not {want}"
            );
        }
    }
}
