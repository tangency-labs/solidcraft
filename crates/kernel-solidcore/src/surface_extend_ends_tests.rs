//! Surface Extend on a flat sheet at a side whose neighbours, carried on, miss the moved side
//! itself (#37026): it runs on past its ends, ends square to itself, or ends on its neighbour.
//! Areas are measured on meshes where a side is curved, so those are compared to 1e-4.

use cad_geom::det::DetMath;
use cad_geom::plane_geom::PlaneGeom;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use crate::body::Body;
use crate::{ExtendLimit, ExtendMode, ExtendOptions, SplitTool, extend_surface, measure, patch_region};

fn extended(sheet: &Body, picks: &[Vec3], limit: ExtendLimit) -> crate::Result<Body> {
    extend_surface(sheet, picks, &ExtendOptions { mode: ExtendMode::Natural, limit, neighbours: true, angle: 0.0 })
}

fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
    Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }
}

fn sheet(segs: Vec<Seg2>) -> Body {
    patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap()
}

/// The sheet between the arc (0, 0)-(20, 5)-(40, 0), of radius (20² + 5²) / 10 = 42.5 about
/// (20, −37.5), and y = 25.
fn over_an_arc() -> Body {
    let half = (20.0_f64 / 42.5).det_asin();
    let arc = Seg2::Arc { center: Vec2::new(20.0, -37.5), radius: 42.5, start: FRAC_PI_2 + half, sweep: -2.0 * half };
    sheet(vec![arc, line([40.0, 0.0], [40.0, 25.0]), line([40.0, 25.0], [0.0, 25.0]), line([0.0, 25.0], [0.0, 0.0])])
}

fn assert_area(b: &Body, want: f64) {
    let got = measure(b).unwrap().area;
    assert!((got - want).abs() < 1e-4 * want, "{got}, not {want}");
}

/// The arc side moved out 1 is the circle of radius 41.5, met by the straight sides at
/// y = −37.5 + √(41.5² − 20²); the area is 40 · 62.5 less that under the circle,
/// 20 √(R² − 400) + R² asin(20 / R).
#[test]
fn an_arc_side_that_curves_in_extends() {
    let out = extended(&over_an_arc(), &[Vec3::new(20.0, 5.0, 0.0)], ExtendLimit::Distance(1.0)).unwrap();
    assert_eq!((out.face_count(), out.edge_count()), (1, 4));
    let root = (41.5_f64 * 41.5 - 400.0).sqrt();
    assert_area(&out, 2500.0 - 20.0 * root - 41.5 * 41.5 * (20.0_f64 / 41.5).det_asin());
    let low = measure(&out).unwrap().bbox.min.y;
    assert!((low - (root - 37.5)).abs() < 1e-6, "{low}");
}

/// Up to the plane y = −3, a face on it and a block one of whose faces it is, the sheet is the
/// rectangle 40 by 28.
#[test]
fn an_arc_side_that_curves_in_extends_up_to_a_target() {
    let s = over_an_arc();
    let at = [Vec3::new(20.0, 5.0, 0.0)];
    let plane = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, -3.0, 0.0), Vec3::Y).unwrap());
    let chain = vec![line([-5.0, -3.0], [45.0, -3.0])];
    let wall = crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 5.0).unwrap();
    let face = SplitTool::Face { body: &wall, face: 0 };
    let block = crate::box_solid(Vec3::new(-5.0, -10.0, -5.0), Vec3::new(45.0, -3.0, 5.0)).unwrap();
    for limit in [ExtendLimit::UpTo(&plane), ExtendLimit::UpTo(&face), ExtendLimit::UpToBody(&block)] {
        let out = extended(&s, &at, limit).unwrap();
        assert_area(&out, 1120.0);
        assert!((measure(&out).unwrap().bbox.min.y + 3.0).abs() < 1e-6);
    }
}

/// Past 22.5 the circle is narrower than the sheet; from 42.5 it has shrunk to nothing.
#[test]
fn an_arc_side_moved_too_far_says_why() {
    let s = over_an_arc();
    for (d, says) in [(30.0, "passes beside the moved edge"), (45.0, "folds over itself")] {
        let e = extended(&s, &[Vec3::new(20.0, 5.0, 0.0)], ExtendLimit::Distance(d)).unwrap_err().to_string();
        assert!(e.contains(says), "{d}: {e}");
    }
}

