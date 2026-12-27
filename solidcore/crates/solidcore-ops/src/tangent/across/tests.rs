//! Offsets on across smooth edges (#34046): closed-form lengths and points on extruded sheets.

use std::f64::consts::{FRAC_PI_2, PI};

use solidcore::math::det;
use solidcore_record::brep::Brep;
use solidcore_record::Vec3;

use super::{boundary_chain, chain_stops, AcrossOffset, SmoothFaces, StationEnd, MAX_LEGS};
use crate::curve::{arc_length, OffsetMeasure, OffsetSide};
use crate::query::Query;
use crate::sweep::{extrude, Curve, DraftCorner};
use crate::{Body, Error, Order};

/// SolidCraft's smooth-edge angle: half a degree.
const ANGLE: f64 = 0.008_726_646_259_971_648;
const TOL: f64 = 1e-4;

type OnFace<'a> = &'a dyn Fn(usize, [f64; 3]) -> bool;

/// [`super::offset_across_faces_legs`] on the region of `face`, read for it.
#[allow(clippy::too_many_arguments)]
fn offset_across_faces_legs(
    body: &Body,
    order: &Order,
    face: usize,
    curve: &solidcore_record::brep::Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    angle: f64,
    on_face: OnFace<'_>,
    max_legs: usize,
    measure: OffsetMeasure,
) -> crate::Result<AcrossOffset> {
    let on = SmoothFaces::of(body, order, face, angle)?;
    super::offset_across_faces_legs(
        &on, face, curve, range, distance, side, tolerance, on_face, max_legs, measure,
    )
}

/// [`super::offset_across_faces`], likewise.
#[allow(clippy::too_many_arguments)]
fn offset_across_faces(
    body: &Body,
    order: &Order,
    face: usize,
    curve: &solidcore_record::brep::Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    angle: f64,
    on_face: OnFace<'_>,
) -> crate::Result<AcrossOffset> {
    offset_across_faces_legs(
        body,
        order,
        face,
        curve,
        range,
        distance,
        side,
        tolerance,
        angle,
        on_face,
        MAX_LEGS,
        OffsetMeasure::Surface,
    )
}

/// [`super::ends_across_faces`], likewise.
#[allow(clippy::too_many_arguments)]
fn ends_across_faces(
    body: &Body,
    order: &Order,
    face: usize,
    curve: &solidcore_record::brep::Curve,
    range: [f64; 2],
    params: &[f64],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    angle: f64,
    on_face: OnFace<'_>,
    measure: OffsetMeasure,
) -> crate::Result<Vec<Option<StationEnd>>> {
    let on = SmoothFaces::of(body, order, face, angle)?;
    super::ends_across_faces(
        &on, face, curve, range, params, distance, side, tolerance, on_face, measure,
    )
}

/// [`super::stays_across_faces`], likewise.
#[allow(clippy::too_many_arguments)]
fn stays_across_faces(
    body: &Body,
    order: &Order,
    face: usize,
    curve: &solidcore_record::brep::Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    angle: f64,
    on_face: OnFace<'_>,
    measure: OffsetMeasure,
) -> crate::Result<()> {
    let on = SmoothFaces::of(body, order, face, angle)?;
    super::stays_across_faces(
        &on, face, curve, range, distance, side, tolerance, on_face, measure,
    )
}

/// Every point on its face: an untrimmed sheet's faces are their parameter boxes.
fn anywhere(_: usize, _: [f64; 3]) -> bool {
    true
}

fn line(a: [f64; 2], b: [f64; 2]) -> Curve {
    Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    }
}

