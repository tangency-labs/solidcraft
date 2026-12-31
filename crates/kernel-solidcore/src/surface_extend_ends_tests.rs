//! Surface Extend on a flat sheet at a side whose neighbours, carried on, miss the moved side
//! (#37026): it ends square to itself or on its neighbour. And up to a target, with a curved side.
//! Areas are measured on meshes where a side is curved, so those are compared to 1e-4.

use cad_geom::det::DetMath;
use cad_geom::plane_geom::PlaneGeom;
use cad_geom::vec_geom::Vec3Geom as _;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use crate::body::Body;
use crate::surface_extend::ExtendNote;
use crate::{ExtendLimit, ExtendMode, ExtendOptions, SplitTool, extend_surface, extend_surface_noted, measure, patch_region};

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

/// Up to an upright sheet on y = −3 that starts at x = 50, 10 past the side's right end: the whole side
/// stands past its border, so it goes to the sheet's plane, continued. It gives the same rectangle, 40 by
/// 28, and says that the end is off the sheet, its left corner 50 from it.
#[test]
fn an_arc_side_that_curves_in_goes_to_a_sheet_it_stands_past() {
    let wall = upright(&[[50.0, -3.0], [90.0, -3.0]]);
    let opts = ExtendOptions { mode: ExtendMode::Natural, limit: ExtendLimit::UpToBody(&wall), neighbours: true, angle: 0.0 };
    let (out, notes) = extend_surface_noted(&over_an_arc(), &[Vec3::new(20.0, 5.0, 0.0)], &opts).unwrap();
    assert_area(&out, 1120.0);
    assert!((measure(&out).unwrap().bbox.min.y + 3.0).abs() < 1e-6);
    let [ExtendNote::EndsPastBody { farthest, unchecked: None, .. }] = notes.as_slice() else { panic!("{notes:?}") };
    assert!((farthest - 50.0).abs() < 1e-6, "{farthest}");
}

/// From 42.5 the circle has shrunk to nothing.
#[test]
fn an_arc_side_moved_too_far_says_why() {
    let e = extended(&over_an_arc(), &[Vec3::new(20.0, 5.0, 0.0)], ExtendLimit::Distance(45.0)).unwrap_err().to_string();
    assert!(e.contains("folds over itself"), "{e}");
}

/// The arc side up to slanted lines. Moved out d < 42.5 its ends run on straight to the sides, to
/// y = −17 d / 15 there, never below −48.17. The line from (0, −61) to (40, −1) cuts the moved arc off
/// at the right and leaves the straight piece at x = 0 short of it: refused. The one from (0, −20) to
/// (40, −4) is reached all along: 40 (25 + 12) = 1480 in area.
#[test]
fn an_arc_side_that_curves_in_reaches_a_slanted_target_all_along_or_is_refused() {
    let at = [Vec3::new(20.0, 5.0, 0.0)];
    for (left, right, area) in [(-61.0, -1.0, None), (-20.0, -4.0, Some(1480.0))] {
        let slope = (right - left) / 40.0;
        let plane = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, left, 0.0), Vec3::new(-slope, 1.0, 0.0)).unwrap());
        let wall = upright(&[[-10.0, left - 10.0 * slope], [50.0, right + 10.0 * slope]]);
        let face = SplitTool::Face { body: &wall, face: 0 };
        for limit in [ExtendLimit::UpTo(&plane), ExtendLimit::UpTo(&face), ExtendLimit::UpToBody(&wall)] {
            let out = extended(&over_an_arc(), &at, limit);
            match area {
                Some(area) => assert_flat_area(&out.unwrap(), area),
                None => assert_refused(out),
            }
        }
    }
}

