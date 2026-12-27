use super::*;

/// The volume and face count of the design's one body.
fn measured(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap())
}

/// The design of `graze-ball-wedge-<operation>-0.69.0.sc`: the wedge with the section (10, 0),
/// (50, 0), (50, -20), (0, -20) in x and z, 0 <= y <= 100, and a ball of radius 10 about
/// (0, 50, 0), combined. The ball touches the wedge's top face z = 0 only at (10, 50, 0), on its
/// side x = 10, from outside, and the wedge's slanted face cuts into the ball there.
fn wedge_touched_by_a_ball(s: &mut Session, operation: &str) {
    run(s, "sketch.create", json!({"plane": "XZ"}));
    let corners = [[10, 0], [50, 0], [50, -20], [0, -20]];
    for (i, from) in corners.iter().enumerate() {
        run(s, "sketch.line", json!({"points": [from, corners[(i + 1) % 4]]}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 100, "body_name": "B"}));
    run(s, "solid.sphere", json!({"radius": 10, "center": [0, 50, 0], "body_name": "S"}));
    run(s, "solid.combine", json!({"target": "B", "tools": ["S"], "operation": operation}));
}

/// #33610: a section that touches a side of a bounded plane from outside keeps its touch point,
/// and the boolean family's pending result version (`boolean-curve-grazing-plane-side-touch.txt`)
/// rebuilds saved booleans once on open. The combines SolidCraft 0.69.0 saved of
/// [`wedge_touched_by_a_ball`] rebuild to the same bodies, with nothing said and nothing unsaved.
/// By hand: the wedge holds 90000, and its slanted face 2x - z = 20 stands 20 / sqrt 5 from the
/// ball's centre, so it takes a cap of height h = 10 - 20 / sqrt 5 off the ball,
/// `pi h^2 (30 - h) / 3`.
#[test]
fn combines_touching_a_side_from_outside_saved_by_0_69_0_reopen_as_saved() {
    let h = 10.0 - 20.0 / 5f64.sqrt();
    let cap = PI * h * h * (30.0 - h) / 3.0;
    for (operation, want) in [("cut", 90000.0 - cap), ("join", 90000.0 + 4000.0 * PI / 3.0 - cap)] {
        let mut fresh = Session::default();
        wedge_touched_by_a_ball(&mut fresh, operation);
        let built = measured(&mut fresh);
        assert!(rel(built.0, want) < 1e-9, "{operation} built here: {built:?} against {want}");

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/graze-ball-wedge-{operation}-0.69.0.sc"));
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        let saved = measured(&mut opened);
        assert!(rel(saved.0, want) < 1e-9 && saved.1 == built.1, "{operation} as 0.69.0 saved it: {saved:?} against {want}");
        let said = opened.settle_recheck(true);
        assert!(said.is_empty() && !opened.is_dirty(), "{operation}, the same body: {said:?}");
        let rebuilt = measured(&mut opened);
        assert!(rel(rebuilt.0, want) < 1e-9 && rebuilt.1 == built.1, "{operation} rebuilt: {rebuilt:?} against {want}");
    }
}

