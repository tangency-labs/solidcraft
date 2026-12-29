//! Surface Extend on a curved sheet at a side whose neighbours, carried on, miss the moved side
//! (#37051): it ends square to itself at a rounded corner, or on its neighbour at an inside one,
//! as on a flat sheet. Areas are measured on meshes, so those are compared to 1e-3.

use cad_geom::det::DetMath;
use cad_geom::plane_geom::PlaneGeom;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use crate::body::Body;
use crate::distance::{Members, point_closest};
use crate::{ExtendLimit, ExtendMode, ExtendOptions, SplitTool, TrimKeep, extend_surface_noted, measure, patch_region};

fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
    Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }
}

/// The part of `sheet`, which stands over the xz plane, inside `outline`, drawn there in x and z;
/// `keep` is on it.
fn cut(sheet: &Body, outline: Vec<Seg2>, keep: Vec3) -> Body {
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let tool = crate::extrude_sheet(&xz, &[outline], -40.0, 0.0).unwrap();
    crate::trim_sheet_keep(sheet, &tool, TrimKeep::Side(keep)).unwrap()
}

/// `x` −10…10 by `z` 10…30, its lower corners rounded at 3.
fn rounded() -> Vec<Seg2> {
    let arc = |x: f64, start: f64| Seg2::Arc { center: Vec2::new(x, 13.0), radius: 3.0, start, sweep: FRAC_PI_2 };
    vec![
        line([-7.0, 10.0], [7.0, 10.0]),
        arc(7.0, -FRAC_PI_2),
        line([10.0, 13.0], [10.0, 30.0]),
        line([10.0, 30.0], [-10.0, 30.0]),
        line([-10.0, 30.0], [-10.0, 13.0]),
        arc(-7.0, PI),
    ]
}

/// `x` −10…10 by `z` 10…30 with a step up to 16 over `x` 0…10, its inside corner at (0, 16).
fn stepped() -> Vec<Seg2> {
    vec![
        line([-10.0, 10.0], [0.0, 10.0]),
        line([0.0, 10.0], [0.0, 16.0]),
        line([0.0, 16.0], [10.0, 16.0]),
        line([10.0, 16.0], [10.0, 30.0]),
        line([10.0, 30.0], [-10.0, 30.0]),
        line([-10.0, 30.0], [-10.0, 10.0]),
    ]
}

/// The point of the cylinder of radius 20 about z over (x, z).
fn on_cylinder(x: f64, z: f64) -> Vec3 {
    Vec3::new(x, (400.0 - x * x).sqrt(), z)
}

/// The half of that cylinder over y > 0, z 0…40, cut to `outline`.
fn cylinder(outline: Vec<Seg2>) -> Body {
    let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 20.0, start: 0.0, sweep: PI };
    let sheet = crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 40.0).unwrap();
    cut(&sheet, outline, on_cylinder(-3.0, 25.0))
}

fn extended(sheet: &Body, picks: &[Vec3], mode: ExtendMode, limit: ExtendLimit) -> Body {
    let (out, notes) = extend_surface_noted(sheet, picks, &ExtendOptions { mode, limit, neighbours: true, angle: 0.0 }).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(out.face_count(), 1);
    out
}

fn assert_gained(out: &Body, sheet: &Body, want: f64) {
    let (got, old) = (measure(out).unwrap().area, measure(sheet).unwrap().area);
    assert!((got - old - want).abs() < 1e-3 * got, "{} gained, not {want}", got - old);
}

/// The side between two rounds, over x −7…7, is 40 asin(7 / 20) long on the cylinder: 2 further
/// it gains twice that and two square sides, whichever way the sheet is continued, and up to the
/// plane z = 8, a face on it or a block it is the top of.
#[test]
fn a_side_between_rounded_corners_of_a_cylinder_extends() {
    let sheet = cylinder(rounded());
    let side = [on_cylinder(0.0, 10.0)];
    let plane = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 8.0), Vec3::Z).unwrap());
    let corners = [Vec2::new(-15.0, 0.0), Vec2::new(15.0, 0.0), Vec2::new(15.0, 25.0), Vec2::new(-15.0, 25.0)];
    let floor = Plane::new(Vec3::new(0.0, 0.0, 8.0), Vec3::X, Vec3::Y).unwrap();
    let floor = patch_region(&floor, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap();
    let face = SplitTool::Face { body: &floor, face: 0 };
    let block = crate::box_solid(Vec3::new(-15.0, 0.0, 0.0), Vec3::new(15.0, 25.0, 8.0)).unwrap();
    for (mode, limit) in [
        (ExtendMode::Natural, ExtendLimit::Distance(2.0)),
        (ExtendMode::Tangent, ExtendLimit::Distance(2.0)),
        (ExtendMode::Curvature, ExtendLimit::Distance(2.0)),
        (ExtendMode::Natural, ExtendLimit::UpTo(&plane)),
        (ExtendMode::Natural, ExtendLimit::UpTo(&face)),
        (ExtendMode::Natural, ExtendLimit::UpToBody(&block)),
    ] {
        let out = extended(&sheet, &side, mode, limit);
        assert_gained(&out, &sheet, 80.0 * 0.35_f64.det_asin());
        assert_eq!(out.edge_count(), 8);
        assert!((measure(&out).unwrap().bbox.min.z - 8.0).abs() < 1e-6);
    }
}