/// The quarter arc R10 about (20, 10) from (20, 0) to (30, 10), tangent to the x axis at its start.
fn quarter() -> Curve {
    Curve::Arc {
        center: [20.0, 10.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 10.0,
        start: -FRAC_PI_2,
        end: 0.0,
    }
}

/// The profile extruded 10 along +z as a sheet, with its record.
fn sheet(profile: &[Curve]) -> (Body, Brep, Order) {
    let body = extrude(
        profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap();
    let (record, order) = body.to_record().unwrap();
    (body, record, order)
}

/// The record face through `p` and its edge nearest `e`.
fn pick(record: &Brep, p: [f64; 3], e: [f64; 3]) -> (usize, usize) {
    let q = Query::new(record);
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let face = q.faces_at(v(p), 1e-6).first().unwrap().1;
    let edge = (0..record.edges.len())
        .filter(|&i| record.edges[i].uses.iter().any(|u| u.face as usize == face))
        .min_by(|&a, &b| {
            let d = |i| q.edge_distance(i, v(e), 1e-6).unwrap_or(f64::INFINITY);
            d(a).total_cmp(&d(b))
        })
        .unwrap();
    (face, edge)
}

/// Edge `edge` offset `d` into face `face`: the side whose geodesics stay on the sheet.
fn offset(
    body: &Body,
    record: &Brep,
    order: &Order,
    face: usize,
    edge: usize,
    d: f64,
) -> crate::Result<AcrossOffset> {
    let e = &record.edges[edge];
    let try_side = |side| {
        offset_across_faces(
            body,
            order,
            face,
            e.parameters(),
            e.interval,
            d,
            side,
            TOL,
            ANGLE,
            &anywhere,
        )
    };
    try_side(OffsetSide::Left).or_else(|_| try_side(OffsetSide::Right))
}

fn length(o: &AcrossOffset) -> f64 {
    arc_length(&o.curve, None).unwrap()
}

fn ends(o: &AcrossOffset) -> [[f64; 3]; 2] {
    let (_, s) = crate::curve::samples_at_fractions(&o.curve, None, &[0.0, 1.0]).unwrap();
    [s[0].point, s[1].point]
}

/// The issue's sheet: a plane (0..20 along x) and a quarter cylinder R10 tangent to it at x = 20.
/// From the plane's bottom edge the chain runs on along the cylinder's bottom arc (tangent at
/// (20, 0, 0)) and stops at the sheet's two corners. Offset 5 up each face: on the plane the
/// line at z = 5, 20 long; on the cylinder the quarter circle R10 at z = 5 (a cylinder's
/// geodesics square to its base circle are its rulings), 10 pi / 2 long: 20 + 5 pi = 35.708 mm.
#[test]
fn the_issues_offset_runs_over_the_plane_and_the_cylinder() {
    let (body, record, order) = sheet(&[line([0.0, 0.0], [20.0, 0.0]), quarter()]);
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [10.0, 0.0, 0.0]);
    let chain = boundary_chain(&body, &order, face, edge, ANGLE).unwrap();
    assert_eq!(chain.pieces.len(), 2, "{chain:?}");
    let mut stops = chain.stops.clone();
    stops.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(stops.len(), 2, "{chain:?}");
    for (s, want) in stops.iter().zip([[0.0, 0.0, 0.0], [30.0, 10.0, 0.0]]) {
        assert!((0..3).all(|i| (s[i] - want[i]).abs() < 1e-6), "{chain:?}");
    }
    let mut total = 0.0;
    for p in &chain.pieces {
        let o = offset(&body, &record, &order, p.face, p.edge, 5.0).unwrap();
        assert!(!o.crossed, "{o:?}");
        for end in ends(&o) {
            assert!((end[2] - 5.0).abs() < 1e-3, "{end:?}");
        }
        total += length(&o);
    }
    assert!((total - (20.0 + 5.0 * PI)).abs() < 2e-3, "{total}");
}

/// The plane's left edge (x = 0) offset 25 into the plane: each geodesic runs 20 along the plane
/// to the smooth edge at x = 20 and 5 on along the cylinder, a ruling's worth of arc 5 / 10 rad
/// round the axis: the vertical line through (20 + 10 sin 0.5, 10 - 10 cos 0.5), 10 long.
#[test]
fn a_geodesic_runs_on_across_the_smooth_edge() {
    let (body, record, order) = sheet(&[line([0.0, 0.0], [20.0, 0.0]), quarter()]);
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [0.0, 0.0, 5.0]);
    let o = offset(&body, &record, &order, face, edge, 25.0).unwrap();
    assert!(o.crossed, "{o:?}");
    let (x, y) = (20.0 + 10.0 * det::sin(0.5), 10.0 - 10.0 * det::cos(0.5));
    for end in ends(&o) {
        assert!(
            (end[0] - x).abs() < 1e-3 && (end[1] - y).abs() < 1e-3,
            "{end:?} against ({x}, {y})"
        );
    }
    assert!((length(&o) - 10.0).abs() < 1e-3, "{}", length(&o));
    // every station's geodesic, the first and the last at the offset's ends, ended on the cylinder
    let stations = [o.ends[0], o.ends[o.ends.len() - 1]];
    for (e, end) in stations.iter().zip(ends(&o)) {
        assert!(
            (0..3).all(|i| (e.point[i] - end[i]).abs() < 1e-3),
            "{e:?} {end:?}"
        );
    }
    assert!(o.ends.iter().all(|e| e.face != face), "{:?}", o.ends);
    assert!(o.ends.windows(2).all(|w| w[0].t < w[1].t), "{:?}", o.ends);
}

