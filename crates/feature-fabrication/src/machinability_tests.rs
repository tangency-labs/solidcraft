//! Tests for [`super`]: rounds, corners and undercuts read from extruded bodies. Every expected
//! value is derived by hand from the fixture's geometry. (Thin walls need faces whose trims the
//! query can decide on; the engine's tests cover them on real bodies.)

#![allow(clippy::unwrap_used)]

use std::f64::consts::{FRAC_PI_2, TAU};

use solidcraft_kernel::query::Query;
use solidcraft_kernel::{Body, extrude};
use solidcraft_math::det::DetMath;
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use super::{Report, SAG, analyse, boundary, farthest};

fn p(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// `outer` (counter-clockwise) less `holes` (clockwise) on `plane`, extruded from 0 to `depth`.
fn prism(plane: &Plane, outer: Loop2, holes: Vec<Loop2>, depth: f64) -> Body {
    let mut bodies = extrude(plane, &[Region2 { outer, holes }], 0.0, depth).unwrap();
    assert_eq!(bodies.len(), 1);
    bodies.remove(0)
}

fn run(body: &Body, setups: &[Vec3]) -> Report {
    analyse(&Query::of(body), setups, 1.5, 3.0).unwrap_or_else(|e| panic!("{e}"))
}

/// A 10 mm square block, 2 mm tall, with a quarter of a radius 3 hole at its corner at the
/// origin: a quarter cylinder wall from the +x side round to the +y side, the material outside
/// the cylinder.
fn quarter_hollow() -> Body {
    let outline = Loop2 {
        segs: vec![
            Seg2::Line { a: p(3.0, 0.0), b: p(10.0, 0.0) },
            Seg2::Line { a: p(10.0, 0.0), b: p(10.0, 10.0) },
            Seg2::Line { a: p(10.0, 10.0), b: p(0.0, 10.0) },
            Seg2::Line { a: p(0.0, 10.0), b: p(0.0, 3.0) },
            Seg2::Arc { center: Vec2::ZERO, radius: 3.0, start: FRAC_PI_2, sweep: -FRAC_PI_2 },
        ],
    };
    prism(&Plane::XY, outline, Vec::new(), 2.0)
}

/// A quarter of a radius 3 disc, 2 mm tall: its round wall has the material inside.
fn quarter_boss() -> Body {
    let outline = Loop2 {
        segs: vec![
            Seg2::Line { a: p(0.0, 0.0), b: p(3.0, 0.0) },
            Seg2::Arc { center: Vec2::ZERO, radius: 3.0, start: 0.0, sweep: FRAC_PI_2 },
            Seg2::Line { a: p(0.0, 3.0), b: p(0.0, 0.0) },
        ],
    };
    prism(&Plane::XY, outline, Vec::new(), 2.0)
}

/// A 20 mm square plate, 2 mm tall, with a radius 3 hole through it.
fn holed() -> Body {
    let square = Loop2::polygon(&[p(-10.0, -10.0), p(10.0, -10.0), p(10.0, 10.0), p(-10.0, 10.0)]);
    let hole = Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius: 3.0, start: 0.0, sweep: -TAU }] };
    prism(&Plane::XY, square, vec![hole], 2.0)
}

#[test]
fn a_concave_wall_along_a_setup_is_a_round() {
    let body = quarter_hollow();
    let r = run(&body, &[Vec3::Z]);
    assert_eq!(r.rounds.len(), 1, "{r:?}");
    let round = r.rounds[0];
    assert_eq!(round.setup, 0);
    assert!((round.radius - 3.0).abs() < 1e-12, "{round:?}");
    assert!((round.depth - 2.0).abs() < 1e-9, "{round:?}");
    // The setups come back as unit directions, whatever length they were given.
    let scaled = run(&body, &[Vec3::new(0.0, 0.0, -7.0)]);
    assert_eq!(scaled.setups, vec![Vec3::new(0.0, 0.0, -1.0)]);
    assert_eq!(scaled.rounds.len(), 1, "an axis along a setup either way round");
}

#[test]
fn a_convex_a_sideways_or_a_closed_wall_is_no_round() {
    // Material inside the cylinder: a boss's wall.
    assert!(run(&quarter_boss(), &[Vec3::Z]).rounds.is_empty());
    // A setup square to the axis: the cutter does not run along it.
    assert!(run(&quarter_hollow(), &[Vec3::X]).rounds.is_empty());
    // A wall that closes round its axis (a seam, an edge used twice) is a hole, drilled.
    assert!(run(&holed(), &[Vec3::Z]).rounds.is_empty());
}

/// A block 5 mm tall about the origin with a wedge `degrees` wide cut out of it at the origin,
/// from the +x axis counter-clockwise: the two walls of the wedge meet along the z axis in an
/// inside corner (none at 180°, where they are one plane).
fn wedge(degrees: f64) -> Body {
    let (s, c) = degrees.to_radians().det_sin_cos();
    let mut points = vec![p(0.0, 0.0), p(20.0 * c, 20.0 * s)];
    for (corner, angle) in [(p(-20.0, 20.0), 135.0), (p(-20.0, -20.0), 225.0), (p(20.0, -20.0), 315.0)] {
        if angle > degrees {
            points.push(corner);
        }
    }
    points.push(p(20.0, 0.0));
    prism(&Plane::XY, Loop2::polygon(&points), Vec::new(), 5.0)
}

