//! The end of a part-turn revolve moved again (tangency-labs/solidcraft#38089): its round wall only
//! gets shorter, and the move was refused.

use super::*;
use solidcraft_derive::json;

/// The volume below `top` of an arc's wall revolved by `turn` degrees, solid to the axis, the arc from
/// `(r0, 0)` through `(rm, -h / 2)` to `(r1, -h)`: half the turn times the integral of the radius squared.
fn below(arc: [f64; 4], turn: f64, top: f64) -> f64 {
    let [r0, rm, r1, h] = arc;
    // the circle through the three points: its centre's depth and radius from the two chords
    let (ax, ay, bx, by) = (rm - r0, h / 2.0, r1 - r0, h);
    let d = 2.0 * (ax * by - ay * bx);
    let (a, b) = (ax * ax + ay * ay, bx * bx + by * by);
    let (cx, cy) = ((by * a - ay * b) / d, (ax * b - bx * a) / d);
    let (radius2, side) = (cx * cx + cy * cy, (ax - cx).signum());
    let square = |depth: f64| {
        let r = r0 + cx + side * (radius2 - (depth - cy) * (depth - cy)).sqrt();
        r * r
    };
    // Simpson's rule
    let n = 2000;
    let step = (h - top) / f64::from(n);
    let sum: f64 = (0..=n).map(|i| square(top + step * f64::from(i)) * if i == 0 || i == n { 1.0 } else { 2.0 + 2.0 * f64::from(i % 2) }).sum();
    turn * std::f64::consts::PI / 360.0 * sum * step / 3.0
}

