//! tangency-labs/solidcraft#16686: when a round's trace cannot skin its fillet surface, the
//! flush notes the solver's status (`SurfSkinningFailure`) and stops before the rails get
//! their curves. Upstream's `CalcFilletGeom` then returns success with every trace point
//! processed, and a later step fails on the rails it never made (a null pointer, 1006, was
//! how the goldens case `sweep4-native-crash-sphere_diff_3cylinders-e30-r0.1` ended). The
//! solver's geometry step now fails, as `CreateFilletBrep` reports a failed `CalcFilletGeom`:
//! `SM_FILERR_EDGE_PROBLEM` (4) with status 10 at the edge.
//!
//! The case is `Fillet/bottle.smb`, edge 15 rounded r 0.1 (circular cross section, G1,
//! thumbweight 1): its flush's error is "the fillet surface could not be skinned"
//! (MEASURED; edge 23 at r 0.1 ends the same way).
//!
//! Until tangency-labs/solidcraft#30537 the case was the goldens one
//! `sweep5-sphere_diff_3cylinders-e29-r1.0`: `Fillet/sphere_diff_3cylinders.smb`, edge 29
//! rounded r 1, the edge where two of the sphere's three bores meet. That round could not be
//! skinned for a reason that was the trace's own: continued past the edge's end at the third
//! bore, the two bores come tangent at their crown, the round's two contacts become one point
//! there, and the trace marched through that point onto the other branch of the offsets'
//! intersection, which gave the surface sections of no width between its ends. The trace now
//! ends where the round closes up, and that round builds: the last test below holds it to
//! the rolling ball's surface and to the volume the ball removes, both derived here.
//! (Edge 30 at r 0.1, the goldens case `sweep4-native-crash-sphere_diff_3cylinders-e30-r0.1`
//! this began with, has not reached the skinning since #16373's projection changes: its
//! trace stops earlier, where the fillet touches the base surface's boundary a second time;
//! upstream's own error, solver status left `Unprocessed`; MEASURED; #16373 moved that row
//! from 1006 to 1001.)
//!
//! The first test pins where a real skinning failure is reported. It is not known to be a
//! regression case for the trace's refusal (the sphere's edge 29 was not: with the refusal
//! disabled it ended with the same (4, 10) note, and the bottle's edge was not measured that
//! way). The refusal's own sequences are pinned by `fillet_solver::p4`'s unit tests on
//! `UnmadeGeometry` and `c4_trace`, from the flush's flags
//! (`an_unmade_geometry_is_refused_before_the_cusp_recovery`,
//! `an_unmade_geometry_fails_unless_a_later_flush_makes_it`,
//! `a_trace_fails_only_for_its_own_unmade_geometry`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_geom::p1::{FilStatus, FilletSolverId};
use solidcore::geom::attribute::AttributeStore;
use solidcore::geom::vector2d::Point2;
use solidcore::mass::integrator::properties::{brep_volume_default, edge_length, face_area};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3, PI};
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::brep::p1;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::p7::read_from_file;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::database_io::FileType;
use solidcore::topology::edge;
use solidcore::topology::face::p2 as face;
use solidcore::topology::topology::NotifyRecords;
use solidcore::{Brep, Kernel};

/// An upstream test file read by the Rust reader, arena-named.
fn read(k: &mut Kernel, rel: &str) -> Option<Brep> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../upstream/TestFiles/pt_TestFiles")
        .join(rel);
    let Ok(bytes) = std::fs::read(&path) else {
        assert!(
            std::env::var_os("SOLIDCORE_REQUIRE_UPSTREAM").is_none(),
            "SOLIDCORE_REQUIRE_UPSTREAM is set and the upstream test file is missing: {}",
            path.display()
        );
        eprintln!("unavailable upstream test file: {}", path.display());
        return None;
    };
    let mut b = Brep::new_with_infinite_region().unwrap();
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let key = solidcore::topology::loopuse::notify_ref;
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &key,
        records: &mut records,
        next_key: 1 << 50,
    };
    read_from_file(k, &mut b, bytes, FileType::Ascii, false, &mut env).unwrap();
    b.use_arena_naming().unwrap();
    Some(b)
}

