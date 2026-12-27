//! Regression test for WR-542 (the fork's tangency-labs/smlib@c0d74ee): both vertical
//! edges at one end of a 40 x 10 x 20 box rounded past half the box's width. Each
//! round's rail on the end face lies inside the band the other takes off it, and no
//! corner trims them (the edges share no vertex); upstream builds a body that is not
//! closed. The fillet is refused (no room), and a radius that fits still builds.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_executive::NoRoomReason;
use solidcore::boolean::api_brep::{boolean_difference, boolean_lists};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::Point3;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::EdgeId;
use solidcore::{Brep, Kernel};

fn round_the_end(radius: f64) -> solidcore::Result<()> {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 10.0, 20.0).unwrap();
    // the two vertical edges at x = 40
    let ends: Vec<_> = b
        .edges()
        .iter()
        .filter(|(_, e)| {
            let c = e.curve.as_ref().unwrap();
            let p = c.evaluate_point(&k, e.interval.min()).unwrap();
            let q = c.evaluate_point(&k, e.interval.max()).unwrap();
            (p.x - 40.0).abs() < 1e-9 && (q.x - 40.0).abs() < 1e-9 && (p.z - q.z).abs() > 1.0
        })
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ends.len(), 2, "the two vertical edges at x = 40");
    fillet_edges(&mut k, &mut b, &ends, radius, 1, 1, 1.0)
}

#[test]
fn wr_542_rounds_wider_than_half_the_end_are_refused() {
    assert!(round_the_end(6.0).is_err());
    round_the_end(4.0).unwrap();
}

// #13611: before many blends are built in one call, the band check tells whether a rail of
// one lies in the band of another, pair by pair. A pair whose boxes are apart is not sampled
// (#16645), but a hole's rim, a circle, had no box, so every pair of rims on one face was
// sampled: 15 points of one rail, each classified on the face, for each ordered pair. The
// rims are boxed now, and none of the pairs of rims far apart is sampled.
fn pick(k: &Kernel, b: &Brep, q: Point3) -> EdgeId {
    b.edges()
        .ids()
        .filter_map(|e| {
            edge_closest_point(k, b, e, q)
                .ok()
                .map(|c| (e, c.closest.distance))
        })
        .filter(|&(_, d)| d <= 0.1)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("edge")
        .0
}

/// A `w` x `h` x `t` plate with `nx` x `ny` through holes of radius `r` at `pitch`, the first
/// at (`pitch`, `pitch`), and a point on each hole's top rim.
fn plate(
    k: &mut Kernel,
    [w, h, t]: [f64; 3],
    [nx, ny]: [u32; 2],
    r: f64,
    pitch: f64,
) -> (Brep, Vec<Point3>) {
    let mut b = create_box(k, Point3::ZERO, w, h, t).unwrap();
    let mut rims = Vec::new();
    for j in 0..ny {
        for i in 0..nx {
            let (x, y) = (pitch * f64::from(i + 1), pitch * f64::from(j + 1));
            let hole = create_cylinder(k, Point3::new(x, y, -1.0), r, t + 2.0).unwrap();
            b = boolean_difference(k, b, hole).unwrap();
            rims.push(Point3::new(x + r, y, t));
        }
    }
    (b, rims)
}

/// Chamfers the edges through `rims` by `d` in one call: the reason it is refused, if it is.
fn try_chamfer(
    k: &mut Kernel,
    b: &mut Brep,
    rims: &[Point3],
    d: f64,
) -> Result<(), Option<NoRoomReason>> {
    let edges: Vec<EdgeId> = rims.iter().map(|&q| pick(k, b, q)).collect();
    let mut session = FilletSession::new(k, b).unwrap();
    session
        .prepare_constant_radius_edges(k, &edges, d, 0, 2, 0.0)
        .unwrap();
    let done = session.do_fillet(k);
    done.map_err(|_| session.error_info().no_room_reason())
}

/// Chamfers the edges through `rims` by `d` in one call, which builds.
fn chamfer(k: &mut Kernel, b: &mut Brep, rims: &[Point3], d: f64) {
    assert_eq!(try_chamfer(k, b, rims, d), Ok(()));
}