/// A step whose top bulges, the arc (20, 10)-(40, 10) of radius 50 / 3 about (30, −10 / 3), beside a wall
/// that climbs from (20, 10) along (−0.96, 0.28) to (−4, 17). Moved out d it ends at (20 − 0.6 d, 10 + 0.8
/// d) and runs on straight, along (−0.8, −0.6), to the wall at (20 − 1.2 d, 10 + 0.35 d). Up to y = 18,
/// over the wall's top, it is on the line all along from 22.86 out, past the wall, which is carried on
/// from its top to (−52 / 7, 18): 24 · 13.5 = 324 under the wall, 20 · 18 = 360 under the line right of it, and
/// the triangle between the wall and the line, 192 / 7 by 8 halved: 793.7143. Up to y = 14 it is reached
/// all along from 80 / 7 out: 44 by 14, and the sheet's corner over the line, 72 / 7 by 3 halved, which the
/// plane or the face's surface also runs through and which stays (#43244), 616 + 15.4286. The same with an
/// upright face 8 high sewn to the sheet's lower side, 352 more: the sewing keeps the straight piece known
/// as part of the side.
#[test]
fn a_curved_side_that_runs_on_to_its_neighbour_is_cut_all_along() {
    let s = sheet(vec![
        line([-4.0, 0.0], [40.0, 0.0]),
        line([40.0, 0.0], [40.0, 10.0]),
        arc_through([40.0, 10.0], [30.0, 40.0 / 3.0], [20.0, 10.0]),
        line([20.0, 10.0], [-4.0, 17.0]),
        line([-4.0, 17.0], [-4.0, 0.0]),
    ]);
    let at = [Vec3::new(30.0, 40.0 / 3.0, 0.0)];
    let (high, low) = (falling(18.0, 0.0), falling(14.0, 0.0));
    let (over, under) = (upright(&[[-30.0, 18.0], [60.0, 18.0]]), upright(&[[-30.0, 14.0], [60.0, 14.0]]));
    let face = |body| SplitTool::Face { body, face: 0 };
    for limit in [ExtendLimit::UpTo(&high), ExtendLimit::UpTo(&face(&over)), ExtendLimit::UpToBody(&over)] {
        assert_area(&extended(&s, &at, limit).unwrap(), 792.0 + 12.0 / 7.0);
    }
    for limit in [ExtendLimit::UpTo(&low), ExtendLimit::UpTo(&face(&under))] {
        assert_area(&extended(&s, &at, limit).unwrap(), 616.0 + 108.0 / 7.0);
    }
    let flap = crate::extrude_sheet(&Plane::XY, &[vec![line([-4.0, 0.0], [40.0, 0.0])]], 0.0, 8.0).unwrap();
    let sewn = crate::stitch(&[&s, &flap], 0.0).unwrap();
    assert_area(&extended(&sewn, &at, ExtendLimit::UpTo(&high)).unwrap(), 792.0 + 12.0 / 7.0 + 352.0);
    assert_area(&extended(&sewn, &at, ExtendLimit::UpTo(&low)).unwrap(), 616.0 + 108.0 / 7.0 + 352.0);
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

/// The L a hundred times as large with the wall beside its step only 2e-4 high. The step moved up that
/// much takes it away, and picked next it is gone. Every point of it is as near to the top it ended on
/// as two edges have to be to be one, 1e-7 of the sheet's size; the top is not what was picked.
#[test]
fn a_short_side_that_is_gone_is_not_the_side_it_ended_on() {
    let half = (20.0_f64 / 42.5).det_asin();
    let arc = Seg2::Arc { center: Vec2::new(2000.0, 3750.0), radius: 4250.0, start: -FRAC_PI_2 - half, sweep: 2.0 * half };
    let (step, top) = (1000.0, 1000.0002);
    let at = [[4000.0, 0.0], [4000.0, step], [2000.0, step], [2000.0, top], [0.0, top], [0.0, 0.0]];
    let s = sheet(std::iter::once(arc).chain(at.windows(2).map(|w| line(w[0], w[1]))).collect());
    let picks = [Vec3::new(3000.0, step, 0.0), Vec3::new(2000.0, step + 1e-4, 0.0)];
    let one = extended(&s, &picks[..1], ExtendLimit::Distance(top - step)).unwrap();
    assert!(one.edge_count() < s.edge_count());
    let gone = extended(&s, &picks, ExtendLimit::Distance(top - step)).unwrap_err().to_string();
    assert!(gone.contains("is gone"), "{gone}");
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

/// The sheet with corners at `at`, straight between them.
fn outline(at: &[[f64; 2]]) -> Body {
    sheet(at.iter().zip(at.iter().cycle().skip(1)).map(|(a, b)| line(*a, *b)).collect())
}

/// An L, `x` along: its foot 40 by 10, its wall from y = 10 to `top` at x = 20. The foot's upper side
/// (20, 10)-(40, 10) moved up ends on that wall, the side beside it, as long as it stays under `top`.
fn straight_ell(x: f64, top: f64) -> Body {
    outline(&[[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [20.0, 10.0], [20.0, top], [0.0, top]].map(|[a, b]| [a + x, b]))
}

/// Where the foot's upper side of [`straight_ell`] is picked.
const STEP: Vec3 = Vec3::new(30.0, 10.0, 0.0);

/// The upright plane over the line through (20, `high`) that falls by `slope` along X.
fn falling(high: f64, slope: f64) -> SplitTool<'static> {
    SplitTool::Plane(Plane::from_normal(Vec3::new(20.0, high, 0.0), Vec3::new(slope, 1.0, 0.0)).unwrap())
}

/// The upright sheet over the lines through `at`, 5 to either side of the XY plane.
fn upright(at: &[[f64; 2]]) -> Body {
    let chain = at.windows(2).map(|w| line(w[0], w[1])).collect();
    crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 5.0).unwrap()
}

fn assert_flat_area(b: &Body, want: f64) {
    let got = measure(b).unwrap().area;
    assert!((got - want).abs() < 1e-6, "{got}, not {want}");
}

/// The area up to a body, whose stop leaves the corners there within the body's tolerance, 1e-5.
fn assert_area_to_a_body(b: &Body, want: f64) {
    let got = measure(b).unwrap().area;
    assert!((got - want).abs() < 1e-3, "{got}, not {want}");
}

/// Refused as a distance no length reaches, by no fault of the kernel's.
fn assert_refused(out: crate::Result<Body>) {
    match out {
        Err(crate::KernelError::Invalid(_)) => {}
        Err(e) => panic!("{e:?}"),
        Ok(b) => panic!("built, {} in area", measure(&b).unwrap().area),
    }
}

/// Refused as the target would cut off a part of the sheet as it was (#43244).
fn assert_cuts_the_sheet(out: crate::Result<Body>) {
    let e = out.map(|b| measure(&b).unwrap().area).unwrap_err().to_string();
    assert!(e.contains("the target also cuts through another part of the surface, which would be cut off with the extension"), "{e}");
}

/// The foot's upper side up to the slanted line y = 30 − (x − 20) / 2: at the wall the line is at 30,
/// past the wall's top at 25. A side that ended on the wall would be 6 short of it there at 24, say. It
/// goes on past the wall's top instead, as a side moved out by its own distance does, and the wall is
/// carried on to the line: 500 and 20 (30 + 20) / 2 = 500 more, six edges. The same up to a face and a
/// body over the line.
#[test]
fn a_side_that_ends_on_its_neighbour_goes_on_past_it_up_to_a_plane_over_its_top() {
    let s = straight_ell(0.0, 25.0);
    let plane = falling(30.0, 0.5);
    let wall = upright(&[[20.0, 30.0], [50.0, 15.0]]);
    let face = SplitTool::Face { body: &wall, face: 0 };
    for limit in [ExtendLimit::UpTo(&plane), ExtendLimit::UpTo(&face)] {
        let out = extended(&s, &[STEP], limit).unwrap();
        assert_flat_area(&out, 1000.0);
        assert_eq!((out.face_count(), out.edge_count()), (1, 6));
    }
    assert_area_to_a_body(&extended(&s, &[STEP], ExtendLimit::UpToBody(&wall)).unwrap(), 1000.0);
}

/// The same up to the line y = 22 − (x − 20) / 2, from 22 at the wall to 12 at x = 40: 12 out the side is
/// past it all along, and the sheet right of the wall is 20 (22 + 12) / 2 = 340 in area. A plane there, and
/// a face's surface extended, run on through the sheet left of the wall, across its corner from (20, 22) to
/// (14, 25), and leave it whole (#43244): 500 + 340. So does a body that turns up along the wall there. One
/// that only starts at the wall leaves the extension joined to the sheet above it at any length past 12,
/// and is refused.
#[test]
fn a_side_that_ends_on_its_neighbour_is_cut_all_along_by_what_it_reaches() {
    let s = straight_ell(0.0, 25.0);
    let plane = falling(22.0, 0.5);
    let wall = upright(&[[20.0, 22.0], [50.0, 7.0]]);
    let face = SplitTool::Face { body: &wall, face: 0 };
    for limit in [ExtendLimit::UpTo(&plane), ExtendLimit::UpTo(&face)] {
        assert_flat_area(&extended(&s, &[STEP], limit).unwrap(), 500.0 + 340.0);
    }
    let bent = upright(&[[20.0, 30.0], [20.0, 22.0], [50.0, 7.0]]);
    assert_area_to_a_body(&extended(&s, &[STEP], ExtendLimit::UpToBody(&bent)).unwrap(), 500.0 + 340.0);
    assert_refused(extended(&s, &[STEP], ExtendLimit::UpToBody(&wall)));
}

/// Up to a body over the line y = 22 − (x − 20) / 2 that turns up along the wall beside the side: the sheet
/// as it was, 700, and 20 by 7 in the mean over the foot, whichever way the sheet lies (turned by quarters
/// about the origin, the body with it). The kernel's own point inside the face is a twentieth of the way
/// up the sheet, and with the wall pointing down that is past the line. The level plane y = 22 runs on
/// through the wall, 3 under its top, and leaves it whole (#43244): 700 and 20 by 12.
#[test]
fn a_side_that_ends_on_its_neighbour_keeps_its_own_piece_whichever_way_the_sheet_lies() {
    let ell = [[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [20.0, 10.0], [20.0, 25.0], [0.0, 25.0]];
    for (c, s) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
        let turned = |[x, y]: [f64; 2]| [c * x - s * y, s * x + c * y];
        let ([px, py], [nx, ny], [x, y]) = (turned([20.0, 22.0]), turned([0.0, 1.0]), turned([STEP.x, STEP.y]));
        let plane = SplitTool::Plane(Plane::from_normal(Vec3::new(px, py, 0.0), Vec3::new(nx, ny, 0.0)).unwrap());
        let (sheet, at) = (outline(&ell.map(turned)), [Vec3::new(x, y, 0.0)]);
        assert_flat_area(&extended(&sheet, &at, ExtendLimit::UpTo(&plane)).unwrap(), 940.0);
        let bent = upright(&[[20.0, 30.0], [20.0, 22.0], [50.0, 7.0]].map(turned));
        assert_area_to_a_body(&extended(&sheet, &at, ExtendLimit::UpToBody(&bent)).unwrap(), 840.0);
    }
}

/// The L's wall 35 high, 25 of it over the foot, and the line y = 27.5 − 7 (x − 20) / 24: the side's middle
/// is 14.5833 under it, 14 square across (the line's normal is (7, 24) / 25), so the search's first length,
/// 1.25 times that, is 17.5 and puts the side's end on the wall at 27.5, on the line itself, and the rest
/// past it. Nothing of the side is left: up to a body over the line that turns up along the wall, the sheet
/// is the wall, 20 · 35, and what lies under the line right of it, 20 (27.5 + 21.6667) / 2 = 491.6667. The
/// plane crosses the wall as well, from 33.3333 at x = 0 to 27.5 at x = 20, and leaves it whole (#43244):
/// the same 1191.6667.
#[test]
fn a_side_whose_end_on_its_neighbour_is_on_the_target_is_cut_off() {
    let s = straight_ell(0.0, 35.0);
    assert_flat_area(&extended(&s, &[STEP], ExtendLimit::UpTo(&falling(27.5, 7.0 / 24.0))).unwrap(), 700.0 + 1475.0 / 3.0);
    let bent = upright(&[[20.0, 40.0], [20.0, 27.5], [44.0, 20.5]]);
    assert_area_to_a_body(&extended(&s, &[STEP], ExtendLimit::UpToBody(&bent)).unwrap(), 700.0 + 1475.0 / 3.0);
}

/// A body over the lines (28, 30)-(28, 16)-(50, 16), 6 from the side's middle: the search's first length is
/// 7.5, and the side then ends at y = 17.5, the middle of the wall beside it, which an edge that is that
/// wall also holds. The body cuts it off right of x = 28 and leaves it from 20 to 28: refused, as no length
/// brings it onto the body there.
#[test]
fn a_side_that_ends_at_the_middle_of_its_neighbour_is_not_the_neighbour() {
    let bent = upright(&[[28.0, 30.0], [28.0, 16.0], [50.0, 16.0]]);
    assert_refused(extended(&straight_ell(0.0, 25.0), &[STEP], ExtendLimit::UpToBody(&bent)));
}

/// Stairs down from y = 40 to 25 at x = 20 and to 10 at x = 40, 60 long. Both steps' upper sides picked in
/// one go end on the wall beside them, and need as long an extension each up to a line that falls 3 in 4:
/// 14 up to the one through (20, 39), short of the 15 at which the walls are gone. Under it the sheet right
/// of x = 20 is 40 (39 + 9) / 2 = 960 in area. But the line also crosses both picked sides themselves, at
/// (38.6667, 25) and (58.6667, 10), and those 960 lack the sheet's own corners past it there, 2 / 3 each:
/// at an inside corner nothing of the sheet may go (#43244), so it is refused. Up to the line through
/// (20, 44) both move 19 and more, past the tops of the walls beside them: 800 and 40 (44 + 14) / 2 = 1160.
#[test]
fn two_sides_that_end_on_their_neighbours_are_cut_all_along_or_refused() {
    let s = outline(&[[0.0, 0.0], [60.0, 0.0], [60.0, 10.0], [40.0, 10.0], [40.0, 25.0], [20.0, 25.0], [20.0, 40.0], [0.0, 40.0]]);
    let steps = [Vec3::new(30.0, 25.0, 0.0), Vec3::new(50.0, 10.0, 0.0)];
    assert_cuts_the_sheet(extended(&s, &steps, ExtendLimit::UpTo(&falling(39.0, 0.75))));
    assert_flat_area(&extended(&s, &steps, ExtendLimit::UpTo(&falling(44.0, 0.75))).unwrap(), 1960.0);
}

/// The L of [`a_side_that_ends_on_its_neighbour_is_cut_all_along_by_what_it_reaches`] in a body of
/// several faces: beside another L 100 along (700 in area), and sewn to an upright face 8 high on its
/// lower side (320). By 12 it is 700 + 20 · 12 = 940 with the other face as it was. Up to the lower line it
/// is 840, as it is alone, its corner over the line whole (#43244); the sewn body has that up to a body
/// there that turns up along the wall, too. Up to the higher line, past the wall's top, it is 1000, as it
/// is alone.
#[test]
fn a_side_that_ends_on_its_neighbour_is_the_same_in_a_body_of_several_faces() {
    let ell = straight_ell(0.0, 25.0);
    let beside = straight_ell(100.0, 25.0);
    let apart = [&ell, &beside]
        .iter()
        .enumerate()
        .map(|(i, s)| (s.record().clone(), vec![crate::record::from_face(i, 0, crate::history::Change::Modified)]))
        .collect();
    let apart = crate::surfaces::sheet_of(apart, false, &[&ell, &beside]).unwrap();
    let flap = crate::extrude_sheet(&Plane::XY, &[vec![line([0.0, 0.0], [40.0, 0.0])]], 0.0, 8.0).unwrap();
    let sewn = crate::stitch(&[&ell, &flap], 0.0).unwrap();
    for (body, edges, other) in [(&apart, 12, 700.0), (&sewn, 9, 320.0)] {
        assert_eq!((body.face_count(), body.edge_count()), (2, edges), "{other}");
        let out = extended(body, &[STEP], ExtendLimit::UpTo(&falling(22.0, 0.5))).unwrap_or_else(|e| panic!("{other}: {e}"));
        assert_flat_area(&out, 840.0 + other);
        let out = extended(body, &[STEP], ExtendLimit::Distance(12.0)).unwrap_or_else(|e| panic!("{other}: {e}"));
        assert_flat_area(&out, 940.0 + other);
        let out = extended(body, &[STEP], ExtendLimit::UpTo(&falling(30.0, 0.5))).unwrap_or_else(|e| panic!("{other}: {e}"));
        assert_flat_area(&out, 1000.0 + other);
    }
    let bent = upright(&[[20.0, 30.0], [20.0, 22.0], [50.0, 7.0]]);
    assert_area_to_a_body(&extended(&sewn, &[STEP], ExtendLimit::UpToBody(&bent)).unwrap(), 840.0 + 320.0);
}

/// The arc from `a` through `m` to `b`.
fn arc_through(a: [f64; 2], m: [f64; 2], b: [f64; 2]) -> Seg2 {
    let sq = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
    let d = 2.0 * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
    let x = (sq(a) * (m[1] - b[1]) + sq(m) * (b[1] - a[1]) + sq(b) * (a[1] - m[1])) / d;
    let y = (sq(a) * (b[0] - m[0]) + sq(m) * (a[0] - b[0]) + sq(b) * (m[0] - a[0])) / d;
    let angle = |p: [f64; 2]| (p[1] - y).det_atan2(p[0] - x);
    let turn = |from: f64, to: f64| (to - from).rem_euclid(2.0 * PI);
    let start = angle(a);
    let round = turn(start, angle(b));
    let sweep = if turn(start, angle(m)) < round { round } else { round - 2.0 * PI };
    Seg2::Arc { center: Vec2::new(x, y), radius: ((a[0] - x).det_powi(2) + (a[1] - y).det_powi(2)).sqrt(), start, sweep }
}

/// Trim with Extend of a hand-drawn sheet up to an upright wall. The spline side nearest the wall moves
/// out and ends on the side (5.346, −1.774)-(16.756, 13.347) beside it, which runs along the wall 19.24
/// away from it all the way: no length brings the moved side's end there onto the wall, and the
/// trim is refused. A length at which its other end just touches the wall is not enough.
#[test]
fn trim_with_extend_is_refused_where_the_moved_side_stays_off_the_wall() {
    let s = sheet(vec![
        arc_through([-21.970203, 6.105975], [-23.598591, 4.195154], [-24.212973, 1.760936]),
        line([-24.212973, 1.760936], [-24.485188, -13.391745]),
        arc_through([-24.485188, -13.391745], [-22.674241, -18.391378], [-17.988258, -20.904824]),
        line([-17.988258, -20.904824], [6.439, -24.02]),
        Seg2::Cubic { p0: Vec2::new(6.439, -24.02), p1: Vec2::new(0.228, -16.966), p2: Vec2::new(2.043, -9.295), p3: Vec2::new(5.346, -1.774) },
        line([5.346, -1.774], [16.756, 13.347]),
        line([16.756, 13.347], [1.520093, 19.935771]),
        arc_through([1.520093, 19.935771], [-1.376038, 20.365135], [-4.100598, 19.293364]),
        line([-4.100598, 19.293364], [-21.970203, 6.105975]),
    ]);
    let along = |t: f64| [19.616209 + 0.602337 * t, -14.801993 + 0.798242 * t];
    let chain = vec![line(along(-150.0), along(150.0))];
    let wall = crate::extrude_sheet(&Plane::XY, &[chain], -20.0, 20.0).unwrap();
    let [x, y] = along(149.0);
    let (keep, keep_wall) = (crate::TrimKeep::Side(Vec3::new(10.700718, 5.338893, 0.0)), crate::TrimKeep::Side(Vec3::new(x, y, -19.0)));
    let out = crate::mutual_trim(&s, &wall, keep, keep_wall, true);
    assert_refused(out.map(|(sheet, _)| sheet));
}

fn plane_at(origin: [f64; 2], normal: [f64; 2]) -> SplitTool<'static> {
    SplitTool::Plane(Plane::from_normal(Vec3::new(origin[0], origin[1], 0.0), Vec3::new(normal[0], normal[1], 0.0)).unwrap())
}

