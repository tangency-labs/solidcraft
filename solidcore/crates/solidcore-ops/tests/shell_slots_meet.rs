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
fn moved_in(corners: &[[f64; 2]], d: f64) -> Vec<[f64; 2]> {
    moved_in_by(corners, |_| d)
}

/// The convex outline `corners`, counterclockwise, with side `i`, from corner `i` on, moved in
/// by `by(i)`.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn moved_in_by(corners: &[[f64; 2]], by: impl Fn(usize) -> f64) -> Vec<[f64; 2]> {
    let n = corners.len();
    // each side as its unit direction, and its height along the normal to the left of it
    let side = |i: usize| {
        let (a, b) = (corners[i % n], corners[(i + 1) % n]);
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let l = (x * x + y * y).sqrt();
        ([x / l, y / l], (x * a[1] - y * a[0]) / l + by(i % n))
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

/// Two slots turned 30 and 60 degrees on one floor at 8, 2 and 3 deep, in a 30 x 24 x 20 block
/// shelled 2 with the bottom open (solidcraft#38534). By hand: the block is 14400 less twice the
/// two outlines' union in it (150 + 80 - 26.166) and once the deeper one's 80 more, 13912.332.
/// The hollow is 26 x 20 (520) by 18, less each slot grown by the wall: from 6 to 12 the two
/// cover 198.243 + 91.331 - 58.868 of the 520, from 12 to 13 the deeper one 91.331, which leaves
/// 7884.433. So 6027.899 is left. A wall that runs on 1.18 past the corner of the grown slots was
/// taken out, which cut a triangle of 1.216 off them over 6 of height: 6020.602, without a word.
/// A shell may be refused, but never so.
#[test]
fn a_shell_of_two_turned_slots_keeps_the_corner_where_they_cross() {
    let shallow = [
        [-10.490_381_056_766_58, -5.830_127_018_922_193],
        [15.490_381_056_766_58, 9.169_872_981_077_805],
        [10.490_381_056_766_58, 17.830_127_018_922_195],
        [-15.490_381_056_766_58, 2.830_127_018_922_194_5],
    ];
    let deep = [
        [-1.535_898_384_862_246_5, 1.339_745_962_155_614],
        [8.464_101_615_137_755, 18.660_254_037_844_386],
        [1.535_898_384_862_246_5, 22.660_254_037_844_386],
        [-8.464_101_615_137_755, 5.339_745_962_155_614_5],
    ];
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let mut body = make_box([0.0; 3], [30.0, 24.0, 20.0]).unwrap();
    body = less(body, prism(&shallow, 8.0, 2.0));
    body = less(body, prism(&deep, 8.0, 3.0));
    assert!((body.volume(1e-10).unwrap() - 13_912.331_615).abs() < 1e-5);
    if let Ok(v) = shelled(&body, [15.0, 12.0, 0.0], 2.0) {
        assert!((v - 6_027.898_812).abs() < 1e-5, "{v}");
    }
}

/// `block` less each slot: an outline, the height it starts at and how tall it is.
fn slotted(block: [f64; 3], slots: &[([[f64; 2]; 4], f64, f64)]) -> Body {
    let mut body = make_box([0.0; 3], block).unwrap();
    for (outline, z, height) in slots {
        let tool = prism(outline, *z, *height);
        body = boolean(body, tool, BooleanOp::Subtract).unwrap().unwrap();
    }
    body
}

/// Four turned slots in a 30 x 24 x 20 block shelled 2.5 with the bottom open (solidcraft#38534).
/// By hand, with each slot its rectangle turned and moved: the block, 14400 less the union of the
/// outlines in every layer between the slots' floors and ceilings, is 11747.842. The hollow is
/// 25 x 19 (475) from 0 to 17.5, less in every layer the union there of the outlines grown by 2.5
/// all round, floors and ceilings too: from 0 to 7.959040 it is 475 - 237.755, to 11.627507
/// 475 - 435.343, to 14.959040 475 - 378.918, to 17.102299 475 - 272.199, then 475. That is
/// 2977.392, which leaves 8770.450.
#[test]
fn a_shell_of_four_turned_slots_is_still_made() {
    let slots = [
        (
            [
                [11.544_692_008_396, 7.755_640_708_756],
                [17.635_338_171_459, 13.846_284_881_428],
                [10.811_603_991_604, 20.670_021_291_244],
                [4.720_957_828_541, 14.579_377_118_572],
            ],
            10.459_04,
            2.0,
        ),
        (
            [
                [17.486_745_628_634, 32.165_479_173_096],
                [10.331_685_371_029, 5.462_387_243_598],
                [19.008_786_371_366, 3.137_368_826_904],
                [26.163_846_628_971, 29.840_460_756_402],
            ],
            10.459_04,
            4.143_259,
        ),
        (
            [
                [6.676_408_358_317, 23.204_964_192_269],
                [23.776_065_840_316, 6.105_301_793_018],
                [29.989_127_641_683, 12.318_361_807_731],
                [12.889_470_159_684, 29.418_024_206_982],
            ],
            -1.0,
            10.127_507,
        ),
        (
            [
                [14.826_909_302_741, 20.875_146_104_139],
                [4.706_273_212_949, 3.345_698_481_974],
                [12.451_478_697_259, -1.126_000_104_139],
                [22.572_114_787_051, 16.403_447_518_026],
            ],
            10.459_04,
            2.0,
        ),
    ];
    let body = slotted([30.0, 24.0, 20.0], &slots);
    assert!((body.volume(1e-10).unwrap() - 11_747.842_495).abs() < 1e-4);
    let top = [6.536_775_217_819, 8.975_165_350_146, 0.0];
    let v = shelled(&body, top, 2.5).unwrap();
    assert!((v - 8_770.450_497).abs() < 1e-4, "{v}");
}

/// Four turned slots in a 55.232891 x 27.394986 x 23.00562 block shelled 3 with the top open
/// (solidcraft#38534). By hand as above: the block, less the slots' union layer by layer, is
/// 31435.489. The hollow is the block moved in by 3 (49.232891 x 21.394986) from 3 up to the top,
/// less the slots grown by 3, 13147.003, which leaves 18288.486. The slot through the whole block
/// parts the hollow in two, 7748.890 and 5398.113, and both reach the open face. The larger was
/// left solid without a word. A shell may be refused, but never so.
#[test]
fn a_shell_that_loses_one_of_the_hollows_under_its_open_face_is_refused() {
    let slots = [
        (
            [
                [23.807_612_759_599, 20.363_962_352_38],
                [39.363_959_708_978, 4.807_610_929_551],
                [42.192_387_240_401, 7.636_037_647_62],
                [26.636_040_291_022, 23.192_389_070_449],
            ],
            -1.0,
            25.005_62,
        ),
        (
            [
                [27.919_872_851_483, 10.531_087_429_591],
                [31.419_874_330_758, 4.468_910_457_16],
                [40.080_127_148_517, 9.468_912_570_409],
                [36.580_125_669_242, 15.531_089_542_84],
            ],
            8.522_229,
            4.301_062,
        ),
        (
            [
                [18.901_920_984_799, 24.490_378_592_664],
                [33.901_927_324_546, -1.490_379_860_613],
                [39.098_079_015_201, 1.509_621_407_336],
                [24.098_072_675_454, 27.490_379_860_613],
            ],
            -1.0,
            6.808_202,
        ),
        (
            [
                [24.499_999_653_589, 21.000_001_905_256],
                [13.499_999_653_59, 20.999_998_094_744],
                [13.500_000_346_411, 18.999_998_094_744],
                [24.500_000_346_41, 19.000_001_905_256],
            ],
            8.522_229,
            15.483_391,
        ),
    ];
    let body = slotted([55.232_891, 27.394_986, 23.005_62], &slots);
    assert!((body.volume(1e-10).unwrap() - 31_435.489_356).abs() < 1e-4);
    let top = [41.493_248_921_5, 14.330_023_483_353, 23.005_62];
    if let Ok(v) = shelled(&body, top, 3.0) {
        assert!((v - 18_288.486_001).abs() < 1e-4, "{v}");
    }
}

/// Two slots on one floor at 9, 2 and 3 deep, that do not touch, in a 30 x 24 x 20 block shelled
/// 1.2 with no face open (solidcraft#38534). By hand: each slot has 60 of its outline in the
/// block, so the block is 14400 less 120 and 180, 14100. The hollow is 27.6 x 21.6 x 17.6 =
/// 10492.416, less each slot grown by 1.2: the straight one covers 8.4 x 10 = 84 of it from 7.8
/// to 12.2 (369.6), the slanted one 68.578735 from 7.8 to 13.2 (370.325), and the two do not
/// meet. That is 9752.491, which leaves 4347.509.
#[test]
fn a_closed_shell_of_two_slots_apart_is_still_made() {
    let straight = [[18.0, -10.0], [18.0, 10.0], [12.0, 10.0], [12.0, -10.0]];
    let slanted = [
        [6.791_958_365_377, 4.070_983_569_005],
        [-1.305_754_361_363, 22.358_330_249_02],
        [-6.791_958_365_377, 19.929_016_430_995],
        [1.305_754_361_363, 1.641_669_750_98],
    ];
    let slots = [(straight, 9.0, 2.0), (slanted, 9.0, 3.0)];
    let body = slotted([30.0, 24.0, 20.0], &slots);
    assert!((body.volume(1e-10).unwrap() - 14_100.0).abs() < 1e-6);
    let order = body.to_record().unwrap().1;
    shell(&body, &order, &[], -1.2).unwrap();
    let v = body.volume(1e-10).unwrap();
    assert!((v - 4_347.509_169).abs() < 1e-5, "{v}");
}

/// solidcraft#40813: 30 x 24 x 20 blocks with slots that cross, shelled with the bottom and one
/// side of a slot open. The narrow side beside the open one runs out in the wall it meets, and
/// its inset turns round only behind the inset of the block's outer side, where there is no
/// hollow: these were refused as "it closes to nothing between the faces beside it as they move".
/// What is left is the block less its hollow, the outline moved in by the wall less each slot
/// moved out by it, but for the open side. In the last two rows the turned piece reaches into the
/// hollow, and a shell built with it had a wall too thin: those may be refused, never so built.
#[test]
fn a_block_open_at_the_side_of_a_slot_keeps_its_walls() {
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    // the wall; the slots' outlines, floors and heights; the slot with the open side, that side,
    // and the volume by hand
    let rows = [
        (
            2.94,
            vec![
                (
                    [
                        [33.21676068280214, 4.097786521218753],
                        [23.98858411683594, 23.887675030617395],
                        [20.012017317197863, 22.03337147878125],
                        [29.240193883164057, 2.243482969382603],
                    ],
                    6.1,
                    2.71,
                ),
                (
                    [
                        [33.90625, -1.643019],
                        [33.90625, 24.165893],
                        [27.492726, 24.165893],
                        [27.492726, -1.643019],
                    ],
                    5.67,
                    3.38,
                ),
            ],
            0,
            1,
            Some(7_500.796_1),
        ),
        (
            2.59,
            vec![
                (
                    [[17.3, -2.51], [17.3, 24.89], [7.92, 24.89], [7.92, -2.51]],
                    10.41,
                    3.0,
                ),
                (
                    [[34.03, 5.5], [26.69, 21.79], [16.87, 17.37], [24.21, 1.08]],
                    5.48,
                    2.16,
                ),
            ],
            1,
            1,
            Some(8_630.504_6),
        ),
        (
            1.37,
            vec![
                (
                    [
                        [29.46, 23.2],
                        [15.91, 15.08],
                        [17.84, 11.86],
                        [31.39, 19.98],
                    ],
                    6.29,
                    1.84,
                ),
                (
                    [[27.14, 5.31], [27.14, 22.23], [22.32, 22.23], [22.32, 5.31]],
                    10.48,
                    2.55,
                ),
            ],
            0,
            0,
            Some(4_363.933_5),
        ),
        (
            1.88,
            vec![
                (
                    [[44.83, 10.28], [22.04, 10.28], [22.04, 4.85], [44.83, 4.85]],
                    5.06,
                    3.07,
                ),
                (
                    [
                        [38.08, 22.44],
                        [21.12, 22.44],
                        [21.12, 17.01],
                        [38.08, 17.01],
                    ],
                    7.5,
                    2.41,
                ),
                (
                    [[2.47, 26.62], [25.87, 16.33], [28.08, 21.35], [4.67, 31.63]],
                    10.92,
                    2.41,
                ),
            ],
            2,
            1,
            Some(5_579.233_7),
        ),
        (
            2.6,
            vec![
                (
                    [[15.51, 1.47], [15.51, 19.17], [6.51, 19.17], [6.51, 1.47]],
                    8.73,
                    2.62,
                ),
                (
                    [
                        [16.69, 21.61],
                        [39.27, 21.61],
                        [39.27, 25.55],
                        [16.69, 25.55],
                    ],
                    5.77,
                    3.44,
                ),
                (
                    [[5.77, 11.0], [29.48, 11.0], [29.48, 16.33], [5.77, 16.33]],
                    5.45,
                    2.67,
                ),
            ],
            1,
            0,
            None,
        ),
        (
            2.94,
            vec![
                (
                    [
                        [24.77, -2.97],
                        [24.77, 11.92],
                        [18.27, 11.92],
                        [18.27, -2.97],
                    ],
                    4.38,
                    1.85,
                ),
                (
                    [[8.37, 31.49], [8.37, 8.91], [12.82, 8.91], [12.82, 31.49]],
                    4.59,
                    3.61,
                ),
                (
                    [
                        [29.14, 27.77],
                        [29.14, -1.16],
                        [32.14, -1.16],
                        [32.14, 27.77],
                    ],
                    10.8,
                    2.39,
                ),
            ],
            2,
            0,
            None,
        ),
    ];
    // as it is, and turned by the angle of a 3-4-5 triangle about two axes and moved far off
    let far = [
        [0.6, 0.8, 0.0, 0.0],
        [-0.48, 0.36, 0.8, 0.0],
        [0.64, -0.48, 0.6, 0.0],
        [500.0, -350.0, 200.0, 1.0],
    ];
    let outline = [[0.0, 0.0], [30.0, 0.0], [30.0, 24.0], [0.0, 24.0]];
    for (wall, slots, open, side, by_hand) in rows {
        let mut body = prism(&outline, 0.0, 20.0);
        let mut hollow = prism(&moved_in(&outline, wall), 0.0, 20.0 - wall);
        for (i, (slot, z, h)) in slots.iter().enumerate() {
            body = less(body, prism(slot, *z, *h));
            let kept = |s: usize| if (i, s) == (open, side) { 0.0 } else { -wall };
            let grown = prism(&moved_in_by(slot, kept), z - wall, h + 2.0 * wall);
            hollow = less(hollow, grown);
        }
        let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap();
        let (slot, z, h) = &slots[open];
        let (a, b) = (slot[side], slot[(side + 1) % 4]);
        let order = body.to_record().unwrap().1;
        // a point of the open side: inside the block, and in no other slot
        let at = (1..60).find_map(|k| {
            let s = f64::from(k) / 60.0;
            let p = [
                a[0] + s * (b[0] - a[0]),
                a[1] + s * (b[1] - a[1]),
                z + 0.5 * h,
            ];
            body.face_at(&order, p, 1e-6).unwrap()
        });
        let faces = [
            at.expect("the slot's side"),
            body.face_at(&order, [0.3, 0.3, 0.0], 1e-3)
                .unwrap()
                .expect("the bottom"),
        ];
        for moved in [false, true] {
            let (part, order) = body.copy_with_order(&order).unwrap();
            if moved {
                part.transform(&far).unwrap();
            }
            let got = shell(&part, &order, &faces, -wall).map(|()| part.volume(1e-10).unwrap());
            let right = got.as_ref().is_ok_and(|v| (v - want).abs() < 1e-7 * want);
            if let Some(by_hand) = by_hand {
                assert!((want - by_hand).abs() < 1e-3, "{want}, not {by_hand}");
                assert!(right, "{wall}, moved {moved}: {got:?}, not {want}");
            } else {
                assert!(right || got.is_err(), "{wall}: {got:?}, not {want}");
            }
        }
    }
}

/// A 60 x 40 x 24 block with a pocket 20 x 20 from the top down to 14, and in it a square pocket
/// 10 x 10, turned by an eighth, whose corner stands 0.2 short of the first pocket's side and
/// whose floor is `step` lower, shelled 1 with the bottom open. Moved out by the wall, the corner
/// passes that side by h = sqrt 2 - 1.2, so the side cuts it off, down to the lower pocket's
/// floor. The side was carried on by one wall only, and a step longer than that was refused.
/// The body is 57600 - 4000 - 100 step, the hollow 58 x 38 x 23 - 22 x 22 x 10 less the lower
/// pocket's, step x (12 x 12 - h h). As it is, turned and small, and turned, large and far away.
#[test]
#[allow(clippy::disallowed_methods)] // the volumes by hand, not ops geometry
fn a_deeper_pockets_corner_that_passes_the_wall_beside_it_is_cut_off_to_its_floor() {
    let half = 50.0_f64.sqrt();
    let x = 29.8 - half;
    let block = [[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]];
    let pocket = [[10.0, 10.0], [30.0, 10.0], [30.0, 30.0], [10.0, 30.0]];
    let deeper = [
        [x - half, 20.0],
        [x, 20.0 - half],
        [x + half, 20.0],
        [x, 20.0 + half],
    ];
    let h = 2.0_f64.sqrt() - 1.2;
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let mut failed = Vec::new();
    // the turn as a cosine and a sine, the size and the place
    for ([c, s], size, far) in [
        ([1.0, 0.0], 1.0, 0.0),
        ([0.6, 0.8], 0.05, 0.0),
        ([-0.28, 0.96], 40.0, 5000.0),
    ] {
        let place = |[x, y]: [f64; 2]| [far + size * (c * x - s * y), size * (s * x + c * y) - far];
        for step in [0.5, 2.0, 4.0, 8.0] {
            let mut body = prism(&block.map(place), 0.0, 24.0 * size);
            body = less(body, prism(&pocket.map(place), 14.0 * size, 10.0 * size));
            let floor = 14.0 - step;
            body = less(
                body,
                prism(&deeper.map(place), floor * size, (24.0 - floor) * size),
            );
            let hollow = 58.0 * 38.0 * 23.0 - 22.0 * 22.0 * 10.0 - step * (144.0 - h * h);
            let want = (57_600.0 - 4000.0 - 100.0 * step - hollow) * size * size * size;
            let [u, v] = place([5.0, 5.0]);
            let got = shelled(&body, [u, v, 0.0], size);
            if !got.as_ref().is_ok_and(|v| (v - want).abs() < 1e-7 * want) {
                failed.push(format!("size {size}, step {step}: {got:?}, not {want}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Two pockets whose outlines cross twice near a corner of the higher one: in the inset one side
/// of its floor turns round there, and a corner of the deeper pocket passes the wall at the other
/// end. Were the wall carried on to the deeper floor alone, the shell would come out 13.8 too
/// small, 0.63 of the wall thick beside the higher pocket's corner. So the shell is refused, or
/// what is left is the body less its hollow (but for the deeper pocket's corner, cut off with the
/// wall whole, 0.5).
#[test]
fn two_pockets_whose_corners_pass_each_other_get_no_thin_wall() {
    let wall = 1.9;
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let block = [[0.0, 0.0], [140.0, 0.0], [140.0, 90.0], [0.0, 90.0]];
    let higher = [
        [56.664, 53.479],
        [89.323, 54.207],
        [89.077, 65.263],
        [56.417, 64.535],
    ];
    let deeper = [
        [76.368, 25.757],
        [88.327, 53.658],
        [63.632, 64.243],
        [51.673, 36.342],
    ];
    let mut body = prism(&block, 0.0, 24.0);
    let mut hollow = prism(&moved_in(&block, wall), 0.0, 24.0 - wall);
    for (pocket, floor) in [(higher, 18.2), (deeper, 11.3)] {
        body = less(body, prism(&pocket, floor, 24.0 - floor));
        let grown = moved_in(&pocket, -wall);
        hollow = less(hollow, prism(&grown, floor - wall, 24.0 - floor + wall));
    }
    let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap();
    if let Ok(got) = shelled(&body, [2.0, 2.0, 0.0], wall) {
        assert!((got - want).abs() < 1.0, "{got}, not {want}");
    }
}