fn revolved(arc: [f64; 4], turn: f64) -> Session {
    let [r0, rm, r1, h] = arc;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [r0, 0], "through": [rm, -h / 2.0], "end": [r1, -h]}));
    for line in [[[r1, -h], [0.0, -h]], [[0.0, -h], [0.0, 0.0]], [[0.0, 0.0], [r0, 0.0]]] {
        run(&mut s, "sketch.line", json!({"points": line}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": format!("{turn} deg")}));
    s
}

/// Waisted and bulging walls, one, two and three moves in, with both commands, against the integral.
#[test]
fn the_end_of_a_part_turn_moves_in_again() {
    let parts: [([f64; 4], f64, &[f64]); 3] = [
        ([5.840_798_454, 5.030_323_744, 5.207_719_546, 9.703_130_528], 150.232, &[0.361_369, 0.203_067]),
        ([10.093_459_6, 9.944_111_271, 8.752_384_146, 12.876_024_164], 135.655, &[0.437_996, 0.022_075]),
        ([8.0, 6.5, 8.0, 10.0], 90.0, &[0.3, 0.2, 0.4]),
    ];
    for (arc, turn, moves) in parts {
        for command in ["solid.offset_face", "solid.transform_face"] {
            let mut s = revolved(arc, turn);
            let mut top = 0.0;
            for d in moves {
                let half = turn * std::f64::consts::PI / 360.0;
                let at = json!([3.0 * cad_geom::det::cos(half), 3.0 * cad_geom::det::sin(half), top]);
                let params =
                    if command == "solid.offset_face" { json!({"faces": [at], "distance": -d}) } else { json!({"face": at, "translate": [0, 0, d]}) };
                run(&mut s, command, params);
                top += d;
                let volume = volume(&mut s);
                let want = below(arc, turn, top);
                assert!((volume - want).abs() < 1e-7 * want, "{command} {turn} at {top}: {volume} against {want}");
            }
        }
    }
}

/// A bulging wall that leans over the moved end keeps its lip, in two moves as in one.
#[test]
fn two_moves_in_under_a_leaning_wall_are_one() {
    let turn = 150.39_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let made = |steps: &[f64]| {
        let mut s = revolved([18.1206, 21.6936, 19.0612, 5.6737], turn);
        let mut top = 0.0;
        for d in steps {
            let at = json!([5.0 * cad_geom::det::cos(half), 5.0 * cad_geom::det::sin(half), top]);
            run(&mut s, "solid.transform_face", json!({"face": at, "translate": [0, 0, d]}));
            top += d;
        }
        volume(&mut s)
    };
    let (one, two) = (made(&[0.7312]), made(&[0.4988, 0.2324]));
    assert!((one - 3035.2838).abs() < 1e-3, "{one}");
    assert!((two - one).abs() < 1e-7 * one, "{two} against {one}");
}

/// Moved out twice, the waisted wall outside and the bulging one inside (its circle's centre lies
/// past the axis) both go on round their arcs.
#[test]
fn a_second_move_out_beside_two_round_walls_stays_on_both() {
    let turn = 160.437_f64;
    let half = turn * std::f64::consts::PI / 360.0;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [14.871508854, 0], "through": [12.556460537, -3.656963712], "end": [13.033189891, -7.313927423]}),
    );
    run(&mut s, "sketch.line", json!({"points": [[13.033189891, -7.313927423], [6.326372549, -7.313927423]]}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [7.057904713, 0], "through": [6.919864985, -3.656963712], "end": [6.326372549, -7.313927423]}),
    );
    run(&mut s, "sketch.line", json!({"points": [[7.057904713, 0], [14.871508854, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": format!("{turn} deg")}));
    let at = |z: f64| json!([11.0 * cad_geom::det::cos(half), 11.0 * cad_geom::det::sin(half), z]);
    run(&mut s, "solid.transform_face", json!({"face": at(0.0), "translate": [0, 0, -0.376814]}));
    run(&mut s, "solid.transform_face", json!({"face": at(-0.376814), "translate": [0, 0, -0.11233]}));
    let top = -0.376814 - 0.11233;
    let want = below([14.871508854, 12.556460537, 13.033189891, 7.313927423], turn, top)
        - below([7.057904713, 6.919864985, 6.326372549, 7.313927423], turn, top);
    let volume = volume(&mut s);
    assert!((volume - want).abs() < 1e-7 * want, "{volume} against {want}");
}

/// Barrels whose ends move in twice at a quarter, a half and a full turn, and an arc so flat that its
/// radius can't be read off it, whose end moves out (#37284).
#[test]
fn a_barrels_end_moves_twice_and_a_flat_arcs_end_moves_out() {
    for (arc, moves) in [([10.0, 12.0, 10.0, 16.0], [0.6, 0.6]), ([30.0, 33.0, 30.0, 20.0], [0.002, 0.05]), ([10.0, 12.0, 10.0, 16.0], [1.0, -0.5])] {
        for turn in [90.0_f64, 180.0, 360.0] {
            let mut s = revolved(arc, turn);
            let mut top = 0.0;
            for d in moves {
                let half = turn * std::f64::consts::PI / 360.0;
                run(
                    &mut s,
                    "solid.offset_face",
                    json!({"faces": [[3.0 * cad_geom::det::cos(half), 3.0 * cad_geom::det::sin(half), top]], "distance": -d}),
                );
                top += d;
                let (volume, want) = (volume(&mut s), below(arc, turn, top));
                assert!((volume - want).abs() < 1e-7 * want, "{arc:?} {turn} at {top}: {volume} against {want}");
            }
        }
    }
    let mut s = revolved([7.427427797, 8.051525778, 8.675619425, 8.437870878], 360.0);
    run(&mut s, "solid.offset_face", json!({"faces": [[-4.085085288, 0, 0]], "distance": 0.338869}));
    let volume = volume(&mut s);
    assert!((volume - 1780.234445).abs() < 1e-3, "{volume}");
}

/// A wall that leans over the moved end by a little: the plane meets its circle twice, close together,
/// and the farther one would cut the lip off (2267.787, 4365.934 and 629.006). Two moves keep the lip,
/// as one move does, or the second is refused.
#[test]
fn a_second_move_never_cuts_a_small_lip_off() {
    let parts = [
        ([11.16, 15.879, 10.623, 7.681], 219.17_f64, [0.5346, 2.1384], 2959.276),
        ([18.78, 22.735, 18.612, 6.359], 242.42, [0.4402, 1.7608], 5220.967),
        ([15.186, 16.825, 15.288, 3.146], 126.89, [0.2152, 0.8608], 708.528),
    ];
    for (arc, turn, moves, want) in parts {
        let half = turn * std::f64::consts::PI / 360.0;
        let at = |z: f64| json!([3.0 * cad_geom::det::cos(half), 3.0 * cad_geom::det::sin(half), z]);
        let mut one = revolved(arc, turn);
        run(&mut one, "solid.transform_face", json!({"face": at(0.0), "translate": [0, 0, moves[0] + moves[1]]}));
        let kept = volume(&mut one);
        assert!((kept - want).abs() < 1e-2, "{turn}: {kept}");
        let mut two = revolved(arc, turn);
        run(&mut two, "solid.transform_face", json!({"face": at(0.0), "translate": [0, 0, moves[0]]}));
        match two.execute("solid.transform_face", &json!({"face": at(moves[0]), "translate": [0, 0, moves[1]]})) {
            Ok(_) => {
                let volume = volume(&mut two);
                assert!((volume - kept).abs() < 1e-7 * kept, "{turn}: {volume} against {kept}");
            }
            Err(e) => assert!(e.to_string().contains("one move in place of several"), "{e}"),
        }
    }
}

/// A waisted ring's end moved in and then a little farther out: its wall carried on round its arc
/// makes a body the final check refuses, so it runs on straight, as before #37284.
#[test]
fn an_end_moved_in_and_out_again_builds() {
    let (arc, turn, inner) = ([20.10067590179942, 19.571798382721923, 20.630689874928507, 4.750950352975526], 262.878_f64, 11.058118846127037);
    let [r0, rm, r1, h] = arc;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [r0, 0], "through": [rm, h / 2.0], "end": [r1, h]}));
    for line in [[[inner, 0.0], [inner, h]], [[r0, 0.0], [inner, 0.0]], [[r1, h], [inner, h]]] {
        run(&mut s, "sketch.line", json!({"points": line}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": format!("{turn} deg")}));
    let at = |z: f64| json!([-10.310792548007244, 11.679262800699822, z]);
    run(&mut s, "solid.offset_face", json!({"faces": [at(0.0)], "distance": -0.2331}));
    run(&mut s, "solid.transform_face", json!({"face": at(-0.2331), "translate": [0, 0, 0.2491]}));
    let volume = volume(&mut s);
    let top = 0.2331 - 0.2491;
    let want = below(arc, turn, top) - turn * std::f64::consts::PI / 360.0 * inner * inner * (h - top);
    assert!((volume - want).abs() < 1e-7 * want, "{volume} against {want}");
}

/// Long part turns whose end was moved in and is then tilted by 2 to 4 degrees: their round walls
/// go on round the axis for the move, and each end only as far as the other leaves room for (#38709).
/// The volume is the section's area moment under the tilted plane, integrated over the turn: of
/// each wall's arc from where it meets the plane down, and of the plane's line between the two.
#[test]
fn a_long_part_turns_end_moved_in_then_tilts() {
    // the walls' start, middle and end (radius at depth 0, h / 2 and h; a wall on the axis has none)
    // and h; the turn; the move in; the point of the face; the axis, origin and angle; the volume
    let parts = [
        (
            [21.508_478_862_957_695, 20.857_050_638_107_122, 22.287_868_280_139_37, 5.708_580_187_987_17],
            Some([11.835_829_864_941_886, 12.388_884_046_914_313, 11.727_590_288_161_762]),
            177.818,
            0.1562,
            [0.317_444_345_882_741_4, 16.669_131_957_682_655],
            [0.700_235_119_494_714_2, 0.713_912_303_736_406_7],
            [-0.995_938_828_401_430_6, 15.175_560_802_074_14],
            -3.919,
            2_729.060_145,
        ),
        (
            [17.339_167_371_352_133, 17.042_832_188_905_44, 19.034_037_062_499_45, 9.310_031_058_458_218],
            None,
            241.065,
            0.2495,
            [-4.404_382_807_142_824, 7.467_469_007_038_818],
            [-0.185_627_314_907_150_84, -0.982_620_221_632_122_5],
            [-8.131_088_499_326_736, 8.883_220_633_200_42],
            -2.096,
            5_640.530_473,
        ),
        (
            [14.191_750_432_884_632, 14.637_115_359_063_01, 15.632_346_856_147_414, 9.017_985_781_058_906],
            Some([4.447_852_434_359_113, 4.920_115_531_515_009, 5.030_159_337_220_525]),
            278.083,
            0.1632,
            [-7.038_170_269_836_746, 6.109_243_653_262_363],
            [-0.964_089_357_012_757, -0.265_578_070_809_185_55],
            [-7.680_725_958_935_68, 10.463_956_634_337_082],
            2.306,
            4_336.454_032,
        ),
    ];
    for ([r0, rm, r1, h], inner, turn, inset, at, axis, origin, angle, want) in parts {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [r0, 0], "through": [rm, h / 2.0], "end": [r1, h]}));
        let [i0, i1] = if let Some([i0, im, i1]) = inner {
            run(&mut s, "sketch.arc.three_point", json!({"start": [i0, 0], "through": [im, h / 2.0], "end": [i1, h]}));
            [i0, i1]
        } else {
            run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [0.0, h]]}));
            [0.0, 0.0]
        };
        for line in [[[r0, 0.0], [i0, 0.0]], [[r1, h], [i1, h]]] {
            run(&mut s, "sketch.line", json!({"points": line}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": format!("{turn} deg")}));
        run(&mut s, "solid.offset_face", json!({"faces": [[at[0], at[1], 0.0]], "distance": -inset}));
        run(
            &mut s,
            "solid.transform_face",
            json!({"face": [at[0], at[1], -inset], "translate": [0, 0, 0], "axis": [axis[0], axis[1], 0],
                "origin": [origin[0], origin[1], -inset], "angle": format!("{angle} deg")}),
        );
        let volume = volume(&mut s);
        assert!((volume - want).abs() < 1e-4, "{turn}: {volume} against {want}");
    }
}

/// `transform-face-long-part-turn-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`):
/// the first part of [`a_long_part_turns_end_moved_in_then_tilts`], which 0.70.0 made 3.2 mm³ too
/// small, with no message. Opened, it is shown as saved; the rebuild says it came out differently
/// and keeps the saved one, and Undo shows the right one.
#[test]
fn a_tilted_part_turn_0_70_0_made_too_small_is_right_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-long-part-turn-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 2_725.851_345).abs() < 1e-4, "shown as 0.70.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - 2_729.060_145).abs() < 1e-4, "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// tangency-labs/solidcraft#38779: a part turn between a spline's wall and an arc's, its end moved in
/// by 0.230427 and part way back by 0.022052, is the part of the one move of 0.208375 in. The way back
/// is over a stretch of both walls that was there before the first move.
#[test]
fn an_end_beside_a_spline_wall_moved_in_and_part_way_back_is_one_move() {
    let made = |moves: &[f64]| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(
            &mut s,
            "sketch.spline.fit_point",
            json!({"points": [[9.405_825_908, 0], [10.875_054_984, -2.545_628_392], [11.478_134_344, -5.091_256_785], [11.382_460_794, -7.636_885_177], [10.564_819_302, -10.182_513_57], [8.770_789_355, -12.728_141_962]]}),
        );
        run(&mut s, "sketch.line", json!({"points": [[8.770_789_355, -12.728_141_962], [4.618_442_296, -12.728_141_962]]}));
        run(
            &mut s,
            "sketch.arc.three_point",
            json!({"start": [3.909_544_222, 0], "through": [5.051_375_142, -6.364_070_981], "end": [4.618_442_296, -12.728_141_962]}),
        );
        run(&mut s, "sketch.line", json!({"points": [[3.909_544_222, 0], [9.405_825_908, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": "239.6700602735167 deg"}));
        let mut top = 12.728_141_962;
        for d in moves {
            let at = [-3.330_600_912, 5.807_321_122, top];
            run(&mut s, "solid.transform_face", json!({"face": at, "translate": [0, 0, d]}));
            top += d;
        }
        volume(&mut s)
    };
    let (two, one) = (made(&[-0.230_427, 0.022_052]), made(&[-0.208_375]));
    assert!((two - one).abs() < 1e-9 * one, "{two} against {one}");
}

/// The full turn of tangency-labs/solidcraft#41154: its wall is an arc only 0.00002 mm off straight
/// over its 6.1 mm, the arc of a circle of some 223 m whose centre lies past the axis.
const NEARLY_STRAIGHT: [f64; 4] = [18.760_948, 18.561_389_973_154_988, 18.361_79, 6.097_183];

/// Its volume with the end at the arc's start moved out by `down` and the other by `up`: the integral
/// of the radius squared from `down` before the arc's start to `up` past its end, the last stretch that
/// of the same arc read from its end ([`below`] of the arc turned round).
fn nearly_straight_moved_out(down: f64, up: f64) -> f64 {
    let [r0, rm, r1, h] = NEARLY_STRAIGHT;
    let turned_round = [r1, rm, r0, h];
    below(NEARLY_STRAIGHT, 360.0, -down) + below(turned_round, 360.0, -up) - below(turned_round, 360.0, 0.0)
}

/// tangency-labs/solidcraft#41154: both ends of the nearly straight wall move out, by 1.396138 and
/// 0.007336, with both commands, and the wall carries on round its arc (8158.673070 mm³; run on
/// straight, 0.00024 mm³ more). Read off the wall about the axis, the arc missed the wall's own ends
/// by 4e-8 mm and its circle 1.4 mm past them by 1.2e-7 mm, more than the 1e-7 mm a wall carried on is
/// held to: the wall was carried on only 0.7 mm, short of the moved end, and the move was refused.
#[test]
fn a_nearly_straight_walls_ends_move_out_round_its_arc() {
    let (down, up) = (1.396_138, 0.007_336);
    let want = nearly_straight_moved_out(down, up);
    for command in ["solid.offset_face", "solid.transform_face"] {
        let mut s = revolved(NEARLY_STRAIGHT, 360.0);
        for (z, d) in [(0.0, -down), (NEARLY_STRAIGHT[3], up)] {
            let at = json!([9.0, 0, z]);
            let params = if command == "solid.offset_face" {
                json!({"faces": [at], "distance": d.abs()})
            } else {
                json!({"face": at, "translate": [0, 0, d]})
            };
            run(&mut s, command, params);
        }
        let volume = volume(&mut s);
        assert!((volume - want).abs() < 1e-9 * want, "{command}: {volume} against {want}");
    }
}

/// `transform-face-nearly-straight-wall-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run
/// --save`): [`a_nearly_straight_walls_ends_move_out_round_its_arc`] with Transform Face, its wall run
/// on straight (0.00024 mm³ more). Opened, it is shown as saved; rebuilt, the first move is not refused
/// and the wall carries on round its arc.
#[test]
fn a_nearly_straight_wall_0_73_0_moved_out_rebuilds_round_its_arc() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-nearly-straight-wall-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 8_158.673_312_603) < 1e-9, "shown as 0.73.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{said}: {:?}", s.model.results);
    let want = nearly_straight_moved_out(1.396_138, 0.007_336);
    assert!(rel(volume(&mut s), want) < 1e-9, "{said}: the rebuild: {} against {want}", volume(&mut s));
}