/// From the cylinder's far edge (the vertical line through (30, 10)), offset 5 pi + 5 into the
/// cylinder: each geodesic runs the quarter circle's 10 pi / 2 = 5 pi round to the smooth edge at
/// (20, 0) and 5 on along the plane in -x: the vertical line through (15, 0), 10 long. The
/// crossing is from a curved leg, where the leg's end direction is the fit's.
#[test]
fn a_geodesic_runs_on_from_the_cylinder_onto_the_plane() {
    let (body, record, order) = sheet(&[line([0.0, 0.0], [20.0, 0.0]), quarter()]);
    let p = [
        20.0 + 10.0 * det::cos(-0.5),
        10.0 + 10.0 * det::sin(-0.5),
        2.0,
    ];
    let (face, edge) = pick(&record, p, [30.0, 10.0, 5.0]);
    let o = offset(&body, &record, &order, face, edge, 5.0 * PI + 5.0).unwrap();
    assert!(o.crossed, "{o:?}");
    for end in ends(&o) {
        assert!(
            (end[0] - 15.0).abs() < 1e-3 && end[1].abs() < 1e-3,
            "{end:?}"
        );
    }
    assert!((length(&o) - 10.0).abs() < 1e-3, "{}", length(&o));
}

/// A crease: two planes at a right angle (x = 0..20 along y = 0, then y = 0..20 along x = 20).
/// The chain from the first plane's bottom edge stops at both its ends, (0, 0, 0) and the
/// crease's foot (20, 0, 0); the left edge offset 25 would cross the crease at every station:
/// refused as leaving the surface, as a single face refuses it, so a caller keeps nothing past it.
#[test]
fn a_crease_stops_the_chain_and_the_offset() {
    let (body, record, order) = sheet(&[
        line([0.0, 0.0], [20.0, 0.0]),
        line([20.0, 0.0], [20.0, 20.0]),
    ]);
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [10.0, 0.0, 0.0]);
    let chain = boundary_chain(&body, &order, face, edge, ANGLE).unwrap();
    assert_eq!(chain.pieces.len(), 1, "{chain:?}");
    let mut stops = chain.stops.clone();
    stops.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(stops.len(), 2, "{chain:?}");
    assert!(
        (stops[1][0] - 20.0).abs() < 1e-6 && stops[1][1].abs() < 1e-6,
        "{chain:?}"
    );
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [0.0, 0.0, 5.0]);
    let e = &record.edges[edge];
    for side in [OffsetSide::Left, OffsetSide::Right] {
        let r = offset_across_faces(
            &body,
            &order,
            face,
            e.parameters(),
            e.interval,
            25.0,
            side,
            TOL,
            ANGLE,
            &anywhere,
        );
        assert!(
            r.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("leaves the surface")),
            "{r:?}"
        );
    }
}