/// #38047: `shallow-crossing-cut-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate 7.116226 high
/// whose lower side is one cubic, cut by a bar whose flat y = 0 touches that side near x = 12.786
/// and crosses it near x = 13.092 at about 1e-5 rad. 0.69.0 saved the plate uncut, at 527.331574.
/// Past the crossing the side lies below the flat: that area, the integral of -y from the crossing
/// to the end, over the bar's height 1.423245 is 0.734690, so the cut leaves 526.596884. The
/// boolean family's pending result version (`boolean-shallow-crossing-past-a-touch.txt`) shows the
/// plate as saved, says that it came out differently, and Undo shows it cut.
#[test]
fn a_cut_lost_past_a_shallow_crossing_saved_by_0_69_0_says_it_came_out_differently() {
    let (saved, cut) = (527.331_574, 526.596_884);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shallow-crossing-cut-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let shown = volume(&mut opened);
    assert!((shown - saved).abs() < 1e-4, "shown as 0.69.0 saved it: {shown}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-4, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - cut).abs() < 1e-4, "rebuilt: {rebuilt} vs {cut}");
}

/// A plate 2 high (`P`) on the plane with origin `at` and x direction `x_dir`: its lower side is the
/// cubic with the control `points`, its top the line y = `top`. A bar (`T`) from 1 below the plate to
/// 1 above it takes y = `flat`.0 to `flat`.1, one of them 0, and is cut out of it.
fn plate_cut_along_its_spline(
    s: &mut Session,
    at: [f64; 2],
    x_dir: [f64; 2],
    points: [[f64; 2]; 4],
    top: f64,
    flat: (f64, f64),
) -> std::result::Result<(), String> {
    let plane = |z: f64| json!({"origin": [at[0], at[1], z], "x_dir": [x_dir[0], x_dir[1], 0], "y_dir": [-x_dir[1], x_dir[0], 0]});
    let ([left, last], long) = ([points[0], points[3]], points[3][0]);
    run(s, "sketch.create", json!({"plane": plane(0.0), "name": "A"}));
    run(s, "sketch.spline.control_point", json!({"points": points}));
    run(s, "sketch.line", json!({"points": [last, [long, top], [0, top], left]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "A", "distance": 2, "operation": "new", "body_name": "P"}));
    run(s, "sketch.create", json!({"plane": plane(-1.0), "name": "B"}));
    let (low, high) = flat;
    run(s, "sketch.line", json!({"points": [[-1, low], [long + 1.0, low], [long + 1.0, high], [-1, high]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "B", "distance": 4, "operation": "new", "body_name": "T"}));
    s.execute("solid.combine", &json!({"target": "P", "tools": ["T"], "operation": "cut"})).map(|_| ()).map_err(|e| e.to_string())
}

/// #38047, review: a side that misses a touch by nanometres, as a typed dimension gives, cuts as it
/// did before. The cubic dips through the flat y = 0 between its parameters 0.203392 and 0.203493,
/// lies below it before 0.203392 and past it to 0.643722, and above it from there on. The bar below the
/// flat leaves the plate's part above it: 2 (29.6767 * 1.9275793 less the cubic's area above
/// y = 0), 107.266997.
#[test]
fn a_side_that_misses_a_touch_by_nanometres_is_still_cut() {
    let points = [
        [0.0, -0.108_282_865_547_414_51],
        [9.892_241_922_657_961, 0.302_623_626_365_573_4],
        [19.784_483_845_315_922, -0.709_771_682_516_430_3],
        [29.676_725_767_973_885, 0.918_758_590_692_025_1],
    ];
    let mut s = Session::default();
    let (at, x_dir) = ([33.337_429_318_877_1, -37.469_552_978_218_24], [0.980_453_590_440_029_3, -0.196_750_494_264_322_8]);
    plate_cut_along_its_spline(&mut s, at, x_dir, points, 1.927_579_321_719_494_3, (-2.5, 0.0)).unwrap();
    let got = measured(&mut s).0;
    assert!((got - 107.266_997).abs() < 1e-5, "{got}");
}

/// #38047, review: a cubic that lies below the flat y = 0 from x = 0 to 3.657305 and from 3.671839 to
/// 16.142842. A bar above the flat leaves those two pieces, 2 * 0.037428 = 0.074856. The cut gives
/// both or is refused with the plate as it was, never the first piece alone.
#[test]
fn a_cut_past_two_close_crossings_never_drops_a_piece() {
    let points = [
        [0.0, -0.003_574_078_158_874_046_4],
        [9.408_177_400_804_071, 0.016_860_693_794_891_597],
        [18.816_354_801_608_142, -0.065_463_873_320_128_24],
        [28.224_532_202_412_213, 0.120_149_564_241_417_3],
    ];
    let mut s = Session::default();
    let done = plate_cut_along_its_spline(&mut s, [0.0, 0.0], [1.0, 0.0], points, 3.171_977_902_476_912_4, (0.0, 4.2));
    if done.is_ok() {
        let got = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - 0.074_856).abs() < 1e-5, "{got}");
    }
}

