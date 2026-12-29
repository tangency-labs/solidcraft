//! SolidCraft's `smooth_edges_and_unfinished_tangent_chains_are_refused_saying_why`: the box
//! 60 x 40 x 20, its top back edge rounded 5, its top right edge rounded 3 alone, then the
//! upright (60, 40) rounded r alone. The upright runs on tangentially into the r 5 round's end
//! arc, and a blend run on there leaves the part, so it has no cap (#2656). Above
//! r = 5 - sqrt 21, where the rail reaches the arc's far end (60, 39.58, 17), the rail runs past
//! that end: the round goes on until it leaves the material.
//!
//! The body is convex, so the result is the rounded box cut by the upright's cylinder: at height
//! z the section's corner is X(z) = 60 up to z = 17, then on the r 3 round's arc, by Y(z) = 40 up
//! to z = 15, then on the r 5 round's arc, less the quarter disc about (60 - r, 40 - r).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test: the closed form uses roots
use solidcore::math::det;

mod common;

use common::{edge_at, kernel_copy, rel, volume};
use solidcore::kernel::UpstreamFixes;
use solidcore_ops::blend::tangent_chain;
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::make_cylinder;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{make_box, session, Body, CheckLevel};

/// The box with its two top edges rounded.
fn rounded() -> Body {
    session::set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
    let b = make_box([0.0; 3], [60.0, 40.0, 20.0]).unwrap();
    let e = edge_at(&b, [30.0, 40.0, 20.0]);
    blend(&b, Blend::Round, &[e], &[5.0], &[], Corners::Filled).unwrap();
    let e = edge_at(&b, [60.0, 20.0, 20.0]);
    blend(&b, Blend::Round, &[e], &[3.0], &[], Corners::Filled).unwrap();
    b
}

/// What the upright's round of radius `r` takes from the section at height `z`.
fn layer(z: f64, r: f64) -> f64 {
    let s = |h: f64, c: f64| (h * h - c * c).max(0.0).sqrt();
    let x = if z <= 17.0 {
        60.0
    } else {
        57.0 + s(3.0, z - 17.0)
    };
    let y = if z <= 15.0 {
        40.0
    } else {
        35.0 + s(5.0, z - 15.0)
    };
    let (a, b) = (x - (60.0 - r), y - (40.0 - r));
    if a <= 0.0 || b <= 0.0 || a * a + b * b <= r * r {
        return 0.0;
    }
    // the part of the corner [0, a] x [0, b] inside the disc: b to where the circle comes down
    // to height b, then under the circle
    let under = |t: f64| 0.5 * (t * s(r, t) + r * r * det::asin((t / r).min(1.0)));
    let x0 = s(r, b);
    a * b - (b * x0.min(a) + (under(a) - under(x0)).max(0.0))
}

/// What the round takes in all: constant to z = 15, Simpson's rule above.
fn taken(r: f64) -> f64 {
    let n = 100_000;
    let mut sum = 15.0 * layer(7.5, r);
    for (lo, hi) in [(15.0, 17.0), (17.0, 20.0)] {
        let h = (hi - lo) / f64::from(n);
        let mut s = layer(lo, r) + layer(hi, r);
        for i in 1..n {
            s += f64::from(if i % 2 == 1 { 4 } else { 2 }) * layer(lo + f64::from(i) * h, r);
        }
        sum += s * h / 3.0;
    }
    sum
}

