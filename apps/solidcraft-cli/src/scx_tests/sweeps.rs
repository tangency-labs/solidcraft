//! Sweeps and lofts scx makes for the router, against volumes and areas worked out by hand and the
//! names solidcore gives the same faces.

use std::f64::consts::{FRAC_PI_2, TAU};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_kernel::api::DefinitionKind;
use solidcraft_kernel::{
    PathSeg, PointPath, PointPiece, RailFit, SweepOptions, crossing, loft, loft_regions, loft_to_point, loft_to_point_tangent,
    loft_to_point_with_rails, loft_with_rails, sweep, sweep_helix, sweep_point_path_with, sweep_with,
};

use super::*;

const TOP: Plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };

fn at(z: f64) -> Plane {
    Plane { origin: v(0.0, 0.0, z), ..TOP }
}

fn circle(radius: f64) -> Loop2 {
    Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius, start: 0.0, sweep: TAU }] }
}

fn polygon(points: &[(f64, f64)]) -> Loop2 {
    Loop2::polygon(&points.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>())
}

fn square(half: f64) -> Loop2 {
    polygon(&[(-half, -half), (half, -half), (half, half), (-half, half)])
}

fn full(outer: Loop2) -> Region2 {
    Region2 { outer, holes: Vec::new() }
}

/// A guide rail straight up 20 from `x` on the x axis.
fn upright(x: f64) -> Vec<Vec3> {
    vec![v(x, 0.0, 0.0), v(x, 0.0, 20.0)]
}

/// An L of area 12 whose corner is at (1, 1), so that no mirror or turn of it is itself.
fn ell() -> Region2 {
    full(polygon(&[(1.0, 1.0), (6.0, 1.0), (6.0, 3.0), (2.0, 3.0), (2.0, 5.0), (1.0, 5.0)]))
}

fn line(a: Vec3, b: Vec3) -> PathSeg {
    PathSeg::Line { a, b }
}

/// Up from the origin and round a quarter turn of radius `r` towards +x.
fn quarter(r: f64) -> PathSeg {
    PathSeg::Arc { a: Vec3::ZERO, center: v(r, 0.0, 0.0), axis: Vec3::Y, angle: FRAC_PI_2 }
}

/// A sweep that ends half as large.
fn half() -> SweepOptions {
    SweepOptions { scale: 0.5, ..SweepOptions::default() }
}

struct Swept {
    what: &'static str,
    build: Build,
    volume: f64,
    /// The area, or about how much it is where it has no closed form.
    area: Result<f64, f64>,
    faces: usize,
    /// How many solidcore makes, where it joins flat walls that scx keeps apart.
    joined: Option<usize>,
}

