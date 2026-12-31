//! Domes on planar faces (#19532) against their closed forms: a face raised into a smooth cap
//! of height `h` whose outline is the face's own edges and whose apex is `h` above the face's
//! centroid along the outward normal. The volume of a dome is `(2/3) A h` over the face's area
//! `A`, for every outline (each section at height `h sin t` is the outline scaled by `cos t`
//! about the centroid); a circle's elliptical dome is the half-ellipsoid, a circle's spherical
//! dome the spherical cap.
#![allow(
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
)]

use std::f64::consts::{FRAC_PI_2, PI};

use crate::dome::{DomeRefusal, DomeShape};
use solidcore::geom::extent3d::Extent3d;
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::face_bounding_box;

use crate::boolean::boolean;
use crate::dome::dome;
use crate::session;
use crate::sweep::{extrude, Curve, DraftCorner};
use crate::{make_box, make_cylinder, Body, BooleanOp, Error, Order};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

/// The record order of `b`: record face `i` is the kernel face `order.faces[i]`.
fn order(b: &Body) -> Order {
    b.to_record().unwrap().1
}

/// The record index (through `order`) of the face of `b` whose tight box `pick` accepts.
fn face(b: &Body, order: &Order, pick: impl Fn(&Extent3d) -> bool) -> usize {
    let k = Kernel::default();
    let brep = b.lock();
    order
        .faces
        .iter()
        .position(|&f| pick(&face_bounding_box(&k, &brep, f, true).unwrap()))
        .unwrap()
}

/// The flat face at height `z` (both box ends equal to `z`), by its record index.
fn flat_at(b: &Body, order: &Order, z: f64) -> usize {
    face(b, order, |bx| {
        (bx.min().z - z).abs() < 1e-9 && (bx.max().z - z).abs() < 1e-9
    })
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-10).unwrap()
}

/// The highest point of `b` along z.
fn top_z(b: &Body) -> f64 {
    b.bounds().unwrap().1[2]
}

/// The straight edge from `a` to `b` at height `z`.
fn line(a: [f64; 2], b: [f64; 2], z: f64) -> Curve {
    Curve::Line {
        start: [a[0], a[1], z],
        end: [b[0], b[1], z],
    }
}

/// The closed polygon through `points` at height `z`, one line per side.
fn polygon(points: &[[f64; 2]], z: f64) -> Vec<Curve> {
    (0..points.len())
        .map(|i| line(points[i], points[(i + 1) % points.len()], z))
        .collect()
}

/// The circular arc of radius `r` about `centre` from angle `from` counter-clockwise by a right
/// angle, at height `z`.
fn quarter_arc(centre: [f64; 2], r: f64, from: f64, z: f64) -> Curve {
    Curve::Arc {
        center: [centre[0], centre[1], z],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: from,
        end: from + FRAC_PI_2,
    }
}

/// The slot of two straight sides and two semicircular ends (each end two quarter arcs):
/// the rectangle between the end centres (±10, 0) plus two half discs of radius 5.
fn slot(z: f64) -> Vec<Curve> {
    let r = 5.0;
    vec![
        line([-10.0, -r], [10.0, -r], z),
        quarter_arc([10.0, 0.0], r, -FRAC_PI_2, z),
        quarter_arc([10.0, 0.0], r, 0.0, z),
        line([10.0, r], [-10.0, r], z),
        quarter_arc([-10.0, 0.0], r, FRAC_PI_2, z),
        quarter_arc([-10.0, 0.0], r, PI, z),
    ]
}

/// The regular pentagon of circumradius `R` about the origin, at height `z`.
fn pentagon(radius: f64, z: f64) -> Vec<Curve> {
    let corners: Vec<[f64; 2]> = (0..5)
        .map(|k| {
            let a = FRAC_PI_2 + 2.0 * PI * f64::from(k) / 5.0;
            [radius * a.cos(), radius * a.sin()]
        })
        .collect();
    polygon(&corners, z)
}

/// The U-shaped outline of area 52 (a base 10 by 2 and two arms 2 wide), whose area centroid
/// lies in the notch between the arms, outside the material.
fn u_shape(z: f64) -> Vec<Curve> {
    polygon(
        &[
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [8.0, 10.0],
            [8.0, 2.0],
            [2.0, 2.0],
            [2.0, 10.0],
            [0.0, 10.0],
        ],
        z,
    )
}