#[test]
fn the_upright_round_runs_on_until_it_leaves_the_material() {
    // r 0.48 to 0.65 (#3062): where the round crosses the seam of the r 5 and r 3 rounds,
    // near (60, 40 - r, 17), the r 5 round's curve with the upright meets the r 3 round at a
    // grazing angle, so the vertex there is the three faces' common point
    for r in [2.0, 1.0, 0.7, 0.65, 0.6, 0.55, 0.5, 0.48, 0.45, 0.42] {
        let b = rounded();
        let v0 = volume(&b);
        let e = edge_at(&b, [60.0, 40.0, 8.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {}", report.text);
        let (_, brep) = kernel_copy(&b);
        assert_eq!(brep.face_list().len(), 9, "r {r}");
        let want = v0 - taken(r);
        assert!(rel(volume(&b), want) < 1e-8, "r {r}: {} {want}", volume(&b));
    }
}

/// #3062: at r 0.5 the edges at the vertex where the upright crosses the seam of the r 5 and
/// r 3 rounds lie on both their faces' surfaces along their last stretch (the continued
/// span, 1.2e-4 long, and on), within each edge's tolerance: measured at 200 points of the
/// last 1e-3 of each edge's length, by dropping each point on each face's surface.
#[test]
fn the_edges_at_the_grazing_crossing_lie_on_their_faces() {
    use solidcore::surface::surface::p4::NoObject;
    use solidcore::surface::surface::p5::DropPointOptions;
    use solidcore::topology::{edge, edgeuse, face, vertex};
    let r = 0.5;
    let b = rounded();
    let e = edge_at(&b, [60.0, 40.0, 8.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    let (k, brep) = kernel_copy(&b);
    let near = solidcore::math::Point3::new(60.0, 40.0 - r, 17.0);
    let mut seen = 0;
    for &e in brep.edge_list() {
        let curve = edge::curve(&brep, e).unwrap().unwrap();
        let ivl = edge::interval(&brep, e).unwrap();
        let ends = [
            (edge::start_vertex(&brep, e).unwrap(), ivl.min()),
            (edge::end_vertex(&brep, e).unwrap(), ivl.max()),
        ];
        for (v, at) in ends {
            let Some(v) = v else { continue };
            let p = vertex::point(&brep, v).unwrap();
            if p.distance(near) > 0.2 || (p.z - 17.0).abs() < 1e-6 {
                continue;
            }
            seen += 1;
            let tol = edge::tolerance(&brep, e).unwrap();
            let span = 1e-3 * ivl.length();
            for eu in edge::edgeuses(&brep, e, None, None).unwrap() {
                let f = edgeuse::p1::face(&brep, eu).unwrap().unwrap();
                let s = face::p2::surface(&brep, f).unwrap().unwrap();
                let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
                let mut worst = 0.0_f64;
                for i in 0..=200 {
                    let t = if at == ivl.min() {
                        at + span * f64::from(i) / 200.0
                    } else {
                        at - span * f64::from(i) / 200.0
                    };
                    let x = curve.evaluate_point(&k, t).unwrap();
                    let d = s
                        .drop_point::<NoObject>(&k, x, &dom, &DropPointOptions::default())
                        .unwrap();
                    worst = worst.max(d.gap);
                }
                assert!(
                    worst <= tol,
                    "{e:?} on {f:?}: {worst:e} off, tolerance {tol:e}"
                );
            }
        }
    }
    assert!(seen >= 3, "the crossing's three edges, found {seen}");
}

/// A wall 2 mm thick and 20 high on a plate 2 thick, bent by [`BENT`], the inner upright of its
/// bend rounded [`BEND`]: the inner foot is a line, an arc and a line on one curve. A cylinder of
/// radius [`HOLE`], its axis square to the plate on the wall's inner face line at the wall's end,
/// is cut `up` past the plate's top, all lengths times `scale`. The foot's first straight run
/// then ends on an upright of the cutout that stops `up` above the plate, below where a blend of
/// more than `up` meets the wall.
fn bent_wall(up: f64, scale: f64) -> Body {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
    session::set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
    let (s, c) = (det::sin(BENT), det::cos(BENT));
    let k = det::tan(BENT / 2.0);
    let end = [RUN + 60.0 * c, 60.0 * s];
    let corners: Vec<Vec2> = [
        [0.0, -1.0],
        [RUN + k, -1.0],
        [end[0] + s, end[1] - c],
        [end[0] - s, end[1] + c],
        [RUN - k, 1.0],
        [0.0, 1.0],
    ]
    .iter()
    .map(|p| Vec2::new(p[0] * scale, p[1] * scale))
    .collect();
    let segs = (0..corners.len())
        .map(|i| Seg2::Line {
            a: corners[i],
            b: corners[(i + 1) % corners.len()],
        })
        .collect();
    let region = Region2 {
        outer: Loop2 { segs },
        holes: Vec::new(),
    };
    let ground = Plane {
        origin: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::Y,
    };
    let at = |p: [f64; 3]| p.map(|x| x * scale);
    let wall = extrude_planar_regions(&ground, &[region], 0.0, 20.0 * scale).unwrap();
    let plate = make_box(at([0.0, -60.0, 0.0]), at([160.0, 120.0, 2.0])).unwrap();
    let part = boolean(plate, wall, BooleanOp::Union).unwrap().unwrap();
    let upright = edge_at(&part, at([RUN - k, 1.0, 10.0]));
    let bend = [BEND * scale];
    blend(&part, Blend::Round, &[upright], &bend, &[], Corners::Filled).unwrap();
    let hole = make_cylinder(at([0.0, 1.0, -1.0]), HOLE * scale, (3.0 + up) * scale).unwrap();
    boolean(part, hole, BooleanOp::Subtract).unwrap().unwrap()
}

const BENT: f64 = std::f64::consts::FRAC_PI_6;
const BEND: f64 = 6.0;
const HOLE: f64 = 10.0;
const RUN: f64 = 80.0;

/// What a blend of size `r` along the whole inner foot of [`bent_wall`] adds, whatever the
/// cutout's height: `height(d)` of it stands at the distance `d` from the wall, over the two
/// straight runs, less the cutout's half chord there, and over the bend's arc of radius
/// `BEND - d`. Simpson's rule in `t`, `d = r (1 - sin t)`, in which it is smooth.
fn foot_adds(r: f64, height: impl Fn(f64) -> f64) -> f64 {
    let straight = RUN + 60.0 - 2.0 * (1.0 + BEND) * det::tan(BENT / 2.0);
    let n = 2000;
    let step = std::f64::consts::FRAC_PI_2 / f64::from(n);
    let mut sum = 0.0;
    for i in 0..=n {
        let t = f64::from(i) * step;
        let d = r * (1.0 - det::sin(t));
        let length = straight - (HOLE * HOLE - d * d).sqrt() + BENT * (BEND - d);
        let weight = match i {
            0 => 1.0,
            _ if i == n => 1.0,
            _ if i % 2 == 1 => 4.0,
            _ => 2.0,
        };
        sum += weight * height(d) * length * r * det::cos(t);
    }
    sum * step / 3.0
}

/// Blends the inner foot of `part`, picked at `foot`, and returns what that adds.
fn blend_foot(part: &Body, kind: Blend, foot: [f64; 3], size: f64) -> f64 {
    let v0 = volume(part);
    let chain = tangent_chain(part, None, &[edge_at(part, foot)], &[], 0.01).unwrap();
    assert_eq!(chain.members.len(), 3);
    blend(part, kind, &chain.members, &[size], &[], Corners::Filled).unwrap();
    let report = part.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    volume(part) - v0
}

/// #38579: the foot of a bent wall beside a cutout that stops `up` above the plate. Every edge of
/// the foot is on one curve that is no line, so the straight run's end past the cutout's upright
/// was not seen as one, and each `up` between 0 and the radius was refused. On to 0 and past the
/// radius, and nearer to it than a loop's gap closes (the last), it was built before.
#[test]
fn the_foot_of_a_bent_wall_rounds_past_a_cutout_lower_than_the_round() {
    for (up, r) in [
        (0.05, 3.0),
        (0.5, 3.0),
        (1.0, 3.0),
        (2.0, 3.0),
        (2.9, 3.0),
        (1.0, 1.1),
        (1.0, 2.0),
        (1.0, 5.5),
        (0.0, 3.0),
        (3.1, 3.0),
        (2.9995, 3.0),
    ] {
        let part = bent_wall(up, 1.0);
        let added = blend_foot(&part, Blend::Round, [40.0, 1.0, 2.0], r);
        let want = foot_adds(r, |d| r - (r * r - (r - d) * (r - d)).max(0.0).sqrt());
        assert!(rel(added, want) < 1e-7, "up {up}, r {r}: {added} {want}");
    }
}

/// #38579: the same foot chamfered.
#[test]
fn the_foot_of_a_bent_wall_is_chamfered_past_a_cutout_lower_than_the_chamfer() {
    for (up, d) in [(1.0, 3.0), (2.0, 3.0), (1.0, 1.5)] {
        let part = bent_wall(up, 1.0);
        let added = blend_foot(&part, Blend::Chamfer, [40.0, 1.0, 2.0], d);
        let want = foot_adds(d, |at| d - at);
        assert!(rel(added, want) < 1e-7, "up {up}, d {d}: {added} {want}");
    }
}

/// #38579: the same part tiny, and huge, turned and far from the origin, where the curve's points
/// are rounded by more than a straight curve's own tolerance.
#[test]
fn the_foot_of_a_bent_wall_rounds_at_any_size_and_place() {
    let (s, c) = (det::sin(0.7), det::cos(0.7));
    for (scale, moved) in [(0.01, false), (1000.0, false), (1000.0, true)] {
        let part = bent_wall(1.0, scale);
        let mut foot = [40.0 * scale, scale, 2.0 * scale];
        if moved {
            // turned about X, then moved
            let [x, y, z] = foot;
            let to = [7e5, -4e5, 3e5];
            part.transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, c, s, 0.0],
                [0.0, -s, c, 0.0],
                [to[0], to[1], to[2], 1.0],
            ])
            .unwrap();
            foot = [x + to[0], c * y - s * z + to[1], s * y + c * z + to[2]];
        }
        let added = blend_foot(&part, Blend::Round, foot, 3.0 * scale) / det::powi(scale, 3);
        let want = foot_adds(3.0, |d| 3.0 - (9.0 - (3.0 - d) * (3.0 - d)).max(0.0).sqrt());
        assert!(
            rel(added, want) < 1e-6,
            "x {scale}, {moved}: {added} {want}"
        );
    }
}