/// #43244: the L (0, 0) (12, 0) (12, 5) (4, 5) (4, 12) (0, 12), 88, and the T of 450. An edge at an
/// inside corner up to a plane along it, or a face on that plane, that also crosses the leg beside it adds
/// the strip, 8 × 1, 7 × 1 and 10 × 2, for 96, 95 and 470, as an extension by that distance does. The leg
/// was cut off at the plane, for 72, 60 and 340.
#[test]
fn an_edge_at_an_inside_corner_extends_to_a_plane_that_crosses_the_leg_beside_it() {
    let l = [[0.0, 0.0], [12.0, 0.0], [12.0, 5.0], [4.0, 5.0], [4.0, 12.0], [0.0, 12.0]];
    let t = [[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [20.0, 10.0], [20.0, 25.0], [10.0, 25.0], [10.0, 10.0], [0.0, 10.0]];
    for (corners, at, to, normal, distance, right) in [
        (&l[..], [8.0, 5.0], [8.0, 6.0], [0.0, 1.0], 1.0, 96.0),
        (&l[..], [4.0, 8.5], [5.0, 8.5], [1.0, 0.0], 1.0, 95.0),
        (&t[..], [25.0, 10.0], [25.0, 12.0], [0.0, 1.0], 2.0, 470.0),
    ] {
        let (s, at) = (outline(corners), [Vec3::new(at[0], at[1], 0.0)]);
        let along = [normal[1] * 50.0, normal[0] * 50.0];
        let chain = vec![line([to[0] - along[0], to[1] - along[1]], [to[0] + along[0], to[1] + along[1]])];
        let wall = crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 5.0).unwrap();
        for tool in [plane_at(to, normal), SplitTool::Face { body: &wall, face: 0 }] {
            assert_flat_area(&extended(&s, &at, ExtendLimit::UpTo(&tool)).unwrap(), right);
        }
        assert_flat_area(&extended(&s, &at, ExtendLimit::Distance(distance)).unwrap(), right);
    }
}