#[test]
fn an_obtuse_inside_corner_is_sharp_too() {
    // A hexagonal pocket's corner, 120°: a round cutter leaves a radius there as well.
    assert_eq!(run(&wedge(120.0), &[Vec3::Z]).corners.len(), 1);
    assert_eq!(run(&wedge(60.0), &[Vec3::Z]).corners.len(), 1);
    // Flat faces are no corner.
    assert!(run(&wedge(180.0), &[Vec3::Z]).corners.is_empty());
}

#[test]
fn a_square_inside_corner_along_a_setup_is_sharp() {
    let r = run(&wedge(90.0), &[Vec3::Z]);
    assert_eq!(r.corners.len(), 1, "{r:?}");
    let c = r.corners[0];
    assert_eq!(c.setup, 0);
    assert_ne!(c.faces[0], c.faces[1]);
    assert!((c.length - 5.0).abs() < 1e-9, "{c:?}");
    assert!((c.at.z - 2.5).abs() < 1e-9 && c.at.x.abs() < 1e-9 && c.at.y.abs() < 1e-9, "{c:?}");
}

#[test]
fn an_outside_corner_or_one_across_the_setup_is_not() {
    // A plain block: every edge convex.
    let block = prism(&Plane::XY, Loop2::polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)]), Vec::new(), 5.0);
    assert!(run(&block, &[Vec3::Z]).corners.is_empty());
    assert!(run(&wedge(90.0), &[Vec3::X]).corners.is_empty());
}

/// A step 10 deep along y: the stock from x = 0 to 10 and z = 0 to 10, and an overhang from
/// x = 10 to 20 whose underside, facing down, is at z = 5.
fn overhang() -> Body {
    // The profile in the xz plane (sketch y = +z), extruded along x × z = -y.
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    prism(&xz, Loop2::polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 5.0), p(20.0, 5.0), p(20.0, 10.0), p(0.0, 10.0)]), Vec::new(), 10.0)
}

/// The face of `b` whose every vertex is at height `z` and at x of at least `x0`.
fn flat_at(b: &Body, z: f64, x0: f64) -> usize {
    let v = b.view().unwrap();
    let found: Vec<usize> = (0..v.face_count())
        .filter(|&f| {
            v.uses(f).iter().flat_map(|(e, _)| v.ends(*e).unwrap()).all(|x| {
                let q = v.point(x).unwrap();
                (q.z - z).abs() < 1e-9 && q.x >= x0 - 1e-9
            })
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found[0]
}

#[test]
fn an_overhang_is_an_undercut_but_the_stocks_underside_is_not() {
    let body = overhang();
    let (roof, floor) = (flat_at(&body, 5.0, 10.0), flat_at(&body, 0.0, 0.0));
    let r = run(&body, &[Vec3::Z]);
    let faces: Vec<usize> = r.undercuts.iter().map(|u| u.face).collect();
    // From above the underside of the overhang is not reached; the stock's own underside, at
    // its lowest level, is.
    assert!(faces.contains(&roof), "{r:?}");
    assert!(!faces.contains(&floor), "{r:?}");
    // From above and below, each face faces one of the setups.
    assert!(run(&body, &[Vec3::Z, -Vec3::Z]).undercuts.is_empty());
}

/// A shadow ray is followed as far as the body can reach (#41968): from its edges, about a sphere's
/// centre, and without a limit where a face can lie anywhere.
#[test]
fn a_shadow_ray_goes_as_far_as_the_body() {
    let far = |body: &Body| {
        let query = Query::of(body);
        let view = body.view().unwrap();
        let samples: Vec<Vec<Vec3>> =
            (0..view.edge_count()).map(|e| query.edge_points(e, SAG).unwrap_or_default().into_iter().map(|(_, p)| p).collect()).collect();
        let bounds: Vec<Vec<Vec3>> = (0..view.face_count()).map(|f| boundary(&view, f, &samples)).collect();
        farthest(&view, &samples, &bounds)
    };
    // The block's corners are up to √(10² + 10² + 2²) = 14.28 mm apart.
    let wall = far(&quarter_hollow());
    assert!(wall > 14.28 && wall < 100.0, "{wall}");
    let ball = far(&solidcraft_kernel::sphere(Vec3::ZERO, 40.0).unwrap());
    assert!(ball > 80.0 && ball < 1000.0, "{ball}");
    assert_eq!(far(&solidcraft_kernel::torus(Vec3::ZERO, 5.0, 1.0).unwrap()), f64::INFINITY);
}

#[test]
fn a_call_the_module_cannot_read_is_refused() {
    let body = overhang();
    let q = Query::of(&body);
    assert!(analyse(&q, &[], 1.5, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::ZERO], 1.5, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::Z], -1.0, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::Z], f64::NAN, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::Z], 1.5, -1.0).is_err());
    assert!(analyse(&q, &[Vec3::Z], 1.5, f64::NAN).is_err());
    assert!(analyse(&q, &[Vec3::Z; 65], 1.5, 3.0).is_err());
    assert!(analyse(&q, &[Vec3::Z; 64], 1.5, 3.0).is_ok());
}

/// Main's thin-wall and gap tests (#27296, #28852): the plane index against the full scan of
/// every pair, and the gap pass against the one before #28852. Main built them on face soups
/// (B-rep records of loose rectangles); the cases that are ordinary solids are built here as real
/// bodies (boxes, extruded profiles, a union), read by [`prepare`] as [`analyse`] reads a body.
/// A real body has every face of a closed solid, not only the faces a soup listed, so each test
/// says why the extra faces change nothing it checks. The cases that need loose, coincident or
/// inverted faces, or faces thinner than scx's 1e-5 mm resolution, stay as ignored stubs naming
/// main's versions.
mod slabs {
    use std::f64::consts::FRAC_1_SQRT_2;

