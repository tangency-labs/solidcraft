//! The closed bound of a curve's gap to a ball patch face (#21124,
//! `query::ball_patch_gap`): that it majorizes the distance to the patch, on patch edges and on
//! random curves, and the work it spares on a body whose every edge is rounded.
#![allow(clippy::disallowed_methods)] // closed-form oracles of the tests, not ops geometry
use super::*;
use solidcore::curve::curve::Curve as KCurve;
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::math::CPoint;
use solidcore::query::api_queries::surface_closest_point;
use solidcore::query::ball_patch_gap_bound;
use solidcore::surface::ball_patch::BallPatch;
use solidcore::surface::surface::Surface as KSurface;
use solidcore::Brep;
use solidcore::Vec3;

/// The pyramid on the rectangle (-10, -6, 0) to (10, 6, 0) with its apex at (0, 0, 12)
/// (brep-bench `fillet/rectangular-pyramid-all-edges`).
fn rectangular_pyramid_record() -> r::Brep {
    let points = [
        [-10.0, -6.0, 0.0],
        [10.0, -6.0, 0.0],
        [10.0, 6.0, 0.0],
        [-10.0, 6.0, 0.0],
        [0.0, 0.0, 12.0],
    ];
    let mut faces = vec![vec![3, 2, 1, 0]];
    for i in 0..4 {
        faces.push(vec![i, (i + 1) % 4, 4]);
    }
    polyhedron_record(&points, &faces)
}

/// The kernel's work rounding every edge of `rec` at `radius` and the result's record: as the
/// ops' blend does on the kernel's body (closed form where it applies), or `sessions`, the
/// fillet sessions' pass the closed form leaves it to (a quadrilateral patch of the ball at each
/// four-round corner, the faces then stitched).
fn rounded_work(rec: &r::Brep, radius: f64, mode: u8) -> (Kernel, Brep, r::Brep) {
    use crate::blend::{blend_on_body, Blend, BlendOptions, Corners, Turn};
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (mut b, _) = to_kernel(&mut k, rec, true).unwrap();
    let n = b.edge_list().len();
    let list: Vec<usize> = (0..n).collect();
    let each = vec![radius; n];
    let mut crossing = Vec::new();
    // (a swept turn is the sessions' alone: the closed form leaves it to them)
    let options = BlendOptions {
        turn: if mode == 2 {
            Turn::Swept
        } else {
            Turn::default()
        },
        contract: if mode == 1 {
            crate::Contract::Proved
        } else {
            crate::Contract::Closed
        },
        ..BlendOptions::default()
    };
    let made = blend_on_body(
        &mut k,
        &mut b,
        None,
        Blend::Round,
        &list,
        &each,
        &[],
        &[],
        Corners::Filled,
        options,
        &mut crossing,
    )
    .unwrap();
    assert!(made.is_ok(), "the rounds were refused: {:?}", made.err());
    let (record, _) = to_record(&mut k, &mut b).unwrap();
    (k, b, record)
}

/// A deterministic generator in `[0, 1)`.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 11) as f64) / ((1_u64 << 53) as f64)
    }
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / n, v[1] / n, v[2] / n]
}

fn at(c: [f64; 3], radius: f64, d: [f64; 3]) -> [f64; 3] {
    [
        c[0] + radius * d[0],
        c[1] + radius * d[1],
        c[2] + radius * d[2],
    ]
}

/// The ball patch between the three contacts `c + radius d` (the corner patch of the rounds'
/// ball), as the kernel's surface.
fn patch(k: &Kernel, c: [f64; 3], radius: f64, dirs: [[f64; 3]; 3]) -> KSurface {
    let contacts = dirs.map(|d| at(c, radius, d));
    let face = corner_face(k, c, radius, contacts, true).unwrap().unwrap();
    let k::Surface::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    } = &face.net
    else {
        panic!("a corner patch's net is a rational spline");
    };
    let nu = homogeneous.len();
    let nv = homogeneous[0].len();
    let (p, q) = (u_knots.len() - nu - 1, v_knots.len() - nv - 1);
    let rows: Vec<Vec<CPoint>> = homogeneous
        .iter()
        .map(|row| {
            row.iter()
                .map(|&[x, y, z, w]| CPoint { x, y, z, w })
                .collect()
        })
        .collect();
    let net = BSurface::from_data(
        nu - 1,
        nv - 1,
        p,
        q,
        u_knots.len() - 1,
        v_knots.len() - 1,
        &rows,
        u_knots,
        v_knots,
    )
    .unwrap();
    KSurface::from(BallPatch::create(&net, Vec3::new(c[0], c[1], c[2]), radius).unwrap())
}

