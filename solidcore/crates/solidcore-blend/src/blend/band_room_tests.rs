//! The band's room against closed forms: a box edge, a notch, a wedge closing to a point,
//! faces closing at both ends, a leaning end, a radius law refused where it runs out, and a
//! boundary edge with no hull ahead of the edge that limits the room, and a rational law's
//! rounding bound.

use super::*;
use crate::boolean::api_brep::boolean_difference;
use crate::curve::curve::Curve;
use crate::geom::extent1d::Extent1d;
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::math::CPoint;
use crate::primitive::api_curves::create_line_segment;
use crate::primitive::api_primitives::{create_box, create_cylinder};
use crate::query::api_queries::edge_closest_point;
use crate::sweep::api_brep::create_taper_extrude;

/// The prism of the polygon `pts` (in xy, counter-clockwise) from z = 0 to `h`.
fn prism(k: &mut Kernel, pts: &[(f64, f64)], h: f64) -> Brep {
    let n = pts.len();
    let curves: Vec<Curve> = (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            Curve::from(
                create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0)).unwrap(),
            )
        })
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_taper_extrude(k, &refs, h, 0.0, 3, false).unwrap()
}

/// The edge of `b` through `p`.
fn edge_at(k: &Kernel, b: &Brep, p: Point3) -> EdgeId {
    b.edge_list()
        .iter()
        .copied()
        .find(|&e| edge_closest_point(k, b, e, p).unwrap().closest.distance < 1e-9)
        .unwrap()
}

/// Whether the edge `e` of `b` starts at `p`.
fn starts_at(b: &Brep, e: EdgeId, p: Point3) -> bool {
    let s = edge::start_end_vertices(b, e).unwrap().0.unwrap();
    (b.vertex(s).unwrap().point - p).length() < 1e-9
}

/// `room` holds `exact` and is within `spread` of it at both ends.
fn holds(room: Room, exact: f64, spread: f64) {
    assert!(
        room.lower <= exact && exact <= room.upper,
        "{room:?} vs {exact}"
    );
    assert!(
        exact - room.lower <= spread && room.upper - exact <= spread,
        "{room:?} vs {exact}"
    );
}

/// [`face_widths`] of a block with a pocket cut into its top beside the edge (#36093 review): the
/// faces' whole widths, 9.946 and 16.752, not the 3.523 to the pocket, for a round and a chamfer
/// alike at a right angle. At a wedge's corner of 60 degrees between two sides 10 long, a chamfer
/// is as wide as the distance, 10, and a round of radius `10 tan(30)` reaches as far. The rim of a
/// cylinder is no straight edge between planes: no widths.
#[test]
fn face_widths_are_the_faces_whole_extent_as_sizes_of_the_blend() {
    let close = |got: Option<[f64; 2]>, want: [f64; 2]| {
        let mut got = got.unwrap();
        got.sort_by(f64::total_cmp);
        let near = |(g, w): (&f64, &f64)| (g - w).abs() < 1e-9;
        assert!(got.iter().zip(&want).all(near), "{got:?}, not {want:?}");
    };
    let mut k = Kernel::default();
    let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 39.149, 9.946, 16.752).unwrap();
    let at = Point3::new(11.7447, 3.523, 8.376);
    let pocket = create_box(&mut k, at, 15.6596, 9.946, 16.752).unwrap();
    let mut b = boolean_difference(&mut k, block, pocket).unwrap();
    let e = edge_at(&k, &b, Point3::new(5.0, 0.0, 16.752));
    for round in [true, false] {
        close(face_widths(&k, &mut b, e, round).unwrap(), [9.946, 16.752]);
    }

    let up = 10.0 * 0.75_f64.sqrt();
    let mut wedge = prism(&mut k, &[(0.0, 0.0), (10.0, 0.0), (5.0, up)], 20.0);
    let e = edge_at(&k, &wedge, Point3::new(0.0, 0.0, 10.0));
    close(face_widths(&k, &mut wedge, e, false).unwrap(), [10.0; 2]);
    let r = 10.0 / 3.0_f64.sqrt();
    close(face_widths(&k, &mut wedge, e, true).unwrap(), [r; 2]);

    let mut c = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 10.0).unwrap();
    let rim = edge_at(&k, &c, Point3::new(5.0, 0.0, 10.0));
    assert_eq!(face_widths(&k, &mut c, rim, true).unwrap(), None);
}

