//! Shelled blocks with slots that overlap (tangency-labs/solidcraft#37129): the inset of a
//! slot's floor or wall crosses an outer wall's inset beside the edge the two share too, and the
//! hollow behind that crossing is made as well. Every volume is by hand: the bodies are boxes
//! less boxes, whose sharp inset is the box moved in by the wall, less each cut moved out by it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::split::{split_faces, Tool};
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, shell, Body, BooleanOp, CheckLevel};
use solidcore_record::brep::Surface;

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

/// solidcraft#40070: a 35.4 x 25.7 x 20.4 block with two turned slots that cross, both from 4.3 up,
/// one to 9.7 and one to 12, shelled with the bottom open, the top open, and closed.
///
/// The taller slot's corner lies 0.164 inside the lower slot's side. Moved out by a wall of more
/// than 0.45 it reaches past that side's own move, and the lower slot's moved roof ends in a small
/// triangle there with the hollow under it. Closed, the block was hollowed; with a face open the
/// triangle was dropped, and the block stayed solid without a word (17377.833 at a wall of 1).
///
/// By hand: the hollow is the inset block less each slot moved out by the wall, from its floor to
/// its roof, the two counted once where they overlap; under the lower slot's moved roof the corner
/// past its side (`tri`) is hollow. The outlines are convex, so the areas are those of polygons cut
/// by half planes. An open face takes the wall's slab under it as well.
#[test]
fn a_block_with_a_slot_whose_corner_reaches_past_a_lower_slot_is_hollowed_with_a_face_open() {
    let block = [[0.0, 0.0], [35.4, 0.0], [35.4, 25.7], [0.0, 25.7]];
    let low = [
        [29.722_246_677_424_778, 3.732_222_771_948_507_5],
        [38.988_718_497_918_27, 9.082_222_771_948_505],
        [30.088_718_497_918_276, 24.497_474_959_311_51],
        [20.822_246_677_424_783, 19.147_474_959_311_516],
    ];
    let tall = [
        [32.631_354_250_918_58, 5.600_609_494_795_618],
        [38.681_354_250_918_574, 16.079_516_880_587_327],
        [31.493_343_399_507_733, 20.229_516_880_587_326],
        [25.443_343_399_507_736, 9.750_609_494_795_617],
    ];
    let (height, floor, low_top, tall_top) = (20.4, 4.3, 9.7, 12.0);
    // the part of `corners` in every one of the outlines `by`
    let within = |corners: &[[f64; 2]], by: &[&[[f64; 2]]]| {
        let mut kept = corners.to_vec();
        for outline in by {
            for i in 0..outline.len() {
                kept = left_of(&kept, outline[i], outline[(i + 1) % outline.len()]);
            }
        }
        area(&kept)
    };
    let filled = |outline: &[[f64; 2]], low: &[[f64; 2]], tall: &[[f64; 2]], d: f64| {
        let both = within(outline, &[low, tall]);
        (within(outline, &[low]) - both) * (low_top - floor + 2.0 * d)
            + within(outline, &[tall]) * (tall_top - floor + 2.0 * d)
    };
    let body = area(&block) * height - filled(&block, &low, &tall, 0.0);
    for wall in [0.3, 0.6, 1.0, 1.5] {
        let inside = moved_in(&block, wall);
        let (wide, taller) = (moved_in(&low, -wall), moved_in(&tall, -wall));
        // the taller slot's corner past the lower one's first side
        let past = left_of(&taller, wide[1], wide[0]);
        let tri = within(&past, &[&inside]);
        let closed = area(&inside) * (height - 2.0 * wall) - filled(&inside, &wide, &taller, wall)
            + tri * (low_top - floor + 2.0 * wall);
        for (name, at) in [
            ("bottom", Some(0.0)),
            ("top", Some(height)),
            ("closed", None),
        ] {
            // (closed, a wall of 1.5 is refused: an edge of its inset closes to nothing)
            if at.is_none() && wall > 1.0 {
                continue;
            }
            let mut b = prism(&block, 0.0, height);
            for (slot, top) in [(&low, low_top), (&tall, tall_top)] {
                let tool = prism(slot, floor, top - floor);
                b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
            }
            assert!((b.volume(1e-10).unwrap() - body).abs() < 1e-7);
            let order = b.to_record().unwrap().1;
            let open: Vec<usize> = at
                .map(|z| b.face_at(&order, [1.0, 1.0, z], 1e-3).unwrap().expect(name))
                .into_iter()
                .collect();
            shell(&b, &order, &open, -wall).unwrap_or_else(|e| panic!("{name}, {wall}: {e}"));
            let slab = area(&inside) * wall * f64::from(u8::from(at.is_some()));
            let (got, want) = (b.volume(1e-10).unwrap(), body - closed - slab);
            assert!(
                (got - want).abs() < 1e-6,
                "{name}, {wall}: {got} for {want}"
            );
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{name}, {wall}: {}", report.text);
        }
    }
}