/// The extruded prism of `profile` from height 0 to `height`.
fn prism(profile: &[Curve], height: f64) -> Body {
    extrude(
        profile,
        [0.0, 0.0, 1.0],
        height,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

#[test]
fn a_box_top_domed_ten_millimetres_is_exact_and_valid() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let domed = dome(&b, &o, top, 10.0, DomeShape::Elliptical, false).unwrap();
    // the block 6000 plus (2/3) * (30 * 20) * 10
    let exact = 6000.0 + 4000.0;
    assert!(
        (volume(&domed) - exact).abs() <= exact * 1e-9,
        "volume {:.12} vs {exact}",
        volume(&domed)
    );
    // the apex is exactly 10 above the top
    assert!(
        (top_z(&domed) - 20.0).abs() <= 1e-9,
        "top {}",
        top_z(&domed)
    );
    assert!(domed.is_manifold_solid().unwrap());
    domed.check_solid().unwrap();
}

#[test]
fn a_pentagon_top_domed_matches_two_thirds_a_h() {
    all_fixes();
    let b = prism(&pentagon(10.0, 0.0), 10.0);
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let domed = dome(&b, &o, top, 10.0, DomeShape::Elliptical, false).unwrap();
    // a regular pentagon of circumradius R has area (5/2) R^2 sin 72 degrees
    let area = 2.5 * 100.0 * (2.0 * PI / 5.0).sin();
    let exact = area * 10.0 + (2.0 / 3.0) * area * 10.0;
    assert!(
        (volume(&domed) - exact).abs() <= exact * 1e-9,
        "volume {:.12} vs {exact}",
        volume(&domed)
    );
    assert!((top_z(&domed) - 20.0).abs() <= 1e-9);
    assert!(domed.is_manifold_solid().unwrap());
    domed.check_solid().unwrap();
}

#[test]
fn a_slot_top_domed_matches_two_thirds_a_h() {
    all_fixes();
    let b = prism(&slot(0.0), 10.0);
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let domed = dome(&b, &o, top, 4.0, DomeShape::Elliptical, false).unwrap();
    let area = 200.0 + 25.0 * PI;
    let exact = area * 10.0 + (2.0 / 3.0) * area * 4.0;
    assert!(
        (volume(&domed) - exact).abs() <= exact * 1e-9,
        "volume {:.12} vs {exact}",
        volume(&domed)
    );
    assert!((top_z(&domed) - 14.0).abs() <= 1e-9);
    assert!(domed.is_manifold_solid().unwrap());
    domed.check_solid().unwrap();
}

/// A slot 14 wide with its end centres 30 apart, (±15, 0), at height `z`: two lines and two half
/// circles of radius 7.
fn wide_slot(z: f64) -> Vec<Curve> {
    let r = 7.0;
    let half_circle = |x: f64, from: f64| Curve::Arc {
        center: [x, 0.0, z],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: from,
        end: from + PI,
    };
    vec![
        line([-15.0, -r], [15.0, -r], z),
        half_circle(15.0, -FRAC_PI_2),
        line([15.0, r], [-15.0, r], z),
        half_circle(-15.0, FRAC_PI_2),
    ]
}

/// A cap knows its trims exactly, so none is left to be fitted when it is sewn on, and each is a
/// curve in the surface's plane (dimension 2). The slot's outline is smooth: one face, its 4 rim
/// edges and the seam where the outline closes, 5 edges.
#[test]
fn a_slot_s_cap_lacks_no_trim_curve_and_each_is_flat() {
    use solidcore::topology::brep::dome::dome_cap;
    use solidcore::topology::brep::p2::edgeuses;
    use solidcore::topology::edgeuse::p1::uv_trim_curve;
    all_fixes();
    let b = prism(&wide_slot(0.0), 8.0);
    let o = order(&b);
    let top = flat_at(&b, &o, 8.0);
    session::with_body("dome_cap", &b, |k, brep| {
        let made = dome_cap(k, brep, o.faces[top], 1.0, DomeShape::Elliptical, false);
        let cap = made.unwrap().unwrap().sheet;
        assert_eq!(cap.edge_list().len(), 5);
        for eu in edgeuses(&cap, None).unwrap() {
            let (trim, _) = uv_trim_curve(&cap, eu).unwrap();
            assert_eq!(
                trim.map(solidcore::curve::curve::Curve::dim),
                Some(2),
                "{eu:?}"
            );
        }
        Ok(())
    })
    .unwrap();
}

/// A slot 14 wide with its end centres 30 apart whose round ends are cut out of whole circles that start
/// 35.13 degrees round, not at a quarter point: each arc ends with a weight of 0.85992, and one end is
/// two arcs, 15.287 and 6.704 long. Domed by 1 on 8: 7 faces (5 walls, the bottom, the cap) and
/// (14 * 30 + 49 pi)(8 + 2/3 * 1) = 4974.1297 mm3. With the pieces joined at unlike weights the cap's rim
/// ran up to 0.0126 inside the arcs: 4974.0909.
#[test]
fn a_slot_with_an_end_in_two_arcs_is_domed_onto_its_own_edges() {
    all_fixes();
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let (end, near, far) = (0.859919652736479, 0.884087265314118, 0.8230195158724527);
    let (ax, ay) = (5.725077352106, 4.027839285821);
    let (cx, cy) = (9.752916637927, 1.697238066286);
    // the points of the arcs about their own circle's centre (x, 0), from the slot's lower side on
    let arc = |x: f64, points: &[[f64; 3]], knots: &[f64]| Curve::Nurbs {
        degree: 2,
        points: points
            .iter()
            .map(|&[px, py, w]| [x + px, py, 0.0, w])
            .collect(),
        knots: knots.to_vec(),
    };
    let first = 0.2835397422510157;
    let (one, two) = (0.197875415408178, 0.697875415408158);
    let profile = [
        line([-15.0, -7.0], [15.0, -7.0], 0.0),
        arc(
            15.0,
            &[
                [0.0, -7.0, end],
                [2.215693800563, -7.0, near],
                [ay, -ax, 1.0],
                [cx, -cy, half],
                [ax, ay, 1.0],
            ],
            &[0.0, 0.0, 0.0, first, first, 1.0, 1.0, 1.0],
        ),
        arc(
            15.0,
            &[[ax, ay, 1.0], [3.634033868835, 7.0, far], [0.0, 7.0, end]],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        ),
        line([15.0, 7.0], [-15.0, 7.0], 0.0),
        arc(
            -15.0,
            &[
                [0.0, 7.0, end],
                [-2.215693800563, 7.0, near],
                [-ay, ax, 1.0],
                [-cx, cy, half],
                [-ax, -ay, 1.0],
                [-3.634033868835, -7.0, far],
                [0.0, -7.0, end],
            ],
            &[0.0, 0.0, 0.0, one, one, two, two, 1.0, 1.0, 1.0],
        ),
    ];
    let slot = prism(&profile, 8.0);
    let o = order(&slot);
    let top = flat_at(&slot, &o, 8.0);
    let domed = dome(&slot, &o, top, 1.0, DomeShape::Elliptical, false).unwrap();
    let exact = (14.0 * 30.0 + 49.0 * PI) * (8.0 + 2.0 / 3.0);
    assert_eq!(order(&domed).faces.len(), 7);
    assert!(
        (volume(&domed) - exact).abs() <= exact * 1e-9,
        "volume {:.12} vs {exact}",
        volume(&domed)
    );
    domed.check_solid().unwrap();
}

#[test]
fn a_circular_top_elliptical_is_the_half_ellipsoid() {
    all_fixes();
    let b = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let domed = dome(&b, &o, top, 6.0, DomeShape::Elliptical, false).unwrap();
    // the cylinder 25 pi 10 plus the half ellipsoid (2/3) pi r^2 h
    let exact = 250.0 * PI + (2.0 / 3.0) * PI * 25.0 * 6.0;
    assert!(
        (volume(&domed) - exact).abs() <= exact * 1e-9,
        "volume {:.12} vs {exact}",
        volume(&domed)
    );
    assert!((top_z(&domed) - 16.0).abs() <= 1e-9);
    assert!(domed.is_manifold_solid().unwrap());
    domed.check_solid().unwrap();
}

#[test]
fn a_circular_top_spherical_is_the_spherical_cap() {
    all_fixes();
    let b = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let domed = dome(&b, &o, top, 3.0, DomeShape::Spherical, false).unwrap();
    // the sphere radius R = (r^2 + h^2) / (2h); its cap has volume pi h^2 (3R - h) / 3
    let h = 3.0_f64;
    let big_r = (25.0 + h * h) / (2.0 * h);
    let cap = PI * h * h * (3.0 * big_r - h) / 3.0;
    let exact = 250.0 * PI + cap;
    assert!(
        (volume(&domed) - exact).abs() <= exact * 1e-9,
        "volume {:.12} vs {exact}",
        volume(&domed)
    );
    assert!((top_z(&domed) - 13.0).abs() <= 1e-9);
    assert!(domed.is_manifold_solid().unwrap());
    domed.check_solid().unwrap();
}

#[test]
fn a_dome_on_a_circle_keeps_the_face_count_and_adds_one_seam_edge() {
    all_fixes();
    let b = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let before = b.counts().unwrap();
    let domed = dome(&b, &o, top, 6.0, DomeShape::Elliptical, false).unwrap();
    let after = domed.counts().unwrap();
    // an outline without corners is one smooth run: one cap face for the top face, its seam the
    // one edge added, the apex the one vertex
    assert_eq!(after[0], before[0], "faces {after:?}");
    assert_eq!(after[1], before[1] + 1, "edges {after:?}");
    assert_eq!(after[2], before[2] + 1, "vertices {after:?}");
}

#[test]
fn a_dome_on_a_box_top_has_a_face_per_side_and_an_edge_per_corner() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let before = b.counts().unwrap();
    let domed = dome(&b, &o, top, 10.0, DomeShape::Elliptical, false).unwrap();
    let after = domed.counts().unwrap();
    // a face's surface must be smooth across its knots, so the cap is one face per smooth run of
    // the outline: four for the top face, a meridian edge from each corner to the apex
    assert_eq!(after[0], before[0] + 3, "faces {after:?}");
    assert_eq!(after[1], before[1] + 4, "edges {after:?}");
    assert_eq!(after[2], before[2] + 1, "vertices {after:?}");
}