#[test]
fn a_fillet_surface_that_cannot_be_skinned_fails_the_solver_s_geometry() {
    let mut k = Kernel::default();
    let Some(mut b) = read(&mut k, "Fillet/bottle.smb") else {
        return;
    };
    let edge = p1::edges(&b, None).unwrap()[15];
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    s.prepare_constant_radius_edges(&mut k, &[edge], 0.1, 1, 1, 1.0)
        .unwrap();
    let result = s.do_fillet(&mut k);
    assert!(result.is_err(), "{result:?}");
    // the trace could not skin the fillet surface
    let solver = s.solver(FilletSolverId(0)).unwrap();
    assert_eq!(solver.base().status, FilStatus::SurfSkinningFailure);
    // reported where the solver's geometry is made, not by a later step on unmade rails
    let info = s.error_info();
    assert_eq!((info.code, info.status), (4, 10), "{info:?}");
    assert_eq!(info.comment, "Fillet Surface Computation Failure");
}

// ---- #30537: the round where two bores meet builds ----

/// The round's tolerance: its solver's approximation tolerance, 4 times the body's 1e-5
/// (`SetFilletParameters`).
const ROUND_TOL: f64 = 4e-5;

/// A bore of the sphere: its axis (a point and a unit direction) and its radius.
struct Bore {
    origin: Point3,
    axis: Vec3,
    radius: f64,
}

impl Bore {
    fn of(s: &Surface) -> Self {
        let SurfaceKind::Cone(cone) = s.kind() else {
            panic!("a bore is a cylinder");
        };
        assert!(cone.is_cylinder(), "a bore is a cylinder");
        let frame = cone.rev().position();
        Self {
            origin: frame.origin(),
            axis: frame.z_axis().unitize().unwrap(),
            radius: cone.bot_radius(),
        }
    }

    /// Distance of `x` from the axis.
    fn distance_to_axis(&self, x: Point3) -> f64 {
        let q = x - self.origin;
        (q - self.axis * q.dot(self.axis)).length()
    }
}

/// The centre of the ball of radius `r` resting in both bores' walls from outside, at the
/// angle `phi` round the first bore's axis, on the `side` (+-1) of the second's: the
/// point of the first bore's offset by `r` at `phi` whose height along its axis puts it on
/// the second's offset (a quadratic in the height). `None` where there is none.
fn ball_centre(bores: &[Bore; 2], r: f64, phi: f64, side: f64) -> Option<Point3> {
    let [a, b] = bores;
    let ex = (b.axis - a.axis * b.axis.dot(a.axis)).unitize().unwrap();
    let ey = a.axis.cross(ex);
    let at = a.origin + (ex * det::cos(phi) + ey * det::sin(phi)) * (a.radius + r);
    let q = at - b.origin;
    let u = q - b.axis * q.dot(b.axis);
    let w = a.axis - b.axis * a.axis.dot(b.axis);
    let (ww, uw) = (w.dot(w), u.dot(w));
    let disc = uw * uw - ww * (u.dot(u) - det::powi(b.radius + r, 2));
    (disc >= 0.0).then(|| at + a.axis * ((-uw + side * disc.sqrt()) / ww))
}

/// The largest `| |X - centre| - r |` over a grid of the whole surface `s` (its part past
/// the edge's ends included), the distance to the ball's centre minimised over the centre's
/// position (a grid of both sides, then golden section); and the rails' (v = min, max)
/// largest distance from the nearer bore's wall.
fn off_ball(k: &Kernel, s: &Surface, bores: &[Bore; 2], r: f64) -> (f64, f64) {
    let d = s.natural_uv_domain_with_nurb(k).unwrap();
    let n = 4096;
    let h = 2.0 * PI / f64::from(n);
    let (mut worst, mut rails) = (0.0f64, 0.0f64);
    for i in 0..=40 {
        for j in 0..=20 {
            let u = d.min().x + (d.max().x - d.min().x) * f64::from(i) / 40.0;
            let v = d.min().y + (d.max().y - d.min().y) * f64::from(j) / 20.0;
            let x = s.evaluate_point(k, Point2::new(u, v)).unwrap();
            if j == 0 || j == 20 {
                let off = |bore: &Bore| (bore.distance_to_axis(x) - bore.radius).abs();
                rails = rails.max(off(&bores[0]).min(off(&bores[1])));
            }
            let dist = |t: f64, side: f64| {
                ball_centre(bores, r, t, side).map_or(f64::INFINITY, |c| x.distance(c))
            };
            let (mut best, mut side) = (0, 1.0);
            for m in 0..n {
                for sd in [1.0, -1.0] {
                    if dist(f64::from(m) * h, sd) < dist(f64::from(best) * h, side) {
                        (best, side) = (m, sd);
                    }
                }
            }
            let (mut lo, mut hi) = (f64::from(best) * h - h, f64::from(best) * h + h);
            let g = 0.5 * (5f64.sqrt() - 1.0);
            for _ in 0..80 {
                let (m1, m2) = (hi - g * (hi - lo), lo + g * (hi - lo));
                if dist(m1, side) < dist(m2, side) {
                    hi = m2;
                } else {
                    lo = m1;
                }
            }
            worst = worst.max((dist(0.5 * (lo + hi), side) - r).abs());
        }
    }
    (worst, rails)
}