/// The 30 x 20 x 10 box's top front edge: at right angles (tan 45 = 1) its band reaches
/// as far along each face as its radius, so the room is the narrower face, the front's 10,
/// all along and at both (square) ends.
#[test]
fn a_box_edge_has_the_room_of_its_narrower_face() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    let e = edge_at(&k, &b, Point3::new(15.0, 0.0, 10.0));
    let r = band_room(&k, &mut b, e, &[0.1, 0.5, 0.9]).unwrap();
    for room in &r.stations {
        holds(*room, 10.0, 1e-11);
    }
    for end in [r.at_start, r.at_end] {
        let EndRoom::Square(room) = end else {
            panic!("{end:?}")
        };
        holds(room, 10.0, 1e-11);
    }
    assert!(band_room(&k, &mut b, e, &[0.0]).is_err());
    assert!(band_room(&k, &mut b, e, &[1.0]).is_err());
}

/// A notch 5 deep and 10 wide cut into the top face from its back, x 10 to 20: across it
/// the top face reaches only 5 from the front edge, beside it 20 (the front's 10 holds).
#[test]
fn a_notch_narrows_the_room_across_it() {
    let mut k = Kernel::default();
    let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    let notch = create_box(&mut k, Point3::new(10.0, 5.0, 5.0), 10.0, 20.0, 10.0).unwrap();
    let mut b = boolean_difference(&mut k, block, notch).unwrap();
    let e = edge_at(&k, &b, Point3::new(15.0, 0.0, 10.0));
    let r = band_room(&k, &mut b, e, &[0.1, 0.5]).unwrap();
    holds(r.stations[0], 10.0, 1e-11);
    holds(r.stations[1], 5.0, 1e-11);
}

/// The wedge (0, 0), (40, 0), (0, 20) 15 high: along its top front edge the top face is
/// 20 (1 - x / 40) wide and closes to a point at x = 40, the front 15 high; square at
/// x = 0, where the room is the front's 15.
#[test]
fn a_wedge_closes_to_a_point_at_one_end() {
    let mut k = Kernel::default();
    let mut b = prism(&mut k, &[(0.0, 0.0), (40.0, 0.0), (0.0, 20.0)], 15.0);
    let e = edge_at(&k, &b, Point3::new(20.0, 0.0, 15.0));
    let from_origin = starts_at(&b, e, Point3::new(0.0, 0.0, 15.0));
    let x = |u: f64| {
        if from_origin {
            40.0 * u
        } else {
            40.0 * (1.0 - u)
        }
    };
    let stations = [0.125, 0.25, 0.5, 0.75, 0.875];
    let r = band_room(&k, &mut b, e, &stations).unwrap();
    for (&u, room) in stations.iter().zip(&r.stations) {
        holds(*room, (20.0 * (1.0 - x(u) / 40.0)).min(15.0), 1e-11);
    }
    let (square, closed) = if from_origin {
        (r.at_start, r.at_end)
    } else {
        (r.at_end, r.at_start)
    };
    assert_eq!(closed, EndRoom::ClosesToPoint);
    let EndRoom::Square(room) = square else {
        panic!("{square:?}")
    };
    holds(room, 15.0, 1e-11);
}

/// The wedge's slanted top edge: the top face closes to a point at both its ends.
#[test]
fn faces_closing_at_both_ends_are_refused() {
    let mut k = Kernel::default();
    let mut b = prism(&mut k, &[(0.0, 0.0), (40.0, 0.0), (0.0, 20.0)], 15.0);
    let e = edge_at(&k, &b, Point3::new(20.0, 10.0, 15.0));
    let err = band_room(&k, &mut b, e, &[0.5]).unwrap_err();
    assert_eq!(
        err,
        SolidError::RoundRefused {
            operation: OP,
            code: crate::error::SM_ERR,
            refusal: RoundRefusal::FacesCloseAtBothEnds { edge: e },
        }
    );
}

/// The trapezoid (0, 0), (40, 0), (30, 20), (10, 20) 15 high: its top back edge's top face
/// widens past both its ends, the sides leaning out 10 along the edge: refused at its start.
#[test]
fn an_end_leaning_away_is_refused_naming_its_vertex_and_lean() {
    let mut k = Kernel::default();
    let mut b = prism(
        &mut k,
        &[(0.0, 0.0), (40.0, 0.0), (30.0, 20.0), (10.0, 20.0)],
        15.0,
    );
    let e = edge_at(&k, &b, Point3::new(20.0, 20.0, 15.0));
    let start = edge::start_end_vertices(&b, e).unwrap().0.unwrap();
    let err = band_room(&k, &mut b, e, &[0.5]).unwrap_err();
    let SolidError::RoundRefused {
        refusal: RoundRefusal::TaperEndUnsupported { vertex, lean },
        ..
    } = err
    else {
        panic!("{err:?}")
    };
    assert_eq!(vertex, start);
    assert!((lean.unwrap() - 10.0).abs() < 1e-12, "{lean:?}");
}