type BSurface = BSplineSurface;

/// The kernel's B-spline of the rational form `(knots, homogeneous)`, every point moved from `c`
/// by the factor `scale` of its offset (a radial offset of a curve on the sphere about `c`).
fn spline(knots: &[f64], homogeneous: &[[f64; 4]], c: [f64; 3], scale: f64) -> BSplineCurve {
    let pw: Vec<CPoint> = homogeneous
        .iter()
        .map(|&[x, y, z, w]| CPoint {
            x: c[0] * w + scale * (x - c[0] * w),
            y: c[1] * w + scale * (y - c[1] * w),
            z: c[2] * w + scale * (z - c[2] * w),
            w,
        })
        .collect();
    let p = knots.len() - pw.len() - 1;
    BSplineCurve::from_data(3, pw.len() - 1, knots.len() - 1, p, &pw, knots).unwrap()
}

/// The arc about `centre` of `radius` from `p0` to `p1` as a B-spline.
fn arc_spline(
    centre: [f64; 3],
    radius: f64,
    p0: [f64; 3],
    p1: [f64; 3],
) -> Option<(Vec<f64>, Vec<[f64; 4]>)> {
    match arc(centre, radius, p0, p1)?.1 {
        k::Curve::RationalSpline { knots, homogeneous } => Some((knots, homogeneous)),
        _ => None,
    }
}

/// The largest nearest-point distance from `curve`'s points over `samples` equal steps to the
/// patch `surface` (each distance is that of a point found of the patch: at least the true one).
fn sampled_gap(k: &Kernel, surface: &KSurface, curve: &BSplineCurve, samples: usize) -> f64 {
    let c = KCurve::from(curve.clone());
    let (lo, hi) = (
        curve.knots(None).unwrap().0[0],
        *curve.knots(None).unwrap().0.last().unwrap(),
    );
    let mut most = 0.0_f64;
    for i in 0..=samples {
        let t = lo + (hi - lo) * (i as f64) / (samples as f64);
        let p = c.evaluate_point(k, t).unwrap();
        let near = surface_closest_point(k, surface, p).unwrap();
        most = most.max(p.distance(near.closest.point));
    }
    most
}

/// A face domain that holds the net's whole box.
fn everywhere() -> solidcore::geom::extent2d::Extent2d {
    solidcore::geom::extent2d::Extent2d::from_bounds(-1.0e9, -1.0e9, 1.0e9, 1.0e9)
}

fn interval(curve: &BSplineCurve) -> [f64; 2] {
    let (knots, _) = curve.knots(None).unwrap();
    [knots[0], *knots.last().unwrap()]
}

/// The bound on a patch's own sides (its rounds' end arcs, which are on the patch up to
/// rounding, tangent to the round): shown within the tolerance in a few pieces, where the
/// bisection took thousands.
#[test]
fn a_patchs_own_sides_are_within_the_tolerance_in_a_few_pieces() {
    let k = Kernel::default();
    let c = [1.0, -2.0, 3.0];
    let radius = 2.0;
    let dirs = [
        unit([1.0, 0.1, 0.0]),
        unit([0.0, 1.0, 0.2]),
        unit([0.1, 0.0, 1.0]),
    ];
    let s = patch(&k, c, radius, dirs);
    for (i, j) in [(0, 1), (1, 2), (2, 0)] {
        let (knots, h) =
            arc_spline(c, radius, at(c, radius, dirs[i]), at(c, radius, dirs[j])).unwrap();
        let curve = spline(&knots, &h, c, 1.0);
        let (bound, pieces) = ball_patch_gap_bound(
            &k,
            &s,
            &everywhere(),
            &curve,
            interval(&curve),
            [2.0e-7, f64::INFINITY],
        )
        .unwrap();
        let bound = bound.expect("a side of the patch is shown within the tolerance");
        assert!(bound <= 2.0e-7, "bound {bound}");
        assert!(pieces <= 12, "pieces {pieces}");
        let seen = sampled_gap(&k, &s, &curve, 200);
        // (the nearest point is found to about 1e-11 of distance: a point on the patch is that far
        // from where it is searched)
        assert!(
            bound >= seen - 1.0e-10,
            "side {i}-{j}: bound {bound} below the sampled gap {seen}"
        );
    }
}