/// #43244: up to a slanted plane the L keeps its long leg. The plane through (4, 6) and (12, 7) crosses
/// that leg, at y = 5.5 where x = 0, and adds 8 (1 + 2) / 2 = 12 to the 88.
#[test]
fn an_edge_extended_up_to_a_slanted_plane_keeps_another_leg_it_crosses() {
    let s = outline(&[[0.0, 0.0], [12.0, 0.0], [12.0, 5.0], [4.0, 5.0], [4.0, 12.0], [0.0, 12.0]]);
    let out = extended(&s, &[Vec3::new(8.0, 5.0, 0.0)], ExtendLimit::UpTo(&plane_at([4.0, 6.0], [-1.0, 8.0]))).unwrap();
    assert_flat_area(&out, 100.0);
}

/// #43244, between rounds: a U 40 wide with legs 10 wide, the left one 20 high with its two top corners
/// rounded at 3, the right one 35 high. 40 × 10 + 10 × 10 + 10 × 25 less 2 × 9 (1 − π/4). The top of the
/// left leg, 4 wide between its rounds, gains 4 × 5 up to y = 25, which crosses the right leg too, as an
/// extension by 5 does, and as much up to a plane that slants about its middle there.
#[test]
fn an_edge_between_rounds_extends_to_a_plane_that_crosses_another_leg() {
    let arc = |x: f64, start: f64| Seg2::Arc { center: Vec2::new(x, 17.0), radius: 3.0, start, sweep: FRAC_PI_2 };
    let s = sheet(vec![
        line([0.0, 0.0], [40.0, 0.0]),
        line([40.0, 0.0], [40.0, 35.0]),
        line([40.0, 35.0], [30.0, 35.0]),
        line([30.0, 35.0], [30.0, 10.0]),
        line([30.0, 10.0], [10.0, 10.0]),
        line([10.0, 10.0], [10.0, 17.0]),
        arc(7.0, 0.0),
        line([7.0, 20.0], [3.0, 20.0]),
        arc(3.0, FRAC_PI_2),
        line([0.0, 17.0], [0.0, 0.0]),
    ]);
    let before = 750.0 - 18.0 * (1.0 - FRAC_PI_4);
    assert_area(&s, before);
    let at = [Vec3::new(5.0, 20.0, 0.0)];
    assert_area(&extended(&s, &at, ExtendLimit::UpTo(&plane_at([5.0, 25.0], [0.0, 1.0]))).unwrap(), before + 20.0);
    assert_area(&extended(&s, &at, ExtendLimit::Distance(5.0)).unwrap(), before + 20.0);
    assert_area(&extended(&s, &at, ExtendLimit::UpTo(&plane_at([5.0, 25.0], [-0.1, 1.0]))).unwrap(), before + 20.0);
    // Slanted, and through no more of the right leg than its corner: y = 25 + 0.396 (x − 5) is at 34.9 at
    // x = 30, 0.1 under the top. The same for a face on it.
    let wall = upright(&[[-20.0, 15.1], [60.0, 46.78]]);
    for slanted in [plane_at([5.0, 25.0], [-0.396, 1.0]), SplitTool::Face { body: &wall, face: 0 }] {
        assert_area(&extended(&s, &at, ExtendLimit::UpTo(&slanted)).unwrap(), before + 20.0);
    }
}