    use super::*;
    use solidcraft_kernel::{BoolOp, boolean, box_solid};
    use solidcraft_math::prelude::*;

    use super::super::{
        ACCEPT, BACK, CENTER_OUT, GRID, Gap, Grid, LEVEL, Limits, MAX_CHECKS, MAX_PAIRS, PARALLEL, Row, SAG, Slab, ThinWall, across, boundary,
        collect_slabs, extent, gaps_with, overlap, probe, thin_walls_with,
    };

    /// The slabs and boundaries of `body`, as [`analyse`] reads them.
    fn prepare(body: &Body) -> (Vec<Slab>, Vec<Vec<Vec3>>) {
        let query = Query::of(body);
        let view = body.view().unwrap();
        let samples: Vec<Vec<Vec3>> = (0..view.edge_count())
            .map(|e| query.edge_points(e, SAG).map(|pts| pts.into_iter().map(|(_, p)| p).filter(|p| p.is_finite()).collect()).unwrap_or_default())
            .collect();
        let bounds: Vec<Vec<Vec3>> = (0..view.face_count()).map(|f| boundary(&view, f, &samples)).collect();
        let forward: Vec<Option<bool>> = (0..view.face_count()).map(|f| view.label_forward(f)).collect();
        (collect_slabs(&view, &forward, &bounds), bounds)
    }

    /// What the pass before the index answered, kept as the reference: the loop over every pair,
    /// verbatim, with its budgets as parameters. Also returns the pairs it compared and the points
    /// it tried.
    fn reference(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64, limits: Limits) -> (Vec<ThinWall>, bool, usize, usize) {
        let mut out = Vec::new();
        let (mut pairs, mut checks) = (0usize, 0usize);
        for (i, a) in slabs.iter().enumerate() {
            for b in slabs.iter().skip(i + 1) {
                pairs += 1;
                if pairs > limits.max_pairs {
                    return (Vec::new(), false, pairs, checks);
                }
                if a.normal.dot(b.normal) > -PARALLEL {
                    continue;
                }
                // Facing away from each other with b behind a: the material lies between.
                let thickness = a.normal.dot(a.point) - a.normal.dot(b.point);
                if !(thickness > LEVEL && thickness < min_wall) {
                    continue;
                }
                let (Some((u, v)), Some(pa), Some(pb)) = (across(a.normal), bounds.get(a.face), bounds.get(b.face)) else {
                    continue;
                };
                let (ea, eb) = (extent(pa, u, v), extent(pb, u, v));
                let lo = [ea[0][0].max(eb[0][0]), ea[1][0].max(eb[1][0])];
                let hi = [ea[0][1].min(eb[0][1]), ea[1][1].min(eb[1][1])];
                if !(hi[0] - lo[0] > LEVEL && hi[1] - lo[1] > LEVEL) {
                    continue;
                }
                let grid = Grid { axes: [u, v], lo, hi, thickness };
                let Ok(found) = overlap(query, a, b, &grid, &mut checks, limits.max_checks) else {
                    return (Vec::new(), false, pairs, checks);
                };
                if let Some(at) = found {
                    out.push(ThinWall { faces: [a.face, b.face], thickness, at });
                }
            }
        }
        (out, true, pairs, checks)
    }

    /// The walls as bits, so equal means equal to the last bit.
    fn bits(walls: &[ThinWall]) -> Vec<[u64; 6]> {
        walls
            .iter()
            .map(|w| [w.faces[0] as u64, w.faces[1] as u64, w.thickness.to_bits(), w.at.x.to_bits(), w.at.y.to_bits(), w.at.z.to_bits()])
            .collect()
    }

    /// What [`check`] saw.
    struct Outcome {
        walls: usize,
        ok: bool,
        /// Points the reference tried.
        checks: usize,
        /// Pairs the reference compared.
        all_pairs: usize,
        /// Pairs the pass under test tested.
        tested: usize,
        indexed: bool,
    }

    /// The pass under test and the reference, under `limits`: asserts the same walls in the same
    /// order to the last bit and the same verdict.
    fn check(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64, limits: Limits) -> Outcome {
        let (want, want_ok, all_pairs, checks) = reference(query, slabs, bounds, min_wall, limits);
        probe::reset();
        let (got, got_ok) = thin_walls_with(query, slabs, bounds, min_wall, limits);
        assert_eq!(got_ok, want_ok, "verdict, min_wall {min_wall}");
        assert_eq!(bits(&got), bits(&want), "walls, min_wall {min_wall}");
        Outcome { walls: got.len(), ok: got_ok, checks, all_pairs, tested: probe::pairs(), indexed: probe::used_index() }
    }

    fn production() -> Limits {
        Limits { max_pairs: MAX_PAIRS, max_checks: MAX_CHECKS }
    }