#[test]
fn a_dome_on_a_non_planar_face_is_refused() {
    all_fixes();
    let b = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let o = order(&b);
    let side = face(&b, &o, |bx| {
        (bx.max().z - bx.min().z - 10.0).abs() < 1e-9 && (bx.max().x - bx.min().x) > 9.0
    });
    let err = dome(&b, &o, side, 2.0, DomeShape::Elliptical, false).err();
    assert!(
        matches!(err, Some(Error::Dome(DomeRefusal::NotPlanar))),
        "{err:?}"
    );
}

#[test]
fn a_dome_on_a_face_with_a_hole_is_refused() {
    all_fixes();
    let block = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let drill = make_cylinder([15.0, 10.0, -5.0], 3.0, 20.0).unwrap();
    let holed = boolean(block, drill, BooleanOp::Subtract).unwrap().unwrap();
    let o = order(&holed);
    let top = flat_at(&holed, &o, 10.0);
    let err = dome(&holed, &o, top, 4.0, DomeShape::Elliptical, false).err();
    assert!(
        matches!(err, Some(Error::Dome(DomeRefusal::Holes))),
        "{err:?}"
    );
}

/// A tube about the z axis moved to `at`: outer radius 10, bore 4, 12 high. With `turn`, each wall
/// is four quarters, the bore's turned by that much against the outer ones.
fn tube(at: [f64; 3], turn: Option<f64>) -> Body {
    let wall = |r: f64, from: f64, z: f64, h: f64| {
        let quarter = |i| quarter_arc([at[0], at[1]], r, from + f64::from(i) * FRAC_PI_2, z);
        prism(&(0..4).map(quarter).collect::<Vec<_>>(), h)
    };
    let (outer, bore) = match turn {
        Some(turn) => (
            wall(10.0, 0.0, at[2], 12.0),
            wall(4.0, turn, at[2] - 1.0, 14.0),
        ),
        None => (
            make_cylinder(at, 10.0, 12.0).unwrap(),
            make_cylinder([at[0], at[1], at[2] - 1.0], 4.0, 14.0).unwrap(),
        ),
    };
    boolean(outer, bore, BooleanOp::Subtract).unwrap().unwrap()
}