/// A 39 x 39 x 10 plate with 2 x 2 holes of radius 2, 13 apart, every top rim chamfered 0.5 in
/// one call: no pair of rims is sampled (12 on main, every ordered pair), and the volume is
/// Pappus's: each rim loses the triangle of legs 0.5 at radius `2 + 0.5 / 3`.
#[test]
fn hole_rims_far_apart_are_not_sampled_in_pairs() {
    use std::f64::consts::PI;
    let mut k = Kernel::default();
    let (mut b, rims) = plate(&mut k, [39.0, 39.0, 10.0], [2, 2], 2.0, 13.0);
    k.work_counters.reset();
    chamfer(&mut k, &mut b, &rims, 0.5);
    assert_eq!(k.work_counters.band_pairs_sampled(), 0);
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    let v = brep_volume(&k, &mut b, 1e-7, &attrs).unwrap();
    let want = 15210.0 - 4.0 * PI * 4.0 * 10.0 - 4.0 * 0.125 * 2.0 * PI * (2.0 + 0.5 / 3.0);
    assert!((v - want).abs() <= 1e-7 * want, "{v} vs {want}");
}

/// 3 x 3 holes of radius 3, 10 apart, every top rim chamfered 1: the rails are 2 apart, more
/// than the 1.41 a strip 1 wide can reach, so no pair is sampled (each hole's with all its
/// neighbours before the rails were bounded in pieces).
#[test]
fn hole_rims_just_clear_of_each_other_are_not_sampled_in_pairs() {
    let mut k = Kernel::default();
    let (mut b, rims) = plate(&mut k, [40.0, 40.0, 10.0], [3, 3], 3.0, 10.0);
    k.work_counters.reset();
    chamfer(&mut k, &mut b, &rims, 1.0);
    assert_eq!(k.work_counters.band_pairs_sampled(), 0);
}

/// Holes 2 from two sides of a plate, chamfered 1 with the top's outline: the strips touch, and
/// the outline's rail cuts the top into several faces. What the splits keep of the faces
/// changes nothing: with the kernel's shortcuts off the body is the same.
#[test]
fn strips_that_touch_the_outlines_build_the_same_without_what_the_splits_keep() {
    let build = |shortcuts: bool| {
        let mut k = Kernel {
            memoize_curve_caches: shortcuts,
            ..Kernel::default()
        };
        let (mut b, mut picks) = plate(&mut k, [35.0, 35.0, 10.0], [3, 3], 3.0, 10.0);
        picks.extend([
            Point3::new(35.0, 17.0, 10.0),
            Point3::new(17.0, 35.0, 10.0),
            Point3::new(0.0, 17.0, 10.0),
            Point3::new(17.0, 0.0, 10.0),
        ]);
        chamfer(&mut k, &mut b, &picks, 1.0);
        let store = AttributeStore::default();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let volume = brep_volume(&k, &mut b, 1e-7, &attrs).unwrap();
        let points: Vec<_> = b
            .vertices()
            .iter()
            .map(|(id, v)| (id, v.point.x, v.point.y, v.point.z))
            .collect();
        ((b.faces().len(), b.edges().len()), points, volume)
    };
    let (kept, plain) = (build(true), build(false));
    assert_eq!((kept.0, &kept.1), (plain.0, &plain.1));
    assert!((kept.2 - plain.2).abs() <= 1e-9 * plain.2);
}

/// Two holes of radius 2 whose centres are 4.6 apart, both top rims chamfered 0.5 in one call:
/// the strip of the top between them, 0.6 wide, is narrower than the two bands, so each rail
/// runs inside the other's band and the band check refuses, as on main. The rims' boxes are
/// close, so the pair is still sampled.
#[test]
fn hole_rims_whose_bands_overlap_are_sampled_and_refused() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::ZERO, 20.0, 12.0, 10.0).unwrap();
    let mut rims = Vec::new();
    for x in [7.7, 12.3] {
        let hole = create_cylinder(&mut k, Point3::new(x, 6.0, -1.0), 2.0, 12.0).unwrap();
        b = boolean_difference(&mut k, b, hole).unwrap();
        rims.push(Point3::new(x, 8.0, 10.0));
    }
    k.work_counters.reset();
    let refused = try_chamfer(&mut k, &mut b, &rims, 0.5);
    assert_eq!(refused, Err(Some(NoRoomReason::BandsOverlap)));
    assert!(k.work_counters.band_pairs_sampled() > 0);
}

/// Not a check: #13611's pegboard, a 400 x 500 x 5.25 board with 9 x 12 holes of diameter 12,
/// 40 apart, the top rims of 9, 36 and 108 of them chamfered 1 in one call
/// (`--ignored --nocapture`).
#[test]
#[ignore = "timing harness"]
fn pegboard_timings() {
    for n in [9, 36, 108] {
        let mut k = Kernel::default();
        let (mut b, rims) = plate(&mut k, [400.0, 500.0, 5.25], [9, 12], 6.0, 40.0);
        k.work_counters.reset();
        let t0 = std::time::Instant::now();
        chamfer(&mut k, &mut b, &rims[..n], 1.0);
        eprintln!(
            "timing {n} rims chamfer 1: {:.1} ms, {} pairs sampled",
            t0.elapsed().as_secs_f64() * 1e3,
            k.work_counters.band_pairs_sampled()
        );
    }
}

