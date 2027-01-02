//! Lofts as the Loft feature asks for them, each segment of a section said to go on the drawn curve of the one
//! before it or not: scx's against volumes worked out by hand and the names solidcore gives the same faces.

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, TAU};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_kernel::{Continuity, LoftLeave, LoftPoint, LoftShape, loft_regions_shaped};

use super::*;

/// A section: its plane, its outline and whether its segments are the pieces of one drawn curve.
type Section = (Plane, Loop2, bool);

/// The plane `z` up, its middle at `(x, y)`.
fn up(x: f64, y: f64, z: f64) -> Plane {
    Plane { origin: v(x, y, z), x: Vec3::X, y: Vec3::Y }
}

/// The plane 20 up that leans by `angle` about y.
fn leaning(angle: f64) -> Plane {
    Plane { origin: v(0.0, 0.0, 20.0), x: v(angle.cos(), 0.0, angle.sin()), y: Vec3::Y }
}

fn arc(center: Vec2, radius: f64, start: f64, sweep: f64) -> Seg2 {
    Seg2::Arc { center, radius, start, sweep }
}

fn line(a: Vec2, b: Vec2) -> Seg2 {
    Seg2::Line { a, b }
}

fn circle(radius: f64, start: f64, sweep: f64) -> Loop2 {
    Loop2 { segs: vec![arc(Vec2::ZERO, radius, start, sweep)] }
}

/// A rectangle `2 a` by `2 b`, its corner `first` first.
fn oblong(a: f64, b: f64, first: usize) -> Loop2 {
    let mut corners = [(-a, -b), (a, -b), (a, b), (-a, b)].map(|(x, y)| Vec2::new(x, y));
    corners.rotate_left(first);
    Loop2::polygon(&corners)
}

/// A square of `8 k` with its corners rounded by `k`.
fn rounded(k: f64) -> Loop2 {
    let middle = |x: f64, y: f64| Vec2::new(3.0 * k * x, 3.0 * k * y);
    let segs = vec![
        line(Vec2::new(-3.0 * k, -4.0 * k), Vec2::new(3.0 * k, -4.0 * k)),
        arc(middle(1.0, -1.0), k, -FRAC_PI_2, FRAC_PI_2),
        line(Vec2::new(4.0 * k, -3.0 * k), Vec2::new(4.0 * k, 3.0 * k)),
        arc(middle(1.0, 1.0), k, 0.0, FRAC_PI_2),
        line(Vec2::new(3.0 * k, 4.0 * k), Vec2::new(-3.0 * k, 4.0 * k)),
        arc(middle(-1.0, 1.0), k, FRAC_PI_2, FRAC_PI_2),
        line(Vec2::new(-4.0 * k, 3.0 * k), Vec2::new(-4.0 * k, -3.0 * k)),
        arc(middle(-1.0, -1.0), k, PI, FRAC_PI_2),
    ];
    Loop2 { segs }
}

/// The ellipse of half axes `a` and `b` in its four quarters.
fn ellipse(a: f64, b: f64) -> Loop2 {
    let at = |x: f64, y: f64| Vec2::new(a * x, b * y);
    let quarter = |from: Vec2, apex: Vec2, to: Vec2| Seg2::Conic { a: from, apex, b: to, w: FRAC_1_SQRT_2 };
    let (east, north, west, south) = (at(1.0, 0.0), at(0.0, 1.0), at(-1.0, 0.0), at(0.0, -1.0));
    let segs = vec![
        quarter(east, at(1.0, 1.0), north),
        quarter(north, at(-1.0, 1.0), west),
        quarter(west, at(-1.0, -1.0), south),
        quarter(south, at(1.0, -1.0), east),
    ];
    Loop2 { segs }
}