/// A radius law on the wedge's top front edge: 12 all along runs out where the top face is
/// narrower than 12, past x = 16, and is refused at the first station there (x = 20, room
/// 10), naming the room; one following the room (15 at the square end down to 0 at the
/// point, the room 20 (1 - x / 40) past x = 10 being above 15 (1 - x / 40)) fits.
#[test]
fn a_radius_law_is_refused_where_the_room_runs_out() {
    let mut k = Kernel::default();
    let mut b = prism(&mut k, &[(0.0, 0.0), (40.0, 0.0), (0.0, 20.0)], 15.0);
    let e = edge_at(&k, &b, Point3::new(20.0, 0.0, 15.0));
    let from_origin = starts_at(&b, e, Point3::new(0.0, 0.0, 15.0));
    let reversed = !from_origin;
    // from x = 0 to x = 40
    let stations = if from_origin {
        [0.0, 0.25, 0.5, 0.75, 1.0]
    } else {
        [1.0, 0.75, 0.5, 0.25, 0.0]
    };
    let constant = FilletLaw::of_radii(1, &[0.0, 0.0, 1.0, 1.0], &[12.0, 12.0], reversed).unwrap();
    let err = law_fits_band(&k, &mut b, e, &stations, &constant).unwrap_err();
    let SolidError::RoundRefused {
        refusal: RoundRefusal::RoomRunsOut { edge, at, largest },
        ..
    } = err
    else {
        panic!("{err:?}")
    };
    assert_eq!(edge, e);
    assert_eq!(at, 0.5);
    assert!(
        (largest - 10.0).abs() < 1e-11 && largest <= 10.0,
        "{largest}"
    );
    let follows = FilletLaw::of_radii(1, &[0.0, 0.0, 1.0, 1.0], &[15.0, 0.0], reversed).unwrap();
    law_fits_band(&k, &mut b, e, &stations, &follows).unwrap();
}

/// The box edge's top face with one of its side edges stripped of its curve, so it has no
/// hull to bound the room by, read before the back edge 20 away: the side edge proves no
/// room, and the back edge still caps it at 20 (#35677). Before, the edge with no hull ended
/// the reading, and the room had no upper end.
#[test]
fn an_edge_with_no_hull_still_lets_the_next_edges_cap_the_room() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    let e = edge_at(&k, &b, Point3::new(15.0, 0.0, 10.0));
    let side_edge = edge_at(&k, &b, Point3::new(0.0, 10.0, 10.0));
    b.edge_mut(side_edge).unwrap().curve = None;
    let band = EdgeBand::of(&k, &mut b, e).unwrap().unwrap();
    let top = band
        .sides
        .iter()
        .find(|s| s.others.contains(&side_edge))
        .unwrap();
    let mut others = top.others.clone();
    others.retain(|&x| x != side_edge);
    others.insert(0, side_edge);
    let first = Side { t: top.t, others };
    let (p, ep) = band.station(0.5);
    let [lower, upper] = band.reach(&b, &first, p, ep).unwrap();
    assert_eq!(lower, 0.0);
    assert!((upper - 20.0).abs() < 1e-11 && upper >= 20.0, "{upper}");
}

/// The degree-1 law with Euclidean radii `radii` at weights `weights`, over [0, 1].
fn rational_law(radii: [f64; 2], weights: [f64; 2]) -> BSplineCurve {
    let cps = [
        Point3::new(radii[0], 0.0, 0.0),
        Point3::new(radii[1], 1.0, 0.0),
    ];
    BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: 1,
        control_points: &cps,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[2, 2],
        knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&weights),
        trim: None,
    })
    .unwrap()
}

/// `a + b` as a double-double (Knuth's two-sum).
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let v = s - a;
    (s, (a - (s - v)) + (b - v))
}

/// `(1 - u) a + u b` for a dyadic `u` (so `1 - u` is exact), as a double-double: each product
/// is split exactly by a fused multiply-add.
fn dd_lerp(u: f64, a: f64, b: f64) -> (f64, f64) {
    let (p, q) = ((1.0 - u) * a, u * b);
    let (pe, qe) = ((1.0 - u).mul_add(a, -p), u.mul_add(b, -q));
    let (s, e) = two_sum(p, q);
    two_sum(s, e + pe + qe)
}