/// An L on an arc curving out below (the circle of radius 42.5 about (20, 37.5) through (0, 0),
/// (20, −5) and (40, 0)), its inside corner at (20, 10): the step's top (40, 10)-(20, 10) moved up
/// 3 ends on the wall x = 20, 60 mm² more.
#[test]
fn a_side_at_an_inside_corner_of_a_sheet_with_a_curved_side_extends() {
    let s = ell(0.0);
    let out = extended(&s, &[Vec3::new(30.0, 10.0, 0.0)], ExtendLimit::Distance(3.0)).unwrap();
    assert_area(&out, measure(&s).unwrap().area + 60.0);
    assert_eq!((out.face_count(), out.edge_count()), (1, 6));
}

/// The 20 by 20 sheet with its lower corners rounded at 3: the side between them, 14 long, moves
/// out 2 square to itself. Then both sides beside a round and the round itself, in one go: the
/// outline there is the true offset, 22 by 22 rounded at 5, the other round kept with the lower
/// side's square end beside it.
#[test]
fn a_side_between_rounded_corners_extends() {
    let arc = |x: f64, start: f64| Seg2::Arc { center: Vec2::new(x, 3.0), radius: 3.0, start, sweep: FRAC_PI_2 };
    let s = sheet(vec![
        line([3.0, 0.0], [17.0, 0.0]),
        arc(17.0, -FRAC_PI_2),
        line([20.0, 3.0], [20.0, 20.0]),
        line([20.0, 20.0], [0.0, 20.0]),
        line([0.0, 20.0], [0.0, 3.0]),
        arc(3.0, PI),
    ]);
    let cut = 1.0 - FRAC_PI_4; // a square corner less its round, per radius squared
    let side = Vec3::new(10.0, 0.0, 0.0);
    let out = extended(&s, &[side], ExtendLimit::Distance(2.0)).unwrap();
    assert_eq!((out.face_count(), out.edge_count()), (1, 8));
    assert_area(&out, 400.0 - 18.0 * cut + 28.0);

    let half = 3.0 * FRAC_PI_4.det_sin();
    let round = Vec3::new(17.0 + half, 3.0 - half, 0.0);
    let out = extended(&s, &[side, Vec3::new(20.0, 11.0, 0.0), round], ExtendLimit::Distance(2.0)).unwrap();
    // x 3…22 by y −2…20 with its corner rounded at 5, and x 0…3 by y 0…20 with its at 3
    assert_area(&out, 19.0 * 22.0 - 25.0 * cut + 60.0 - 9.0 * cut);
    assert_eq!((out.face_count(), out.edge_count()), (1, 7));
}

/// The L of [`a_side_at_an_inside_corner_of_a_sheet_with_a_curved_side_extends`], `x` along.
fn ell(x: f64) -> Body {
    let half = (20.0_f64 / 42.5).det_asin();
    let arc = Seg2::Arc { center: Vec2::new(x + 20.0, 37.5), radius: 42.5, start: -FRAC_PI_2 - half, sweep: 2.0 * half };
    let at = [[40.0, 0.0], [40.0, 10.0], [20.0, 10.0], [20.0, 25.0], [0.0, 25.0], [0.0, 0.0]].map(|[a, b]| [a + x, b]);
    sheet(std::iter::once(arc).chain(at.windows(2).map(|w| line(w[0], w[1]))).collect())
}

/// The L's step moved up 3 cuts the wall beside it back to 13…25, and then the wall, picked at
/// y = 11 where the step now ends nearer than it runs, moves out 3 too: 20 by 3 and 12 by 3 more.
/// So it does picked beside it at (20.5, 13.4), nearest to a part that is left, but nearer to the
/// step's new edge (0.4, not 0.5). Moved up 15 the step takes the whole wall away: the wall picked
/// after it is refused, not the step's own new edge moved again.
#[test]
fn a_side_cut_back_by_one_extended_before_it_is_still_the_one_picked() {
    let step = Vec3::new(30.0, 10.0, 0.0);
    let s = ell(0.0);
    for wall in [Vec3::new(20.0, 11.0, 0.0), Vec3::new(20.5, 13.4, 0.0)] {
        let out = extended(&s, &[step, wall], ExtendLimit::Distance(3.0)).unwrap();
        assert_area(&out, measure(&s).unwrap().area + 60.0 + 36.0);
        assert_eq!((out.face_count(), out.edge_count()), (1, 6));
    }
    let gone = extended(&s, &[step, Vec3::new(20.0, 24.0, 0.0)], ExtendLimit::Distance(15.0)).unwrap_err().to_string();
    assert!(gone.contains("is gone"), "{gone}");
}