/// A closed spline of eight cubics, `k` times as large, and its area.
fn wavy(k: f64) -> (Loop2, f64) {
    let at = |i: usize| {
        let turn = FRAC_PI_4 * (i % 8) as f64;
        let radius = k * (10.0 + 2.0 * (3.0 * turn).cos());
        Vec2::new(radius * turn.cos(), radius * turn.sin())
    };
    let way = |i: usize| (at(i + 1) - at(i + 7)) * (1.0 / 6.0);
    let pieces: Vec<[Vec2; 4]> = (0..8).map(|i| [at(i), at(i) + way(i), at(i + 1) - way(i + 1), at(i + 1)]).collect();
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    // Half the integral of `x dy - y dx` along a cubic, by its control points.
    let swept = |[a, b, c, d]: &[Vec2; 4]| {
        (6.0 * cross(*a, *b) + 3.0 * cross(*a, *c) + cross(*a, *d) + 3.0 * cross(*b, *c) + 3.0 * cross(*b, *d) + 6.0 * cross(*c, *d)) / 20.0
    };
    let area = pieces.iter().map(swept).sum();
    (Loop2 { segs: pieces.into_iter().map(|[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 }).collect() }, area)
}

/// Between a regular polygon of `n` sides whose corners lie `a` from its middle and a circle of radius `r`, 20 apart.
/// Two sections `P` and `C` joined point by point by lines hold `h / 3 (|P| + |C| + M)`, `M` half the integral of
/// `p x dc` round them. Each side goes with the arc between the corners' directions, half of it `t` wide, the point
/// `s` of the way from the side's middle with the one where `tan(angle / 2) = s tan(t / 2)`, as an arc is drawn.
fn polygon_to_circle(n: f64, a: f64, r: f64) -> f64 {
    let t = PI / n;
    let (apothem, half) = (a * t.cos(), a * t.sin());
    let mixed = n * r * (apothem * t.sin() + half * (t - t.sin()) / (t / 2.0).tan());
    20.0 / 3.0 * (n * apothem * half + PI * r * r + mixed)
}

struct Loft {
    what: &'static str,
    sections: Vec<Section>,
    volume: f64,
    faces: usize,
}

fn lofts() -> Vec<Loft> {
    let two = |what, a: Loop2, b: Loop2, one_curve, volume, faces| Loft {
        what,
        sections: vec![(up(0.0, 0.0, 0.0), a, one_curve), (up(3.0, -2.0, 20.0), b, one_curve)],
        volume,
        faces,
    };
    // Between an outline and the same half as large: 20 (1 + 1/2 + 1/4) / 3 of its area, wherever it lies.
    let halved = 35.0 / 3.0;
    let drawn = |x: f64, y: f64| Vec2::new(x, y);
    let hexagon = Loop2::polygon(&(0..6).map(|i| f64::from(i) * PI / 3.0).map(|a| drawn(10.0 * a.cos(), 10.0 * a.sin())).collect::<Vec<_>>());
    let lean: f64 = 0.5;
    vec![
        two("a circle to one half as large", circle(10.0, 0.0, TAU), circle(5.0, 0.0, TAU), false, halved * 100.0 * PI, 3),
        two("a circle to one that starts elsewhere", circle(10.0, 0.0, TAU), circle(5.0, 1.5, TAU), false, halved * 100.0 * PI, 3),
        two("a circle to one drawn the other way round", circle(10.0, 0.0, TAU), circle(5.0, 0.0, -TAU), false, halved * 100.0 * PI, 3),
        two("a square to one half as large", oblong(10.0, 10.0, 0), oblong(5.0, 5.0, 0), false, halved * 400.0, 6),
        two("an oblong to one that starts at another corner", oblong(10.0, 2.0, 0), oblong(5.0, 1.0, 2), false, halved * 80.0, 6),
        two("a square to a circle", oblong(10.0, 10.0, 0), circle(5.0, 0.0, TAU), false, polygon_to_circle(4.0, 200.0_f64.sqrt(), 5.0), 6),
        two("a circle to a square", circle(10.0, 0.0, TAU), oblong(5.0, 5.0, 0), false, polygon_to_circle(4.0, 50.0_f64.sqrt(), 10.0), 6),
        two("a hexagon to a circle", hexagon, circle(5.0, 0.0, TAU), false, polygon_to_circle(6.0, 10.0, 5.0), 8),
        two("a rounded square to one half as large", rounded(2.0), rounded(1.0), false, halved * 4.0 * (60.0 + PI), 10),
        two("a spline to one half as large", wavy(1.0).0, wavy(0.5).0, true, halved * wavy(1.0).1, 3),
        two("an ellipse to one half as large", ellipse(10.0, 6.0), ellipse(5.0, 3.0), true, halved * 60.0 * PI, 3),
        // A bar of 10 by 10 cut off at a slant, as long in its middle as it is high there.
        Loft {
            what: "a square to a slanting cut",
            sections: vec![(up(0.0, 0.0, 0.0), oblong(5.0, 5.0, 0), false), (leaning(lean), oblong(5.0 / lean.cos(), 5.0, 0), false)],
            volume: 2000.0,
            faces: 6,
        },
        // Halfway along it is 10 wide, and `20 - 40 t + 40 t^2` at the part `t` of the way: 40 times the integral of its square.
        Loft {
            what: "three squares",
            sections: [(0.0, 10.0), (20.0, 5.0), (40.0, 10.0)].map(|(z, half)| (up(0.0, 0.0, z), oblong(half, half, 0), false)).to_vec(),
            volume: 22_400.0 / 3.0,
            faces: 6,
        },
        // At uneven heights the squares lie along the wall by how far their corners are from each other, so the second
        // at 0.28436 of the way. The half width and the height are the parabolas through the three there, and the volume
        // is 4 times the integral of the half width squared over the height.
        Loft {
            what: "three squares at uneven heights",
            sections: [(0.0, 20.0), (5.0, 10.0), (40.0, 20.0)].map(|(z, half)| (up(0.0, 0.0, z), oblong(half, half, 0), false)).to_vec(),
            volume: 24_462.767_521,
            faces: 6,
        },
    ]
}