/// Both sides beside a round and the round itself, 2 further in one go: the outline there is the
/// true offset, the round's strip on the unrolled cylinder 2 L + (π / 2) 2² / 2, with L the
/// round's length there (x stretched by 20 / y); the lower side ends square at the other round.
#[test]
fn two_sides_and_the_round_between_them_extend_together() {
    let sheet = cylinder(rounded());
    let half = 3.0 * FRAC_PI_4.det_sin();
    let round = on_cylinder(7.0 + half, 13.0 - half);
    let out = extended(&sheet, &[on_cylinder(0.0, 10.0), on_cylinder(10.0, 20.0), round], ExtendMode::Natural, ExtendLimit::Distance(2.0));
    let n = 2000;
    let length: f64 = (0..n)
        .map(|i| FRAC_PI_2 * (f64::from(i) + 0.5) / f64::from(n))
        .map(|t| {
            let x = 7.0 + 3.0 * t.det_sin();
            3.0 * (t.det_cos().det_powi(2) / (1.0 - x * x / 400.0) + t.det_sin().det_powi(2)).sqrt()
        })
        .sum::<f64>()
        * (FRAC_PI_2 / f64::from(n));
    assert_gained(&out, &sheet, 80.0 * 0.35_f64.det_asin() + 34.0 + 2.0 * length + PI);
}

/// At an inside corner the step's side, over x 0…10, moved 2 down ends on the wall over x = 0,
/// cut back to there: 2 · 20 asin(1 / 2) more, no side more.
#[test]
fn a_side_at_an_inside_corner_of_a_cylinder_extends() {
    let sheet = cylinder(stepped());
    let out = extended(&sheet, &[on_cylinder(5.0, 16.0)], ExtendMode::Natural, ExtendLimit::Distance(2.0));
    assert_gained(&out, &sheet, 40.0 * 0.5_f64.det_asin());
    assert_eq!(out.edge_count(), 6);
}

/// The loft through the parabolas y = 20 − x² (0.01 + 0.0005 z) at z = 0, 20 and 40, which bend by
/// no more than 0.05 over the sheet, and the point of it over (x, z).
fn loft() -> (Body, impl Fn(f64, f64) -> Vec3) {
    let bend = |z: f64| 0.01 + 0.0005 * z;
    let sections = [0.0, 20.0, 40.0].map(|z| {
        let (low, apex) = (20.0 - 400.0 * bend(z), 20.0 + 400.0 * bend(z));
        let parabola = Seg2::Conic { a: Vec2::new(-20.0, low), apex: Vec2::new(0.0, apex), b: Vec2::new(20.0, low), w: 1.0 };
        (Plane::new(Vec3::new(0.0, 0.0, z), Vec3::X, Vec3::Y).unwrap(), vec![parabola])
    });
    (crate::loft_sheet(&sections).unwrap(), move |x, z| Vec3::new(x, 20.0 - x * x * bend(z), z))
}

/// Whether the edge of `out` nearest `at` is 2 from each of `old`, points of the edge it was moved
/// from: 2 along the loft, so no more than 2 in space and, along a curve bending by no more than
/// 0.05, no less than 2 by 2³ · 0.05² / 24.
fn assert_moved_2(out: &Body, at: Vec3, old: &[Vec3]) {
    let (moved, _) = out.nearest_edge(at, 1e-3).unwrap().unwrap();
    for p in old {
        let d = point_closest(*p, out, Members::Edges(&[moved])).unwrap().unwrap().distance;
        assert!((2.0 - 9e-4..2.0 + 1e-5).contains(&d), "at {p:?}: {d}");
    }
}