/// A face whose parameters are the half of the net's box (a face split on the same net): the
/// bound measures the gap to that half, so a side of the patch off the half is not shown within
/// the tolerance by its being on the net, and a side in the half still is.
#[test]
fn a_face_on_half_of_the_net_is_measured_to_that_half() {
    use solidcore::geom::extent2d::Extent2d;
    let k = Kernel::default();
    let c = [1.0, -2.0, 3.0];
    let radius = 2.0;
    let dirs = [
        unit([1.0, 0.1, 0.0]),
        unit([0.0, 1.0, 0.2]),
        unit([0.1, 0.0, 1.0]),
    ];
    let s = patch(&k, c, radius, dirs);
    let half = Extent2d::from_bounds(0.0, 0.0, 0.5, 1.0);
    let (mut inside, mut refused) = (0, 0);
    for (i, j) in [(0, 1), (1, 2), (2, 0)] {
        let (knots, h) =
            arc_spline(c, radius, at(c, radius, dirs[i]), at(c, radius, dirs[j])).unwrap();
        let curve = spline(&knots, &h, c, 1.0);
        let target = [2.0e-7, f64::INFINITY];
        let (whole, _) =
            ball_patch_gap_bound(&k, &s, &everywhere(), &curve, interval(&curve), target).unwrap();
        assert!(whole.is_some(), "side {i}-{j} of the whole patch");
        let (part, _) =
            ball_patch_gap_bound(&k, &s, &half, &curve, interval(&curve), target).unwrap();
        if part.is_some() {
            inside += 1;
        } else {
            refused += 1;
        }
    }
    // (one side of the triangle is the half's edge u = 0; the others leave the half)
    assert_eq!((inside, refused), (1, 2));
    // a domain off the box, or empty: no answer
    let off = Extent2d::from_bounds(2.0, 2.0, 3.0, 3.0);
    let (knots, h) = arc_spline(c, radius, at(c, radius, dirs[0]), at(c, radius, dirs[1])).unwrap();
    let curve = spline(&knots, &h, c, 1.0);
    let (none, _) =
        ball_patch_gap_bound(&k, &s, &off, &curve, interval(&curve), [1.0, f64::INFINITY]).unwrap();
    assert!(none.is_none());
}

/// A side lifted off the sphere by a known offset: the bound majorizes the gap (the offset along
/// the radius) and is within the tolerance only where the gap is.
#[test]
fn the_bound_majorizes_a_lifted_side_and_refuses_one_past_the_tolerance() {
    let k = Kernel::default();
    let c = [0.0, 0.0, 0.0];
    let radius = 2.0;
    let dirs = [
        unit([1.0, 0.0, 0.3]),
        unit([0.0, 1.0, 0.3]),
        unit([-0.8, -0.8, 0.5]),
    ];
    let s = patch(&k, c, radius, dirs);
    let (knots, h) = arc_spline(c, radius, at(c, radius, dirs[0]), at(c, radius, dirs[1])).unwrap();
    for (lift, within) in [
        (1.0e-9, true),
        (2.0e-8, true),
        (3.0e-7, false),
        (1.0e-6, false),
    ] {
        let curve = spline(&knots, &h, c, 1.0 + lift);
        let gap = radius * lift;
        let (bound, _) = ball_patch_gap_bound(
            &k,
            &s,
            &everywhere(),
            &curve,
            interval(&curve),
            [2.0e-7, f64::INFINITY],
        )
        .unwrap();
        assert_eq!(bound.is_some(), within, "lift {lift}: {bound:?}");
        if let Some(b) = bound {
            assert!(b >= gap * (1.0 - 1.0e-9), "bound {b} below the gap {gap}");
            assert!(b <= 2.0e-7, "bound {b} past the target");
        }
    }
}