fn swept() -> Vec<Swept> {
    vec![
        Swept {
            what: "a rod of radius 5 along 100",
            build: || sweep(&TOP, &full(circle(5.0)), &[line(Vec3::ZERO, v(0.0, 0.0, 100.0))]),
            volume: 2500.0 * PI,
            area: Ok(1050.0 * PI),
            faces: 3,
            joined: None,
        },
        // Pappus: the disc's middle goes 10 pi, and so does its rim's.
        Swept {
            what: "a rod of radius 3 round a quarter of radius 20",
            build: || sweep(&TOP, &full(circle(3.0)), &[quarter(20.0)]),
            volume: 90.0 * PI * PI,
            area: Ok(60.0 * PI * PI + 18.0 * PI),
            faces: 3,
            joined: None,
        },
        // The mitre takes from the one side of the corner what it gives to the other.
        Swept {
            what: "a square of 10 along 50 and, round a sharp corner, 50",
            build: || sweep(&TOP, &full(square(5.0)), &[line(Vec3::ZERO, v(0.0, 0.0, 50.0)), line(v(0.0, 0.0, 50.0), v(50.0, 0.0, 50.0))]),
            volume: 10_000.0,
            area: Ok(4200.0),
            faces: 10,
            joined: Some(8),
        },
        // Drawn on a plane that faces away from the path, beside it: area 12 and way round 18.
        Swept {
            what: "an L seen from behind along 10",
            build: || sweep(&at(4.0), &ell(), &[line(v(0.0, 0.0, 4.0), v(0.0, 0.0, -6.0))]),
            volume: 120.0,
            area: Ok(204.0),
            faces: 8,
            joined: None,
        },
        // A prism of height 10 along z over the L's 12, leaning by 10 in x: the walls along x
        // (5, 4 and 1 long, 10 wide seen square) stay upright, those along y (2, 2 and 4) lean.
        Swept {
            what: "an L kept upright along a slanted line",
            build: || {
                let upright = SweepOptions { orientation: solidcraft_kernel::SweepOrientation::Parallel, ..SweepOptions::default() };
                sweep_with(&TOP, &ell(), &[line(Vec3::ZERO, v(10.0, 0.0, 10.0))], &upright)
            },
            volume: 120.0,
            area: Ok(24.0 + 100.0 + 80.0 * 2.0_f64.sqrt()),
            faces: 8,
            joined: None,
        },
        // Every level of a twisted square is the square. A wall 5 from the axis turning by w a
        // millimetre has the area 50 int sqrt(1 + w^2 s^2) ds over s from -5 to 5.
        Swept {
            what: "a square of 10 along 50 with a quarter twist",
            build: || {
                let twist = SweepOptions { twist: FRAC_PI_2, ..SweepOptions::default() };
                sweep_with(&TOP, &full(square(5.0)), &[line(Vec3::ZERO, v(0.0, 0.0, 50.0))], &twist)
            },
            volume: 5000.0,
            area: Ok({
                let w = FRAC_PI_2 / 50.0;
                200.0 + 200.0 * (5.0 * (1.0 + 25.0 * w * w).sqrt() + (5.0 * w).asinh() / w)
            }),
            faces: 6,
            joined: None,
        },
        // A cone's frustum: 50 pi (25 + 12.5 + 6.25) / 3, its wall sqrt(50^2 + 2.5^2) high.
        Swept {
            what: "a rod of radius 5 along 50 that ends half as large",
            build: || sweep_with(&TOP, &full(circle(5.0)), &[line(Vec3::ZERO, v(0.0, 0.0, 50.0))], &half()),
            volume: 2187.5 / 3.0 * PI,
            area: Ok((31.25 + 7.5 * 2506.25_f64.sqrt()) * PI),
            faces: 3,
            joined: None,
        },
        // A frustum: 50 (100 + 50 + 25) / 3, its walls sqrt(50^2 + 2.5^2) high.
        Swept {
            what: "a square of 10 along 50 whose rail comes in by half",
            build: || {
                let rails = vec![vec![v(5.0, 0.0, 0.0), v(2.5, 0.0, 50.0)]];
                let railed = SweepOptions { rails, ..SweepOptions::default() };
                sweep_with(&TOP, &full(square(5.0)), &[line(Vec3::ZERO, v(0.0, 0.0, 50.0))], &railed)
            },
            volume: 8750.0 / 3.0,
            area: Ok(125.0 + 30.0 * 2506.25_f64.sqrt()),
            faces: 6,
            joined: None,
        },
        Swept {
            what: "the same between two rails that come in by half",
            build: || {
                let rails = [1.0, -1.0].map(|side| vec![v(5.0 * side, 0.0, 0.0), v(2.5 * side, 0.0, 50.0)]).to_vec();
                let railed = SweepOptions { rails, ..SweepOptions::default() };
                sweep_with(&TOP, &full(square(5.0)), &[line(Vec3::ZERO, v(0.0, 0.0, 50.0))], &railed)
            },
            volume: 8750.0 / 3.0,
            area: Ok(125.0 + 30.0 * 2506.25_f64.sqrt()),
            faces: 6,
            joined: None,
        },
        // Pappus again: a screw's rise adds nothing to the volume of a disc in a plane through its axis.
        Swept {
            what: "a disc of radius 1 three turns round an axis 10 away",
            build: || {
                let side = Plane { origin: v(10.0, 0.0, 0.0), x: Vec3::X, y: Vec3::Z };
                sweep_helix(&side, &full(circle(1.0)), Vec3::ZERO, Vec3::Z, 5.0, 3.0)
            },
            volume: 60.0 * PI * PI,
            area: Err(1200.0),
            faces: 3,
            joined: None,
        },
        Swept {
            what: "a loft from a circle of radius 10 to one of 5, 20 up",
            build: || loft(&[(TOP, circle(10.0)), (at(20.0), circle(5.0))]),
            volume: 3500.0 / 3.0 * PI,
            area: Ok(125.0 * PI + 15.0 * PI * 425.0_f64.sqrt()),
            faces: 3,
            joined: None,
        },
        // 20 (400 + 200 + 100) / 3, its walls sqrt(20^2 + 5^2) high.
        Swept {
            what: "a loft from a square of 20 to one of 10, 20 up",
            build: || loft(&[(TOP, square(10.0)), (at(20.0), square(5.0))]),
            volume: 14_000.0 / 3.0,
            area: Ok(500.0 + 60.0 * 425.0_f64.sqrt()),
            faces: 6,
            joined: None,
        },
        Swept {
            what: "a loft from a square of 20 to a point 30 up",
            build: || loft_to_point(&TOP, &square(10.0), v(0.0, 0.0, 30.0)),
            volume: 4000.0,
            area: Ok(400.0 + 40.0 * 1000.0_f64.sqrt()),
            faces: 5,
            joined: None,
        },
        Swept {
            what: "the same along a straight rail from a corner",
            build: || {
                let rail = vec![v(10.0, 10.0, 0.0), v(0.0, 0.0, 30.0)];
                loft_to_point_with_rails(&TOP, &square(10.0), v(0.0, 0.0, 30.0), &[rail], RailFit::Scale)
            },
            volume: 4000.0,
            area: Ok(400.0 + 40.0 * 1000.0_f64.sqrt()),
            faces: 5,
            joined: None,
        },
        // A quarter of a circle about the axis: half a ball.
        Swept {
            what: "a dome 10 high over a circle of radius 10",
            build: || loft_to_point_tangent(&TOP, &circle(10.0), v(0.0, 0.0, 10.0)),
            volume: 2000.0 / 3.0 * PI,
            area: Ok(300.0 * PI),
            faces: 2,
            joined: None,
        },
    ]
}