/// A loft's side between two rounds moves 2 along the sheet, and ends square.
#[test]
fn a_side_between_rounded_corners_of_a_loft_extends() {
    let (whole, on) = loft();
    let sheet = cut(&whole, rounded(), on(-3.0, 25.0));
    for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
        let out = extended(&sheet, &[on(0.0, 10.0)], mode, ExtendLimit::Distance(2.0));
        assert_eq!(out.edge_count(), 8, "{mode:?}");
        assert_moved_2(&out, on(0.0, 8.0), &[-6.0, -3.0, 0.0, 3.0, 6.0].map(|x| on(x, 10.0)));
    }
}

/// A loft's step, its side moved 2 down along the wall over x = 0 (the loft is even about it, so
/// the side's end moves along the wall itself). The check that the sheet doesn't run back through
/// itself, which a spline sheet needs, splits off what was added along that wall too: it is made,
/// so nothing is noted.
#[test]
fn a_side_at_an_inside_corner_of_a_loft_extends() {
    let (whole, on) = loft();
    let sheet = cut(&whole, stepped(), on(-3.0, 25.0));
    for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
        let out = extended(&sheet, &[on(5.0, 16.0)], mode, ExtendLimit::Distance(2.0));
        assert_moved_2(&out, on(5.0, 14.0), &[1.0, 3.0, 5.0, 7.0, 8.0].map(|x| on(x, 16.0)));
    }
}

/// Refused as a distance no length reaches, by no fault of the kernel's.
fn assert_refused(sheet: &Body, pick: Vec3, limit: ExtendLimit) {
    match extend_surface_noted(sheet, &[pick], &ExtendOptions { mode: ExtendMode::Natural, limit, neighbours: true, angle: 0.0 }) {
        Err(crate::KernelError::Invalid(_)) => {}
        Err(e) => panic!("{e:?}"),
        Ok((b, _)) => panic!("built, {} in area", measure(&b).unwrap().area),
    }
}

/// Refused as the target would cut off a part of the sheet as it was (#43244). That is asked last, of a
/// sheet whose moved side was cut all along by the target.
fn assert_cuts_the_sheet(sheet: &Body, pick: Vec3, limit: ExtendLimit) {
    let e = match extend_surface_noted(sheet, &[pick], &ExtendOptions { mode: ExtendMode::Natural, limit, neighbours: true, angle: 0.0 }) {
        Err(e) => e.to_string(),
        Ok((b, _)) => panic!("built, {} in area", measure(&b).unwrap().area),
    };
    assert!(e.contains("the target also cuts through another part of the surface, which would be cut off with the extension"), "{e}");
}

/// The sheet square to the xz plane over the lines through `at`, given in x and z, over y 0…110.
fn standing(at: &[[f64; 2]]) -> Body {
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let chain = at.windows(2).map(|w| line(w[0], w[1])).collect();
    crate::extrude_sheet(&xz, &[chain], -110.0, 0.0).unwrap()
}

/// The plane z = `at` + `slope` x.
fn slanted(at: f64, slope: f64) -> SplitTool<'static> {
    SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, at), Vec3::new(-slope, 0.0, 1.0)).unwrap())
}

/// The step's side, moved down, ends on the wall over x = 0, which runs from z = 16 down to 10. Up to the
/// plane z = 8 + 0.6 x no length short of the wall's lower end brings that end onto it: refused, though
/// it cuts the side off right of there. The plane z = 12 + 0.2 x is reached all along, but it runs on
/// through the sheet beside the wall, from 12 there to 10 at x = −10, and would cut off that sheet's
/// corner under it, ∫ (2 + 0.2 x) ds over x −10…0: refused (#43244). A body over the same line that turns
/// down along the wall cuts nothing off the sheet, and adds ∫ (4 − 0.2 x) ds over x 0…10. With x = 20 sin t
/// and ds = 20 dt that is 80 · (π / 6) − 0.2 · 400 (1 − cos(π / 6)).
#[test]
fn a_side_that_ends_on_its_neighbour_on_a_cylinder_is_cut_all_along_or_refused() {
    let sheet = cylinder(stepped());
    let pick = on_cylinder(5.0, 16.0);
    assert_refused(&sheet, pick, ExtendLimit::UpTo(&slanted(8.0, 0.6)));
    assert_cuts_the_sheet(&sheet, pick, ExtendLimit::UpTo(&slanted(12.0, 0.2)));
    let bent = standing(&[[0.0, 5.0], [0.0, 12.0], [20.0, 16.0]]);
    let out = extended(&sheet, &[pick], ExtendMode::Natural, ExtendLimit::UpToBody(&bent));
    assert_gained(&out, &sheet, 80.0 * PI / 6.0 - 80.0 * (1.0 - (PI / 6.0).det_cos()));
}