/// #24927: a dome on the end of a tube, between circles of 10 and 4. Its section is a half ellipse
/// 6 wide and `h` high, of area `(pi / 4) 6 h`, and its centroid goes round at 7: by Pappus the
/// volume is `(pi / 4) A h` with `A = 84 pi`. The crown is `h` above the rims, which stay. The
/// rims are one edge each, or four that start at other places round the bore than outside.
#[test]
fn a_dome_on_a_ring_is_a_half_ellipse_turned_about_its_axis() {
    all_fixes();
    let area = 84.0 * PI;
    for at in [[0.0; 3], [1000.0, -300.0, 40.0]] {
        for turn in [None, Some(0.0), Some(0.7)] {
            for h in [0.5, 3.0, 20.0] {
                let b = tube(at, turn);
                let o = order(&b);
                let top = flat_at(&b, &o, at[2] + 12.0);
                let domed = dome(&b, &o, top, h, DomeShape::Elliptical, false)
                    .unwrap_or_else(|e| panic!("{at:?} {turn:?} {h}: {e}"));
                let exact = area * 12.0 + PI / 4.0 * area * h;
                let got = volume(&domed);
                assert!(
                    (got - exact).abs() <= exact * 1e-9,
                    "{at:?} {turn:?} {h}: {got} vs {exact}"
                );
                assert!((top_z(&domed) - (at[2] + 12.0 + h)).abs() <= 1e-9);
                assert!(domed.is_manifold_solid().unwrap());
                domed.check_solid().unwrap();
            }
        }
    }
}