/// The n-point Gauss-Legendre nodes and weights on [-1, 1].
fn gauss(n: usize) -> Vec<(f64, f64)> {
    let legendre = |x: f64| {
        let (mut p0, mut p1) = (1.0, x);
        for k in 2..=n {
            let p2 = ((2 * k - 1) as f64 * x * p1 - (k - 1) as f64 * p0) / k as f64;
            p0 = p1;
            p1 = p2;
        }
        (p1, n as f64 * (x * p1 - p0) / (x * x - 1.0))
    };
    (0..n)
        .map(|i| {
            let mut x = det::cos(PI * (i as f64 + 0.75) / (n as f64 + 0.5));
            for _ in 0..100 {
                let (p, dp) = legendre(x);
                x -= p / dp;
            }
            let (_, dp) = legendre(x);
            (x, 2.0 / ((1.0 - x * x) * dp * dp))
        })
        .collect()
}

/// `int f` over [a, b], composite `m` panels of Gauss-Legendre `g`.
fn integrate(g: &[(f64, f64)], a: f64, b: f64, m: usize, f: &dyn Fn(f64) -> f64) -> f64 {
    let h = (b - a) / m as f64;
    let mut s = 0.0;
    for i in 0..m {
        let (lo, hi) = (a + h * i as f64, a + h * (i + 1) as f64);
        for &(x, w) in g {
            s += w * 0.5 * (hi - lo) * f(0.5 * (lo + hi) + 0.5 * (hi - lo) * x);
        }
    }
    s
}

/// The length of the edge where two of three equal bores of radius `big_r` at right angles
/// through one point meet, from the plane of their axes to the third bore:
/// `(R cos p, -R cos p, R sin p)` for p from 0 to pi/4 (bores about x and y, the third
/// about z), whose speed is `R sqrt(1 + sin^2 p)`.
fn edge_length_between_bores(big_r: f64) -> f64 {
    integrate(&gauss(20), 0.0, 0.25 * PI, 4, &|p| {
        big_r * (1.0 + det::powi(det::sin(p), 2)).sqrt()
    })
}

/// The first-order volume a round of radius `r` removes along that edge: the section of a
/// straight edge whose faces' normals are at the angle `a`, `r^2 (tan(a/2) - a/2)`, along
/// the edge's length. The walls' normals at `p` are `(cos p, 0, sin p)` and
/// `(0, -cos p, sin p)`, so `a = acos(sin^2 p)`, from 90 degrees down to 60. What it
/// leaves out is of the order `r / R` of it (the edge's and the walls' curvature, and the
/// oblique end at the third bore).
fn first_order_removed_volume(big_r: f64, r: f64) -> f64 {
    integrate(&gauss(20), 0.0, 0.25 * PI, 4, &|p| {
        let a = det::acos(det::powi(det::sin(p), 2));
        r * r * (det::tan(0.5 * a) - 0.5 * a) * big_r * (1.0 + det::powi(det::sin(p), 2)).sqrt()
    })
}

/// The volume a round of radius `r` removes along that edge.
///
/// The body there is what lies outside the three bores `y^2 + z^2 = R^2`,
/// `x^2 + z^2 = R^2` and `x^2 + y^2 = R^2`, and the edge is convex. The ball rests in the
/// first two walls from outside with its centre at `c(p) = (R + r)(cos p, -cos p, sin p)`.
/// Its contacts lie along `e1 = -(cos p, 0, sin p)` and `e2 = (0, cos p, -sin p)`, both
/// normal to `c'`, at the angle `acos(sin^2 p)` to each other. The round removes the
/// points of the body farther than `r` from the centre's path whose nearest point of the
/// path is `c(p)`: those of the plane normal to the path at `c(p)`, between the two
/// contact directions. So the removed points are `X = c(p) + s d(p, t)` with `d` the unit
/// direction at the fraction `t` of that angle and `s` from `r` to the nearer of the two
/// walls, and the volume is the integral of `|det(X_p, X_s, X_t)|`, which is
/// `s (c' + s d_p) . (d x d_t)`: a cubic in `s`, integrated in closed form, then
/// Gauss-Legendre over `t` (split where the nearer wall changes) and `p`.
///
/// The round ends at `p = 0` on the plane `z = 0` (normal to the edge there: the path's
/// normal plane at `p = 0`), and at the other end at the third bore, which cuts it
/// obliquely: there the part of each ray inside `x^2 + y^2 < R^2` is left out, and `p`
/// runs on to `pi/4 + 0.08`, past which every ray is inside the third bore from `s = r`
/// on (its last panels add nothing).
fn removed_volume(big_r: f64, r: f64) -> f64 {
    let (near, past) = (0.25 * PI - 0.08, 0.25 * PI + 0.08);
    removed_volume_over(big_r, r, &[(0.0, near, 32), (near, past, 400)])
}