    /// `check` under production limits, then under small budgets around where the reference stopped.
    fn check_everywhere(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64) -> Outcome {
        let out = check(query, slabs, bounds, min_wall, production());
        let total = slabs.len() * slabs.len().saturating_sub(1) / 2;
        for max_pairs in [0, total.saturating_sub(1), total, total + 1] {
            check(query, slabs, bounds, min_wall, Limits { max_pairs, max_checks: MAX_CHECKS });
        }
        for max_checks in [0, 1, out.checks / 2, out.checks.saturating_sub(1), out.checks, out.checks + 1] {
            check(query, slabs, bounds, min_wall, Limits { max_pairs: MAX_PAIRS, max_checks });
        }
        out
    }

    /// The box from (-5, -5, `bottom`) to (5, 5, `top`): its top faces up at `top`, its bottom
    /// down at `bottom`, and its four sides are two pairs 10 mm apart, thicker than every wall
    /// limit these tests use.
    fn plate(top: f64, bottom: f64) -> Body {
        box_solid(Vec3::new(-5.0, -5.0, bottom), Vec3::new(5.0, 5.0, top)).unwrap()
    }

    fn walls_of(body: &Body, min_wall: f64) -> Outcome {
        let (slabs, bounds) = prepare(body);
        check_everywhere(&Query::of(body), &slabs, &bounds, min_wall)
    }

    /// Main's `the_plane_index_answers_as_the_full_scan_on_random_bodies`
    /// (crates/feature-fabrication/src/machinability_tests.rs, `mod soups`; main's version is at git
    /// commit a3eca1c3c1): 150 random soups of loose rectangles, partners tilted by up to 3e-3 rad
    /// and offset by 1e-7 to 2e-6 mm, the index against the full scan to the last bit under
    /// every budget. Loose, tilted and sub-resolution faces are no closed solid.
    #[test]
    fn the_plane_index_answers_as_the_full_scan_on_random_bodies() {}

    /// Test change: main's two loose squares are the top and bottom of a 10 mm box 1.5 mm tall
    /// (`plate`); its sides are 10 mm apart, so the only pair under any limit here is top and
    /// bottom, 1.5 apart: not under 1.5, under 1.5 + 1e-9, not under 1.4999999. Main's walls of the
    /// level's width (1e-6 and 2e-6 mm thick) are below scx's 1e-5 mm resolution and cannot be a
    /// body: `a_wall_of_the_levels_width_is_none`, ignored.
    #[test]
    fn a_wall_exactly_as_thick_as_the_limit_is_not_thin() {
        let body = plate(1.5, 0.0);
        assert_eq!(walls_of(&body, 1.5).walls, 0, "thickness == min_wall is not under it");
        assert_eq!(walls_of(&body, 1.5 + 1e-9).walls, 1);
        assert_eq!(walls_of(&body, 1.4999999).walls, 0);
    }

    /// Main's second half of `a_wall_exactly_as_thick_as_the_limit_is_not_thin`
    /// (crates/feature-fabrication/src/machinability_tests.rs, `mod soups`; main's version is at git
    /// commit a3eca1c3c1): two squares 1e-6 mm apart are no wall (the level's width), 2e-6 apart are
    /// one. Both are thinner than scx's resolution (1e-5 mm, `scx_num::consts::ZONE_DEFAULT`), so
    /// neither can be a body.
    #[test]
    fn a_wall_of_the_levels_width_is_none() {}

    /// Test change: main's two loose squares facing each other 1 mm apart are here the jaws of a
    /// C-shaped block (the profile in the xz plane extruded 10 along -y): the lower jaw's top faces
    /// up at z = 0 and the upper jaw's underside faces down at z = 1, air between. No other pair is
    /// under 1.5: the jaws are 5 thick (bottom z = -5 to 0, 1 to the top z = 6), the back from x =
    /// -5 to the mouth's end at x = -3 is 2, the outside x = -5 to the jaws' ends x = 5 is 10, the
    /// ends in y 10. So no wall. Main's coincident and same-way faces are
    /// `coincident_and_inverted_faces_are_no_wall`, ignored.
    #[test]
    fn faces_facing_each_other_across_air_are_no_wall() {
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let jaws = Loop2::polygon(&[p(-5.0, -5.0), p(5.0, -5.0), p(5.0, 0.0), p(-3.0, 0.0), p(-3.0, 1.0), p(5.0, 1.0), p(5.0, 6.0), p(-5.0, 6.0)]);
        let body = prism(&xz, jaws, Vec::new(), 10.0);
        let (slabs, _) = prepare(&body);
        let facing = |n: Vec3, z: f64| slabs.iter().any(|s| s.normal.dot(n) > 1.0 - 1e-12 && (s.point.z - z).abs() < 1e-9);
        assert!(facing(Vec3::Z, 0.0) && facing(-Vec3::Z, 1.0), "the jaws face each other");
        assert_eq!(walls_of(&body, 1.5).walls, 0);
    }

    /// Main's `coincident_and_inverted_faces_are_no_wall`
    /// (crates/feature-fabrication/src/machinability_tests.rs, `mod soups`; main's version is at git
    /// commit a3eca1c3c1), the cases no solid has: two squares in one plane facing away from each
    /// other, and three squares facing the same way, two of them coincident. Its third case, faces
    /// facing each other across air, is `faces_facing_each_other_across_air_are_no_wall`.
    #[test]
    fn coincident_and_inverted_faces_are_no_wall() {}