/// Random arcs, small circles of the sphere, lifted by a random offset, across and past the
/// patch's sides: every bound the closed form gives is above the sampled distance, and the
/// ones past the patch are measured to the patch, not to the whole sphere.
#[test]
fn the_bound_majorizes_the_sampled_gap_of_random_arcs() {
    let k = Kernel::default();
    let mut rng = Lcg(0x5eed_21124);
    let mut answered = 0;
    for _ in 0..80 {
        let c = [
            rng.next() * 4.0 - 2.0,
            rng.next() * 4.0 - 2.0,
            rng.next() * 4.0 - 2.0,
        ];
        let radius = 0.5 + rng.next() * 3.0;
        let axis = unit([rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5 + 0.2]);
        let around = |rng: &mut Lcg, spread: f64| {
            unit([
                axis[0] + spread * (rng.next() - 0.5),
                axis[1] + spread * (rng.next() - 0.5),
                axis[2] + spread * (rng.next() - 0.5),
            ])
        };
        let dirs = [
            around(&mut rng, 0.9),
            around(&mut rng, 0.9),
            around(&mut rng, 0.9),
        ];
        let det = {
            let [a, b, d] = dirs;
            a[0] * (b[1] * d[2] - b[2] * d[1]) - a[1] * (b[0] * d[2] - b[2] * d[0])
                + a[2] * (b[0] * d[1] - b[1] * d[0])
        };
        if det.abs() < 0.05 {
            continue;
        }
        let Ok(Some(_)) = corner_face(&k, c, radius, dirs.map(|d| at(c, radius, d)), true) else {
            continue;
        };
        let s = patch(&k, c, radius, dirs);
        // an arc between two points of the patch's span, a little past its sides at times
        let inside = |rng: &mut Lcg| {
            let w = [
                rng.next() * 1.15 - 0.15,
                rng.next() * 1.15 - 0.15,
                rng.next() * 1.15 - 0.15,
            ];
            let sum = w[0] + w[1] + w[2];
            if sum < 0.2 {
                return dirs[0];
            }
            unit([
                (w[0] * dirs[0][0] + w[1] * dirs[1][0] + w[2] * dirs[2][0]) / sum,
                (w[0] * dirs[0][1] + w[1] * dirs[1][1] + w[2] * dirs[2][1]) / sum,
                (w[0] * dirs[0][2] + w[1] * dirs[1][2] + w[2] * dirs[2][2]) / sum,
            ])
        };
        let (e0, e1) = (inside(&mut rng), inside(&mut rng));
        let (p0, p1) = (at(c, radius, e0), at(c, radius, e1));
        let Some((knots, h)) = arc_spline(c, radius, p0, p1) else {
            continue;
        };
        let lift = [0.0, 1.0e-9, 1.0e-8, 1.0e-7, 1.0e-6][(rng.next() * 5.0) as usize];
        let curve = spline(&knots, &h, c, 1.0 + lift * (rng.next() * 2.0 - 1.0));
        let (bound, _) = ball_patch_gap_bound(
            &k,
            &s,
            &everywhere(),
            &curve,
            interval(&curve),
            [1.0e-3, f64::INFINITY],
        )
        .unwrap();
        let Some(b) = bound else { continue };
        answered += 1;
        let seen = sampled_gap(&k, &s, &curve, 300);
        assert!(
            b >= seen - 1.0e-12,
            "bound {b} below the sampled gap {seen}"
        );
    }
    assert!(answered >= 30, "only {answered} random arcs were answered");
}

/// The work of showing every edge of a ball patch face of the rounded body within its tolerance
/// of the face: the pieces the bisection bounds and the pieces the closed bound does, on the
/// same calls (the edge's tolerance as the target, the floor as the cover gives it), and the
/// same calls through `curve_face_gap_bound` (the kernel's `curve_face_gap_bound_for_tests`),
/// which takes the closed bound first.
#[derive(Debug)]
struct GapWork {
    edges: usize,
    bisection_pieces: usize,
    closed_pieces: usize,
    answered: usize,
    /// How many of the cover's calls gave a bound within the edge's tolerance.
    within: usize,
    bisection_time: std::time::Duration,
    closed_time: std::time::Duration,
    /// What the counters of the kernel read after the calls through `curve_face_gap_bound`.
    hook: (u64, u64, u64),
}