/// #43244: at an inside corner nothing of the sheet may go. A plane behind the edge, y = 4, and one
/// that crosses it at x = 9, y = 5 + (x − 9)/4, which runs through the long leg at y ≤ 3.75, are refused. A
/// target face shorter than the edge is its whole plane, y = 6: 88 and 8 × 1 more.
#[test]
fn an_edge_at_an_inside_corner_up_to_a_plane_behind_or_through_it_is_refused() {
    let s = outline(&[[0.0, 0.0], [12.0, 0.0], [12.0, 5.0], [4.0, 5.0], [4.0, 12.0], [0.0, 12.0]]);
    let at = [Vec3::new(8.0, 5.0, 0.0)];
    for tool in [plane_at([8.0, 4.0], [0.0, 1.0]), plane_at([9.0, 5.0], [-0.25, 1.0]), plane_at([7.0, 5.0], [0.25, 1.0])] {
        let out = extended(&s, &at, ExtendLimit::UpTo(&tool)).map(|b| measure(&b).unwrap().area);
        assert!(matches!(out, Err(crate::KernelError::Invalid(_))), "{out:?}");
    }
    let wall = crate::extrude_sheet(&Plane::XY, &[vec![line([7.0, 6.0], [9.0, 6.0])]], -5.0, 5.0).unwrap();
    assert_flat_area(&extended(&s, &at, ExtendLimit::UpTo(&SplitTool::Face { body: &wall, face: 0 })).unwrap(), 96.0);
}

/// #43244 on a curved sheet: the half round wall of radius 20 about Z, z 0…30, less its part x > 0,
/// z > 12: 20 × π/2 × (30 + 12). Its edge z = 12 at the inside corner up to the plane z = 14, which also
/// crosses the high part, adds 20 × π/2 × 2 and loses nothing of what lies over 14 there: the edge ends
/// on the side beside it, as on a flat sheet. By the distance 2 the same. Up to z = 32, past the top of
/// that side, it is refused.
#[test]
fn an_edge_at_an_inside_corner_of_a_curved_sheet_extends_where_the_plane_crosses_the_rest() {
    let round = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 20.0, start: 0.0, sweep: PI }];
    let wall = crate::extrude_sheet(&Plane::XY, &[round], 0.0, 30.0).unwrap();
    let front = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let step = crate::extrude_sheet(&front, &[vec![line([0.0, 40.0], [0.0, 12.0]), line([0.0, 12.0], [30.0, 12.0])]], -40.0, 5.0).unwrap();
    let (low, on_step) = (Vec3::new(-20.0 * FRAC_PI_4.det_cos(), 20.0 * FRAC_PI_4.det_sin(), 5.0), Vec3::new(25.0, 30.0, 12.0));
    let (s, _) = crate::mutual_trim(&wall, &step, crate::TrimKeep::Side(low), crate::TrimKeep::Side(on_step), false).unwrap();
    assert_area(&s, 420.0 * PI);
    let at = [Vec3::new(-low.x, low.y, 12.0)];
    let level = |z: f64| SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY });
    assert_area(&extended(&s, &at, ExtendLimit::UpTo(&level(14.0))).unwrap(), 440.0 * PI);
    assert_area(&extended(&s, &at, ExtendLimit::Distance(2.0)).unwrap(), 440.0 * PI);
    assert_refused(extended(&s, &at, ExtendLimit::UpTo(&level(32.0))));
}

/// A second search with the strips let go past the walls beside them is worth its time only where a flat face
/// grows: the L's foot, and the round part of a wall that runs on tangent into a flat one, which grows with it.
/// Not the round part where it meets the flat one at a crease, which stays as it is.
#[test]
fn only_an_extension_that_grows_a_flat_face_is_searched_past_the_walls() {
    let grows = |s: &Body, at: Vec3| {
        let picked = crate::surface_extend::picked_edges(s.record(), s.size(), &[at]).unwrap();
        crate::surface_extend::grows_a_flat_face(s, &picked)
    };
    assert!(grows(&outline(&ELL), Vec3::new(30.0, 10.0, 0.0)));
    let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 20.0, start: 0.0, sweep: PI };
    let wall = |segs: Vec<Seg2>| crate::extrude_sheet(&Plane::XY, &[segs], 0.0, 30.0).unwrap();
    let top = Vec3::new(0.0, 20.0, 30.0);
    assert!(!grows(&wall(vec![round]), top));
    assert!(grows(&wall(vec![round, line([-20.0, 0.0], [-20.0, -10.0])]), top));
    assert!(!grows(&wall(vec![round, line([-20.0, 0.0], [-30.0, 0.0])]), top));
}

/// #43244: two edges of the L (0, 0) (40, 0) (40, 10) (20, 10) (20, 25) (0, 25) at once, the foot's end x = 40
/// and the wall's side x = 20 at the inside corner, up to the plane x = 42 − 0.4 y. It crosses the end
/// itself at y = 5, so what the foot has past it would go: refused, as past one of several edges no part of
/// the sheet goes. The end alone is a plain edge, and ends at the plane: 700 and 5 × 2 / 2 on, 5 × 2 / 2 off.
/// The side alone up to x = 32 + 0.2 y, which runs through the foot beside it, adds 15 (14 + 17) / 2 = 232.5
/// and leaves the foot whole. Both up to x = 42 − 2.4 y, at 18 where y = 10, are refused: it cuts the end
/// and the side off in one part, and gave 367.5.
#[test]
fn a_plain_edge_ends_at_a_plane_that_crosses_it_alone_and_not_with_one_at_an_inside_corner() {
    let s = straight_ell(0.0, 25.0);
    let (end, side) = (Vec3::new(40.0, 5.0, 0.0), Vec3::new(20.0, 17.0, 0.0));
    let crossing = plane_at([42.0, 0.0], [1.0, 0.4]);
    for picks in [[end, side], [side, end]] {
        assert_cuts_the_sheet(extended(&s, &picks, ExtendLimit::UpTo(&crossing)));
    }
    assert_flat_area(&extended(&s, &[end], ExtendLimit::UpTo(&crossing)).unwrap(), 700.0);
    assert_flat_area(&extended(&s, &[side], ExtendLimit::UpTo(&plane_at([32.0, 0.0], [1.0, -0.2]))).unwrap(), 932.5);
    assert_cuts_the_sheet(extended(&s, &[end, side], ExtendLimit::UpTo(&plane_at([42.0, 0.0], [1.0, 2.4]))));
}