/// Three faces: plane, quarter cylinder, plane (x = 30, y = 10..30). The chain from the first
/// plane's bottom edge runs over all three, and the offset 5 up is 20 + 5 pi + 20 = 55.708 mm.
#[test]
fn a_chain_of_three_faces() {
    let (body, record, order) = sheet(&[
        line([0.0, 0.0], [20.0, 0.0]),
        quarter(),
        line([30.0, 10.0], [30.0, 30.0]),
    ]);
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [10.0, 0.0, 0.0]);
    let chain = boundary_chain(&body, &order, face, edge, ANGLE).unwrap();
    assert_eq!(chain.pieces.len(), 3, "{chain:?}");
    let mut stops = chain.stops.clone();
    stops.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    assert_eq!(stops.len(), 2, "{chain:?}");
    for (s, want) in stops.iter().zip([[0.0, 0.0, 0.0], [30.0, 30.0, 0.0]]) {
        assert!((0..3).all(|i| (s[i] - want[i]).abs() < 1e-6), "{chain:?}");
    }
    let total: f64 = chain
        .pieces
        .iter()
        .map(|p| length(&offset(&body, &record, &order, p.face, p.edge, 5.0).unwrap()))
        .sum();
    assert!((total - (40.0 + 5.0 * PI)).abs() < 3e-3, "{total}");
}

/// Hostile input is refused, not a panic: a distance, a tolerance, an angle out of range, and a
/// face past the order.
#[test]
fn bad_input_is_refused() {
    let (body, record, order) = sheet(&[line([0.0, 0.0], [20.0, 0.0]), quarter()]);
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [10.0, 0.0, 0.0]);
    let e = &record.edges[edge];
    let go = |face: usize, d: f64, tol: f64, angle: f64| {
        offset_across_faces(
            &body,
            &order,
            face,
            e.parameters(),
            e.interval,
            d,
            OffsetSide::Left,
            tol,
            angle,
            &anywhere,
        )
    };
    for r in [
        go(face, -1.0, TOL, ANGLE),
        go(face, f64::NAN, TOL, ANGLE),
        go(face, 5.0, 0.0, ANGLE),
        go(face, 5.0, TOL, 2.0),
        go(99, 5.0, TOL, ANGLE),
    ] {
        assert!(matches!(r, Err(Error::Argument)), "{r:?}");
    }
    assert!(matches!(
        boundary_chain(&body, &order, face, 999, ANGLE),
        Err(Error::Argument)
    ));
    assert!(matches!(
        boundary_chain(&body, &order, face, edge, 0.0),
        Err(Error::Argument)
    ));
}

/// The left edge's offset 25 of [`a_geodesic_runs_on_across_the_smooth_edge`] with a hole in the
/// plane: the disc R2 about (16, 0, 5), which the caller's `on_face` says is off the plane. Each
/// geodesic runs along z = its station's height, so the stations with z in (3, 7) run over the
/// hole before the smooth edge: the offset leaves (the caller keeps the runs that stay), and the
/// stations from z = 0 to 2 still cross, to the same line as without the hole.
#[test]
fn a_geodesic_over_a_hole_leaves_before_the_smooth_edge() {
    let (body, record, order) = sheet(&[line([0.0, 0.0], [20.0, 0.0]), quarter()]);
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [0.0, 0.0, 5.0]);
    let plane = face;
    let holed = |f: usize, p: [f64; 3]| f != plane || (p[0] - 16.0).hypot(p[2] - 5.0) > 2.0;
    let e = &record.edges[edge];
    let at_z = |z: f64| {
        // the left edge runs along z: its parameter at height z
        let (_, s) =
            crate::curve::samples_at_fractions(e.parameters(), Some(e.interval), &[0.0, 1.0])
                .unwrap();
        let [z0, z1] = [s[0].point[2], s[1].point[2]];
        e.interval[0] + (e.interval[1] - e.interval[0]) * (z - z0) / (z1 - z0)
    };
    let go = |range: [f64; 2], side| {
        offset_across_faces(
            &body,
            &order,
            face,
            e.parameters(),
            range,
            25.0,
            side,
            TOL,
            ANGLE,
            &holed,
        )
    };
    let whole = go(e.interval, OffsetSide::Left).or_else(|_| go(e.interval, OffsetSide::Right));
    assert!(
        whole
            .as_ref()
            .err()
            .is_some_and(|e| e.to_string().contains("leaves the surface")),
        "{whole:?}"
    );
    let mut low = [at_z(0.0), at_z(2.0)];
    low.sort_by(f64::total_cmp);
    let o = go(low, OffsetSide::Left)
        .or_else(|_| go(low, OffsetSide::Right))
        .unwrap();
    assert!(o.crossed, "{o:?}");
    let (x, y) = (20.0 + 10.0 * det::sin(0.5), 10.0 - 10.0 * det::cos(0.5));
    for end in ends(&o) {
        assert!(
            (end[0] - x).abs() < 1e-3 && (end[1] - y).abs() < 1e-3,
            "{end:?} against ({x}, {y})"
        );
    }
    assert!((length(&o) - 2.0).abs() < 1e-3, "{}", length(&o));
}