/// [`removed_volume`]'s integral over the ranges of `p` given, each with its panels.
fn removed_volume_over(big_r: f64, r: f64, ranges: &[(f64, f64, usize)]) -> f64 {
    let rho = big_r + r;
    let centre = |p: f64| Vec3::new(rho * det::cos(p), -rho * det::cos(p), rho * det::sin(p));
    let centre_dp = |p: f64| Vec3::new(-rho * det::sin(p), rho * det::sin(p), rho * det::cos(p));
    // the direction at the fraction t of the opening, and its t derivative
    let dir = |p: f64, t: f64| {
        let e1 = Vec3::new(-det::cos(p), 0.0, -det::sin(p));
        let e2 = Vec3::new(0.0, det::cos(p), -det::sin(p));
        let om = det::acos(e1.dot(e2));
        let f2 = (e2 - e1 * e1.dot(e2)).unitize().unwrap();
        let (c, s) = (det::cos(t * om), det::sin(t * om));
        (e1 * c + f2 * s, (f2 * c - e1 * s) * om)
    };
    // the two s (ascending) where the ray c + s d crosses the wall of the bore about `axis`
    let crossings = |c: Vec3, d: Vec3, axis: usize| {
        let (c, d) = ([c.x, c.y, c.z], [d.x, d.y, d.z]);
        let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
        let a = d[i] * d[i] + d[j] * d[j];
        let half = c[i] * d[i] + c[j] * d[j];
        let disc = half * half - a * (c[i] * c[i] + c[j] * c[j] - big_r * big_r);
        (a > 0.0 && disc >= 0.0).then(|| ((-half - disc.sqrt()) / a, (-half + disc.sqrt()) / a))
    };
    // how far the ray runs before the wall of the bore about `axis`
    let reach = |c: Vec3, d: Vec3, axis: usize| match crossings(c, d, axis) {
        Some((s0, _)) if s0 > 0.0 => s0,
        Some((_, s1)) if s1 > 0.0 => s1,
        _ => f64::INFINITY,
    };
    let along = |p: f64, t: f64| {
        let (c, (d, d_t)) = (centre(p), dir(p, t));
        let h = 1e-3;
        let d_p = (dir(p - 2.0 * h, t).0 - dir(p + 2.0 * h, t).0
            + (dir(p + h, t).0 - dir(p - h, t).0) * 8.0)
            * (1.0 / (12.0 * h));
        let n = d.cross(d_t);
        let (a, b) = (centre_dp(p).dot(n), d_p.dot(n));
        let primitive = |s: f64| a * s * s / 2.0 + b * s * s * s / 3.0;
        let far = reach(c, d, 0).min(reach(c, d, 1));
        // outside the third bore
        let pieces = match crossings(c, d, 2) {
            Some((s0, s1)) => [(r, far.min(s0)), (r.max(s1), far)],
            None => [(r, far), (0.0, 0.0)],
        };
        pieces
            .iter()
            .filter(|(lo, hi)| hi > lo)
            .map(|&(lo, hi)| primitive(hi) - primitive(lo))
            .sum::<f64>()
            .abs()
    };
    let g = gauss(10);
    let section = |p: f64| {
        // the t where the nearer wall changes
        let first = |t: f64| {
            let (c, d) = (centre(p), dir(p, t).0);
            reach(c, d, 1) < reach(c, d, 0)
        };
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if first(mid) == first(0.0) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let t = 0.5 * (lo + hi);
        integrate(&g, 0.0, t, 8, &|t| along(p, t)) + integrate(&g, t, 1.0, 8, &|t| along(p, t))
    };
    ranges
        .iter()
        .map(|&(from, to, panels)| integrate(&g, from, to, panels, &section))
        .sum()
}

#[test]
fn the_volume_derivation_gives_the_spandrel_of_a_straight_right_angle() {
    // With the bores large the edge near p = 0 is straight and its walls at a right angle
    // (to r / R): the round removes the square less the quarter disc, (1 - pi/4) r^2,
    // along it. Bores of radius 1e6, r 1, p up to 1e-6: an edge 1 long.
    let (big_r, r, p) = (1e6, 1.0, 1e-6);
    let v = removed_volume_over(big_r, r, &[(0.0, p, 1)]);
    let expect = (1.0 - 0.25 * PI) * r * r * big_r * p;
    assert!((v - expect).abs() < 1e-5 * expect, "{v} != {expect}");
}