/// #43244: the ends x = 40 and x = 30 of the two upper steps of a stair, one at the inside corner beside
/// the other, extended at once. Up to x = 42, which crosses the lowest step, out to x = 50, they add 2 × 10 +
/// 12 × 10 to the 1,400, and that step stays whole. Up to x = 52 it isn't crossed: 12 × 10 + 22 × 10 more.
#[test]
fn two_ends_side_by_side_at_an_inside_corner_extend_where_the_plane_crosses_a_third() {
    let corners =
        [[0.0, 0.0], [50.0, 0.0], [50.0, 10.0], [20.0, 10.0], [20.0, 20.0], [40.0, 20.0], [40.0, 30.0], [30.0, 30.0], [30.0, 40.0], [0.0, 40.0]];
    let s = sheet(corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| line(*a, *b)).collect());
    let picks = [Vec3::new(40.0, 25.0, 0.0), Vec3::new(30.0, 35.0, 0.0)];
    assert_flat_area(&extended(&s, &picks, ExtendLimit::UpTo(&plane_at([42.0, 0.0], [1.0, 0.0]))).unwrap(), 1540.0);
    assert_flat_area(&extended(&s, &picks, ExtendLimit::UpTo(&plane_at([52.0, 0.0], [1.0, 0.0]))).unwrap(), 1740.0);
}

/// Between rounds a target that crosses the picked edge is refused, as what lies past it would go: 40 × 20,
/// its lower corners rounded at 4, the edge y = 0 from 4 to 36 up to y = (x − 20)/16, which cuts back half of
/// the 32 and a piece of the round beyond x = 36.
#[test]
fn a_plane_that_crosses_an_edge_between_rounds_is_refused() {
    let arc = |x: f64, start: f64| Seg2::Arc { center: Vec2::new(x, 4.0), radius: 4.0, start, sweep: FRAC_PI_2 };
    let s = sheet(vec![
        line([4.0, 0.0], [36.0, 0.0]),
        arc(36.0, -FRAC_PI_2),
        line([40.0, 4.0], [40.0, 20.0]),
        line([40.0, 20.0], [0.0, 20.0]),
        line([0.0, 20.0], [0.0, 4.0]),
        arc(4.0, PI),
    ]);
    let before = 800.0 - 32.0 * (1.0 - FRAC_PI_4);
    assert_area(&s, before);
    assert_cuts_the_sheet(extended(&s, &[Vec3::new(20.0, 0.0, 0.0)], ExtendLimit::UpTo(&plane_at([20.0, 0.0], [-1.0, 16.0]))));
}

/// A quarter cone, its apex at the origin and its axis Y, 10 in radius at y = 10. Its straight side at
/// x = 0 turns about the apex, so one end of the moved side stays where it was: no inside corner. Up to
/// x = -5 the first length, 1.25 times the 5 from the side's middle, is the one taken, a turn of 1.25
/// at radius 5. Seen along the axis the quarter grows by a triangle from the apex to where the turned
/// side and the rim (30 degrees past the side) meet the plane, and by the rim's 30 degrees; the cone
/// is the square root of 2 times that. What the turned side keeps under the plane is left as it always
/// was.
#[test]
fn a_side_that_turns_about_an_apex_is_no_side_that_ends_on_its_neighbour() {
    let (o, up) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0));
    let cone = crate::revolve_sheet(&Plane::XY, &[vec![line([0.0, 0.0], [10.0, 10.0])]], o, up, 0.0, FRAC_PI_2).unwrap();
    let plane = SplitTool::Plane(Plane::from_normal(Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap());
    let out = extended(&cone, &[Vec3::new(0.0, 5.0, 5.0)], ExtendLimit::UpTo(&plane)).unwrap();
    let triangle = 0.5 * 5.0 * (75.0_f64.sqrt() - 5.0 / 1.25_f64.det_tan());
    let seen = 0.25 * PI * 100.0 + triangle + 50.0 * PI / 6.0;
    assert_area(&out, 2.0_f64.sqrt() * seen);
}

/// A six-sided sheet drawn either way round, and turned over, which lists its edges the other way: a pick
/// at a corner takes the same one of the two sides there alone and after the side across from them, whose
/// extension leaves the corner as it was.
#[test]
fn a_pick_at_a_corner_takes_the_same_side_alone_and_after_another() {
    let corners = [[0.0, 0.0], [30.0, -7.0], [52.0, 11.0], [47.0, 36.0], [19.0, 44.0], [-9.0, 23.0]];
    let gained = |b: &Body, picks: &[Vec3]| {
        let area = |b: &Body| measure(b).unwrap().area;
        area(&extended(b, picks, ExtendLimit::Distance(1.0)).unwrap()) - area(b)
    };
    let mut drawn = vec![corners];
    drawn.push(corners);
    drawn[1].reverse();
    for at in drawn {
        let one_way = outline(&at);
        let over = crate::surfaces::reverse_faces(&one_way, &[]).unwrap();
        for b in [one_way, over] {
            for i in 0..6 {
                let corner = Vec3::new(at[i][0], at[i][1], 0.0);
                let [p, q] = [at[(i + 2) % 6], at[(i + 3) % 6]];
                let across = Vec3::new(0.4 * p[0] + 0.6 * q[0], 0.4 * p[1] + 0.6 * q[1], 0.0);
                let (alone, first) = (gained(&b, &[corner]), gained(&b, &[across]));
                let both = gained(&b, &[across, corner]);
                assert!((both - alone - first).abs() < 1e-6, "corner {i}: {both}, not {alone} and {first}");
            }
        }
    }
}