fn built(sections: &[Section], shape: &LoftShape) -> solidcraft_kernel::Result<Body> {
    let given: Vec<(Plane, Region2)> = sections.iter().map(|(plane, lp, _)| (*plane, Region2 { outer: lp.clone(), holes: Vec::new() })).collect();
    let joins: Vec<bool> = sections.iter().flat_map(|(_, lp, one_curve)| lp.segs.iter().map(move |_| *one_curve)).collect();
    loft_regions_shaped(&given, &joins, shape)
}

/// What is wrong with the loft `what` of scx's, if anything.
fn off(what: &str, made: solidcraft_kernel::Result<Body>, volume: f64, faces: usize) -> Option<String> {
    let body = match made {
        Ok(body) => body,
        Err(e) => return Some(format!("{what}: {e}")),
    };
    assert_eq!(body.held_body().map(|h| h.backend().0), Some(NAME), "{what}");
    let mass = measure_mass(&body).unwrap_or_else(|e| panic!("{what}: {e}"));
    let right = (mass.volume - volume).abs() <= LINEAR * mass.area && body.face_count() == faces && body.validity().is_empty();
    (!right).then(|| format!("{what}: {} for {volume}, {} faces for {faces}, {:?}", mass.volume, body.face_count(), body.validity()))
}