fn gap_work(k: &Kernel, b: &Brep) -> GapWork {
    use solidcore::curve::curve::CurveKind;
    use solidcore::surface::surface::SurfaceKind;
    let mut w = GapWork {
        edges: 0,
        bisection_pieces: 0,
        closed_pieces: 0,
        answered: 0,
        within: 0,
        bisection_time: std::time::Duration::ZERO,
        closed_time: std::time::Duration::ZERO,
        hook: (0, 0, 0),
    };
    let before = (
        k.work_counters.ball_patch_gap_bounds(),
        k.work_counters.ball_patch_gap_pieces(),
        k.work_counters.face_gap_pieces(),
    );
    for e in b.edge_list().to_vec() {
        let rec = b.edge(e).unwrap();
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        let bs = match curve.kind() {
            CurveKind::BSpline(bs) => bs,
            CurveKind::Ellipse(el) => el.base(),
            _ => continue,
        };
        let range = [rec.interval.min(), rec.interval.max()];
        let tol = rec.tolerance;
        let enough = tol / (1.0 + 4.0 * f64::EPSILON);
        for f in solidcore::topology::edge::faces(b, e, None).unwrap() {
            let Some(surface) = b.face(f).unwrap().surface.as_ref() else {
                continue;
            };
            if !matches!(surface.kind(), SurfaceKind::BallPatch(_)) {
                continue;
            }
            w.edges += 1;
            let t = std::time::Instant::now();
            let (_, before) =
                solidcore::query::curve_surface_gap::curve_face_gap_bound_within_counted(
                    k,
                    b,
                    f,
                    bs,
                    range,
                    1.0e-3 * tol,
                    [enough, f64::INFINITY],
                )
                .unwrap();
            w.bisection_time += t.elapsed();
            let t = std::time::Instant::now();
            let (shown, after) = ball_patch_gap_bound(
                k,
                surface,
                &b.face(f).unwrap().uv_domain,
                bs,
                range,
                [enough, f64::INFINITY],
            )
            .unwrap();
            w.closed_time += t.elapsed();
            w.bisection_pieces += before;
            w.closed_pieces += after;
            w.answered += usize::from(shown.is_some());
            // the same call through the cover's entry
            let gap = solidcore::topology::edgeuse::p3::curve_face_gap_bound_for_tests(
                k,
                b,
                (curve, &rec.interval),
                f,
                tol,
                [tol, f64::INFINITY],
            )
            .unwrap();
            w.within += usize::from(gap.is_some_and(|g| g <= tol));
        }
    }
    w.hook = (
        k.work_counters.ball_patch_gap_bounds() - before.0,
        k.work_counters.ball_patch_gap_pieces() - before.1,
        k.work_counters.face_gap_pieces() - before.2,
    );
    w
}

/// Every edge of an octahedron and of a pyramid rounded: the pieces each ball patch edge costs
/// the bisection (some 3400 an edge, as the corner patch of the issue's cases), and the closed
/// bound's (a few): counts, with the times as an indication only.
#[test]
fn rounding_every_edge_spares_the_bisection_of_the_corner_patches() {
    for (name, rec, radius, patch_edges) in [
        ("octahedron", octahedron_record(10.0), 2.0, 36),
        ("pyramid", rectangular_pyramid_record(), 1.5, 18),
    ] {
        let (k, b, _) = rounded_work(&rec, radius, 0);
        let w = gap_work(&k, &b);
        eprintln!("COUNTS {name}: {w:?}");
        assert_eq!(w.edges, patch_edges);
        // every edge of every corner patch is shown within its tolerance, at once
        assert_eq!(w.answered, w.edges);
        assert_eq!(w.within, w.edges);
        assert!(w.closed_pieces <= 8 * w.edges, "{} pieces", w.closed_pieces);
        assert!(
            w.bisection_pieces >= 1000 * w.edges,
            "{} pieces",
            w.bisection_pieces
        );
        // and the cover's entry takes it: one bound each, no bisection
        assert_eq!(w.hook.0, w.edges as u64);
        assert_eq!(w.hook.2, 0);
    }
}