/// solidcraft#40070: a 26 x 27 x 15.6 block with three turned slots, shelled 3 with the bottom open.
/// The slots part the hollow into two pockets over that one face. The larger came out and the other,
/// about 8 mm2 across beside them, stayed solid without a word: 7829.6 was left. Both are hollow, or
/// the shell is refused. A right one leaves 7728 to 7732, by whether the slots are moved out by the
/// wall one by one or together, which differs where a corner of one lies in another; the lost pocket
/// is about 100.
#[allow(clippy::disallowed_methods)] // the slots' corners, not ops geometry
#[test]
fn a_block_whose_open_bottom_has_two_pockets_keeps_both_or_is_refused() {
    // half the length and the width, the angle, the middle, the floor and the height of each
    let slots = [
        ([5.95, 1.25], 45.6_f64, [13.3, 17.9], -1.0, 9.7),
        ([10.35, 1.55], 289.3, [20.2, 10.9], -1.0, 17.6),
        ([7.3, 4.8], 79.7, [11.5, 10.4], 7.5, 5.7),
    ];
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let mut body = make_box([0.0; 3], [26.0, 27.0, 15.6]).unwrap();
    for ([a, b], angle, [x, y], z, h) in slots {
        let (sin, cos) = angle.to_radians().sin_cos();
        let corner = |u: f64, v: f64| [x + u * cos - v * sin, y + u * sin + v * cos];
        let slot = [corner(-a, -b), corner(a, -b), corner(a, b), corner(-a, b)];
        body = less(body, prism(&slot, z, h));
    }
    let order = body.to_record().unwrap().1;
    let bottom = body.face_at(&order, [6.790_527, 6.789_551, 0.0], 1e-3);
    let bottom = bottom.unwrap().expect("the bottom");
    if shell(&body, &order, &[bottom], -3.0).is_ok() {
        let got = body.volume(1e-10).unwrap();
        assert!((7727.9..7732.0).contains(&got), "{got}");
    }
}

