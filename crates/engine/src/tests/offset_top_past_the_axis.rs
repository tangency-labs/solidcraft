//! A turned face whose arc's circle touches or crosses the axis (`r >= R`), moved twice
//! (tangency-labs/solidcraft#40804). Its first offset came out fitted, no longer a circle, so the next
//! move carried it on straight past its walls: 0.045 mm off and no message.

use super::*;
use solidcraft_derive::json;

/// A point of the part below the XY plane (a sketch on XZ points down), 40 degrees round.
fn at(radius: f64, height: f64) -> [f64; 3] {
    let turn = 40f64.to_radians();
    [radius * cad_geom::det::cos(turn), radius * cad_geom::det::sin(turn), -height]
}

/// The heights of the round walls of `body`, by their radius, from the areas `model.faces` gives.
fn walls(s: &mut Session, body: &str) -> Vec<(f64, f64)> {
    let faces = run(s, "model.faces", json!({"body": body}));
    let faces = faces.as_array().or_else(|| faces["faces"].as_array()).unwrap().clone();
    let mut walls: Vec<(f64, f64)> = faces
        .iter()
        .filter_map(|f| Some((f["cylinder"]["radius"].as_f64()?, f["area"].as_f64()?)))
        .map(|(radius, area)| (radius, area / (2.0 * PI * radius)))
        .collect();
    walls.sort_by(|a, b| a.0.total_cmp(&b.0));
    walls
}

fn built(s: &Session, what: &str) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results);
}

/// The ring of the issue: radii 10 and 40, its top an arc of radius 25 about (25, 0) (`dome`), or
/// the same arc turned over as a groove, about (25, 40).
fn ring(dome: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Q"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 20], [10, 0], [40, 0], [40, 20]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [40, 20], "through": [25, if dome { 25 } else { 15 }], "end": [10, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Q", "axis": "Z", "angle": "360 deg", "body_name": "Ring"}));
    s
}

/// The height of the ring's walls and its volume with the arc's radius at `r`, by Pappus.
fn ring_at(dome: bool, r: f64) -> (f64, f64) {
    let above = 15.0 * (r * r - 225.0).sqrt() + r * r * (15.0 / r).det_asin();
    let half = (r * r - 225.0).sqrt();
    if dome { (half, 2.0 * PI * 25.0 * above) } else { (40.0 - half, 2.0 * PI * 25.0 * (30.0 * 40.0 - above)) }
}

/// Offset Face and Press Pull, there and back, twice the same way, and the arc's radius taken
/// across its centre's distance from the axis (25) both ways: each step is as if drawn.
#[test]
fn a_top_whose_circle_reaches_the_axis_moves_twice_as_if_drawn() {
    for dome in [true, false] {
        for steps in [[2.0, -2.0], [-1.0, -1.0], [1.0, -2.0], [-2.0, 3.0], [0.5, 1.5]] {
            for press_pull in [false, true] {
                let mut s = ring(dome);
                let mut r = 25.0;
                for d in steps {
                    let top = if dome { at(25.0, r) } else { at(25.0, 40.0 - r) };
                    if press_pull {
                        run(&mut s, "solid.press_pull", json!({"body": "Ring", "face": top, "distance": d}));
                    } else {
                        run(&mut s, "solid.offset_face", json!({"body": "Ring", "faces": [top], "distance": d}));
                    }
                    r += if dome { d } else { -d };
                    let what = format!("dome {dome}, {steps:?}, press pull {press_pull}, at {r}");
                    built(&s, &what);
                    let (high, volume_mm3) = ring_at(dome, r);
                    let walls = walls(&mut s, "Ring");
                    assert_eq!(walls.len(), 2, "{what}");
                    for (radius, height) in walls {
                        assert!((height - high).abs() < 1e-6, "{what}: the wall of {radius} is {height} high, not {high}");
                    }
                    assert!(rel(volume(&mut s), volume_mm3) < 1e-8, "{what}: {} not {volume_mm3}", volume(&mut s));
                }
            }
        }
    }
}