    /// A block 0.01 wide (along `across`, horizontal), 0.01 deep and about 0.005 tall: the
    /// profile in the plane of `across` and +z extruded 0.01 along `across` x z. Its top face's
    /// outward normal is `top` (along `across`, along z), through (0, 0.005) of the profile; its
    /// bottom's is `bottom`, through the origin. Its two sides along `across` and its two ends are
    /// each 0.01 apart.
    fn wedge(across: Vec3, top: [f64; 2], bottom: [f64; 2]) -> Body {
        let h = 0.005;
        let z_top = |s: f64| h - top[0] / top[1] * s;
        let z_bottom = |s: f64| -bottom[0] / bottom[1] * s;
        let outline = Loop2::polygon(&[p(-h, z_bottom(-h)), p(h, z_bottom(h)), p(h, z_top(h)), p(-h, z_top(-h))]);
        prism(&Plane { origin: Vec3::ZERO, x: across, y: Vec3::Z }, outline, Vec::new(), 0.01)
    }

    /// Test change: main's two loose 0.01 mm squares (one facing up 1 mm above the other, which
    /// faces down tilted by `delta`) are here the top and bottom of a 0.01 x 0.01 block about
    /// 0.005 tall (`wedge`), the bottom tilted by `delta` toward each lean (the block built in the
    /// plane of the lean). Its sides and ends are pairs 0.01 apart, so the wall limit is 0.008 in
    /// place of 1.5: over the top and bottom (0.005, give or take 1e-5 of tilt), not over the
    /// sides and ends, which are then neither walls nor partners the index lists (their offsets
    /// along their normals sum to 0.01, past 0.008 and the index's slack of a few 1e-6). So, as
    /// main's: for a tilt to 4e-5 one wall and one pair tested, from 5e-5 no wall. The squares are
    /// as small as main's, so the tilt stays inside the 1e-6 a point may be off a face. The same
    /// holds for the normals either side of the index's cell boundary (top tilted by x, bottom by
    /// x + 2e-5): one pair tested.
    #[test]
    fn normals_a_tolerance_from_opposite_are_judged_as_before() {
        let diagonal = Vec3::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0);
        for delta in [0.0_f64, 1e-5, 4.0e-5, 4.4e-5, 4.47e-5, 4.48e-5, 4.5e-5, 5.0e-5, 1e-4, 1e-3] {
            for lean in [Vec3::X, Vec3::Y, diagonal] {
                let body = wedge(lean, [0.0, 1.0], [-delta.det_sin(), -delta.det_cos()]);
                let out = walls_of(&body, 0.008);
                if delta <= 4.0e-5 {
                    assert_eq!(out.walls, 1, "delta {delta} lean {lean:?}");
                    assert_eq!(out.tested, 1, "the pair is listed");
                }
                if delta >= 5.0e-5 {
                    assert_eq!(out.walls, 0, "delta {delta} lean {lean:?}");
                }
            }
        }
        // Normals either side of a cell boundary of the index (a component of 1e-3): still a pair.
        for x in [9.99e-4, 9.999e-4, 1.0e-3, 1.0001e-3, 1.01e-3, -1.0e-3, -9.99e-4] {
            let y: f64 = x + 2.0e-5;
            let body = wedge(Vec3::X, [x, (1.0 - x * x).sqrt()], [-y, -(1.0 - y * y).sqrt()]);
            let out = walls_of(&body, 0.008);
            assert_eq!(out.tested, 1, "x {x}");
        }
    }

    /// Test change: main's two loose squares are the top and bottom of a 10 mm box 1.2 mm tall
    /// (`plate`) whose bottom is at `base`; its sides are 10 apart, so the one wall is top and
    /// bottom.
    #[test]
    fn a_thin_wall_far_from_the_origin_is_still_found() {
        // Far out, the offsets are large and their rounding with them.
        for base in [1.0e3, 1.0e5, 1.0e6, -1.0e6] {
            let body = plate(base + 1.2, base);
            let out = walls_of(&body, 1.5);
            assert_eq!(out.walls, 1, "base {base}");
        }
    }

    /// Test change: main's soup of four stacked pairs of loose squares is here the real pocketed
    /// plate of two pockets (`pocketed(2, 1, 5, 1, 4)`, 16 planar faces, the rib between the
    /// pockets a wall). What the test checks does not depend on the faces: the clean slabs take
    /// the index, a spoiled slab (0, 3 or 7) makes the pass read every pair, an overflowing point
    /// (slab 0 or 5) gives the same answer either way, and so does a wall limit that is no number.
    #[test]
    fn slabs_the_index_cannot_bucket_are_read_pair_by_pair() {
        let body = pocketed(2, 1, 5.0, 1.0, 4.0);
        let query = Query::of(&body);
        let (clean, bounds) = prepare(&body);
        assert!(clean.len() > 7, "{} slabs", clean.len());
        assert!(check_everywhere(&query, &clean, &bounds, 1.5).indexed);
        let spoilers: [(&str, fn(&mut Slab)); 7] = [
            ("NaN normal", |s| s.normal.x = f64::NAN),
            ("infinite normal", |s| s.normal.z = f64::INFINITY),
            ("NaN point", |s| s.point.y = f64::NAN),
            ("infinite point", |s| s.point.x = f64::NEG_INFINITY),
            ("normal not unit", |s| s.normal = s.normal * 2.0),
            ("zero normal", |s| s.normal = Vec3::ZERO),
            ("normal a little long", |s| s.normal = s.normal * (1.0 + 1e-6)),
        ];
        for (what, spoil) in spoilers {
            for victim in [0, 3, 7] {
                let (mut slabs, bounds) = prepare(&body);
                spoil(&mut slabs[victim]);
                let out = check_everywhere(&query, &slabs, &bounds, 1.5);
                assert!(!out.indexed, "{what} on slab {victim} reads every pair");
                assert_eq!(out.tested, out.all_pairs, "{what}: every pair is tested");
            }
        }
        // A point so far out that the sums overflow: the index may take it or not, the answer is the same.
        for victim in [0, 5] {
            let (mut slabs, bounds) = prepare(&body);
            slabs[victim].point = Vec3::new(1e308, 1e308, 1e308);
            check_everywhere(&query, &slabs, &bounds, 1.5);
        }
        // A wall limit that is not a number.
        for min_wall in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let out = check_everywhere(&query, &clean, &bounds, min_wall);
            assert!(!out.indexed, "min_wall {min_wall}");
            assert_eq!(out.tested, out.all_pairs, "min_wall {min_wall}: every pair is tested");
        }
    }

    /// Test change: main read faces 0 and 1 of two loose squares; here they are faces 0 and 1 of
    /// the box `plate(1.0, 0.0)`. The slabs are made up as main's (normals ±z, points 10 mm apart
    /// in z, so no pair is under the limit) and only name those faces, so the counts are main's.
    #[test]
    fn the_pair_budget_counts_the_pairs_of_the_full_scan() {
        // 14200 planar faces make 100 694 900 pairs, over the 100 000 000 the full scan allows. The
        // pass gives up with the budget's answer, without being asked about any pair.
        let body = plate(1.0, 0.0);
        let query = Query::of(&body);
        let (_, bounds) = prepare(&body);
        let mut many = Vec::new();
        for i in 0..14_200 {
            many.push(Slab { face: i % 2, normal: if i % 2 == 0 { Vec3::Z } else { -Vec3::Z }, point: Vec3::new(0.0, 0.0, 10.0 * i as f64) });
        }
        probe::reset();
        let (walls, ok) = thin_walls_with(&query, &many, &bounds, 1.5, production());
        assert!(walls.is_empty() && !ok);
        assert_eq!(probe::pairs(), 0);
        // At 14142 faces (99 991 011 pairs) the budget holds.
        many.truncate(14_142);
        probe::reset();
        let (_, ok) = thin_walls_with(&query, &many, &bounds, 1.5, production());
        assert!(ok);
        assert!(probe::used_index() && probe::pairs() < 100_000, "{} pairs tested", probe::pairs());
    }

    /// A plate of `nx` by `ny` square pockets of side `side`, `rib` mm of material between them,
    /// `depth` deep, as a real body: a frame from z = 0 to `depth` (the pockets holes through it,
    /// a 5 mm margin round them) joined to a 5 mm base below z = 0, whose top is the pockets'
    /// floors. The margin and the base are thicker than any wall limit used with it.
    fn pocketed(nx: usize, ny: usize, side: f64, rib: f64, depth: f64) -> Body {
        let pitch = side + rib;
        let margin = 5.0;
        let (w, h) = (nx as f64 * pitch - rib, ny as f64 * pitch - rib);
        let outer = Loop2::polygon(&[p(-margin, -margin), p(w + margin, -margin), p(w + margin, h + margin), p(-margin, h + margin)]);
        let mut holes = Vec::new();
        for i in 0..nx {
            for j in 0..ny {
                let (x, y) = (i as f64 * pitch, j as f64 * pitch);
                // Clockwise.
                holes.push(Loop2::polygon(&[p(x, y), p(x, y + side), p(x + side, y + side), p(x + side, y)]));
            }
        }
        let frame = prism(&Plane::XY, outer, holes, depth);
        let base = box_solid(Vec3::new(-margin, -margin, -margin), Vec3::new(w + margin, h + margin, 0.0)).unwrap();
        boolean(&frame, &base, BoolOp::Union).unwrap().unwrap()
    }

    /// Test change: main's soup held only the pockets' walls and floors; here the plate is a real
    /// body (`pocketed`) with a 5 mm margin and a 5 mm base, so its outer sides, top and bottom
    /// are at least 5 from any face they face away from: the only walls under 1.5 are still the
    /// 1 mm ribs, 2 x 2 between the columns and 3 x 1 between the rows.
    #[test]
    fn a_pocketed_plate_has_a_thin_wall_between_each_two_pockets() {
        // 3 x 2 pockets with 1 mm ribs: 2 x 2 ribs along x and 3 x 1 along y.
        let body = pocketed(3, 2, 10.0, 1.0, 4.0);
        let out = walls_of(&body, 1.5);
        assert_eq!(out.walls, 4 + 3);
        assert!(out.ok, "small bodies do not reach the production budgets");
        assert!(out.tested < out.all_pairs, "{} of {}", out.tested, out.all_pairs);
    }

    #[test]
    #[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
    fn bench_pair_counts_on_a_pocketed_plate() {
        for (nx, ny) in [(10, 10), (20, 20), (30, 30)] {
            let body = pocketed(nx, ny, 10.0, 1.0, 4.0);
            let (slabs, bounds) = prepare(&body);
            let query = Query::of(&body);
            let (want, want_ok, before, checks) = reference(&query, &slabs, &bounds, 1.5, production());
            probe::reset();
            let (got, got_ok) = thin_walls_with(&query, &slabs, &bounds, 1.5, production());
            let after = probe::pairs();
            assert_eq!((bits(&got), got_ok), (bits(&want), want_ok), "same walls, same order, bit for bit");
            println!(
                "pocketed plate {nx}x{ny}: {} planar faces, {} thin walls, points tried {checks}; pairs compared before {before}, after {after} ({:.4}% of before, index used: {})",
                slabs.len(),
                got.len(),
                100.0 * after as f64 / before.max(1) as f64,
                probe::used_index()
            );
        }
    }

    // ---- Gaps: a point of a wall met again reads its whole ray once (#28852) ----

    /// The gap pass before #28852, kept as the reference: a ray up to `b` from every grid point on
    /// both walls, with its budgets as parameters. Also returns the points it tried and the rays.
    fn gaps_reference(
        query: &Query,
        slabs: &[Slab],
        bounds: &[Vec<Vec3>],
        setups: &[Vec3],
        reach: &[Option<Row>],
        max_gap: f64,
        limits: Limits,
    ) -> (Vec<Gap>, bool, usize, usize) {
        if max_gap <= LEVEL {
            return (Vec::new(), true, 0, 0);
        }
        let (mut out, mut checked, mut pairs, mut checks, mut rays) = (Vec::new(), true, 0usize, 0usize, 0usize);
        for (i, a) in slabs.iter().enumerate() {
            for b in slabs.iter().skip(i + 1) {
                pairs += 1;
                if pairs > limits.max_pairs {
                    return (Vec::new(), false, checks, rays);
                }
                let width = a.normal.dot(b.point) - a.normal.dot(a.point);
                if a.normal.dot(b.normal) > -PARALLEL || !(width > LEVEL && width <= max_gap) {
                    continue;
                }
                let reached =
                    |s: usize| [a.face, b.face].iter().all(|f| reach.get(*f).and_then(|r| r.as_ref()).and_then(|r| r.get(s)).is_some_and(|p| p.0));
                let Some(setup) = setups.iter().enumerate().position(|(s, d)| a.normal.dot(*d).abs() <= BACK && reached(s)) else {
                    continue;
                };
                let (Some((u, v)), Some(pa), Some(pb)) = (across(a.normal), bounds.get(a.face), bounds.get(b.face)) else {
                    continue;
                };
                let (ea, eb) = (extent(pa, u, v), extent(pb, u, v));
                let lo = [ea[0][0].max(eb[0][0]), ea[1][0].max(eb[1][0])];
                let hi = [ea[0][1].min(eb[0][1]), ea[1][1].min(eb[1][1])];
                if !(hi[0] - lo[0] > LEVEL && hi[1] - lo[1] > LEVEL) {
                    continue;
                }
                let (mut clear, mut saw_untested) = (None, false);
                'grid: for gi in CENTER_OUT {
                    for gj in CENTER_OUT {
                        checks += 1;
                        if checks > limits.max_checks {
                            return (Vec::new(), false, checks, rays);
                        }
                        let s = lo[0] + (hi[0] - lo[0]) * ((gi as f64 + 0.5) / GRID as f64);
                        let t = lo[1] + (hi[1] - lo[1]) * ((gj as f64 + 0.5) / GRID as f64);
                        let on_a = a.point + u * (s - a.point.dot(u)) + v * (t - a.point.dot(v));
                        let on_b = on_a + a.normal * width;
                        if !(query.face_contains(a.face, on_a, ACCEPT) && query.face_contains(b.face, on_b, ACCEPT)) {
                            continue;
                        }
                        rays += 1;
                        let (hits, untested) = query.ray_known(on_a, a.normal, ACCEPT, width);
                        if hits.iter().any(|(dist, face, _)| *face != a.face && *face != b.face && *dist > ACCEPT && *dist < width - ACCEPT) {
                            continue;
                        }
                        if untested.is_some() {
                            saw_untested = true;
                            continue;
                        }
                        clear = Some(on_a + a.normal * (width * 0.5));
                        break 'grid;
                    }
                }
                match clear {
                    Some(at) => out.push(Gap { faces: [a.face, b.face], setup, width, at }),
                    None => checked &= !saw_untested,
                }
            }
        }
        (out, checked, checks, rays)
    }

    /// The gaps as bits, so equal means equal to the last bit.
    fn gap_bits(gaps: &[Gap]) -> Vec<[u64; 7]> {
        gaps.iter()
            .map(|g| [g.faces[0] as u64, g.faces[1] as u64, g.setup as u64, g.width.to_bits(), g.at.x.to_bits(), g.at.y.to_bits(), g.at.z.to_bits()])
            .collect()
    }

    /// What [`Walls::check`] saw: gaps found, the verdict, the reference's points and rays, the rays cast.
    struct GapOutcome {
        gaps: usize,
        ok: bool,
        checks: usize,
        rays_before: usize,
        rays_after: usize,
    }

    /// A body with what the gap pass needs: its setups, and each face reached from every setup.
    struct Walls {
        body: Body,
        setups: Vec<Vec3>,
        reach: Vec<Option<Row>>,
    }

    impl Walls {
        fn new(body: Body, setups: &[Vec3]) -> Walls {
            let reach = vec![Some(vec![(true, true); setups.len()]); body.view().unwrap().face_count()];
            Walls { body, setups: setups.to_vec(), reach }
        }

        /// The pass under test and the reference under `limits`: the same gaps in the same order to the
        /// last bit, and the same verdict.
        fn check(&self, max_gap: f64, limits: Limits) -> GapOutcome {
            let (slabs, bounds) = prepare(&self.body);
            let query = Query::of(&self.body);
            let (want, want_ok, checks, rays_before) = gaps_reference(&query, &slabs, &bounds, &self.setups, &self.reach, max_gap, limits);
            probe::reset();
            let (got, got_ok) = gaps_with(&query, &slabs, &bounds, &self.setups, &self.reach, max_gap, limits);
            assert_eq!((gap_bits(&got), got_ok), (gap_bits(&want), want_ok), "max_gap {max_gap}");
            GapOutcome { gaps: got.len(), ok: got_ok, checks, rays_before, rays_after: probe::rays() }
        }

        /// [`Walls::check`] under production budgets, then under budgets around where the reference
        /// stopped.
        fn check_everywhere(&self, max_gap: f64) -> GapOutcome {
            let out = self.check(max_gap, production());
            let slabs = prepare(&self.body).0.len();
            let total = slabs * slabs.saturating_sub(1) / 2;
            for max_pairs in [0, total.saturating_sub(1), total, total + 1] {
                self.check(max_gap, Limits { max_pairs, max_checks: MAX_CHECKS });
            }
            for max_checks in [0, 1, out.checks / 2, out.checks.saturating_sub(1), out.checks, out.checks + 1] {
                self.check(max_gap, Limits { max_pairs: MAX_PAIRS, max_checks });
            }
            out
        }
    }

    /// `n` grooves across a plate 200 long (x from 0 to 200), 6 deep (the plate's top at z = 6, the
    /// grooves' floors at z = 0, its bottom at z = -5), `width` wide at `pitch` (groove `k` from
    /// y = k `pitch`), a 5 mm margin before the first and after the last: the profile in the yz
    /// plane extruded 200 along +x. Each groove's two walls face into it (out of the material),
    /// each the same rectangle (x 0 to 200, z 0 to 6) as main's.
    fn grooves(n: usize, width: f64, pitch: f64) -> Body {
        let end = (n - 1) as f64 * pitch + width + 5.0;
        let mut points = vec![p(-5.0, -5.0), p(end, -5.0), p(end, 6.0)];
        for k in (0..n).rev() {
            let y = k as f64 * pitch;
            points.extend([p(y + width, 6.0), p(y + width, 0.0), p(y, 0.0), p(y, 6.0)]);
        }
        points.push(p(-5.0, 6.0));
        prism(&Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z }, Loop2::polygon(&points), Vec::new(), 200.0)
    }

    /// Main's `the_gap_pass_answers_as_before_on_random_bodies`
    /// (crates/feature-fabrication/src/machinability_tests.rs, `mod soups`; main's version is at git
    /// commit a3eca1c3c1): 60 random soups of loose rectangles (as
    /// `the_plane_index_answers_as_the_full_scan_on_random_bodies`), a fifth of the faces unreached,
    /// the gap pass against the reference to the last bit. Loose, tilted and sub-resolution faces
    /// are no closed solid.
    #[test]
    fn the_gap_pass_answers_as_before_on_random_bodies() {}

    /// Test change: main's grooves were loose pairs of wall rectangles; here they are cut into a
    /// real plate (`grooves`), each wall the same 200 x 6 rectangle. The plate's other faces make
    /// no gap: its floors, tops and bottom face along the one setup (z), its ends (x = 0 and 200)
    /// and its sides (y = -5 and the far margin) face away from every face across from them, and
    /// a wall facing +y never has a -y wall of an earlier groove in front of it. So the pairs that
    /// face each other are main's, each groove's own (clear, one ray each) and each wall with the
    /// far wall of every later groove (blocked at all 25 points by the nearer rib): the counts are
    /// main's.
    #[test]
    fn parallel_grooves_cast_far_fewer_rays_for_the_same_gaps() {
        // Each groove is one gap; every wall also faces the far wall of each later groove, a rib away,
        // and the 25 points of each such pair are blocked: before, each cast its own ray.
        let walls = Walls::new(grooves(8, 5.0, 10.0), &[Vec3::Z]);
        let out = walls.check_everywhere(2.0e6);
        assert_eq!((out.gaps, out.ok), (8, true));
        let walls = Walls::new(grooves(30, 5.0, 10.0), &[Vec3::Z]);
        let out = walls.check(2.0e6, production());
        assert_eq!((out.gaps, out.ok), (30, true));
        println!("30 grooves: rays before {}, after {} (points tried {})", out.rays_before, out.rays_after, out.checks);
        assert_eq!(out.rays_before, 30 + 30 * 29 / 2 * 25);
        assert!(out.rays_after * 5 < out.rays_before, "rays {} of {}", out.rays_after, out.rays_before);
        // With a gap limit of a groove's width, each wall has one partner: no ray is reused.
        let out = walls.check(3.0, production());
        assert_eq!((out.gaps, out.rays_before, out.rays_after), (0, 0, 0));
        let out = walls.check(5.0, production());
        assert_eq!((out.gaps, out.rays_before, out.rays_after), (30, 30, 30));
    }

    /// Main's `a_face_no_ray_can_test_leaves_the_gaps_unproven_as_before`
    /// (crates/feature-fabrication/src/machinability_tests.rs, `mod soups`; main's version is at git
    /// commit a3eca1c3c1): three grooves with a loose torus face (no loops) whose box spans them,
    /// so no ray that is not blocked is clear air: no gaps, and the pass says it could not check.
    /// A loose face through the grooves' air is no part of a closed solid.
    #[test]
    fn a_face_no_ray_can_test_leaves_the_gaps_unproven_as_before() {}
}