/// solidcraft#40813: a 30 x 24 x 20 block with three turned slots, shelled 2 with the bottom, the
/// front and one long side of the second slot open. A corner of the first slot reaches 0.1 past the
/// end of that side, and the wall beside it was left 1.045 thick, without a word: 4680.354 was left.
/// It is right or refused.
///
/// The hollow is the block moved in by the wall but at its two open faces, less each slot moved out
/// by it, the second not over its open side.
#[test]
fn a_corner_beside_the_end_of_an_open_slot_side_keeps_its_wall_or_is_refused() {
    let first = [
        [24.599467, 2.066463],
        [34.475789, 2.066463],
        [34.475789, 21.610285],
        [24.599467, 21.610285],
    ];
    // its last side is the open one
    let second = [
        [18.927_277_511_596_34, 12.557_498_483_860_634],
        [35.291_862_568_773_67, 2.942_290_742_079_262],
        [40.666_548_488_403_66, 12.089_727_516_139_368],
        [24.301_963_431_226_33, 21.704_935_257_920_738],
    ];
    let third = [
        [19.008_925_587_040_807, 28.514_532_520_202_845],
        [33.369_146_678_627_5, 2.174_751_765_596_166_6],
        [39.768_396_412_959_19, 5.663_567_479_797_155],
        [25.408_175_321_372_497, 32.003_348_234_403_83],
    ];
    let slots = [(first, 9.0, 3.0), (second, 9.0, 3.0), (third, 10.0, 1.0)];
    let wall = 2.0;
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let mut body = make_box([0.0; 3], [30.0, 24.0, 20.0]).unwrap();
    let mut hollow = make_box([wall, 0.0, 0.0], [26.0, 22.0, 18.0]).unwrap();
    for (i, (slot, z, height)) in slots.into_iter().enumerate() {
        body = less(body, prism(&slot, z, height));
        let mut wide = moved_in(&slot, -wall);
        if i == 1 {
            wide = left_of(&wide, slot[3], slot[0]);
        }
        hollow = less(hollow, prism(&wide, z - wall, height + 2.0 * wall));
    }
    let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap();
    assert!((4686.0..4687.0).contains(&want), "{want}");
    let order = body.to_record().unwrap().1;
    let open = [
        [22.005_284_1, 17.796_106_1, 11.189_7],
        [2.0, 2.0, 0.0],
        [2.0, 0.0, 2.0],
    ]
    .map(|at| {
        body.face_at(&order, at, 1e-3)
            .unwrap()
            .expect("an open face")
    });
    if shell(&body, &order, &open, -wall).is_ok() {
        let got = body.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-6 * want, "{got}, not {want}");
    }
}

/// The part of the convex outline `corners` to the left of the line from `a` to `b`.
fn left_of(corners: &[[f64; 2]], a: [f64; 2], b: [f64; 2]) -> Vec<[f64; 2]> {
    let side = |p: [f64; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let mut kept = Vec::new();
    for (i, &p) in corners.iter().enumerate() {
        let q = corners[(i + 1) % corners.len()];
        let (at_p, at_q) = (side(p), side(q));
        if at_p >= 0.0 {
            kept.push(p);
        }
        if (at_p > 0.0 && at_q < 0.0) || (at_p < 0.0 && at_q > 0.0) {
            let t = at_p / (at_p - at_q);
            kept.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
        }
    }
    kept
}

/// The area inside the outline `corners`.
fn area(corners: &[[f64; 2]]) -> f64 {
    let n = corners.len();
    let twice: f64 = (0..n)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % n]);
            a[0] * b[1] - a[1] * b[0]
        })
        .sum();
    twice.abs() / 2.0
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