/// A spherical dome on the ring: the arc through both rims, `h` above them. At half the ring's
/// width it is a half torus, `pi 3^2 / 2` going round at 7, the same as the elliptical one; lower,
/// the segment of the circle of radius `r = (3^2 + h^2) / 2h`, of area
/// `r^2 asin(3 / r) - 3 (r - h)`. Higher it would lean out over the rims, and is refused.
#[test]
fn a_spherical_dome_on_a_ring_is_a_piece_of_a_torus() {
    all_fixes();
    let b = tube([0.0; 3], None);
    let o = order(&b);
    let top = flat_at(&b, &o, 12.0);
    for h in [1.0_f64, 3.0] {
        let r = (9.0 + h * h) / (2.0 * h);
        let segment = r * r * (3.0 / r).asin() - 3.0 * (r - h);
        let exact = 84.0 * PI * 12.0 + 2.0 * PI * 7.0 * segment;
        let domed = dome(&b, &o, top, h, DomeShape::Spherical, false).unwrap();
        let got = volume(&domed);
        assert!((got - exact).abs() <= exact * 1e-9, "{h}: {got} vs {exact}");
        assert!((top_z(&domed) - (12.0 + h)).abs() <= 1e-9);
        domed.check_solid().unwrap();
    }
    let err = dome(&b, &o, top, 3.01, DomeShape::Spherical, false).err();
    assert!(
        matches!(err, Some(Error::Dome(DomeRefusal::RingTooNarrow))),
        "{err:?}"
    );
}

/// The floor of a round groove 6 deep in a plate, between its walls of radius 10 and 4: the dome
/// rises into the groove.
#[test]
fn a_dome_on_the_floor_of_a_round_groove_rises_between_its_walls() {
    all_fixes();
    let plate = make_box([-15.0, -15.0, 0.0], [30.0, 30.0, 20.0]).unwrap();
    let groove = tube([0.0, 0.0, 14.0], None);
    let b = boolean(plate, groove, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&b);
    let floor = flat_at(&b, &o, 14.0);
    let domed = dome(&b, &o, floor, 3.0, DomeShape::Elliptical, false).unwrap();
    let area = 84.0 * PI;
    let exact = 900.0 * 20.0 - area * 6.0 + PI / 4.0 * area * 3.0;
    let got = volume(&domed);
    assert!((got - exact).abs() <= exact * 1e-9, "{got} vs {exact}");
    domed.check_solid().unwrap();
}

/// A bore 0.5 off the middle, and a second hole in the ring: no exact cap, so both are refused.
#[test]
fn a_dome_on_an_uneven_ring_is_refused() {
    all_fixes();
    let plate = || make_cylinder([0.0; 3], 10.0, 12.0).unwrap();
    let drill = |b: Body, x: f64, r: f64| {
        let hole = make_cylinder([x, 0.0, -1.0], r, 14.0).unwrap();
        boolean(b, hole, BooleanOp::Subtract).unwrap().unwrap()
    };
    for b in [
        drill(plate(), 0.5, 4.0),
        drill(drill(plate(), 0.0, 4.0), 7.0, 1.0),
    ] {
        let o = order(&b);
        let top = flat_at(&b, &o, 12.0);
        let err = dome(&b, &o, top, 2.0, DomeShape::Elliptical, false).err();
        assert!(
            matches!(err, Some(Error::Dome(DomeRefusal::Holes))),
            "{err:?}"
        );
    }
}