/// Sweeps and lofts of scx's, held by it with its history and read by solidcore: the volume and the
/// area are those worked out by hand.
#[test]
fn solidcore_reads_the_sweeps_and_lofts_scx_makes() {
    let mut wrong = Vec::new();
    for Swept { what, build, volume, area, faces, .. } in swept() {
        let body = match by_scx(build) {
            Ok(body) => body,
            Err(e) => {
                wrong.push(format!("{what}: {e}"));
                continue;
            }
        };
        assert_eq!(body.held_body().map(|h| h.backend().0), Some(NAME), "{what}");
        let mass = match measure_mass(&body) {
            Ok(mass) => mass,
            Err(e) => {
                wrong.push(format!("{what}: {e}"));
                continue;
            }
        };
        let (about, known) = (area.unwrap_or_else(|about| about), area.is_ok());
        let off = [mass.volume - volume, if known { mass.area - about } else { 0.0 }];
        if body.face_count() != faces || !body.validity().is_empty() || off.iter().any(|d| d.abs() > LINEAR * about) {
            wrong.push(format!("{what}: {} faces for {faces}, volume and area off by {off:?}, {:?}", body.face_count(), body.validity()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The walls scx holds by the law they were swept by cross to solidcore as nets, and the body says so of
/// each: the four of a square that twists and the one of the coil.
#[test]
fn walls_held_by_their_law_are_said_to_cross_as_nets() {
    let mut nets = Vec::new();
    for Swept { what, build, .. } in swept() {
        let body = by_scx(build).unwrap_or_else(|e| panic!("{what}: {e}"));
        let given = body.held_body().unwrap().to_neutral().unwrap().unwrap();
        if !given.not_kept.is_empty() {
            nets.push((what, given.not_kept.iter().map(|lost| lost.kind).collect::<Vec<_>>()));
        }
    }
    let screw = DefinitionKind::ScrewWall;
    let want =
        [("a square of 10 along 50 with a quarter twist", vec![screw; 4]), ("a disc of radius 1 three turns round an axis 10 away", vec![screw])];
    assert_eq!(nets, want);
}

/// A flat wall that solidcore holds as a plane, a sketch can be drawn on: scx's bodies have no fewer.
#[test]
fn no_plane_of_solidcores_is_lost_on_scx() {
    let planes = |b: &Body| b.record().faces.iter().filter(|f| matches!(f.surface, Surface::Plane { .. })).count();
    let mut fewer = Vec::new();
    for Swept { what, build, .. } in swept() {
        let own = WorkKernel::solidcore().run(build).unwrap_or_else(|e| panic!("{what}: {e}"));
        let theirs = by_scx(build).unwrap_or_else(|e| panic!("{what}: {e}"));
        if planes(&theirs) < planes(&own) {
            fewer.push(format!("{what}: {} for solidcore's {}", planes(&theirs), planes(&own)));
        }
    }
    assert!(fewer.is_empty(), "{}", fewer.join("\n"));
}

/// The same sweep or loft made by solidcore has the same names on its faces, in the same places. Round a
/// sharp corner scx keeps a flat wall's two sides of the mitre apart, which solidcore joins: there the
/// names are the same, and each body has the faces said of it.
#[test]
fn swept_and_lofted_faces_are_named_as_solidcore_names_them() {
    let mut wrong = Vec::new();
    for Swept { what, build, faces, joined, .. } in swept() {
        let own = WorkKernel::solidcore().run(build).unwrap_or_else(|e| panic!("{what}: {e}"));
        let theirs = match by_scx(build) {
            Ok(theirs) => theirs,
            Err(e) => {
                wrong.push(format!("{what}: {e}"));
                continue;
            }
        };
        let (mut a, mut b) = (names(&theirs), names(&own));
        if joined.is_some() {
            for of in [&mut a, &mut b] {
                of.iter_mut().for_each(|(at, _)| *at = Default::default());
                of.sort();
                of.dedup();
            }
        }
        if a != b || theirs.face_count() != faces || own.face_count() != joined.unwrap_or(faces) {
            wrong.push(format!("{what}: {} and {} faces\n  {a:?}\n  {b:?}", theirs.face_count(), own.face_count()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A loft through four squares of very different sizes within 5.1 mm of height, whose shape between them
/// has no closed form: both kernels make the same solid, and its caps are the squares drawn.
#[test]
fn both_kernels_loft_the_same_solid_through_very_different_squares() {
    const DRAWN: [(f64, f64); 4] = [(0.0, 8.471_436), (1.184_637, 26.839_209), (2.395_514, 4.137_695), (5.098_547, 7.776_229)];
    let build = || loft(&DRAWN.map(|(z, half)| (at(z), square(half))));
    let (theirs, own) = (by_scx(build).unwrap(), WorkKernel::solidcore().run(build).unwrap());
    let (a, b) = (measure_mass(&theirs).unwrap(), measure_mass(&own).unwrap());
    assert!((a.volume - b.volume).abs() <= 1e-5 * b.volume, "volume {} for solidcore's {}", a.volume, b.volume);
    assert!((a.area - b.area).abs() <= 1e-5 * b.area, "area {} for solidcore's {}", a.area, b.area);
    let caps = |body: &Body| names(body).into_iter().filter(|(_, name)| name.contains("Cap")).collect::<Vec<_>>();
    assert_eq!(caps(&theirs), caps(&own));
    assert_eq!(caps(&theirs).iter().map(|(at, _)| at[2]).collect::<Vec<_>>(), [0, 5099]);
}

/// Through exactly three squares whose smooth wall would leave the space between the end ones, scx makes
/// a wall of its own, which stays between them.
///
/// - Half 5, 20 and 5 wide at 0, 2 and 40: the half width and the height are the cubics over the corners'
///   distances (the second square at 0.32868 of them) that leave the first square straight toward the second.
///   The volume is 4 times the integral of the half width squared over the height.
/// - Half 30, 3 and 10 wide at 0, 1 and 40: that one would fold, so each step is a cubic of its own, upright at the
///   middle square with 2.4 times the height's even rise, and leaves either end with the even rise and 1.5
///   times the width's.
#[test]
fn through_three_close_squares_scx_s_own_wall_stays_between_them() {
    for (squares, volume) in [([(0.0, 5.0), (2.0, 20.0), (40.0, 5.0)], 59_931.291_676), ([(0.0, 30.0), (1.0, 3.0), (40.0, 10.0)], 5_177.942_857)] {
        let body = by_scx(|| loft(&squares.map(|(z, half)| (at(z), square(half))))).unwrap();
        let mass = measure_mass(&body).unwrap();
        assert!((mass.volume - volume).abs() <= LINEAR * mass.area, "{squares:?}: {} for {volume}", mass.volume);
        assert!(body.validity().is_empty(), "{squares:?}: {:?}", body.validity());
        assert_eq!(crossing(&body).map(|c| c.is_some()), Ok(false), "{squares:?}");
        for past in [(-50.0, 0.0), (40.0, 90.0)] {
            let beyond = box_solid(v(-50.0, -50.0, past.0), v(50.0, 50.0, past.1)).unwrap();
            let there = boolean(&body, &beyond, BoolOp::Intersect).unwrap();
            assert!(there.is_none(), "{squares:?}: a part of it lies from {} to {}", past.0, past.1);
        }
    }
}

/// What this adapter doesn't ask of scx says so by name, and where solidcore may step in it makes it.
#[test]
fn what_is_not_asked_of_scx_says_why_and_solidcore_makes_it() {
    let cases: [(&str, &str, Build); 16] = [
        ("flat walls that lean", "as nets, and not as planes", || {
            sweep_with(&TOP, &full(square(5.0)), &[line(Vec3::ZERO, v(0.0, 0.0, 50.0))], &half())
        }),
        ("a spline", "free-form curve", || {
            let fit = vec![Vec3::ZERO, v(0.0, 0.0, 20.0), v(10.0, 0.0, 40.0)];
            let path = PointPath { pieces: vec![PointPiece::Spline { fit, reversed: false }] };
            sweep_point_path_with(&TOP, &full(circle(1.0)), &path, &SweepOptions::default())
        }),
        ("a twist round a corner", "path with corners", || {
            let twist = SweepOptions { twist: 0.5, ..SweepOptions::default() };
            let path = [line(Vec3::ZERO, v(0.0, 0.0, 50.0)), line(v(0.0, 0.0, 50.0), v(50.0, 0.0, 50.0))];
            sweep_with(&TOP, &full(square(5.0)), &path, &twist)
        }),
        ("a rail beside a profile part way along", "mm from the path's start", || {
            let rails = vec![vec![v(5.0, 0.0, 0.0), v(5.0, 0.0, 50.0)]];
            let railed = SweepOptions { rails, ..SweepOptions::default() };
            sweep_with(&at(10.0), &full(square(5.0)), &[line(Vec3::ZERO, v(0.0, 0.0, 50.0))], &railed)
        }),
        ("a side drawn as one spline in two pieces", "one curve", || {
            let wave = |x: f64| Vec2::new(x, 0.0);
            let bow = |a: f64, b: f64, up: [f64; 2]| Seg2::Cubic {
                p0: wave(a),
                p1: Vec2::new(a + (b - a) / 3.0, up[0]),
                p2: Vec2::new(b - (b - a) / 3.0, up[1]),
                p3: wave(b),
            };
            let (far, near) = (Vec2::new(12.0, 8.0), Vec2::new(0.0, 8.0));
            let side = |a: Vec2, b: Vec2| Seg2::Line { a, b };
            let segs = vec![bow(0.0, 6.0, [-1.0, -1.0]), bow(6.0, 12.0, [1.0, 1.0]), side(wave(12.0), far), side(far, near), side(near, wave(0.0))];
            sweep(&TOP, &full(Loop2 { segs }), &[line(Vec3::ZERO, v(0.0, 0.0, 20.0))])
        }),
        ("a side drawn as two lines in a row", "one curve", || {
            let halves = polygon(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
            sweep(&TOP, &full(halves), &[line(Vec3::ZERO, v(0.0, 0.0, 20.0))])
        }),
        ("a loft through three circles", "three or more sections with curves", || {
            loft(&[(TOP, circle(20.0)), (at(5.0), circle(10.0)), (at(40.0), circle(20.0))])
        }),
        ("a loft along a rail with corners", "a guide rail that bends", || beside(&[(0.0, 30.0), (30.0, 20.0), (0.0, 30.0)])),
        ("a loft along a rail with rounded corners", "a guide rail that bends", || {
            // Each corner in seven chords of a radius of 1, no two of them more than 5 degrees apart.
            let turn = (0..7).map(|i| (5.0 * f64::from(i), 5.0_f64.to_radians()));
            let way: Vec<(f64, f64)> =
                [(0.0, 30.0)].into_iter().chain(turn.clone()).chain([(30.0, 20.0)]).chain(turn.rev()).chain([(0.0, 30.0)]).collect();
            beside(&way)
        }),
        ("a loft of rings", "a section has holes", || {
            let ring = Region2 { outer: circle(10.0), holes: vec![circle(5.0)] };
            loft_regions(&[(TOP, ring.clone()), (at(20.0), ring)])
        }),
        ("a loft scaled by two rails", "two guide rails", || {
            let sections = [(TOP, circle(10.0)), (at(20.0), circle(10.0))];
            loft_with_rails(&sections, &[upright(10.0), upright(-10.0)], RailFit::Scale)
        }),
        ("a loft stretched by two rails", "two guide rails", || {
            let sections = [(TOP, circle(10.0)), (at(20.0), circle(10.0))];
            loft_with_rails(&sections, &[upright(10.0), upright(-10.0)], RailFit::Stretch)
        }),
        ("a loft to a point along two rails", "two guide rails", || {
            let apex = v(0.0, 0.0, 30.0);
            let rails = [vec![v(10.0, 10.0, 0.0), apex], vec![v(-10.0, -10.0, 0.0), apex]];
            loft_to_point_with_rails(&TOP, &square(10.0), apex, &rails, RailFit::Stretch)
        }),
        ("a corner after most of a circle", "more than half a circle", || {
            // An arc of radius 30 in two pieces that turns by 335 degrees, and 20 straight out from its end.
            let way = |a: f64| v(a.cos(), a.sin(), 0.0);
            let turns = [0.0, 35.0_f64.to_radians(), 335.0_f64.to_radians()];
            let arc = |from: f64, to: f64| PathSeg::Arc { a: way(from) * 30.0, center: Vec3::ZERO, axis: Vec3::Z, angle: to - from };
            let out = way(turns[2]);
            let path = [arc(turns[0], turns[1]), arc(turns[1], turns[2]), line(out * 30.0, out * 50.0)];
            let side = Plane { origin: v(30.0, 0.0, 0.0), x: Vec3::Z, y: Vec3::X };
            sweep(&side, &full(polygon(&[(-1.0, -8.0), (1.0, -8.0), (1.0, 0.0), (-1.0, 0.0)])), &path)
        }),
        ("a corner after turns about two centres", "more than half a circle", || back_again(0.5, 30.0)),
        ("a corner after turns of two radii", "more than half a circle", || back_again(0.0, 28.0)),
    ];
    for (what, why, build) in cases {
        let refused = by_scx(build).err().unwrap_or_else(|| panic!("{what}: scx made it")).to_string();
        assert!(refused.contains(why) && refused.contains("doesn't do this with scx yet"), "{what}: {refused}");
        let made = asked::with(Arc::new(ScxKernel), build).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(made.held_body().is_none(), "{what}");
    }
}

/// A bar of 10 by 10 between level squares, along a rail 5 beside its middle whose chords lean from straight up
/// by so many degrees and are so long (scx issue 3674).
fn beside(way: &[(f64, f64)]) -> solidcraft_kernel::Result<Body> {
    let mut end = Vec3::ZERO;
    let mut rail = vec![v(5.0, 0.0, 0.0)];
    for (lean, long) in way {
        end += v(lean.to_radians().sin(), 0.0, lean.to_radians().cos()) * *long;
        rail.push(end + v(5.0, 0.0, 0.0));
    }
    loft_with_rails(&[(TOP, square(5.0)), (Plane { origin: end, ..TOP }, square(5.0))], &[rail], RailFit::Scale)
}

/// To a point a rail only sizes the one section, also round a corner: 20 wide at the foot, 16 at half the height of
/// 30 and nothing at its end, which is 15 (400 + 320 + 256) / 3 and 15 (256) / 3.
#[test]
fn a_loft_to_a_point_follows_a_rail_with_a_corner() {
    let rail = vec![v(10.0, 0.0, 0.0), v(8.0, 0.0, 15.0), v(0.0, 0.0, 30.0)];
    let made = by_scx(|| loft_to_point_with_rails(&TOP, &square(10.0), v(0.0, 0.0, 30.0), &[rail], RailFit::Scale)).unwrap();
    let volume = measure_mass(&made).unwrap().volume;
    assert!((volume - 6160.0).abs() < 1e-5 * 6160.0, "{volume}");
}

/// The same bar along a path that comes back beside its start about two centres: half a circle of radius 30,
/// `straight` on, 155 degrees of radius `second` and, round a sharp corner, 20 outwards.
fn back_again(straight: f64, second: f64) -> solidcraft_kernel::Result<Body> {
    let turn = 155.0_f64.to_radians();
    let (from, centre) = (v(-30.0, -straight, 0.0), v(second - 30.0, -straight, 0.0));
    let way = v((PI + turn).cos(), (PI + turn).sin(), 0.0);
    let mut path = vec![PathSeg::Arc { a: v(30.0, 0.0, 0.0), center: Vec3::ZERO, axis: Vec3::Z, angle: PI }];
    if straight > 0.0 {
        path.push(line(v(-30.0, 0.0, 0.0), from));
    }
    path.push(PathSeg::Arc { a: from, center: centre, axis: Vec3::Z, angle: turn });
    path.push(line(centre + way * second, centre + way * (second + 20.0)));
    let side = Plane { origin: v(30.0, 0.0, 0.0), x: Vec3::Z, y: Vec3::X };
    sweep(&side, &full(polygon(&[(-1.0, -8.0), (1.0, -8.0), (1.0, 0.0), (-1.0, 0.0)])), &path)
}

/// solidcore makes both of them right. By hand the section of 16 times its middle's way, 4 inside the path's,
/// and the corner's square of 8: 16 (26 pi + straight + (second - 4) 155 degrees + 20 + 8). scx 0.10.0 leaves
/// out 0.16 % and 0.53 %, without a word.
#[test]
fn a_path_that_comes_back_about_two_centres_stays_whole() {
    for (straight, second) in [(0.5, 30.0), (0.0, 28.0)] {
        let hand = 16.0 * (26.0 * PI + straight + (second - 4.0) * 155.0_f64.to_radians() + 28.0);
        let made = asked::with(Arc::new(ScxKernel), || back_again(straight, second)).unwrap();
        let volume = measure_mass(&made).unwrap().volume;
        assert!((volume - hand).abs() < 1e-6 * hand, "{straight}, {second}: {volume}, by hand {hand}");
    }
}

/// scx sweeps a closed path listed from the corner before the profile's to a body with nothing in it, and no
/// error (scx issue 4373): that is no result. solidcore doesn't make it either.
#[test]
fn an_empty_body_is_no_result() {
    let corners = [v(0.0, 30.0, 0.0), v(40.0, 30.0, 0.0), v(40.0, 0.0, 0.0), Vec3::ZERO, v(0.0, 30.0, 0.0)];
    let path: Vec<PathSeg> = corners.windows(2).map(|w| line(w[0], w[1])).collect();
    let side = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
    let profile = full(polygon(&[(-4.0, 0.0), (0.0, 0.0), (0.0, 4.0), (-4.0, 4.0)]));
    let refused = by_scx(|| sweep(&side, &profile, &path)).err().expect("nothing to sweep").to_string();
    assert!(refused.contains("an empty body"), "{refused}");
}

/// A rail may end up to a ten thousandth of the loft's size off its section, here 0.02 on a tube of radius
/// 100. scx is asked for 0.01 first, and where it takes the wider measure it is said how near the loft stays.
#[test]
fn a_loft_that_stays_off_its_rail_says_how_far() {
    let said = |off: f64| {
        let rail = vec![v(100.0, 0.0, 0.0), v(100.0 + off, 0.0, 200.0)];
        let (made, notes) =
            asked::noting(|| by_scx(|| loft_with_rails(&[(TOP, circle(100.0)), (at(200.0), circle(100.0))], &[rail], RailFit::Scale)));
        let volume = measure_mass(&made.unwrap()).unwrap().volume;
        assert!((volume / (2e6 * PI) - 1.0).abs() < 1e-6, "{volume}");
        notes.into_iter().map(|note| note.text).collect::<Vec<_>>()
    };
    assert_eq!(said(0.005), Vec::<String>::new());
    assert_eq!(said(0.02), ["the loft stays within 0.02 mm of its guide rails, not nearer"]);
}