/// A rational law (radii 10 to 11, weights 0.001 to 0.003, the least weight a curve takes)
/// evaluates off its exact radius by more than the polynomial bound `gamma max |x_h|` allows,
/// the homogeneous radii being near 0.01 while the radius is near 10, and within [`rational_radius_error`] (#35677). The
/// exact radius is the quotient of the homogeneous sums at each dyadic station, both summed
/// exactly as double-doubles, the division's residual taken exactly by a fused multiply-add.
#[test]
fn a_rational_law_rounds_within_its_weighted_bound() {
    let curve = rational_law([10.0, 11.0], [1e-3, 3e-3]);
    let points = curve.control_points().unwrap();
    let rounds = 2 * curve.degree().unwrap() + 2;
    let bound = rational_radius_error(points, rounds).unwrap();
    let polynomial = gamma(rounds) * points.iter().fold(0.0_f64, |m, c| m.max(c.x.abs()));
    let mut worst = 0.0_f64;
    for i in 0..=256 {
        let u = f64::from(i) / 256.0;
        let r = curve.evaluate_point(u).unwrap().x;
        let (nh, nl) = dd_lerp(u, points[0].x, points[1].x);
        let (dh, dl) = dd_lerp(u, points[0].w, points[1].w);
        let q = nh / dh;
        // num - q den, exactly to well below an ulp of q
        let residual = q.mul_add(-dh, nh) + nl - q * dl;
        let exact_off = residual / dh;
        worst = worst.max(((r - q) - exact_off).abs());
    }
    assert!(worst <= bound, "{worst} > {bound}");
    assert!(
        worst > polynomial,
        "{worst} <= {polynomial}: the case does not need the weights"
    );
}

/// Control radii near the largest float over a small weight overflow the rounding bound:
/// the law is refused, rather than every radius passing a check against an infinite
/// allowance (#35677). A curve's weights lie within 0.001 to 100, so it takes radii this
/// large to overflow; the points are given as they would come from the curve.
#[test]
fn a_rational_law_whose_bound_overflows_is_refused() {
    let points = [
        CPoint::new(f64::MAX / 2.0, 0.0, 0.0, 1e-3),
        CPoint::new(1.0, 1.0, 0.0, 1.0),
    ];
    let err = rational_radius_error(&points, 4).unwrap_err();
    assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    // the same law at sane radii has a finite bound
    let points = [
        CPoint::new(1e-2, 0.0, 0.0, 1e-3),
        CPoint::new(1.0, 1.0, 0.0, 1.0),
    ];
    assert!(rational_radius_error(&points, 4).unwrap().is_finite());
}

/// A constant radius at weights 0.001 and 0.002 (equal weights make a polynomial curve), three
/// ulps above the room's upper end at the box edge's middle: the evaluation's rounding,
/// bounded by the weights (about 2e-14 here), covers three ulps of 10, so the law is not
/// proved to run out and passes; the polynomial bound `gamma max |x_h|` (about 1e-17, the
/// homogeneous radii being a few thousandths of the radius) would refuse it (#35677).
#[test]
fn a_rational_law_within_its_rounding_of_the_room_is_not_refused() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    let e = edge_at(&k, &b, Point3::new(15.0, 0.0, 10.0));
    let band = EdgeBand::of(&k, &mut b, e).unwrap().unwrap();
    let upper = band.room_at(&b, 0.5).unwrap().upper;
    let r = f64::from_bits(upper.to_bits() + 3);
    let curve = rational_law([r, r], [1e-3, 2e-3]);
    let points = curve.control_points().unwrap();
    let rounds = 2 * curve.degree().unwrap() + 2;
    let polynomial = gamma(rounds) * points.iter().fold(0.0_f64, |m, c| m.max(c.x.abs()));
    let at = curve.evaluate_point(0.5).unwrap().x;
    assert!(at - polynomial > upper, "{at} {polynomial} {upper}");
    assert!(at - rational_radius_error(points, rounds).unwrap() <= upper);
    let law = FilletLaw::bspline(curve, &Extent1d::from_raw(0.0, 1.0));
    law_fits_band(&k, &mut b, e, &[0.5], &law).unwrap();
}

/// A flat face's pieces are the faces whose every vertex lies in its plane. Two sides of a prism meet
/// at a turn of 5e-7, so their normals agree, but the far end of the second is 5e-5 off the first's
/// plane: a piece at a tolerance of 1e-4 and not at 1e-5, seen from either side.
#[test]
fn a_flat_faces_pieces_have_every_vertex_in_its_plane() {
    let mut k = Kernel::default();
    let corners = [
        (0.0, 0.0),
        (100.0, 0.0),
        (200.0, 5e-5),
        (200.0, 50.0),
        (0.0, 50.0),
    ];
    let mut b = prism(&mut k, &corners, 10.0);
    let between = edge_at(&k, &b, Point3::new(100.0, 0.0, 5.0));
    let sides = edge::faces(&b, between, None).unwrap();
    assert_eq!(sides.len(), 2);
    for &side in &sides {
        let wide = flat_pieces(&k, &mut b, side, 1e-4, 0.1).unwrap();
        assert!(wide.len() == 2 && sides.iter().all(|f| wide.contains(f)));
        let close = flat_pieces(&k, &mut b, side, 1e-5, 0.1).unwrap();
        assert_eq!(close, vec![side]);
    }
}