/// A barrel, 30 high with a hole of 5: its wall an arc of radius `r` through (20, 0) and (20, 30),
/// its centre 14.4 from the axis, 6.8, and past it. Up to 0.73.0 the wall of the last was carried on
/// straight by a single move in; #38003 carries that one round, and the second move needs the first
/// to be exact.
#[test]
fn a_barrel_wall_moves_as_if_drawn_wherever_its_arcs_centre_is() {
    for r in [16.0_f64, 20.0, 24.0, 40.0, 60.0] {
        let centre = 20.0 - (r * r - 225.0).sqrt();
        for steps in [vec![-1.0], vec![1.0, -1.0], vec![-1.0, -0.5]] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Q"}));
            run(&mut s, "sketch.line", json!({"points": [[20, 30], [5, 30], [5, 0], [20, 0]]}));
            run(&mut s, "sketch.arc.three_point", json!({"start": [20, 0], "through": [centre + r, 15], "end": [20, 30]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.revolve", json!({"sketch": "Q", "axis": "Z", "angle": "360 deg", "body_name": "Barrel"}));
            let mut now = r;
            for d in &steps {
                let e = s.execute("solid.offset_face", &json!({"body": "Barrel", "faces": [at(centre + now, 15.0)], "distance": d}));
                now += d;
                if e.is_err() {
                    // (16 less 1 is half the wall's height: its circle only touches the ends, refused on `main` too)
                    assert!(r == 16.0 && steps[0] < 0.0, "{r} {steps:?}: {e:?}");
                    break;
                }
                built(&s, &format!("{r} {steps:?}"));
                // the integral of (centre + sqrt(now^2 - y^2))^2 for y from -15 to 15
                let half = (now * now - 225.0).sqrt();
                let arc = 15.0 * half + now * now * (15.0 / now).det_asin();
                let square = 30.0 * centre * centre + 2.0 * centre * arc + 30.0 * now * now - 2250.0;
                let want = PI * (square - 750.0);
                assert!(rel(volume(&mut s), want) < 1e-8, "{r} {steps:?} at {now}: {} not {want}", volume(&mut s));
            }
        }
    }
}

/// Two barrels whose arc's centre is past the axis, their walls moved out and then in by more: the
/// first ends as wide as (26.863665, 0) and the second as (9.129255, 0). With the first move
/// fitted, the first barrel was refused by 0.73.0 ("its surface opens across its seam") and came
/// out 0.00048 mm and 4e-7 of its volume off on `main` after it (3ba7be6849); the second was
/// 0.00024 mm and 1.4e-7 off in both, without a message. The volumes are the closed form of a turned arc.
#[test]
fn a_wide_barrel_moved_out_and_in_ends_as_if_drawn() {
    struct Barrel {
        /// The wall's radius at its ends and at mid-height.
        wall: [f64; 2],
        bore: f64,
        high: f64,
        /// Each move, with the volume after it.
        moves: [(f64, f64); 2],
    }
    let barrels = [
        Barrel {
            wall: [27.928_533_806_716_647, 28.280_007_902_358_033],
            bore: 3.684_637_382_219_515_5,
            high: 10.926_263_863_936_555,
            moves: [(0.501_361_180_300_448_3, 27_740.815_528_65), (-1.557_227_748_205_771_7, 24_751.430_177_52)],
        },
        Barrel {
            wall: [10.791_355_981_342_207, 11.600_300_640_429_367],
            bore: 1.132_705_945_021_796_7,
            high: 25.153_796_921_293_8,
            moves: [(0.272_277_894_228_259_76, 10_544.072_965_74), (-1.920_448_236_999_463_8, 7_305.416_955_85)],
        },
    ];
    for Barrel { wall: [end, middle], bore, high, moves } in barrels {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Q"}));
        run(&mut s, "sketch.line", json!({"points": [[end, high], [bore, high], [bore, 0], [end, 0]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [end, 0], "through": [middle, high / 2.0], "end": [end, high]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Q", "axis": "Z", "angle": "360 deg", "body_name": "Barrel"}));
        let mut now = middle;
        for (d, want) in moves {
            run(&mut s, "solid.offset_face", json!({"body": "Barrel", "faces": [at(now, high / 2.0)], "distance": d}));
            now += d;
            let what = format!("{middle} moved by {d}");
            built(&s, &what);
            assert!(rel(volume(&mut s), want) < 1e-8, "{what}: {} not {want}", volume(&mut s));
        }
    }
}

/// A solid barrel, 20 high, its wall an arc of radius 12.5 about 7.5 from the axis: 15 wide at its
/// ends, 20 in the middle. Its wall is moved, and then its end, which carries the wall on. With the
/// first move fitted the wall ran on straight, without a message: out 1 and up 2 gave 37.9 mm³ too
/// much, and in 1 and up 2 was built where the circle, 11.5 round, doesn't reach the end at 12.
#[test]
fn a_barrels_end_moves_along_its_circle_after_the_wall_has_moved() {
    // pi times the integral of (7.5 + sqrt(r^2 - y^2))^2 for y from -10 to `end`
    let solid = |r: f64, end: f64| {
        let upto = |y: f64| (56.25 + r * r) * y - y * y * y / 3.0 + 7.5 * (y * (r * r - y * y).sqrt() + r * r * (y / r).det_asin());
        PI * (upto(end) - upto(-10.0))
    };
    for (out, up) in [(1.0, 2.0), (1.0, 1.0), (0.5, 2.0), (-1.0, 1.0), (-1.0, 2.0)] {
        for transform in [false, true] {
            let what = format!("wall {out}, end {up}, move face {transform}");
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Q"}));
            run(&mut s, "sketch.line", json!({"points": [[15, 20], [0, 20], [0, 0], [15, 0]]}));
            run(&mut s, "sketch.arc.three_point", json!({"start": [15, 0], "through": [20, 10], "end": [15, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.revolve", json!({"sketch": "Q", "axis": "Z", "angle": "360 deg", "body_name": "Barrel"}));
            run(&mut s, "solid.offset_face", json!({"body": "Barrel", "faces": [at(20.0, 10.0)], "distance": out}));
            built(&s, &what);
            let want = solid(12.5 + out, 10.0);
            assert!(rel(volume(&mut s), want) < 1e-8, "{what}, the wall: {} not {want}", volume(&mut s));
            let moved = if transform {
                s.execute("solid.transform_face", &json!({"body": "Barrel", "face": at(4.0, 20.0), "translate": [0, 0, -up]}))
            } else {
                s.execute("solid.offset_face", &json!({"body": "Barrel", "faces": [at(4.0, 20.0)], "distance": up}))
            };
            if 12.5 + out < 10.0 + up {
                assert!(moved.is_err(), "{what}: {}", volume(&mut s));
                continue;
            }
            assert!(moved.is_ok(), "{what}: {moved:?}");
            built(&s, &what);
            let want = solid(12.5 + out, 10.0 + up);
            assert!(rel(volume(&mut s), want) < 1e-8, "{what}: {} not {want}", volume(&mut s));
        }
    }
}

/// Leaning walls: the arc's radius grown by 1, then the top moved straight up and down by 2. The
/// corners are where the drawn circle meets the walls.
#[test]
fn a_moved_top_between_leaning_walls_meets_them_on_its_circle() {
    // the walls from (10, 0) to (12, 20) and from (40, 0) to (37, 20); the arc about (25, -8), 30.87 on
    let section = |r: f64, up: f64| {
        let meet = |foot: f64, lean: f64| {
            // (foot + lean y - 25)^2 + (y + 8 - up)^2 = r^2, the upper root
            let (a, b, c) = (lean * lean + 1.0, lean * (foot - 25.0) + 8.0 - up, (foot - 25.0).det_powi(2) + (8.0 - up).det_powi(2) - r * r);
            let y = (-b + (b * b - a * c).sqrt()) / a;
            [foot + lean * y, y]
        };
        (meet(10.0, 0.1), meet(40.0, -0.15))
    };
    // 2 pi times the integral of x z dx: the cone frustums below the walls, and the arc between them
    let solid = |r: f64, up: f64| {
        let ([x0, y0], [x1, y1]) = section(r, up);
        let wall = |foot: f64, x: f64, y: f64| (x - foot) * y * (foot + 2.0 * x) / 6.0;
        let part = |x: f64| {
            let u = x - 25.0;
            let root = (r * r - u * u).sqrt();
            // the integral of x (up - 8 + sqrt(r^2 - u^2)) dx
            (up - 8.0) * x * x / 2.0 - root.det_powi(3) / 3.0 + 25.0 * 0.5 * (u * root + r * r * (u / r).det_asin())
        };
        2.0 * PI * (wall(10.0, x0, y0) + part(x1) - part(x0) - wall(40.0, x1, y1))
    };
    let r = 31.0;
    for up in [2.0, -2.0] {
        let ([x0, y0], [x1, y1]) = section(r, 0.0);
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Q"}));
        run(&mut s, "sketch.line", json!({"points": [[x0, y0], [10, 0], [40, 0], [x1, y1]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [x1, y1], "through": [25, r - 8.0], "end": [x0, y0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Q", "axis": "Z", "angle": "360 deg", "body_name": "Ring"}));
        assert!(rel(volume(&mut s), solid(r, 0.0)) < 1e-9, "drawn: {} not {}", volume(&mut s), solid(r, 0.0));
        run(&mut s, "solid.offset_face", json!({"body": "Ring", "faces": [at(25.0, r - 8.0)], "distance": 1}));
        built(&s, "offset");
        assert!(rel(volume(&mut s), solid(r + 1.0, 0.0)) < 1e-8, "offset: {} not {}", volume(&mut s), solid(r + 1.0, 0.0));
        run(&mut s, "solid.transform_face", json!({"body": "Ring", "face": at(25.0, r - 7.0), "translate": [0, 0, -up]}));
        built(&s, "moved");
        assert!(rel(volume(&mut s), solid(r + 1.0, up)) < 1e-8, "{up}: {} not {}", volume(&mut s), solid(r + 1.0, up));
    }
}

/// `offset-self-touching-top-twice-0.72.0.sc`, saved by SolidCraft 0.72.0 (`solidcraft-cli run
/// --save`): the ring with its top moved out 2 and back in 2, its walls 20.0446 high instead of 20 and
/// 5.135 mm³ too much. It opens as saved, the rebuild says it came out differently, and Undo shows
/// the ring as drawn.
#[test]
fn a_ring_0_72_0_did_not_bring_back_is_right_after_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-self-touching-top-twice-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 110_304.598_108_711_8) < 1e-9, "shown as 0.72.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let (_, right) = ring_at(true, 25.0);
    assert!(rel(volume(&mut s), right) < 1e-8, "the rebuild: {} not {right}", volume(&mut s));
    built(&s, "rebuilt");
}