/// The L of [`straight_ell`] picked 1e-8 inside the foot's upper side and 3e-8 inside the side at x = 40,
/// at the corner they share, its outline begun at each of its corners: both are as near as can be told
/// (a billionth of the sheet's size), and the extension takes the nearer, whichever the sheet lists
/// first. Up to a target it is that side which has to reach it: the slanted line over the wall's top gives
/// 1000, and so does a body on it; a body over a lower one, turned up along the wall, gives 840, as
/// with the side picked in the middle. So does the plane over that line, which crosses the wall's corner (#43244).
#[test]
fn up_to_a_target_the_side_the_extension_moved_is_followed_from_a_pick_at_a_corner() {
    let mut at = [[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [20.0, 10.0], [20.0, 25.0], [0.0, 25.0]];
    let corner = [Vec3::new(40.0 - 3e-8, 10.0 - 1e-8, 0.0)];
    let (over, reached) = (falling(30.0, 0.5), falling(22.0, 0.5));
    let wall = upright(&[[20.0, 30.0], [50.0, 15.0]]);
    let bent = upright(&[[20.0, 30.0], [20.0, 22.0], [50.0, 7.0]]);
    for _ in 0..at.len() {
        let s = outline(&at);
        assert_flat_area(&extended(&s, &corner, ExtendLimit::UpTo(&over)).unwrap(), 1000.0);
        assert_area_to_a_body(&extended(&s, &corner, ExtendLimit::UpToBody(&wall)).unwrap(), 1000.0);
        assert_flat_area(&extended(&s, &corner, ExtendLimit::UpTo(&reached)).unwrap(), 840.0);
        assert_area_to_a_body(&extended(&s, &corner, ExtendLimit::UpToBody(&bent)).unwrap(), 840.0);
        at.rotate_left(1);
    }
}

/// A spline target over one of two sides extended at once, exactly as wide as it, is continued to the
/// other where that one ends on the walls beside it at both ends, and so adds no corner off the sheet
/// as it was. The leg x 0…10 up to y = 30, the floor y = 0 of the slot x 36…40 between walls up to
/// y = 70, and the base y −10…0 under both, x 0…44. The target over the leg is at y = 35 in the mean
/// (the cubic through 35 at x = 0 and 10, its inner points 10 / 3 below and above, falling 1 in 1 at
/// both ends), and goes on past it as the line y = 45 − x. So it also runs through the walls beside the
/// slot, at y = 15 to 9 and 5 to 1, and leaves them whole (#43244): 1440 + 10 · 5 over the leg + 4 · 7 in the
/// slot = 1518.
#[test]
fn a_spline_target_as_wide_as_one_side_reaches_the_other_that_ends_on_its_neighbours() {
    let s = outline(&[
        [0.0, -10.0],
        [44.0, -10.0],
        [44.0, 70.0],
        [40.0, 70.0],
        [40.0, 0.0],
        [36.0, 0.0],
        [36.0, 70.0],
        [30.0, 70.0],
        [30.0, 0.0],
        [10.0, 0.0],
        [10.0, 30.0],
        [0.0, 30.0],
    ]);
    let third = 10.0 / 3.0;
    let [p0, p1, p2, p3] = [[0.0, 35.0], [third, 35.0 - third], [2.0 * third, 35.0 + third], [10.0, 35.0]].map(|[x, y]| Vec2::new(x, y));
    let wall = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Cubic { p0, p1, p2, p3 }]], -5.0, 5.0).unwrap();
    let tool = SplitTool::Face { body: &wall, face: 0 };
    let (leg, floor) = (Vec3::new(5.0, 30.0, 0.0), Vec3::new(38.0, 0.0, 0.0));
    for picks in [[leg, floor], [floor, leg]] {
        assert_area(&extended(&s, &picks, ExtendLimit::UpTo(&tool)).unwrap(), 1518.0);
    }
}

/// A sheet drawn once and laid in several ways ([`lays`]).
struct Lay {
    /// Along −X of the plane rather than X: drawn mirrored, and so the other way round.
    mirrored: bool,
    plane: Plane,
}

/// As drawn, mirrored, turned by a quarter, and mirrored on a plane that leans every way.
fn lays() -> [Lay; 4] {
    let quarter = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::new(-1.0, 0.0, 0.0) };
    let leaning = Plane::from_normal(Vec3::new(3.0, -2.0, 5.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
    [(false, Plane::XY), (true, Plane::XY), (false, quarter), (true, leaning)].map(|(mirrored, plane)| Lay { mirrored, plane })
}

impl Lay {
    fn flat(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [if self.mirrored { -x } else { x }, y]
    }

    fn at(&self, p: [f64; 2]) -> Vec3 {
        let [x, y] = self.flat(p);
        self.plane.to_world(Vec2::new(x, y))
    }

    /// The sheet with corners at the first of each pair, the side on from it straight, or an arc through
    /// the second.
    fn sheet(&self, corners: &[([f64; 2], Option<[f64; 2]>)]) -> Body {
        let segs = corners.iter().zip(corners.iter().cycle().skip(1)).map(|((a, through), (b, _))| match through {
            Some(m) => arc_through(self.flat(*a), self.flat(*m), self.flat(*b)),
            None => line(self.flat(*a), self.flat(*b)),
        });
        patch_region(&self.plane, &Region2 { outer: Loop2 { segs: segs.collect() }, holes: vec![] }).unwrap()
    }

    /// The plane square to the sheet through `at`, its normal along `normal` in the sheet.
    fn target(&self, at: [f64; 2], normal: [f64; 2]) -> SplitTool<'static> {
        let [x, y] = self.flat(normal);
        SplitTool::Plane(Plane::from_normal(self.at(at), self.plane.dir_to_world(Vec2::new(x, y))).unwrap())
    }
}

/// `corners` with straight sides between them.
fn straight(corners: &[[f64; 2]]) -> Vec<([f64; 2], Option<[f64; 2]>)> {
    corners.iter().map(|c| (*c, None)).collect()
}