/// Asking whether a sliver's geodesics stay shoots its two ends and makes no offset. On the holed
/// plane of [`a_geodesic_over_a_hole_leaves_before_the_smooth_edge`], the left edge by 25: a sliver
/// at z = 1 crosses onto the cylinder, one at z = 5 leaves over the hole. The one that stays reads,
/// for each end, at most the points of two legs and the crossing between them; the offset of the
/// same sliver, a fit of 17 stations and the 16 middles between them, reads more than ten times
/// that (a search for where an offset leaves asks about a hundred slivers).
#[test]
fn asking_whether_a_sliver_stays_shoots_only_its_ends() {
    use solidcore::curve::geodesic_across::LEG_SAMPLES;
    let (body, record, order) = sheet(&[line([0.0, 0.0], [20.0, 0.0]), quarter()]);
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [0.0, 0.0, 5.0]);
    let plane = face;
    let e = &record.edges[edge];
    let (_, s) =
        crate::curve::samples_at_fractions(e.parameters(), Some(e.interval), &[0.0, 1.0]).unwrap();
    let [z0, z1] = [s[0].point[2], s[1].point[2]];
    let sliver = |z: f64| {
        let t = e.interval[0] + (e.interval[1] - e.interval[0]) * (z - z0) / (z1 - z0);
        [t, t + 1e-6 * (e.interval[1] - e.interval[0])]
    };
    let read = std::cell::Cell::new(0_usize);
    let holed = |f: usize, p: [f64; 3]| {
        read.set(read.get() + 1);
        f != plane || (p[0] - 16.0).hypot(p[2] - 5.0) > 2.0
    };
    let stays = |z: f64, side| {
        read.set(0);
        stays_across_faces(
            &body,
            &order,
            face,
            e.parameters(),
            sliver(z),
            25.0,
            side,
            TOL,
            ANGLE,
            &holed,
            OffsetMeasure::Surface,
        )
    };
    // the side into the plane: the one that stays at z = 1
    let side = if stays(1.0, OffsetSide::Left).is_ok() {
        OffsetSide::Left
    } else {
        OffsetSide::Right
    };
    stays(1.0, side).unwrap();
    let probed = read.get();
    assert!(probed <= 2 * (2 * LEG_SAMPLES + 1), "{probed} points read");
    let over = stays(5.0, side);
    assert!(
        over.as_ref()
            .err()
            .is_some_and(|e| e.to_string().contains("leaves the surface")),
        "{over:?}"
    );
    read.set(0);
    offset_across_faces(
        &body,
        &order,
        face,
        e.parameters(),
        sliver(1.0),
        25.0,
        side,
        TOL,
        ANGLE,
        &holed,
    )
    .unwrap();
    assert!(read.get() > 10 * probed, "{} against {probed}", read.get());
    // asked where they end: at z = 1 on the cylinder, 5 / 10 rad round it from (20, 0); at z = 5 the
    // geodesic runs over the hole and leaves
    let at = |params: &[f64]| {
        ends_across_faces(
            &body,
            &order,
            face,
            e.parameters(),
            e.interval,
            params,
            25.0,
            side,
            TOL,
            ANGLE,
            &holed,
            OffsetMeasure::Surface,
        )
    };
    let told = at(&[sliver(1.0)[0], sliver(5.0)[0]]).unwrap();
    let [Some(end), None] = told[..] else {
        panic!("{told:?}")
    };
    let want = [
        20.0 + 10.0 * det::sin(0.5),
        10.0 - 10.0 * det::cos(0.5),
        1.0,
    ];
    assert!(end.t == sliver(1.0)[0] && end.face != plane, "{end:?}");
    assert!(
        (0..3).all(|i| (end.point[i] - want[i]).abs() < 1e-3),
        "{end:?} against {want:?}"
    );
    assert!(matches!(at(&[e.interval[1] + 1.0]), Err(Error::Argument)));
}