/// The step's side slanted, z = 16 + `slope` x over x 0…10, extended down to z = 12: at one end it ends on
/// the wall over x = 0, at the other the side over x = 10 is carried on. Up to a body that is level there
/// and turns down along the wall it is cut all along and adds ∫ (4 + `slope` x) ds over x 0…10. With
/// x = 20 sin t and ds = 20 dt that is 80 · (π / 6) + `slope` · 400 (1 − cos(π / 6)). The plane z = 12 would
/// also take the lowest 2 off the sheet over x −10…0, which reaches down to 10: refused (#43244).
///
/// The wall ends at z = 10, 6 below the corner: the moved side runs past its end once it is
/// 6 cos(atan `slope`) away, and at most 6. At 0.3 that is 5.75, and the plane under the side's far end, 7
/// below it, needs more than 6.7: no length does both, so it is refused.
#[test]
fn a_slanted_side_at_an_inside_corner_of_a_cylinder_extends_up_to_a_target() {
    let up_to = slanted(12.0, 0.0);
    let bent = standing(&[[0.0, 5.0], [0.0, 12.0], [20.0, 12.0]]);
    let step = |slope: f64| {
        let mut outline = stepped();
        outline[2] = line([0.0, 16.0], [10.0, 16.0 + 10.0 * slope]);
        outline[3] = line([10.0, 16.0 + 10.0 * slope], [10.0, 30.0]);
        (cylinder(outline), on_cylinder(5.0, 16.0 + 5.0 * slope))
    };
    for slope in [0.1, -0.1, -0.2] {
        let (sheet, pick) = step(slope);
        assert_cuts_the_sheet(&sheet, pick, ExtendLimit::UpTo(&up_to));
        let out = extended(&sheet, &[pick], ExtendMode::Natural, ExtendLimit::UpToBody(&bent));
        assert_gained(&out, &sheet, 80.0 * PI / 6.0 + slope * 400.0 * (1.0 - (PI / 6.0).det_cos()));
        assert!((measure(&out).unwrap().bbox.min.z - 10.0).abs() < 1e-6);
    }
    let (sheet, pick) = step(0.3);
    assert_refused(&sheet, pick, ExtendLimit::UpTo(&up_to));
}

/// The point of the cylinder of radius 100 about z over (x, z).
fn on_wide(x: f64, z: f64) -> Vec3 {
    Vec3::new(x, (1e4 - x * x).sqrt(), z)
}

/// On the cylinder of radius 100 about z, 44 wide in x: a step whose top bulges, over the arc
/// (22, 15)-(2, 15) of radius 50 / 3 about (12, 5 / 3), beside a wall that climbs from (2, 15) to (-22, 22);
/// and a point of the top. With `side` -1 the sheet is mirrored in x.
fn bulged(side: f64) -> (Body, Vec3) {
    let around = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 100.0, start: FRAC_PI_2 - 0.3, sweep: 0.6 };
    let whole = crate::extrude_sheet(&Plane::XY, &[vec![around]], 0.0, 40.0).unwrap();
    let a = 4.0_f64.det_atan2(3.0);
    let at = |x: f64, z: f64| [side * x, z];
    let (start, sweep) = if side > 0.0 { (a, PI - 2.0 * a) } else { (PI - a, 2.0 * a - PI) };
    let outline = vec![
        line(at(-22.0, 5.0), at(22.0, 5.0)),
        line(at(22.0, 5.0), at(22.0, 15.0)),
        Seg2::Arc { center: Vec2::new(side * 12.0, 5.0 / 3.0), radius: 50.0 / 3.0, start, sweep },
        line(at(2.0, 15.0), at(-22.0, 22.0)),
        line(at(-22.0, 22.0), at(-22.0, 5.0)),
    ];
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let tool = crate::extrude_sheet(&xz, &[outline], -110.0, 0.0).unwrap();
    let sheet = crate::trim_sheet_keep(&whole, &tool, TrimKeep::Side(on_wide(0.0, 10.0))).unwrap();
    (sheet, on_wide(side * 12.0, 5.0 + 40.0 / 3.0))
}