/// The volumes are those worked out by hand, and its faces are named as solidcore names them. How a loft saved
/// before spaces its sections, or by what its ends leave, changes neither.
#[test]
fn the_loft_features_lofts_are_right_and_named_as_solidcores() {
    let saved = LoftShape { homogeneous_spacing: true, control_point_ends: true, ..LoftShape::default() };
    let mut wrong = Vec::new();
    for Loft { what, sections, volume, faces } in lofts() {
        for shape in [&LoftShape::default(), &saved] {
            let build = || built(&sections, shape);
            wrong.extend(off(what, by_scx(build), volume, faces));
            let (Ok(theirs), Ok(own)) = (by_scx(build), WorkKernel::solidcore().run(build)) else { continue };
            let (a, b) = (names(&theirs), names(&own));
            if a != b {
                wrong.push(format!("{what}: named\n  {a:?}\n  {b:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Where the smooth wall through three squares would leave the space between the end ones, the Loft feature gets
/// scx's own wall. The volumes are worked out beside the same lofts in `sweeps.rs`.
#[test]
fn through_three_close_squares_the_wall_is_scx_s_own() {
    for (squares, volume) in [([(0.0, 5.0), (2.0, 20.0), (40.0, 5.0)], 59_931.291_676), ([(0.0, 30.0), (1.0, 3.0), (40.0, 10.0)], 5_177.942_857)] {
        let sections = squares.map(|(z, half)| (up(0.0, 0.0, z), oblong(half, half, 0), false));
        assert_eq!(off("three close squares", by_scx(|| built(&sections, &LoftShape::default())), volume, 6), None);
    }
}

/// A circle drawn as two half circles stays two walls, one from each, where solidcore makes one of them.
#[test]
fn two_half_circles_make_two_walls() {
    let halves = Loop2 { segs: vec![arc(Vec2::ZERO, 10.0, 0.0, PI), arc(Vec2::ZERO, 10.0, PI, PI)] };
    let sections = [(up(0.0, 0.0, 0.0), halves, false), (up(0.0, 0.0, 20.0), circle(5.0, 0.0, TAU), false)];
    let made = by_scx(|| built(&sections, &LoftShape::default()));
    assert_eq!(off("two half circles to a circle", made, 3500.0 / 3.0 * PI, 4), None);
}

/// What the Loft feature can ask for and this adapter doesn't ask of scx says so by name, and solidcore makes it.
#[test]
fn what_the_loft_feature_asks_beyond_that_is_solidcores() {
    let round = [(up(0.0, 0.0, 0.0), circle(10.0, 0.0, TAU), false), (up(0.0, 0.0, 20.0), circle(5.0, 0.0, TAU), false)];
    let plain = LoftShape::default;
    let first = LoftPoint { piece: 0, fraction: 0.0 };
    let shapes = [
        ("connectors", LoftShape { connectors: vec![vec![first, first]], ..plain() }),
        ("how it leaves an end", LoftShape { continuity: [Continuity::G1, Continuity::G0], ..plain() }),
        ("how it leaves an end", LoftShape { leave: [LoftLeave { angle: 0.0, strength: 1.0 }, LoftLeave { angle: 20.0, strength: 1.0 }], ..plain() }),
        ("circles keep where they start", LoftShape { align_circle_seams: false, ..plain() }),
    ];
    let mut cases: Vec<(&str, Vec<Section>, LoftShape)> = shapes.into_iter().map(|(why, shape)| (why, round.to_vec(), shape)).collect();
    let third = (up(0.0, 0.0, 50.0), circle(10.0, 0.0, TAU), false);
    cases.push(("three or more sections with curves", round.iter().cloned().chain([third]).collect(), plain()));
    for (why, sections, shape) in cases {
        let build = || built(&sections, &shape);
        let refused = by_scx(build).err().unwrap_or_else(|| panic!("{why}: scx made it")).to_string();
        assert!(refused.contains(why) && refused.contains("doesn't do this with scx yet"), "{why}: {refused}");
        let made = asked::with(Arc::new(ScxKernel), build).unwrap_or_else(|e| panic!("{why}: {e}"));
        assert!(made.held_body().is_none(), "{why}");
    }
    let ring = Region2 { outer: circle(10.0, 0.0, TAU), holes: vec![circle(5.0, 0.0, TAU)] };
    let build = || loft_regions_shaped(&[(up(0.0, 0.0, 0.0), ring.clone()), (up(0.0, 0.0, 20.0), ring.clone())], &[false; 4], &plain());
    let refused = by_scx(build).err().unwrap().to_string();
    assert!(refused.contains("a section has holes"), "{refused}");
    assert!(asked::with(Arc::new(ScxKernel), build).unwrap().held_body().is_none());
}