/// The crossing of [`a_geodesic_runs_on_across_the_smooth_edge`] with one leg allowed: the
/// geodesic needs two (the plane, then the cylinder), so it is refused as running over too many
/// faces, not as leaving: a caller does not cut the offset there as if at the outline.
#[test]
fn a_geodesic_past_its_legs_is_not_read_as_leaving() {
    let (body, record, order) = sheet(&[line([0.0, 0.0], [20.0, 0.0]), quarter()]);
    let (face, edge) = pick(&record, [10.0, 0.0, 2.0], [0.0, 0.0, 5.0]);
    let e = &record.edges[edge];
    let go = |legs: usize, side| {
        offset_across_faces_legs(
            &body,
            &order,
            face,
            e.parameters(),
            e.interval,
            25.0,
            side,
            TOL,
            ANGLE,
            &anywhere,
            legs,
            OffsetMeasure::Surface,
        )
    };
    // the side into the plane: the one that builds with the legs it needs
    let side = if go(2, OffsetSide::Left).is_ok() {
        OffsetSide::Left
    } else {
        OffsetSide::Right
    };
    assert!(go(2, side).is_ok());
    let r = go(1, side);
    let says = r
        .as_ref()
        .err()
        .map(ToString::to_string)
        .unwrap_or_default();
    assert!(r.is_err() && !says.contains("leaves the surface"), "{r:?}");
    assert!(says.contains("more faces"), "{says}");
}

/// Where an edge chain stops (`chain_stops`): pieces end to end stop at their two far ends, a
/// closed ring nowhere, and a piece left out of the middle makes two runs that stop on both
/// sides of the gap (its two ends), not at the chain's far end alone.
#[test]
fn a_chain_stops_at_the_ends_of_the_pieces_that_built() {
    let v = |x: f64, y: f64| [x, y, 0.0];
    let (a, b, c, d) = (v(0.0, 0.0), v(10.0, 0.0), v(20.0, 0.0), v(30.0, 0.0));
    let has = |got: &[[f64; 3]], want: &[[f64; 3]]| {
        got.len() == want.len()
            && want.iter().all(|w| {
                got.iter()
                    .any(|g| g.iter().zip(w).all(|(x, y)| (x - y).abs() < 1e-12))
            })
    };
    // the whole chain a-b-c-d (one piece reversed)
    let all = chain_stops(&[[a, b], [c, b], [c, d]], 1e-9);
    assert!(has(&all, &[a, d]), "{all:?}");
    // b-c left out
    let gap = chain_stops(&[[a, b], [c, d]], 1e-9);
    assert!(has(&gap, &[a, b, c, d]), "{gap:?}");
    // c-d left out: the run a-b-c stops at c
    let end = chain_stops(&[[a, b], [b, c]], 1e-9);
    assert!(has(&end, &[a, c]), "{end:?}");
    // a closed ring
    let ring = chain_stops(&[[a, b], [b, c], [c, a]], 1e-9);
    assert!(ring.is_empty(), "{ring:?}");
    // ends within the tolerance meet
    let near = chain_stops(&[[a, b], [v(10.0, 1e-10), c]], 1e-9);
    assert!(has(&near, &[a, c]), "{near:?}");
}