/// A 30 x 24 x 20 block with three turned slots of tangency-labs/solidcraft#38871 and what is left
/// of it with walls of 2 mm, its hollow running `past` that far out of the block at the left, front,
/// right, back and bottom where a face is open there.
fn three_slots(slots: &[([[f64; 2]; 4], f64, f64); 3], past: [f64; 5]) -> (Body, Body) {
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let wall = 2.0;
    let [left, front, right, back, bottom] = past;
    let mut body = make_box([0.0; 3], [30.0, 24.0, 20.0]).unwrap();
    let (low, high) = (
        [wall - left, wall - front, wall - bottom],
        [28.0 + right, 22.0 + back, 18.0],
    );
    let size = [high[0] - low[0], high[1] - low[1], high[2] - low[2]];
    let mut hollow = make_box(low, size).unwrap();
    for (slot, z, h) in slots {
        body = less(body, prism(slot, *z, *h));
        let moved = prism(&moved_in(slot, -wall), z - wall, h + 2.0 * wall);
        hollow = less(hollow, moved);
    }
    // what the open sides let run out of the block is none of its hollow
    let block = make_box([0.0; 3], [30.0, 24.0, 20.0]).unwrap();
    let hollow = boolean(hollow, block, BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    (body, hollow)
}

/// Two and three open faces that share an edge: the rim has an edge along the one they share, as
/// long as the wall is thick and beginning on a wall. That is no edge of the hollow, and the wall
/// is not too thin there. The bottom and the right side of the first block came out right and were
/// then refused; what is left is the block less its hollow, which runs out through the open faces.
#[test]
fn open_faces_that_meet_leave_no_thin_wall_at_the_edge_they_share() {
    let slots = [
        (
            [
                [26.262_543, 1.783_224],
                [35.492_117, 1.783_224],
                [35.492_117, 21.898_998],
                [26.262_543, 21.898_998],
            ],
            9.0,
            3.0,
        ),
        (
            [
                [17.252_517_928_357_15, 12.893_362_451_523_97],
                [35.870_067_261_590_76, 2.466_012_811_406_576_7],
                [40.834_574_071_642_85, 11.329_909_548_476_03],
                [22.217_024_738_409_23, 21.757_259_188_593_423],
            ],
            9.0,
            3.0,
        ),
        (
            [
                [40.941_330_662_250_294, 5.225_945_669_352_947],
                [28.543_236_049_303_28, 32.544_204_215_029_21],
                [21.010_439_337_749_71, 29.125_526_330_647_055],
                [33.408_533_950_696_72, 1.807_267_784_970_789_2],
            ],
            9.0,
            2.0,
        ),
    ];
    let mut failed = Vec::new();
    let bottom = [2.0, 2.0, 0.0];
    for (name, past, open) in [
        (
            "bottom and right",
            [0.0, 0.0, 5.0, 0.0, 5.0],
            vec![bottom, [30.0, 1.2, 1.2]],
        ),
        (
            "bottom and front",
            [0.0, 5.0, 0.0, 0.0, 5.0],
            vec![bottom, [2.0, 0.0, 2.0]],
        ),
        (
            "bottom, front and left",
            [5.0, 5.0, 0.0, 0.0, 5.0],
            vec![bottom, [2.0, 0.0, 2.0], [0.0, 2.0, 2.0]],
        ),
    ] {
        let (body, hollow) = three_slots(&slots, past);
        let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap();
        let order = body.to_record().unwrap().1;
        let faces: Vec<usize> = open
            .iter()
            .map(|at| {
                body.face_at(&order, *at, 1e-3)
                    .unwrap()
                    .expect("a face there")
            })
            .collect();
        let got = shell(&body, &order, &faces, -2.0).map(|()| body.volume(1e-10).unwrap());
        if !got.as_ref().is_ok_and(|v| (v - want).abs() < 1e-7 * want) {
            failed.push(format!("{name}: {got:?}, not {want}"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The bottom split at y = 5.28 and only its larger part open. The wall is cut square at the split,
/// so the hollow behind the open part begins right beside the closed one: the hollow is that of the
/// closed bottom and, below it, 26 x 16.72 x 2 = 869.44 more. It came out right and was then
/// refused.
#[test]
fn a_wall_cut_square_at_a_split_is_not_too_thin_there() {
    let slots = [
        (
            [
                [24.708_291, 2.212_681],
                [34.011_679, 2.212_681],
                [34.011_679, 21.920_957],
                [24.708_291, 21.920_957],
            ],
            12.39,
            8.61,
        ),
        (
            [
                [19.162_343_089_652_335, 12.822_272_185_609_851],
                [37.185_354_946_075_04, 3.787_900_692_527_299],
                [41.881_374_910_347_66, 13.156_169_814_390_15],
                [23.858_363_053_924_965, 22.190_541_307_472_703],
            ],
            12.39,
            8.61,
        ),
        (
            [
                [41.073_018_492_805_005, 5.289_906_371_462_365],
                [27.928_608_537_395_224, 32.257_006_455_159_24],
                [20.732_743_507_194_993, 28.749_569_628_537_635],
                [33.877_153_462_604_78, 1.782_469_544_840_758_4],
            ],
            14.66,
            6.34,
        ),
    ];
    let (body, hollow) = three_slots(&slots, [0.0; 5]);
    let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap() - 869.44;
    assert!((want - 5223.5882).abs() < 1e-3, "{want}");
    let order = body.to_record().unwrap().1;
    let bottom = body.face_at(&order, [3.0, 3.0, 0.0], 1e-3).unwrap();
    let cut = Tool {
        surface: Surface::Plane {
            origin: [0.0, 5.28, 0.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[-10.0, 40.0], [-10.0, 10.0]],
    };
    let (split, _) = split_faces(&body, &order, &[bottom.unwrap()], &[cut])
        .unwrap()
        .expect("the bottom is split");
    let got = shelled(&split, [3.0, 23.0, 0.0], 2.0);
    assert!(
        got.as_ref().is_ok_and(|v| (v - want).abs() < 1e-7 * want),
        "{got:?}, not {want}"
    );
}

/// A slot's own floor or ceiling open (tangency-labs/solidcraft#38871): the hollow under the floor
/// runs on under the slots' sides up to the floor's plane, right up to their feet. The first row
/// has three turned slots on one floor, open, and a wall of 2 mm; the second the ceiling of one of
/// two slots, the bottom open as well, and 1.55 mm. Both came out right and were then refused, the
/// wall too thin at such a foot. In the third the open ceiling is 1 mm over its slot's floor, less
/// than the wall of 2 mm: only the slot is between that floor and the hollow. In the fourth three
/// slots share an open floor, one of them lower than the 2.816 mm wall, and the hollow's edge at
/// its foot is that near to the edge its ceiling shares with the slot's own side. What is left is
/// the 30 x 24 x 20 block less its slots and less its hollow: the block moved in by the wall, less
/// each slot moved out by it but at its open face.
#[test]
fn an_open_slot_floor_or_ceiling_leaves_no_thin_wall_at_the_foot_of_its_sides() {
    /// A slot's outline, floor and height, and whether its floor and its ceiling are open.
    type Slot = ([[f64; 2]; 4], f64, f64, bool, bool);
    /// The slots, the wall, a point on each open face, and the volume left, by hand.
    type Row<'a> = (&'a [Slot], f64, Vec<[f64; 3]>, f64);
    let three: &[Slot] = &[
        (
            [
                [25.826_609_486, 2.697_316_318],
                [34.945_573_291, 2.368_117_076],
                [35.615_554_514, 20.926_891_682],
                [26.496_590_709, 21.256_090_924],
            ],
            9.0,
            3.0,
            true,
            false,
        ),
        (
            [
                [18.867_900_175, 12.692_284_429],
                [36.574_001_873, 4.289_361_178],
                [40.423_899_825, 12.401_619_571],
                [22.717_798_127, 20.804_542_822],
            ],
            9.0,
            3.0,
            true,
            false,
        ),
        (
            [
                [40.118_773_162, 5.370_528_509],
                [28.935_564_872, 33.208_198_173],
                [20.992_896_838, 30.017_395_491],
                [32.176_105_128, 2.179_725_827],
            ],
            9.0,
            2.0,
            true,
            false,
        ),
    ];
    let two: &[Slot] = &[
        (
            [
                [27.794_708_116, 4.529_667_359],
                [32.509_303_56, 22.124_777_094],
                [27.586_595_884, 23.443_812_641],
                [22.872_000_44, 5.848_702_906],
            ],
            9.58,
            2.58,
            false,
            true,
        ),
        (
            [
                [32.369_899_77, 17.433_380_93],
                [21.622_894_93, 28.180_385_77],
                [13.434_362_23, 19.991_853_07],
                [24.181_367_07, 9.244_848_23],
            ],
            10.55,
            3.03,
            false,
            false,
        ),
    ];
    let low: &[Slot] = &[
        (
            [
                [24.598_408_870, 1.671_868_253],
                [35.037_701_899, 2.369_236_745],
                [33.821_629_130, 20.573_299_747],
                [23.382_336_101, 19.875_931_255],
            ],
            9.0,
            3.0,
            false,
            false,
        ),
        (
            [
                [17.208_678_446, 12.388_486_944],
                [37.025_298_711, 3.175_358_058],
                [41.177_423_554, 12.106_209_057],
                [21.360_803_289, 21.319_337_942],
            ],
            9.0,
            3.0,
            false,
            false,
        ),
        (
            [
                [39.417_297_834, 5.371_695_043],
                [27.823_408_396, 33.040_842_621],
                [19.863_926_166, 29.705_670_957],
                [31.457_815_604, 2.036_523_379],
            ],
            10.0,
            1.0,
            false,
            true,
        ),
    ];
    let edge: &[Slot] = &[
        (
            [
                [25.321_874_000, 3.557_673_000],
                [34.619_676_000, 3.557_673_000],
                [34.619_676_000, 22.150_357_000],
                [25.321_874_000, 22.150_357_000],
            ],
            9.0,
            3.0,
            true,
            false,
        ),
        (
            [
                [18.323_468_063, 11.472_866_246],
                [36.061_989_403, 3.004_948_319],
                [40.373_229_937, 12.036_097_754],
                [22.634_708_597, 20.504_015_681],
            ],
            9.0,
            3.0,
            true,
            false,
        ),
        (
            [
                [40.135_170_010, 6.331_342_663],
                [26.883_006_078, 33.245_653_932],
                [19.736_579_990, 29.726_871_337],
                [32.988_743_922, 2.812_560_068],
            ],
            9.0,
            2.0,
            true,
            false,
        ),
    ];
    let bottom = [2.0, 2.0, 0.0];
    let rows: [Row; 4] = [
        (
            three,
            2.0,
            vec![[29.003_667_7, 16.982_446_7, 9.0]],
            6_413.856_609_7,
        ),
        (
            two,
            1.55,
            vec![[25.653_577_1, 6.803_876_1, 12.16], bottom],
            4_662.931_197_4,
        ),
        (
            low,
            2.0,
            vec![[27.365_943_3, 20.856_651_9, 11.0], bottom],
            5_822.353_061_5,
        ),
        (
            edge,
            2.816,
            vec![[27.872_632_3, 16.946_291, 9.0]],
            8_442.184_664_3,
        ),
    ];
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    for (slots, wall, open, by_hand) in rows {
        let mut body = make_box([0.0; 3], [30.0, 24.0, 20.0]).unwrap();
        // from the bottom of the block where that is open
        let from = if open.contains(&bottom) { 0.0 } else { wall };
        let size = [30.0 - 2.0 * wall, 24.0 - 2.0 * wall, 20.0 - wall - from];
        let mut hollow = make_box([wall, wall, from], size).unwrap();
        for &(ref slot, z, h, floor, ceiling) in slots {
            body = less(body, prism(slot, z, h));
            let below = if floor { 0.0 } else { wall };
            let above = if ceiling { 0.0 } else { wall };
            let moved = prism(&moved_in(slot, -wall), z - below, h + below + above);
            hollow = less(hollow, moved);
        }
        let want = body.volume(1e-10).unwrap() - hollow.volume(1e-10).unwrap();
        assert!((want - by_hand).abs() < 1e-4, "{want}, not {by_hand}");
        let order = body.to_record().unwrap().1;
        let faces: Vec<usize> = open
            .iter()
            .map(|at| {
                body.face_at(&order, *at, 1e-3)
                    .unwrap()
                    .expect("a face there")
            })
            .collect();
        let got = shell(&body, &order, &faces, -wall).map(|()| body.volume(1e-10).unwrap());
        assert!(
            got.as_ref().is_ok_and(|v| (v - want).abs() < 1e-7 * want),
            "{got:?}, not {want}"
        );
    }
}