/// The body over the line z = `at` + `slope` `side` x that turns up along the wall of [`bulged`],
/// z = 15 − 7 (x − 2) / 24 in x times `side`, where it meets it, at x = c, and runs on past the wall's top.
/// And the area of the sheet between z = 5 and them: ∫ (z − 5) ds over x −22…c under the wall and over
/// c…22 under the line. On the cylinder ∫ ds = 100 asin(x / 100) and ∫ x ds = −100 √(100² − x²).
fn up_along_the_wall(side: f64, at: f64, slope: f64) -> (Body, f64) {
    let (top, fall) = (15.0 + 7.0 / 12.0, 7.0 / 24.0);
    let c = (top - at) / (slope + fall);
    let body = standing(&[[-46.0, 29.0], [c, at + slope * c], [40.0, at + slope * 40.0]].map(|[x, z]| [side * x, z]));
    let strip = |a: f64, b: f64, x: f64| 100.0 * (a * (x / 100.0).det_asin() - b * (1e4 - x * x).sqrt());
    let under = |a: f64, b: f64, from: f64, to: f64| strip(a - 5.0, b, to) - strip(a - 5.0, b, from);
    (body, under(top, -fall, -22.0, c) + under(at, slope, c, 22.0))
}

/// Moved out, the top of [`bulged`] runs on straight along the cylinder past its end to the wall. Up to
/// z = 23, over the wall's top, a length that takes the whole curve past the plane leaves the lower part
/// of the straight piece on the wall, never on the plane: refused, up to the plane, a face on it and a
/// body. Up to z = 19 it is reached all along, but the plane or the face's surface also runs through the
/// sheet under the wall's top, which climbs to 22, and would cut that off: refused (#43244). Up to
/// a body at z = 19 that turns up along the wall it is built, the wall as it was past the body.
#[test]
fn a_curved_side_that_runs_on_to_its_neighbour_on_a_cylinder_is_cut_all_along_or_refused() {
    let level = |z: f64| {
        let corners = [Vec2::new(-40.0, 60.0), Vec2::new(40.0, 60.0), Vec2::new(40.0, 120.0), Vec2::new(-40.0, 120.0)];
        let plane = Plane::new(Vec3::new(0.0, 0.0, z), Vec3::X, Vec3::Y).unwrap();
        patch_region(&plane, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap()
    };
    let (over, under) = (level(23.0), level(19.0));
    let face = |body| SplitTool::Face { body, face: 0 };
    for side in [1.0, -1.0] {
        let (sheet, pick) = bulged(side);
        for limit in [ExtendLimit::UpTo(&slanted(23.0, 0.0)), ExtendLimit::UpTo(&face(&over)), ExtendLimit::UpToBody(&over)] {
            assert_refused(&sheet, pick, limit);
        }
        for limit in [ExtendLimit::UpTo(&slanted(19.0, 0.0)), ExtendLimit::UpTo(&face(&under))] {
            assert_cuts_the_sheet(&sheet, pick, limit);
        }
        let (bent, want) = up_along_the_wall(side, 19.0, 0.0);
        let got = measure(&extended(&sheet, &[pick], ExtendMode::Natural, ExtendLimit::UpToBody(&bent))).unwrap().area;
        assert!((got - want).abs() < 1e-3 * want, "{got}, not {want}");
    }
}

/// Moved 2, the top of [`bulged`] and the straight piece that carries it on to the wall are one edge:
/// five sides, as before. Up to a body over the slanted line z = 19 + 0.05 x that turns up along the wall,
/// that one edge is all on the body, and what is left of the wall is the fifth side. The plane over that
/// line would cut the wall's top off too: refused (#43244).
#[test]
fn a_curved_side_and_what_carries_it_on_are_one_edge() {
    let tool = slanted(19.0, 0.05);
    for side in [1.0, -1.0] {
        let (sheet, pick) = bulged(side);
        let out = extended(&sheet, &[pick], ExtendMode::Natural, ExtendLimit::Distance(2.0));
        assert_eq!((sheet.edge_count(), out.edge_count()), (5, 5));
        assert_cuts_the_sheet(&sheet, pick, ExtendLimit::UpTo(&tool));
        let (bent, want) = up_along_the_wall(side, 19.0, 0.05 * side);
        let out = extended(&sheet, &[pick], ExtendMode::Natural, ExtendLimit::UpToBody(&bent));
        assert_eq!(out.edge_count(), 5);
        assert_gained(&out, &sheet, want - measure(&sheet).unwrap().area);
    }
}