/// The kernel's counters of the stitch's cover, read on the rounding call alone.
#[derive(Debug)]
struct CoverCounts {
    /// Calls of `cover_joined_faces`.
    cover: u64,
    /// Closed bounds of a ball patch edge that answered.
    ball_bounds: u64,
    /// Pieces the closed bounds bounded.
    ball_pieces: u64,
    /// Pieces the bisection bounded.
    face_gap_pieces: u64,
}

/// The cube of side 10 with every edge rounded, `exact_round` active (no switch): the closed form
/// does not cover a corner of rounds of different radii, nor a swept turn, so the fillet sessions
/// build the corner's ball patch and the stitch covers its edges against it (`cover_joined_faces`).
/// Counts of the kernel's work on the rounding call, read as soon as it returns (the checks of
/// the result below call the same bounds on the same kernel), then (on the result) of the
/// bisection the ball patch edges would have taken against the closed bound's.
fn rounded_cube_counts(sizes: &[f64], turn: crate::blend::Turn) -> (CoverCounts, GapWork) {
    use crate::blend::{blend_on_body, Blend, BlendOptions, Corners};
    let rec = crate::make_box([0.0; 3], [10.0; 3])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (mut b, _) = to_kernel(&mut k, &rec, true).unwrap();
    let edges: Vec<usize> = (0..sizes.len()).collect();
    let options = BlendOptions {
        turn,
        ..BlendOptions::default()
    };
    let mut crossing = Vec::new();
    blend_on_body(
        &mut k,
        &mut b,
        None,
        Blend::Round,
        &edges,
        sizes,
        &[],
        &[],
        Corners::Filled,
        options,
        &mut crossing,
    )
    .unwrap()
    .unwrap();
    let c = &k.work_counters;
    let counts = CoverCounts {
        cover: c.cover_joined_faces_calls(),
        ball_bounds: c.ball_patch_gap_bounds(),
        ball_pieces: c.ball_patch_gap_pieces(),
        face_gap_pieces: c.face_gap_pieces(),
    };
    let w = gap_work(&k, &b);
    (counts, w)
}

/// Two inputs on main that reach a ball patch's cover with the closed form active: the cube with
/// one edge rounded wider than the others (a corner of different radii, which `exact_round` leaves
/// to the sessions), and the cube with every round turning swept. Before the closed bound each ball
/// patch edge of the result costs the bisection about 190 pieces (3412 for 18 edges, 4592 for 24) and the closed bound one.
#[test]
fn a_cube_rounded_by_the_sessions_covers_its_ball_patch_edges_in_one_piece_each() {
    use crate::blend::Turn;
    let mut mixed = vec![1.0; 12];
    mixed[0] = 1.5;
    for (name, sizes, turn, bisection_ceiling) in [
        ("mixed radii", mixed, Turn::Mitre, 1_000),
        ("swept", vec![1.0; 12], Turn::Swept, 50),
    ] {
        let (c, w) = rounded_cube_counts(&sizes, turn);
        eprintln!("CUBE {name}: {c:?} ; on the result: {w:?}");
        assert!(c.cover > 0, "{name}: the stitch covered no edge");
        assert!(
            c.ball_bounds > 0,
            "{name}: no ball patch edge reached the closed bound"
        );
        // measured 12 and 16 bounds in 12 and 16 pieces; room for a 3x margin
        assert!(c.ball_pieces <= 3 * c.ball_bounds.max(1) + 40, "{name}");
        // the bisection that is left is the other faces' (measured 658 and 0)
        assert!(
            c.face_gap_pieces <= bisection_ceiling,
            "{name}: {}",
            c.face_gap_pieces
        );
        // what the ball patch edges of the result would have cost the bisection
        assert!(w.edges > 0 && w.answered == w.edges, "{name}: {w:?}");
        assert!(w.closed_pieces * 20 < w.bisection_pieces, "{name}: {w:?}");
    }
}

// The two record builders of `tests.rs`, kept private there: copied, not shared, so this file
// adds tests beside the old ones without editing them.