#[test]
fn a_round_where_two_bores_meet_ends_its_trace_where_the_bores_come_tangent() {
    let mut k = Kernel::default();
    let Some(mut b) = read(&mut k, "Fillet/sphere_diff_3cylinders.smb") else {
        return;
    };
    let r = 1.0;
    let edge = p1::edges(&b, None).unwrap()[29];
    let walls = edge::faces(&b, edge, None).unwrap();
    assert_eq!(walls.len(), 2);
    let bores = [
        Bore::of(face::surface(&b, walls[0]).unwrap().unwrap()),
        Bore::of(face::surface(&b, walls[1]).unwrap().unwrap()),
    ];
    // the derivation's bores: equal, at right angles, the edge between the plane of their
    // axes and the third bore
    let big_r = bores[0].radius;
    assert!((bores[1].radius - big_r).abs() < 1e-6 * big_r);
    assert!(bores[0].axis.dot(bores[1].axis).abs() < 1e-6);
    let length = edge_length(&k, &b, edge, 1e-10).unwrap();
    let expect = edge_length_between_bores(big_r);
    assert!(
        (length - expect).abs() < 1e-5 * expect,
        "edge {length} != {expect}"
    );

    let counts = |b: &Brep| {
        (
            p1::faces(b, None).unwrap().len(),
            p1::edges(b, None).unwrap().len(),
            p1::vertices(b, None).unwrap().len(),
        )
    };
    assert_eq!(counts(&b), (8, 39, 25));
    let before = brep_volume_default(&k, &mut b, 1e-10).unwrap();
    {
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_constant_radius_edges(&mut k, &[edge], r, 1, 1, 1.0)
            .unwrap();
        s.do_fillet(&mut k).unwrap();
        let info = s.error_info();
        assert_eq!((info.code, info.status), (0, 0), "{info:?}");
    }
    let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
    assert!(check.lines().is_empty(), "{:?}", check.lines());
    assert!(is_manifold_solid(&b).unwrap());

    // two faces more: the round (the body's one spline or blend face), and the flat end
    // where the edge runs on unrounded (its one plane)
    assert_eq!(counts(&b), (10, 44, 28));
    let faces = p1::faces(&b, None).unwrap();
    let kind = |f| face::surface(&b, f).unwrap().unwrap().kind();
    let rounds: Vec<_> = faces
        .iter()
        .copied()
        .filter(|&f| {
            matches!(
                kind(f),
                SurfaceKind::BSpline(_) | SurfaceKind::ProceduralBlend(_)
            )
        })
        .collect();
    let ends: Vec<_> = faces
        .iter()
        .copied()
        .filter(|&f| matches!(kind(f), SurfaceKind::Plane(_)))
        .collect();
    assert_eq!((rounds.len(), ends.len()), (1, 1));

    let round = face::surface(&b, rounds[0]).unwrap().unwrap().clone();
    let (off, rails) = off_ball(&k, &round, &bores, r);
    assert!(off < ROUND_TOL, "the round is off the ball by {off:e}");
    assert!(rails < ROUND_TOL, "a rail is off its bore by {rails:e}");

    // the flat end is the section of a right angle: the square less the quarter disc; its
    // three sides (r, r and the arc) may each be the tolerance off
    let end = face_area(&k, &mut b, ends[0], 1e-10).unwrap();
    let expect = (1.0 - 0.25 * PI) * r * r;
    let allowed = ROUND_TOL * (2.0 + 0.5 * PI) * r;
    assert!((end - expect).abs() < allowed, "end face {end} != {expect}");

    // the volume. First order: the straight-edge section along the edge, good to r / R
    let area = face_area(&k, &mut b, rounds[0], 1e-10).unwrap();
    let removed = before - brep_volume_default(&k, &mut b, 1e-10).unwrap();
    let first_order = first_order_removed_volume(big_r, r);
    assert!(
        (removed - first_order).abs() < r / big_r * first_order,
        "removed {removed} != {first_order} to first order (off {:e}, allowed {:e})",
        removed - first_order,
        r / big_r * first_order
    );
    // and in full: two surfaces the tolerance apart over the round's face enclose at most
    // the tolerance times its area
    let expect = removed_volume(big_r, r);
    assert!(
        (removed - expect).abs() < ROUND_TOL * area,
        "removed {removed} != {expect} (off {:e}, allowed {:e})",
        removed - expect,
        ROUND_TOL * area
    );
}