/// The L of [`straight_ell`], 700 in area.
const ELL: [[f64; 2]; 6] = [[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [20.0, 10.0], [20.0, 25.0], [0.0, 25.0]];

/// The middle of the arc of radius 3 about `center` that rounds an inside corner below it, to the left
/// (`sign` −1) or the right (1).
fn round_middle(center: [f64; 2], sign: f64) -> [f64; 2] {
    let off = 3.0 * FRAC_PI_4.det_sin();
    [center[0] + sign * off, center[1] - off]
}

/// Two sides at one inside corner picked at once, in either order. The L's foot and wall up to y = 30 make
/// the rectangle 40 by 30. Its foot's upper side and end up to x + y = 60 make the wall as drawn, 500, and
/// the triangle (20, 0) (60, 0) (20, 40), 800: the plane is over the wall's top at x = 20, and the strip runs
/// free from there. With the wall's top picked too it is the whole triangle, 60 by 60 halved. The rectangle
/// is the same up to a block over y = 30.
#[test]
fn several_sides_at_an_inside_corner_extend_together_up_to_a_plane() {
    let (step, end, top) = ([30.0, 10.0], [40.0, 5.0], [10.0, 25.0]);
    for lay in lays() {
        let s = lay.sheet(&straight(&ELL));
        assert_flat_area(&s, 700.0);
        let (level, across) = (lay.target([0.0, 30.0], [0.0, 1.0]), lay.target([60.0, 0.0], [1.0, 1.0]));
        for (picks, tool, area, edges) in [
            (vec![step, top], &level, 1200.0, 4),
            (vec![top, step], &level, 1200.0, 4),
            (vec![step, end], &across, 1300.0, 5),
            (vec![end, step], &across, 1300.0, 5),
            (vec![step, end, top], &across, 1800.0, 3),
        ] {
            let at: Vec<Vec3> = picks.iter().map(|p| lay.at(*p)).collect();
            let out = extended(&s, &at, ExtendLimit::UpTo(tool)).unwrap_or_else(|e| panic!("{picks:?}: {e}"));
            assert_flat_area(&out, area);
            assert_eq!((out.face_count(), out.edge_count()), (1, edges), "{picks:?}");
        }
    }
    let block = crate::box_solid(Vec3::new(-5.0, 30.0, -5.0), Vec3::new(45.0, 40.0, 5.0)).unwrap();
    let at = [step, top].map(|[x, y]| Vec3::new(x, y, 0.0));
    assert_area_to_a_body(&extended(&outline(&ELL), &at, ExtendLimit::UpToBody(&block)).unwrap(), 1200.0);
}

/// The L with its foot's upper side dipping, the arc (40, 10)-(30, 8)-(20, 10) of radius 26 about (30, 34).
/// Its middle is 2 lower than its ends, so up to y = 22 it has to move 14, and then its end is past the
/// wall's top, 25: 13.85 is as far as the wall goes. The strip that stays ends on the wall at 22 all the
/// same: 500 and 20 · 22, the wall over it still the edge it was. The slanted plane through (20, 22) falling
/// 1 in 2 needs less: 840.
#[test]
fn a_side_that_dips_extends_up_to_a_plane_under_the_top_of_the_wall_beside_it() {
    for lay in lays() {
        let mut corners = straight(&ELL);
        corners[2].1 = Some([30.0, 8.0]);
        let s = lay.sheet(&corners);
        let (at, wall) = ([lay.at([30.0, 8.0])], [[20.0, 10.0], [20.0, 25.0]].map(|p| lay.at(p)));
        let out = extended(&s, &at, ExtendLimit::UpTo(&lay.target([20.0, 22.0], [0.0, 1.0]))).unwrap();
        assert_area(&out, 940.0);
        assert_eq!((out.face_count(), out.edge_count()), (1, 6));
        let r = s.record();
        let on = |v: u32| wall.iter().any(|p| Vec3::from(r.vertices[v as usize].point).dist(*p) < 1e-6);
        let was = r.edges.iter().position(|e| e.vertices.iter().all(|v| on(*v))).unwrap();
        let from = crate::history::EdgeOrigin::Edge { operand: 0, edge: was };
        assert_eq!(out.history().unwrap().edges.iter().filter(|e| e.origins.contains(&from)).count(), 1);
        assert_area(&extended(&s, &at, ExtendLimit::UpTo(&lay.target([20.0, 22.0], [0.5, 1.0]))).unwrap(), 840.0);
    }
}

/// An inside corner rounded at 3 is filled where the side beside it moves farther than that, as it is where
/// it moves less, and the side ends on the wall after the round. The L up to y = 22 and by 12 is 940 and up
/// to the plane falling 1 in 2 from (20, 22) 840, as with its corner sharp. The U, both corners of its slot
/// rounded, is filled up to y = 20: 40 · 25 less 20 · 5.
/// Up to a plane, the wall that goes on past it may stay in two pieces in line, as it does with a sharp corner:
/// one more edge for the L, one on each wall for the U.
#[test]
fn a_side_beside_a_rounded_inside_corner_extends_past_the_round() {
    let left = Some(round_middle([23.0, 13.0], -1.0));
    let ell = [
        ([0.0, 0.0], None),
        ([40.0, 0.0], None),
        ([40.0, 10.0], None),
        ([23.0, 10.0], left),
        ([20.0, 13.0], None),
        ([20.0, 25.0], None),
        ([0.0, 25.0], None),
    ];
    let slot = [
        ([0.0, 0.0], None),
        ([40.0, 0.0], None),
        ([40.0, 25.0], None),
        ([30.0, 25.0], None),
        ([30.0, 13.0], Some(round_middle([27.0, 13.0], 1.0))),
        ([27.0, 10.0], None),
        ([13.0, 10.0], Some(round_middle([13.0, 13.0], -1.0))),
        ([10.0, 13.0], None),
        ([10.0, 25.0], None),
        ([0.0, 25.0], None),
    ];
    for lay in lays() {
        let (l, u) = (lay.sheet(&ell), lay.sheet(&slot));
        let filled = 9.0 * (1.0 - FRAC_PI_4);
        assert_area(&l, 700.0 + filled);
        assert_area(&u, 700.0 + 2.0 * filled);
        let (level, slanted) = (lay.target([20.0, 22.0], [0.0, 1.0]), lay.target([20.0, 22.0], [0.5, 1.0]));
        let at = [lay.at([31.5, 10.0])];
        for (limit, area, edges) in
            [(ExtendLimit::UpTo(&level), 940.0, 6), (ExtendLimit::UpTo(&slanted), 840.0, 7), (ExtendLimit::Distance(12.0), 940.0, 6)]
        {
            let out = extended(&l, &at, limit).unwrap();
            assert_area(&out, area);
            assert_eq!((out.face_count(), out.edge_count()), (1, edges));
        }
        let over = lay.target([20.0, 20.0], [0.0, 1.0]);
        for (limit, edges) in [(ExtendLimit::UpTo(&over), 10), (ExtendLimit::Distance(10.0), 8)] {
            let out = extended(&u, &[lay.at([20.0, 10.0])], limit).unwrap();
            assert_area(&out, 900.0);
            assert_eq!((out.face_count(), out.edge_count()), (1, edges));
        }
    }
}

/// A block over y = 30 stops the same strips as the plane there, past the wall's top at 25. The foot's upper
/// side 20 wide up to it is 500 and 20 · 30, also where the corner beside it is rounded at 3 or the side
/// dips by 2. The part over the wall ends free at x = 20: six edges.
#[test]
fn a_side_beside_a_round_or_that_dips_goes_on_past_the_wall_up_to_a_block() {
    let block = crate::box_solid(Vec3::new(-5.0, 30.0, -5.0), Vec3::new(45.0, 40.0, 5.0)).unwrap();
    let flat = &lays()[0];
    let mut dipping = straight(&ELL);
    dipping[2].1 = Some([30.0, 8.0]);
    let mut rounded = straight(&ELL);
    rounded[3] = ([23.0, 10.0], Some(round_middle([23.0, 13.0], -1.0)));
    rounded.insert(4, ([20.0, 13.0], None));
    for (corners, at) in [(dipping, [30.0, 8.0]), (rounded, [31.5, 10.0])] {
        let (s, at) = (flat.sheet(&corners), [flat.at(at)]);
        for limit in [ExtendLimit::UpTo(&falling(30.0, 0.0)), ExtendLimit::UpToBody(&block)] {
            let out = extended(&s, &at, limit).unwrap();
            assert_area(&out, 1100.0);
            assert_eq!((out.face_count(), out.edge_count()), (1, 6));
        }
    }
}

/// The L with an arm over its foot, the pocket between them 15 high and 15 deep: (0, 0) (40, 0) (40, 10)
/// (20, 10) (20, 25) (35, 25) (35, 35) (0, 35), 1050 in area. Up to y = 21 the foot's upper side gains 20 · 11.
/// Up to y = 30, or 40 past the arm, it would run through the arm: it is let go past no wall there, and
/// refused.
#[test]
fn a_side_under_an_arm_is_not_let_go_through_it() {
    for lay in lays() {
        let s = lay.sheet(&straight(&[[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [20.0, 10.0], [20.0, 25.0], [35.0, 25.0], [35.0, 35.0], [0.0, 35.0]]));
        let at = [lay.at([30.0, 10.0])];
        assert_flat_area(&extended(&s, &at, ExtendLimit::UpTo(&lay.target([20.0, 21.0], [0.0, 1.0]))).unwrap(), 1270.0);
        for y in [30.0, 40.0] {
            assert_refused(extended(&s, &at, ExtendLimit::UpTo(&lay.target([20.0, y], [0.0, 1.0]))));
        }
    }
}

/// A plane through (30, 11) rising 0.3 in 1 is over the L's step right of x = 26.67 and behind it left of
/// there: refused, saying so.
#[test]
fn a_plane_partly_behind_the_picked_side_is_said_to_be() {
    for lay in lays() {
        let s = lay.sheet(&straight(&ELL));
        let e = extended(&s, &[lay.at([30.0, 10.0])], ExtendLimit::UpTo(&lay.target([30.0, 11.0], [-0.3, 1.0])));
        let e = e.map(|b| measure(&b).unwrap().area).unwrap_err().to_string();
        assert!(e.contains("the target runs behind part of the picked edge"), "{e}");
    }
}