/// The record of the convex polyhedron with corners `points` and faces `faces`, each a cycle
/// of corners counter-clockwise about its outward normal: each face on its plane with the
/// outward normal as the natural one, each edge a line used by its two faces.
fn polyhedron_record(points: &[[f64; 3]], faces: &[Vec<usize>]) -> r::Brep {
    let sub = |p: [f64; 3], q: [f64; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
    let dot = |p: [f64; 3], q: [f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let cross = |p: [f64; 3], q: [f64; 3]| {
        [
            p[1] * q[2] - p[2] * q[1],
            p[2] * q[0] - p[0] * q[2],
            p[0] * q[1] - p[1] * q[0],
        ]
    };
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<r::EdgeUseRef>> = Vec::new();
    let mut out = Vec::new();
    for (fi, cycle) in faces.iter().enumerate() {
        // the plane's axes square to each other, not of unit length: (u, v) of a point are its
        // projections over the axes' squared lengths
        let o = points[cycle[0]];
        let u = sub(points[cycle[1]], o);
        let normal = cross(u, sub(points[cycle[2]], o));
        let v = cross(normal, u);
        let uv = |p: [f64; 3]| [dot(sub(p, o), u) / dot(u, u), dot(sub(p, o), v) / dot(v, v)];
        let mut edges = Vec::new();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for k in 0..cycle.len() {
            let (p, q) = (cycle[k], cycle[(k + 1) % cycle.len()]);
            let (e, forward) = if let Some(e) = ends.iter().position(|&x| x == (q, p)) {
                (e, false)
            } else {
                ends.push((p, q));
                uses.push(Vec::new());
                (ends.len() - 1, true)
            };
            uses[e].push(r::EdgeUseRef {
                face: fi as u32,
                r#loop: 0,
                position: k as u32,
                upper: !forward,
            });
            let (s0, s1) = (uv(points[p]), uv(points[q]));
            for w in [s0, s1] {
                for i in 0..2 {
                    lo[i] = lo[i].min(w[i]);
                    hi[i] = hi[i].max(w[i]);
                }
            }
            edges.push(OrientedEdge {
                edge: e as u32,
                forward,
                pcurve: Curve2::Spline {
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![s0, s1],
                },
            });
        }
        out.push(r::Face {
            surface: r::Surface::Plane {
                origin: o,
                u_axis: u,
                v_axis: v,
            },
            nurbs: None,
            domain: [[lo[0], hi[0]], [lo[1], hi[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(p, q), uses)| r::Edge {
            curve: r::Curve::Line {
                start: points[p],
                end: points[q],
            },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [p as u32, q as u32],
            tolerance: 1e-7,
            uses,
        })
        .collect();
    let region = || r::Region {
        shells: vec![0],
        void: false,
    };
    let rec = r::Brep {
        version: r::VERSION,
        tolerance: 1e-7,
        regions: vec![region(), region()],
        shells: vec![Shell::Faces {
            faces: (0..faces.len() as u32)
                .map(|face| OrientedFace {
                    face,
                    forward: true,
                })
                .collect(),
            wires: Vec::new(),
        }],
        faces: out,
        edges,
        vertices: points
            .iter()
            .map(|&point| r::Vertex {
                point,
                tolerance: 1e-7,
            })
            .collect(),
    };
    rec.canonical().unwrap().brep
}

/// The octahedron `|x| + |y| + |z| <= a`: its six corners on the axes and its eight faces.
fn octahedron_record(a: f64) -> r::Brep {
    // corners 0..6: +x, -x, +y, -y, +z, -z
    let points: Vec<[f64; 3]> = (0..6)
        .map(|i| {
            let mut p = [0.0; 3];
            p[i / 2] = if i % 2 == 0 { a } else { -a };
            p
        })
        .collect();
    let mut faces = Vec::new();
    for sx in [0, 1] {
        for sy in [0, 1] {
            for sz in [0, 1] {
                let (x, y, z) = (sx, 2 + sy, 4 + sz);
                // counter-clockwise about the outward normal: x, y, z where the signs' product
                // is positive
                faces.push(if (sx + sy + sz) % 2 == 0 {
                    vec![x, y, z]
                } else {
                    vec![x, z, y]
                });
            }
        }
    }
    polyhedron_record(&points, &faces)
}