/// The L's step moved up 14.999 leaves the last 0.001 of the wall beside it, y = 24.999 to 25: the
/// wall is still there, and moves out 14.999 too, a strip 0.001 high between the step's new side
/// and the top.
#[test]
fn a_side_cut_back_to_a_thousandth_is_still_the_one_picked() {
    let s = ell(0.0);
    let out = extended(&s, &[Vec3::new(30.0, 10.0, 0.0), Vec3::new(20.0, 24.0, 0.0)], ExtendLimit::Distance(14.999)).unwrap();
    assert_area(&out, measure(&s).unwrap().area + 14.999 * (20.0 + 0.001));
    assert_eq!((out.face_count(), out.edge_count()), (1, 6));
    // the wall moved: the step's new side runs from x = 34.999, not from 20
    for at in [[34.999, 24.999, 0.0], [34.999, 25.0, 0.0]] {
        assert!(out.record().vertices.iter().any(|v| v.point.iter().zip(at).all(|(p, q)| (p - q).abs() < 1e-5)), "no corner at {at:?}");
    }
}

/// A wall x = 20 from y = 10 to 30 at the bottom of a notch, between a level side at y = 10 and one
/// climbing at 45° from y = 30. Both moved 8.2 into the notch cut it back from both ends, to
/// y = 18.2 and 30 − 8.2 √2 = 18.4034: a hundredth of it is left, and moves out 8.2 itself. The
/// level side adds 20 × 8.2; the climbing one, met by the top carried on, (20 + 8.2 √2)² / 2 − 200;
/// the wall 8.2 wide, 0.2034 high at x = 20 and climbing at 45°.
#[test]
fn a_side_cut_back_from_both_ends_is_still_the_one_picked() {
    let half = (20.0_f64 / 42.5).det_asin();
    let arc = Seg2::Arc { center: Vec2::new(20.0, 37.5), radius: 42.5, start: -FRAC_PI_2 - half, sweep: 2.0 * half };
    let at = [[40.0, 0.0], [40.0, 10.0], [20.0, 10.0], [20.0, 30.0], [40.0, 50.0], [0.0, 50.0], [0.0, 0.0]];
    let s = sheet(std::iter::once(arc).chain(at.windows(2).map(|w| line(w[0], w[1]))).collect());
    let d = 8.2;
    let picks = [Vec3::new(30.0, 10.0, 0.0), Vec3::new(30.0, 40.0, 0.0), Vec3::new(20.0, 13.0, 0.0)];
    let out = extended(&s, &picks, ExtendLimit::Distance(d)).unwrap();
    let down = d * 2.0_f64.sqrt();
    let climbing = 0.5 * (20.0 + down) * (20.0 + down) - 200.0;
    let wall = d * (20.0 - d - down) + 0.5 * d * d;
    assert_area(&out, measure(&s).unwrap().area + 20.0 * d + climbing + wall);
    assert_eq!((out.face_count(), out.edge_count()), (1, 7));
}

/// Two L's apart in one body, the step of one moved up 15 to the top of the wall beside it, which
/// is then gone: 300 mm² more, with one edge fewer in the extended face and the other as it was.
#[test]
fn a_side_that_takes_its_neighbour_away_extends_beside_a_face_apart() {
    let (a, b) = (ell(0.0), ell(100.0));
    let pieces = [&a, &b]
        .iter()
        .enumerate()
        .map(|(i, s)| (s.record().clone(), vec![crate::record::from_face(i, 0, crate::history::Change::Modified)]))
        .collect();
    let two = crate::surfaces::sheet_of(pieces, false, &[&a, &b]).unwrap();
    assert_eq!((two.face_count(), two.edge_count()), (2, 12));
    let out = extended(&two, &[Vec3::new(30.0, 10.0, 0.0)], ExtendLimit::Distance(15.0)).unwrap();
    assert_area(&out, 2.0 * measure(&a).unwrap().area + 300.0);
    assert_eq!((out.face_count(), out.edge_count()), (2, 11));
}