/// bnoa's #2811 plaque: `nx` x 6 holes of radius 1 through a 100 x 40 x 3 plate,
/// 3.25 apart along x and 6 along y, cut in one list boolean, with a point on each
/// hole's top rim.
fn plaque(k: &mut Kernel, nx: u32) -> (Brep, Vec<Point3>) {
    let plate = create_box(k, Point3::ZERO, 100.0, 40.0, 3.0).unwrap();
    let mut tools = Vec::new();
    let mut rims = Vec::new();
    for j in 0..6 {
        for i in 0..nx {
            let (x, y) = (3.0 + 3.25 * f64::from(i), 5.0 + 6.0 * f64::from(j));
            tools.push(create_cylinder(k, Point3::new(x, y, -1.0), 1.0, 5.0).unwrap());
            rims.push(Point3::new(x + 1.0, y, 3.0));
        }
    }
    let mut cut = boolean_lists(k, &[plate], &[], &tools, &[], 3)
        .unwrap()
        .breps;
    assert_eq!(cut.len(), 1);
    (cut.remove(0), rims)
}

/// The top rims of `rims` rounded 0.3 in one call, as `solid.fillet` asks for.
fn round_rims(k: &mut Kernel, b: &mut Brep, rims: &[Point3], r: f64) {
    let edges: Vec<EdgeId> = rims.iter().map(|&q| pick(k, b, q)).collect();
    let mut session = FilletSession::new(k, b).unwrap();
    session
        .prepare_constant_radius_edges(k, &edges, r, 1, 2, 0.0)
        .unwrap();
    let done = session.do_fillet(k);
    assert!(done.is_ok(), "{done:?}: {}", session.error_info().comment);
}

/// #2811: many hole rims filleted in one call. The rims are far apart, so their
/// bands are clear of each other; the cost of the round and the points its splits
/// classify must not grow with the square of the rims (`--ignored --nocapture`).
#[test]
#[ignore = "timing harness"]
fn plaque_rim_fillets_scaling() {
    for nx in [5, 10, 20, 30] {
        let mut k = Kernel::default();
        let (mut b, rims) = plaque(&mut k, nx);
        k.work_counters.reset();
        let t0 = std::time::Instant::now();
        round_rims(&mut k, &mut b, &rims, 0.3);
        eprintln!(
            "timing {} rims fillet 0.3: {:.1} ms, {} pairs sampled, {} split-face classifications, {} ball sections",
            rims.len(),
            t0.elapsed().as_secs_f64() * 1e3,
            k.work_counters.band_pairs_sampled(),
            k.work_counters.fillet_split_face_classifications(),
            k.work_counters.ball_sections()
        );
    }
}

/// #2811: many hole rims filleted in one call. Every split of the top face reaches
/// every rail and corner, but only the ones near the split-off face need a point
/// classified on it: three per rim here, where the update without the box classified
/// a point for every rail and vertex of every split (quadratic in the rims). The
/// volume is the plate's less its holes' cylinders and one fillet ring per rim: a
/// rim's round removes, in the plane through its axis, the `r` square at the rim less
/// the quarter disc centred `r` into the material; Pappus turns that area's centroid
/// about the hole's axis.
#[test]
fn hole_rim_fillets_far_apart_classify_only_their_split_face() {
    use std::f64::consts::PI;
    let mut k = Kernel::default();
    let (mut b, rims) = plaque(&mut k, 5);
    assert_eq!(rims.len(), 30);
    k.work_counters.reset();
    round_rims(&mut k, &mut b, &rims, 0.3);
    let classifications = k.work_counters.fillet_split_face_classifications();
    let bound = 8 * u64::try_from(rims.len()).unwrap();
    assert!(
        classifications <= bound,
        "{classifications} split-face classifications, at most {bound}"
    );
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    let v = brep_volume(&k, &mut b, 1e-7, &attrs).unwrap();
    let r = 0.3;
    let removed = r * r - PI * r * r / 4.0;
    // The square's centroid is r/2 out from the rim; the quarter disc's centre is r out,
    // and its own centroid lies 4r/(3 pi) back towards the rim.
    let centroid = (r * r * (r / 2.0) - (PI * r * r / 4.0) * (r - 4.0 * r / (3.0 * PI))) / removed;
    let ring = removed * 2.0 * PI * (1.0 + centroid);
    let holes = f64::from(u32::try_from(rims.len()).unwrap());
    let want = 100.0 * 40.0 * 3.0 - holes * PI * 3.0 - holes * ring;
    assert!((v - want).abs() <= 1e-6 * want, "{v} vs {want}");
}