#[test]
fn a_teardrop_top_domed_matches_two_thirds_a_h() {
    all_fixes();
    // a circle of radius 5 about the origin and the two tangents to it from (0, -10): the
    // tangent points are at -30 and 210 degrees, the tangents sqrt(75) long
    let r = 5.0_f64;
    let (from, to) = (-PI / 6.0, 7.0 * PI / 6.0);
    let start = [r * from.cos(), r * from.sin()];
    let end = [r * to.cos(), r * to.sin()];
    let profile = vec![
        line([0.0, -10.0], start, 0.0),
        Curve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: from,
            end: to,
        },
        line(end, [0.0, -10.0], 0.0),
    ];
    let b = prism(&profile, 10.0);
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let domed = dome(&b, &o, top, 4.0, DomeShape::Elliptical, false).unwrap();
    // the kite of the two tangents and two radii, r sqrt(75), plus the 240 degree sector
    let area = r * 75.0_f64.sqrt() + (2.0 / 3.0) * PI * r * r;
    let exact = area * 10.0 + (2.0 / 3.0) * area * 4.0;
    assert!(
        (volume(&domed) - exact).abs() <= exact * 1e-9,
        "volume {:.12} vs {exact}",
        volume(&domed)
    );
    assert!((top_z(&domed) - 14.0).abs() <= 1e-9);
    assert!(domed.is_manifold_solid().unwrap());
    domed.check_solid().unwrap();
}

#[test]
fn a_dome_on_an_outline_the_centroid_does_not_see_round_is_refused() {
    all_fixes();
    let b = prism(&u_shape(0.0), 10.0);
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let err = dome(&b, &o, top, 4.0, DomeShape::Elliptical, false).err();
    assert!(
        matches!(err, Some(Error::Dome(DomeRefusal::NotStar))),
        "{err:?}"
    );
}

#[test]
fn a_dome_height_that_is_not_positive_or_finite_is_refused() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    for h in [0.0, -1.0] {
        let err = dome(&b, &o, top, h, DomeShape::Elliptical, false).err();
        assert!(
            matches!(err, Some(Error::Dome(DomeRefusal::NonPositiveHeight))),
            "h {h}: {err:?}"
        );
    }
    for h in [f64::NAN, f64::INFINITY] {
        let err = dome(&b, &o, top, h, DomeShape::Elliptical, false).err();
        assert!(
            matches!(err, Some(Error::Dome(DomeRefusal::NonFiniteHeight))),
            "h {h}: {err:?}"
        );
    }
}

#[test]
fn a_spherical_dome_needs_a_circular_face() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let err = dome(&b, &o, top, 4.0, DomeShape::Spherical, false).err();
    assert!(
        matches!(err, Some(Error::Dome(DomeRefusal::SphericalNeedsCircle))),
        "{err:?}"
    );
}

#[test]
fn a_reversed_dome_is_not_supported_yet() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let err = dome(&b, &o, top, 4.0, DomeShape::Elliptical, true).err();
    assert!(
        matches!(err, Some(Error::Dome(DomeRefusal::ReverseNotSupported))),
        "{err:?}"
    );
}

/// A dome on the top of a pin standing in a closed cavity rises into the cavity (#32517): its cap
/// was made the other way, into the pin. Dome itself still refuses a face of a closed cavity when
/// it sews the cap on; a dome it builds there is the pin's and the cap's volume.
#[test]
fn a_dome_on_a_pin_in_a_closed_cavity_rises_into_the_cavity() {
    all_fixes();
    let hollow = boolean(
        make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]).unwrap(),
        make_box([-15.0, -15.0, 5.0], [30.0, 30.0, 10.0]).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let pin = make_cylinder([0.0, 0.0, 4.0], 4.0, 6.0).unwrap();
    let b = boolean(hollow, pin, BooleanOp::Union).unwrap().unwrap();
    let o = order(&b);
    let top = flat_at(&b, &o, 10.0);
    let before = volume(&b);
    for shape in [DomeShape::Elliptical, DomeShape::Spherical] {
        let apex = session::with_body("dome_cap", &b, |k, brep| {
            let cap =
                solidcore::topology::brep::dome::dome_cap(k, brep, o.faces[top], 1.5, shape, false);
            Ok(cap.unwrap().unwrap().apex)
        })
        .unwrap();
        assert!((apex[2] - 11.5).abs() < 1e-9, "{shape:?}: {apex:?}");
        let grown = match shape {
            DomeShape::Elliptical => 2.0 / 3.0 * PI * 16.0 * 1.5,
            DomeShape::Spherical => PI * 1.5 / 6.0 * (3.0 * 16.0 + 1.5 * 1.5),
        };
        if let Ok(domed) = dome(&b, &o, top, 1.5, shape, false) {
            let got = volume(&domed) - before;
            assert!((got - grown).abs() < 1e-6 * grown, "{shape:?}: {got}");
        }
    }
}