/// #38047, review: plates whose lower side is one degree 5 spline, cut by a bar with the flat y = 0,
/// keep the result they had. All volumes are the integral of the plate's area over the height.
/// Cut as the app cuts, with "Certify geometry" off: with it on, 0.70.0 and 0.71.0 refuse the first.
/// - The side touches the flat to fourth order at x = 8.28 and lies above it elsewhere. The bar
///   takes all of a band 2.978066 high out of the middle, y = 0 to 9, and leaves two pieces,
///   238.832430 (14.890331 - 2.978066) = 2845.034764.
/// - The side touches the flat near x = 5.00, crosses it at x = 5.19 and again at x = 15.03. The bar
///   lies below the flat over all the height, and leaves the plate's part above it, 2012.227272.
#[test]
fn cuts_along_a_spline_side_that_touches_the_flat_stay_as_they_were() {
    let through_the_middle = (
        json!([
            [0.0, 0.002_435_966_517_264_939_6],
            [6.345_472_764_231_466, -0.006_288_285_077_469_486],
            [16.317_078_679_526_873, 0.014_279_955_656_602_311],
            [23.428_529_987_474_906, -0.023_283_567_423_507_213],
            [30.214_280_180_207_62, -0.010_713_021_776_220_886],
            [40.215_601_477_273_09, 0.355_947_513_824_603_16]
        ]),
        14.890_330_579_130_76,
        (0.744_516_528_956_538_1, 2.978_066_115_826_152),
        (0, 9),
        2_845.034_764,
    );
    let below = (
        json!([
            [0.0, -0.015_642_366_078_962_345],
            [5.690_237_418_683_635, 0.043_060_236_550_679_074],
            [11.380_474_837_367_27, -0.096_579_220_403_719_83],
            [17.070_712_256_050_903, 0.124_391_607_951_289_33],
            [22.760_949_674_734_54, 0.212_240_788_105_136_66],
            [28.451_187_093_418_174, -1.379_447_891_856_766_5]
        ]),
        11.790_333_287_033_437,
        (-1.0, 13.790_333_287_033_437),
        (-9, 0),
        2_012.227_272,
    );
    for (points, height, (from, thick), (low, high), want) in [through_the_middle, below] {
        let mut s = Session::default();
        let (left, last) = (&points[0], &points[5]);
        let long = last[0].as_f64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
        run(&mut s, "sketch.spline.control_point_5", json!({"points": points}));
        run(&mut s, "sketch.line", json!({"points": [last, [long, 6], [0, 6], left]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": height, "operation": "new", "body_name": "P"}));
        let plane = json!({"origin": [0, 0, from], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "B"}));
        run(&mut s, "sketch.line", json!({"points": [[-1, low], [long + 1.0, low], [long + 1.0, high], [-1, high]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": thick, "operation": "new", "body_name": "T"}));
        crate::kernel::rigor::following_designs(|| run(&mut s, "solid.combine", json!({"target": "P", "tools": ["T"], "operation": "cut"})));
        let got = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-3, "{got} against {want}");
    }
}

/// A plate and a bar whose flat y = 0 its spline side touches exactly and crosses close behind
/// ([`a_crossing_close_behind_a_touch_never_gives_a_wrong_volume`]).
struct TouchedPlate {
    name: &'static str,
    /// The sketch plane's origin and x direction.
    at: ([f64; 3], [f64; 2]),
    spline: &'static str,
    /// The side's control points, evenly spaced along `long`: their heights over the flat.
    heights: &'static [f64],
    long: f64,
    /// The plate's straight side, and its height.
    top: f64,
    high: f64,
    /// How deep the bar reaches below the flat, where it starts, and its height.
    bar: (f64, f64, f64),
    operation: &'static str,
    want: f64,
    /// Whether it may be refused instead.
    or_refused: bool,
}

/// #38047, review: an exact touch and a crossing behind it, between which the side leaves the flat by
/// 4e-9 to 9e-6 mm only. With the crossing in, the strip between the two can be put on the wrong
/// side of the flat, and the result then has the whole of the side below it. That is seen where the side is
/// farthest from the flat, and the combine is done again without the crossing. The volumes are the
/// integral of the plate's area on its side of the flat, over the height the bar takes.
#[test]
fn a_crossing_close_behind_a_touch_never_gives_a_wrong_volume() {
    let plates = [
        TouchedPlate {
            name: "3.6e-7 between",
            at: ([-0.521_220_918_121_954_9, 0.217_188_852_753_380_96, 0.0], [0.161_239_142_844_945_84, 0.986_915_365_578_339_4]),
            spline: "sketch.spline.control_point",
            heights: &[0.106_694_873_480_424_49, -0.333_628_396_032_151_3, 1.043_071_284_932_319_8, -3.260_604_976_667_28],
            long: 29.515_216_153_881_11,
            top: 4.801_407_993_826_551,
            high: 2.0,
            bar: (5.100_809_475_402_468, -1.0, 4.0),
            operation: "cut",
            want: 283.0477,
            or_refused: false,
        },
        TouchedPlate {
            name: "8.6e-6 between",
            at: ([0.0; 3], [1.0, 0.0]),
            spline: "sketch.spline.control_point",
            heights: &[-0.104_563_443_041_764_08, 0.190_236_301_033_527_84, -0.345_514_502_208_187_2, 0.626_373_431_440_642_4],
            long: 43.616_646_034_825_28,
            top: 3.079_189_192_537_458_4,
            high: 2.0,
            bar: (3.179_467_861_405_321_6, -1.0, 4.0),
            operation: "cut",
            want: 259.8061,
            or_refused: false,
        },
        TouchedPlate {
            name: "4.0e-9 between",
            at: ([-18.317_175_308_387_696, -9.300_041_890_209_911, 0.0], [0.806_306_384_274_021_5, 0.591_498_110_461_017_4]),
            spline: "sketch.spline.control_point",
            heights: &[-0.015_969_115_315_998_688, 0.078_978_582_678_864_35, -0.390_596_221_173_799, 1.931_687_495_177_979_2],
            long: 12.244_819_957_886_182,
            top: 4.107_017_927_463_634,
            high: 8.0,
            bar: (2.018_893_548_389_107, -1.0, 10.0),
            operation: "cut",
            want: 362.9679,
            or_refused: false,
        },
        TouchedPlate {
            name: "7.1e-6 between, degree 5",
            at: ([-40.767_409_768_331_49, -11.930_983_007_326_745, -40.869_328_556_915_306], [-0.389_539_547_607_992_64, 0.921_009_739_823_287_8]),
            spline: "sketch.spline.control_point_5",
            heights: &[
                1.368_522_362_629_966_3,
                -0.978_962_455_719_428_3,
                -0.277_410_413_086_274_9,
                0.280_234_047_246_686_9,
                -0.128_235_183_335_519_53,
                0.045_714_121_219_906_145,
            ],
            long: 39.498_410_062_307_76,
            top: 6.0,
            high: 3.412_614_901_318_320_5,
            bar: (9.0, -1.0, 5.412_614_901_318_321),
            operation: "cut",
            want: 793.9166,
            or_refused: false,
        },
        TouchedPlate {
            name: "2.6e-6 between, the part below the flat",
            at: ([0.0; 3], [1.0, 0.0]),
            spline: "sketch.spline.control_point",
            heights: &[-0.605_286_246_107_007_2, 0.775_029_377_746_389_9, -0.992_050_638_679_948_4, 1.269_411_923_527_623],
            long: 40.621_440_434_588_39,
            top: 6.0,
            high: 1.085_802_016_418_197_6,
            bar: (9.0, 0.0, 0.542_901_008_209_098_8),
            operation: "intersect",
            want: 1.4632,
            // (main refuses it)
            or_refused: true,
        },
    ];
    for p in plates {
        match combine_touched(&p) {
            Ok(got) => assert!((got - p.want).abs() < 1e-3, "{}: {got} against {}", p.name, p.want),
            Err(why) => assert!(p.or_refused, "{}: {why}", p.name),
        }
    }
}

/// The volume of `p`'s plate and bar combined, or why that is refused.
fn combine_touched(p: &TouchedPlate) -> std::result::Result<f64, String> {
    let mut s = Session::default();
    let ([x, y, z], [c, d]) = p.at;
    let plane = |up: f64| json!({"origin": [x, y, z + up], "x_dir": [c, d, 0], "y_dir": [-d, c, 0]});
    let steps = (p.heights.len() - 1) as f64;
    let points: Vec<[f64; 2]> = p.heights.iter().enumerate().map(|(i, &h)| [p.long * (i as f64 / steps), h]).collect();
    run(&mut s, "sketch.create", json!({"plane": plane(0.0), "name": "A"}));
    run(&mut s, p.spline, json!({"points": points}));
    run(&mut s, "sketch.line", json!({"points": [points.last(), [p.long, p.top], [0, p.top], points.first()]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": p.high, "operation": "new", "body_name": "P"}));
    let (deep, from, thick) = p.bar;
    run(&mut s, "sketch.create", json!({"plane": plane(from), "name": "B"}));
    run(&mut s, "sketch.line", json!({"points": [[-1, -deep], [p.long + 1.0, -deep], [p.long + 1.0, 0], [-1, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": thick, "operation": "new", "body_name": "T"}));
    let combine = json!({"target": "P", "tools": ["T"], "operation": p.operation});
    s.execute("solid.combine", &combine).map_err(|e| e.to_string())?;
    Ok(run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap())
}

/// #39245: a cubic side that all but touches the flat, and crosses it well apart from there. Between the two
/// it leaves the flat by 0.0008 and 0.0007 mm, a gap that was filled in or left out with no message:
/// - Part of the plate below the flat: the side stays 5.5e-7 mm above it at x = 2.006 and goes below it
///   at x = 3.411. The bar shares 2.497552 with the plate; the gap between the two was taken off that.
/// - Plate cut by the bar: the side goes below the flat at x = 28.848 and comes back to 2.5e-8 mm above
///   it at x = 40.684, for 0.05 mm. The cut leaves 382.691371; the gap stayed below the flat.
///
/// The volumes are the integral of the plate's area on its side of the flat, over the height.
#[test]
fn a_crossing_past_a_side_that_all_but_touches_the_flat_is_kept() {
    let shared = TouchedPlate {
        name: "5.5e-7 short of the flat, the part below it",
        at: ([0.0; 3], [1.0, 0.0]),
        spline: "sketch.spline.control_point",
        heights: &[0.025_930_888_245_370_324, -0.058_996_197_086_434_22, 0.127_186_977_835_782_14, -0.249_983_937_203_017_26],
        long: 7.616_664_729_357_035,
        top: 1.144_467_448_553_123_2,
        high: 8.0,
        bar: (3.569_325_142_538_806, -1.0, 10.0),
        operation: "intersect",
        want: 2.497_552,
        or_refused: false,
    };
    let cut = TouchedPlate {
        name: "2.5e-8 past the flat, cut",
        at: ([0.0; 3], [1.0, 0.0]),
        spline: "sketch.spline.control_point",
        heights: &[0.134_421_856_616_996_04, -0.049_616_696_005_866_49, 0.014_667_121_207_964_734, -0.003_922_896_425_937_572],
        long: 48.999_629_431_977_03,
        top: 3.929_223_844_875_483,
        high: 2.0,
        bar: (2.710_265_412_004_356, -1.0, 4.0),
        operation: "cut",
        want: 382.691_371,
        or_refused: false,
    };
    // as the app does it, with "Certify geometry" off
    crate::kernel::rigor::following_designs(|| {
        for p in [shared, cut] {
            let got = combine_touched(&p).unwrap();
            assert!((got - p.want).abs() < 1e-4, "{}: {got} against {}", p.name, p.want);
        }
    });
}

/// #39346: a degree 5 side that touches the flat of a bar and crosses it close behind, joined to the
/// bar above the flat. The join needs the crossings added to the side's edges, but is refused
/// with the one added to the side itself, so only that one may be left out. The bar holds
/// 39.0737869 x 9 x 9.3629430, and the plate adds its area below the flat over its height 7.3629430:
/// 3294.525064.
#[test]
fn a_join_refused_with_a_walls_crossing_keeps_those_of_its_edges() {
    let joined = TouchedPlate {
        name: "1.9e-5 between, joined to the bar above",
        at: ([-43.363_032_273_381_9, 38.873_678_007_130_536, 7.243_086_544_937_469], [0.905_674_542_908_493_3, -0.423_973_610_414_011_16]),
        spline: "sketch.spline.control_point_5",
        heights: &[
            -0.050_655_203_651_322_72,
            0.052_598_875_568_001_21,
            -0.012_911_085_125_171_41,
            -0.020_765_786_461_035_517,
            0.038_454_425_551_437_78,
            -0.042_830_440_375_498_9,
        ],
        long: 37.073_786_938_183_3,
        top: 6.0,
        high: 7.362_943_043_301_28,
        // (the bar is above the flat)
        bar: (-9.0, -1.0, 9.362_943_043_301_28),
        operation: "join",
        want: 3_294.525_064,
        or_refused: false,
    };
    crate::kernel::rigor::following_designs(|| {
        let got = combine_touched(&joined).unwrap();
        assert!((got - joined.want).abs() < 1e-3, "{got} against {}", joined.want);
    });
}

/// #39346: a plate whose degree 5 side touches the flat of a bar and crosses it close behind, joined to
/// the bar and to a block on its far side in one go. The join is refused with the crossing added
/// to the side, and is right without. With the side's area above the flat, 0.032950, the
/// integral over the three bodies is 8321.914739.
#[test]
fn a_join_of_three_refused_with_a_walls_crossing_is_made_without() {
    let (long, high) = (52.974_576_267_858_694, 8.576_221_621_492_913);
    let points = json!([
        [0.0, -0.020_029_969_037_852_185],
        [10.594_915_253_571_74, 0.051_482_975_140_996_74],
        [21.189_830_507_143_48, -0.060_408_337_029_940_07],
        [31.784_745_760_715_218, 0.017_241_897_834_558_945],
        [42.379_661_014_286_96, 0.124_378_473_010_234_15],
        [long, -0.432_054_828_336_655_5]
    ]);
    let plane = |down: f64| json!({"origin": [46.367_468_150_455_835, 41.938_505_381_830_44, -38.702_394_109_477_37 - down], "x_dir": [0.602_529_572_048_563_2, -0.798_096_557_320_588_5, 0], "y_dir": [0.798_096_557_320_588_5, 0.602_529_572_048_563_2, 0]});
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": plane(0.0), "name": "A"}));
    run(&mut s, "sketch.spline.control_point_5", json!({"points": points}));
    run(&mut s, "sketch.line", json!({"points": [points[5], [long, 6], [0, 6], points[0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": high, "operation": "new", "body_name": "P"}));
    let block = (15.892_372_880_357_609, 37.082_203_387_501_09);
    for (name, down, (from, to), (low, top)) in [("T", 1.0, (-1.0, long + 1.0), (-9, 0)), ("U", 0.0, block, (5, 8))] {
        run(&mut s, "sketch.create", json!({"plane": plane(down), "name": name}));
        run(&mut s, "sketch.line", json!({"points": [[from, low], [to, low], [to, top], [from, top]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "distance": high + 2.0 * down, "operation": "new", "body_name": name}));
    }
    crate::kernel::rigor::following_designs(|| run(&mut s, "solid.combine", json!({"target": "P", "tools": ["T", "U"], "operation": "join"})));
    let got = measured(&mut s).0;
    assert!((got - 8_321.914_739).abs() < 2e-3, "{got}");
}

/// #39245: `near-touch-cut-0.70.0.sc`, saved by SolidCraft 0.70.0, is the plate cut in
/// [`a_crossing_past_a_side_that_all_but_touches_the_flat_is_kept`]. It was saved with the gap below the
/// flat still on it, at 382.700579. The boolean family's pending result version
/// (`boolean-crossing-past-a-near-touch.txt`) shows it as saved, says that it came out differently,
/// and Undo shows it cut, at 382.691371.
#[test]
fn a_cut_that_left_a_gap_standing_saved_by_0_70_0_says_it_came_out_differently() {
    let (saved, cut) = (382.700_579, 382.691_371);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/near-touch-cut-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let shown = measured(&mut opened).0;
    assert!((shown - saved).abs() < 1e-4, "shown as 0.70.0 saved it: {shown}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = measured(&mut opened).0;
    assert!((kept - saved).abs() < 1e-4, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = measured(&mut opened).0;
    assert!((rebuilt - cut).abs() < 1e-4, "rebuilt: {rebuilt} against {cut}");
}

/// #38047, review: a plate whose cubic side touches the flat of a bar joined to it and crosses it close
/// behind, a strip at most 1.33e-5 mm high between the two. The strip is left out, as before, so the
/// plate's top can still be moved: Offset Face can't move the edges of a strip that thin.
///
/// By hand: the plate's area above the flat, 25.7441673 x 3.7981752 less the cubic's own above it, is
/// 97.753187, and the bar holds 27.7441673 x 1.3893920 x 2.5 = 96.368810. Joined 96.368810 + 0.5 x
/// 97.753187 = 145.245404, and with the top moved up by 0.1, 155.020722.
#[test]
fn the_top_of_a_plate_joined_along_a_touch_and_a_crossing_can_still_be_moved() {
    let points = [
        [0.0, 0.010_364_656_709_004_676],
        [8.581_389_108_105_917, -0.014_481_930_716_804_892],
        [17.162_778_216_211_834, 0.019_916_554_286_034_97],
        [25.744_167_324_317_754, -0.027_050_535_238_030_707],
    ];
    let ([left, last], long, top, low) = ([points[0], points[3]], points[3][0], 3.798_175_195_137_633_2, -1.389_391_994_388_859_3);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    run(&mut s, "sketch.line", json!({"points": [last, [long, top], [0, top], left]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 0.5, "operation": "new", "body_name": "P"}));
    let plane = json!({"origin": [0, 0, -1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "B"}));
    run(&mut s, "sketch.line", json!({"points": [[-1, low], [long + 1.0, low], [long + 1.0, 0], [-1, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": 2.5, "operation": "new", "body_name": "T"}));
    // as the app does it, with "Certify geometry" off
    crate::kernel::rigor::following_designs(|| {
        run(&mut s, "solid.combine", json!({"target": "P", "tools": ["T"], "operation": "join"}));
        let joined = measured(&mut s).0;
        assert!((joined - 145.245_404).abs() < 1e-3, "joined: {joined}");
        run(&mut s, "solid.offset_face", json!({"faces": [[12.872_083_662, 3.498_175_195, 0.5]], "distance": 0.1}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let moved = measured(&mut s).0;
        assert!((moved - 155.020_722).abs() < 1e-3, "moved: {moved}");
    });
}

/// The volume the post of radius 2 and height 5 about the z axis shares with the ball of radius 3
/// about (0, -2, 4), by Simpson's rule over z from the ball's pole at 1 to the post's top at 5. At each
/// height the post's circle and the ball's, of radius `q` with `q² = 9 - (z - 4)²`, stand 2 apart and
/// share a lens: with `v` the ball's half angle to the crossings and `u` the post's,
/// `4 (u - sin u cos u) + q² (v - sin v cos v)`.
fn post_and_ball_shared() -> f64 {
    let lens = |z: f64| {
        let q2 = 9.0 - (z - 4.0) * (z - 4.0);
        if q2 <= 0.0 {
            return 0.0;
        }
        let (u, v) = (((8.0 - q2) / 8.0).det_acos(), (q2.sqrt() / 4.0).det_acos());
        4.0 * (u - u.det_sin() * u.det_cos()) + q2 * (v - v.det_sin() * v.det_cos())
    };
    let step = 4.0 / 4000.0;
    let weight = |i: u32| if i == 0 || i == 4000 { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
    (0..=4000).map(|i| weight(i) * lens(1.0 + f64::from(i) * step)).sum::<f64>() * step / 3.0
}

/// #32499: `ball-pole-on-post-wall-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a post of radius 2
/// and height 5 (`Post`) and a ball of radius 3 joined to it (`Ball`), its pole on the post's wall. The
/// parameter Side moved the ball from the +Y wall, where it joined, to the -Y wall, where 0.69.0 refused
/// it, and it saved the post alone, `20 pi`.
///
/// Joined, the two hold `20 pi + 36 pi` less what they share ([`post_and_ball_shared`]), 146.9853. The
/// design opens as saved, the note says the post came out differently, and Undo shows it joined.
#[test]
fn a_ball_on_a_posts_wall_refused_by_0_69_0_joins_when_its_design_is_opened() {
    let (post, joined) = (20.0 * PI, 56.0 * PI - post_and_ball_shared());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-pole-on-post-wall-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let refused = |s: &Session| s.model.results.iter().find(|r| r.name == "Ball").unwrap().error.is_some();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = measured(&mut s);
    assert!(rel(saved.0, post) < 1e-9 && saved.1 == 3, "shown as saved: {saved:?}");
    assert!(refused(&s), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert!(!refused(&s), "it builds now: {:?}", s.model.results);
    assert!(said.contains("Post came out differently"), "{said}");
    let kept = measured(&mut s);
    assert!(rel(kept.0, post) < 1e-9 && kept.1 == 3, "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = measured(&mut s);
    assert!(rel(rebuilt.0, joined) < 1e-6, "rebuilt: {rebuilt:?} against {joined}");
}

/// #7039: `cylinder-at-disc-rim-0.70.0.sc`, saved by the 0.70.0 release CLI: a cylinder of radius
/// 13 (`Part`) that reaches 9.3781e-11 past the rim of a turned disc of radius 25 at (0, -25, 0),
/// intersected with that disc (`Revolve1`). 0.70.0 refused the intersection ("SMLib's check refuses
/// the result") and saved the design with `Revolve1` failing and `Part` the cylinder alone. The
/// curves the two surfaces cross in now end on that point
/// (`boolean-intersection-ends-at-near-node-on-domain-side.txt`): opened, the saved cylinder is
/// shown, the rebuild says it came out differently and keeps it, and after Undo `Revolve1` builds.
///
/// By hand: the disc is 2 z(r) high at radius r, and the cylinder holds the angle
/// `2 acos((r^2 + 12^2 - 13^2) / (24 r))` of the circle of radius r (all of it up to r = 1), so the
/// two share the integral of `2 z(r) r` times that angle, 2855.430935.
#[test]
fn a_cylinder_a_hair_past_a_turned_rim_refused_by_0_70_0_builds_on_open() {
    let (cylinder, shared) = (PI * 169.0 * 6.0, 2855.430935);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cylinder-at-disc-rim-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let revolve = opened.doc.features.iter().find(|f| f.name == "Revolve1").unwrap().id;
    let error = |s: &Session| s.model.result(revolve).and_then(|r| r.error.clone());
    assert!(error(&opened).is_some(), "0.70.0 refused Revolve1");
    let saved = measured(&mut opened);
    assert!(rel(saved.0, cylinder) < 1e-9 && saved.1 == 3, "shown as 0.70.0 saved it: {saved:?} against {cylinder}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently"), "{said}");
    let kept = measured(&mut opened);
    assert!(rel(kept.0, cylinder) < 1e-9 && kept.1 == 3, "kept as saved: {kept:?} against {cylinder}");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(error(&opened), None, "Revolve1 builds: {said}");
    let built = measured(&mut opened);
    assert!(rel(built.0, shared) < 1e-8, "{built:?} against {shared}");
    let state = opened.model.state();
    assert!(state.body("Part").unwrap().body.is_manifold_solid().unwrap_or(false), "one closed solid");
}
