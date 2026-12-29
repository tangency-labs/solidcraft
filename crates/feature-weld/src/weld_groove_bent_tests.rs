//! Groove welds along lines and arcs (T49, Q218 A): two bent sheets 4 thick butted end to end,
//! each made by sweeping its section along flange 30, a quarter bend of radius 12 (the toe's) and
//! flange 24. A square butt 2 apart and a 60° V with a land 1 and a gap 2, filled flush, from the
//! outside of the bend and from the inside: the weld's volume against its closed form (the
//! section's area along each flange, Pappus round the bend), the picks in both orders, the parts
//! only read; a sheet with a flange 1.5 tolerances, 1 or 10 shorter.
//!
//! Curved T joints (Q218 B): a bent sheet 6 thick standing on a plate's face, its end beveled 45°
//! from its toe face 4 down to the plate, from the outside of the bend and from the inside; the
//! plate passed first, and the sheet standing 1 off the plate, refused.

use cad_geom::det::DetMath;
use std::f64::consts::FRAC_PI_2;

use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, Contour, FaceSurface, FillOptions, PathSeg, face_surface, sweep};

use super::{BentPick, BentRefusal, bent_groove_weld};
use crate::weld_groove::{GrooveRefusal, JointPart};

const T: f64 = 4.0;
const R: f64 = 12.0;
const L1: f64 = 30.0;
const L2: f64 = 24.0;
const W: f64 = 20.0;
const GAP: f64 = 2.0;
const LAND: f64 = 1.0;

/// The toe's run: along x to the bend, a quarter turn about the line through (0, 0, 12) along y,
/// up z along the second flange `l2` long.
fn path(l2: f64) -> [PathSeg; 3] {
    [
        PathSeg::Line { a: Vec3::new(-L1, 0.0, 0.0), b: Vec3::new(0.0, 0.0, 0.0) },
        PathSeg::Arc { a: Vec3::new(0.0, 0.0, 0.0), center: Vec3::new(0.0, 0.0, R), axis: Vec3::new(0.0, -1.0, 0.0), angle: FRAC_PI_2 },
        PathSeg::Line { a: Vec3::new(R, 0.0, R), b: Vec3::new(R, 0.0, R + l2) },
    ]
}

/// A sheet swept along [`path`] from its section corners: x across the joint (world -y), y out of
/// the toe's face (world -z at the start, away from the bend's axis).
fn sheet(corners: &[(f64, f64)], l2: f64) -> Body {
    let start = Plane { origin: Vec3::new(-L1, 0.0, 0.0), x: Vec3::new(0.0, -1.0, 0.0), y: Vec3::new(0.0, 0.0, -1.0) };
    let pts: Vec<Vec2> = corners.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    sweep(&start, &Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() }, &path(l2)).unwrap()
}

/// The bevel's run across the sheet: (4 - 1) tan 30°.
fn bevel() -> f64 {
    (T - LAND) * 30.0_f64.to_radians().det_tan()
}

/// The V's section, welded from the toe's side (`side` -1: the sheet below the toe, the outside
/// of the bend; 1: above it, the inside).
fn v_weld(side: f64) -> Vec<(f64, f64)> {
    let (g, o) = (GAP / 2.0, bevel());
    vec![(-g - o, 0.0), (-g, side * (T - LAND)), (-g, side * T), (g, side * T), (g, side * (T - LAND)), (g + o, 0.0)]
}

/// Two sheets with a 60° V (see [`v_weld`]), the second's second flange `l2` long.
fn v_sheets(side: f64, l2: f64) -> (Body, Body) {
    let (g, o, s) = (GAP / 2.0, bevel(), side);
    let mut left = vec![(-W, s * T), (-g, s * T), (-g, s * (T - LAND)), (-g - o, 0.0), (-W, 0.0)];
    let mut right = vec![(g, s * T), (W, s * T), (W, 0.0), (g + o, 0.0), (g, s * (T - LAND))];
    if side > 0.0 {
        left.reverse();
        right.reverse();
    }
    (sheet(&left, L2), sheet(&right, l2))
}

/// The faces of `b` whose surface `keep` takes.
fn faces_where(b: &Body, keep: impl Fn(&FaceSurface) -> bool) -> Vec<usize> {
    (0..b.try_record().unwrap().faces.len()).filter(|&f| face_surface(b, f).as_ref().is_some_and(&keep)).collect()
}

/// The groove faces: planes leaning across y (bevels, lands, square ends) but the far end, and
/// cones (the bevel round the bend).
fn groove(b: &Body) -> Vec<usize> {
    faces_where(b, |s| match *s {
        FaceSurface::Plane { normal, point } => normal.y.abs() > 1e-6 && (point.y.abs() - W).abs() > 1e-9,
        FaceSurface::Cone { .. } => true,
        _ => false,
    })
}

/// The faces along the toe's run: the first flange's at z 0, the bend's at radius 12, the second
/// flange's at x 12.
fn outer(b: &Body) -> Vec<usize> {
    let got = faces_where(b, |s| match *s {
        FaceSurface::Plane { normal, point } => {
            (normal.z.abs() > 0.999 && point.z.abs() < 1e-9) || (normal.x.abs() > 0.999 && (point.x - R).abs() < 1e-9)
        }
        FaceSurface::Cylinder { radius, .. } => (radius - R).abs() < 1e-9,
        _ => false,
    });
    assert_eq!(got.len(), 3, "{got:?}");
    got
}

fn flush() -> FillOptions {
    FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None }
}

/// The volume of `section` (x across, y away from the bend's axis, toe at the origin) along both
/// flanges and turned a quarter turn round the bend (Pappus: its moment about the axis, radius
/// 12 + y).
fn closed_form(section: &[(f64, f64)]) -> f64 {
    let n = section.len();
    let (mut area, mut moment) = (0.0, 0.0);
    for i in 0..n {
        let ((x0, y0), (x1, y1)) = (section[i], section[(i + 1) % n]);
        let c = x0 * y1 - x1 * y0;
        area += c / 2.0;
        moment += (y0 + y1) * c / 6.0;
    }
    // the signed sums share the loop's turn: ∫ y dA = moment / sign(area)
    let (area, moment) = (area.abs(), moment * area.signum());
    area * (L1 + L2) + FRAC_PI_2 * (R * area + moment)
}

#[test]
fn a_square_butt_between_bent_sheets_is_filled_along_both_flanges_and_round_the_bend() {
    let g = GAP / 2.0;
    let left = sheet(&[(-W, -T), (-g, -T), (-g, 0.0), (-W, 0.0)], L2);
    let right = sheet(&[(g, -T), (W, -T), (W, 0.0), (g, 0.0)], L2);
    let (lf, lo, rf, ro) = (groove(&left), outer(&left), groove(&right), outer(&right));
    let l = BentPick { part: &left, faces: &lf, outer: &lo };
    let r = BentPick { part: &right, faces: &rf, outer: &ro };
    let got = bent_groove_weld([&l, &r], &flush()).unwrap();
    // 2 x 4 along 30 + 24, and round the bend about its centroid at radius 12 - 2
    let want = GAP * T * (L1 + L2) + FRAC_PI_2 * (R - T / 2.0) * GAP * T;
    assert!((closed_form(&[(-g, 0.0), (-g, -T), (g, -T), (g, 0.0)]) - want).abs() < 1e-9);
    let volume = got.body.volume_at(1e-9).unwrap();
    assert!((volume - want).abs() <= 1e-6 * want, "{volume} != {want}");
}

#[test]
fn a_v_groove_between_bent_sheets_is_filled_from_the_outside_of_the_bend() {
    let (left, right) = v_sheets(-1.0, L2);
    let before = [left.try_record().unwrap().clone(), right.try_record().unwrap().clone()];
    let (lf, lo, rf, ro) = (groove(&left), outer(&left), groove(&right), outer(&right));
    assert_eq!((lf.len(), rf.len()), (6, 6), "a bevel and a land along each flange and round the bend");
    let l = BentPick { part: &left, faces: &lf, outer: &lo };
    let r = BentPick { part: &right, faces: &rf, outer: &ro };
    let want = closed_form(&v_weld(-1.0));
    for picks in [[&l, &r], [&r, &l]] {
        let got = bent_groove_weld(picks, &flush()).unwrap();
        let volume = got.body.volume_at(1e-9).unwrap();
        assert!((volume - want).abs() <= 1e-6 * want, "{volume} != {want}");
        assert!(got.notes().is_empty(), "{:?}", got.notes());
    }
    assert_eq!([left.try_record().unwrap().clone(), right.try_record().unwrap().clone()], before, "the parts are only read");
}

#[test]
fn a_v_groove_from_the_inside_of_the_bend_fills_outwards() {
    let (left, right) = v_sheets(1.0, L2);
    let (lf, lo, rf, ro) = (groove(&left), outer(&left), groove(&right), outer(&right));
    let l = BentPick { part: &left, faces: &lf, outer: &lo };
    let r = BentPick { part: &right, faces: &rf, outer: &ro };
    let got = bent_groove_weld([&l, &r], &flush()).unwrap();
    let want = closed_form(&v_weld(1.0));
    let volume = got.body.volume_at(1e-9).unwrap();
    assert!((volume - want).abs() <= 1e-6 * want, "{volume} != {want}");
}

#[test]
fn a_sheet_with_a_shorter_flange_is_named() {
    // 1.5 tolerances short (CodeRabbit on #24123: every reading inside the flange agrees, the
    // walls' ends are checked at the edge's end), 1 short (CodeRabbit on #24094) and 10 short
    let tol = crate::weld_groove::zone_tolerance().unwrap() * crate::weld_groove::ALLOWANCE;
    for short in [1.5 * tol, 1.0, 10.0] {
        let (left, right) = v_sheets(-1.0, L2 - short);
        let (lf, lo, rf, ro) = (groove(&left), outer(&left), groove(&right), outer(&right));
        let l = BentPick { part: &left, faces: &lf, outer: &lo };
        let r = BentPick { part: &right, faces: &rf, outer: &ro };
        let got = bent_groove_weld([&l, &r], &flush()).unwrap_err();
        assert!(matches!(got, BentRefusal::NoSection { part: JointPart::Right, .. }), "{short} short: {got:?}");
    }
}

/// BR14, BR15 (weld test guide): a butt weld with one bevel of the first flange picked, nothing
/// else, builds the V along both flanges and round the bend, from the outside of the bend and from
/// the inside: each plate's faces along the joint are found from the pick (bentpickone).
#[test]
fn a_v_between_bent_sheets_from_one_bevel_picked_runs_round_the_bend_bentpickone() {
    use crate::weld::{WeldPick, WeldSettings};
    for side in [-1.0, 1.0] {
        let (left, right) = v_sheets(side, L2);
        // the bevel's middle across, 15 along the first flange
        let p = [-15.0, GAP / 2.0 + bevel() / 2.0, -side * (T - LAND) / 2.0];
        let (_, index) = left.nearest_face(p.into()).unwrap();
        let pick = WeldPick {
            point: None,
            edge: None,
            face: Some(p),
            body: Some("left".into()),
            index: Some(index),
            name: None,
            from_edges: None,
            source: None,
        };
        let s = WeldSettings {
            weld_type: "butt".into(),
            face: "flat".into(),
            picks: [("groove".into(), vec![pick])].into_iter().collect(),
            ..WeldSettings::default()
        };
        let got = crate::weld_build::build_weld(&s, &[("left", &left), ("right", &right)]).unwrap_or_else(|e| panic!("side {side}: {e}"));
        let [bead] = &got.bodies[..] else { panic!("side {side}: {} bodies", got.bodies.len()) };
        let (volume, want) = (bead.volume_at(1e-9).unwrap(), closed_form(&v_weld(side)));
        assert!((volume - want).abs() <= 1e-6 * want, "side {side}: {volume} != {want}");
    }
}

/// BR13 (weld test guide): a square butt with one end face picked, nothing else, fills the gap
/// along both flanges and round the bend (bentpickend).
#[test]
fn a_square_butt_between_bent_sheets_from_one_end_face_runs_round_the_bend_bentpickend() {
    use crate::weld::{WeldPick, WeldSettings};
    let g = GAP / 2.0;
    let left = sheet(&[(-W, -T), (-g, -T), (-g, 0.0), (-W, 0.0)], L2);
    let right = sheet(&[(g, -T), (W, -T), (W, 0.0), (g, 0.0)], L2);
    let p = [-15.0, g, T / 2.0];
    let (_, index) = left.nearest_face(p.into()).unwrap();
    let pick = WeldPick {
        point: None,
        edge: None,
        face: Some(p),
        body: Some("left".into()),
        index: Some(index),
        name: None,
        from_edges: None,
        source: None,
    };
    let s = WeldSettings {
        weld_type: "butt".into(),
        groove: "square".into(),
        face: "flat".into(),
        picks: [("groove".into(), vec![pick])].into_iter().collect(),
        ..WeldSettings::default()
    };
    let got = crate::weld_build::build_weld(&s, &[("left", &left), ("right", &right)]).unwrap_or_else(|e| panic!("{e}"));
    let [bead] = &got.bodies[..] else { panic!("{} bodies", got.bodies.len()) };
    let want = GAP * T * (L1 + L2) + FRAC_PI_2 * (R - T / 2.0) * GAP * T;
    let volume = bead.volume_at(1e-9).unwrap();
    assert!((volume - want).abs() <= 1e-6 * want, "{volume} != {want}");
}

/// `corners` (y, z) cut out of `sheet` from x = `from` to `to`.
fn less(sheet: &Body, corners: &[(f64, f64)], from: f64, to: f64) -> Body {
    use solidcraft_kernel::{BoolOp, boolean, extrude_planar_regions};
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let outer = Loop2::polygon(&corners.iter().map(|&(y, z)| Vec2::new(y, z)).collect::<Vec<_>>());
    let tool = extrude_planar_regions(&plane, &[Region2 { outer, holes: Vec::new() }], from, to).unwrap();
    boolean(sheet, &tool, BoolOp::Cut).unwrap().unwrap()
}

/// The square butt of [`a_square_butt_between_bent_sheets_from_one_end_face_runs_round_the_bend_bentpickend`] between
/// `left`, its end face clicked on the first flange beside the bend, and `right`: `beads` bodies, `more` than that
/// one's volume together, a note with `said`.
fn end_butt_is(what: &str, [left, right]: [&Body; 2], more: f64, beads: usize, said: &str) {
    use crate::weld::{WeldPick, WeldSettings};
    use crate::weld_build::{WeldNotice, build_weld};
    let p = [-7.0, GAP / 2.0, T / 2.0];
    let pick = WeldPick {
        point: None,
        edge: None,
        face: Some(p),
        body: Some("left".into()),
        index: Some(left.nearest_face(p.into()).unwrap().1),
        name: None,
        from_edges: None,
        source: None,
    };
    let s = WeldSettings {
        weld_type: "butt".into(),
        groove: "square".into(),
        face: "flat".into(),
        picks: [("groove".into(), vec![pick])].into_iter().collect(),
        ..WeldSettings::default()
    };
    let got = build_weld(&s, &[("left", left), ("right", right)]).unwrap_or_else(|e| panic!("{what}: {e}"));
    let want = GAP * T * (L1 + L2) + FRAC_PI_2 * (R - T / 2.0) * GAP * T + more;
    let volume: f64 = got.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
    assert!((volume - want).abs() <= 1e-4 * want, "{what}: {volume} != {want}, {:?}", got.notices);
    assert_eq!(got.bodies.len(), beads, "{what}");
    assert!(got.notices.iter().any(|n| matches!(n, WeldNotice::Groove(n) if n.text.contains(said))), "{what}: {:?}", got.notices);
}

/// The two sheets with square ends `GAP` apart. With `cut` each is swept longer and cut off by one plane, its end
/// one face along both flanges and round the bend.
fn square_sheets(cut: bool) -> [Body; 2] {
    let g = GAP / 2.0;
    if !cut {
        return [sheet(&[(-W, -T), (-g, -T), (-g, 0.0), (-W, 0.0)], L2), sheet(&[(g, -T), (W, -T), (W, 0.0), (g, 0.0)], L2)];
    }
    let off = |body: Body, y: [f64; 2]| {
        let top = R + L2 + 1.0;
        less(&body, &[(y[0], -1.0), (y[1], -1.0), (y[1], top), (y[0], top)], -L1 - 1.0, R + 1.0)
    };
    let left = off(sheet(&[(-W, -T), (0.0, -T), (0.0, 0.0), (-W, 0.0)], L2), [-1.0, g]);
    let right = off(sheet(&[(0.0, -T), (W, -T), (W, 0.0), (0.0, 0.0)], L2), [-g, 1.0]);
    assert_eq!((groove(&left).len(), groove(&right).len()), (1, 1), "one end face each");
    [left, right]
}

/// W25 (Q271, Q270): the second sheet's end goes back 1 over the far 14 of the first flange (1 × 4 × 14 = 56 mm³
/// more), or is cut at a slant along the second flange, the gap opening from 2 at the bend to 5 at its end, 24 on
/// (4 × 1.5 × 24 = 144 mm³ more): one weld round the bend, told. Of sheets with an end face for each flange and the
/// bend, and of ones cut off by one plane.
#[test]
fn a_gap_that_changes_along_a_flange_is_filled_round_the_bend_w025flange() {
    for cut in [false, true] {
        let [left, right] = square_sheets(cut);
        let step = less(&right, &[(-2.0, -1.0), (0.0, -1.0), (0.0, 5.0), (-2.0, 5.0)], -31.0, -16.0);
        end_butt_is(&format!("step, cut {cut}"), [&left, &step], 56.0, 1, "steps along a flange");
        let slant = less(&right, &[(0.0, R), (0.0, R + 25.0), (-1.0 - 0.125 * 25.0, R + 25.0), (-1.0, R)], R - T - 1.0, R + 1.0);
        end_butt_is(&format!("slant, cut {cut}"), [&left, &slant], 144.0, 1, "drifts 3.00 mm");
    }
}

/// The same of sheets bent right round, 180 degrees, the first flange 50 long, cut off by one plane: both flanges' edges
/// run side by side on the one end face. By hand 2 × 4 × (50 + 24), the bend at its middle radius 10, and the second
/// sheet's end 1 back over the far 14 of the first flange, 56 mm³ more.
#[test]
fn a_step_beside_a_bend_of_180_degrees_is_followed_on_sheets_cut_off_by_one_plane_w025uturn() {
    let path = [
        PathSeg::Line { a: Vec3::new(-50.0, 0.0, 0.0), b: Vec3::new(0.0, 0.0, 0.0) },
        PathSeg::Arc { a: Vec3::new(0.0, 0.0, 0.0), center: Vec3::new(0.0, 0.0, R), axis: Vec3::new(0.0, -1.0, 0.0), angle: 2.0 * FRAC_PI_2 },
        PathSeg::Line { a: Vec3::new(0.0, 0.0, 2.0 * R), b: Vec3::new(-L2, 0.0, 2.0 * R) },
    ];
    let start = Plane { origin: Vec3::new(-50.0, 0.0, 0.0), x: Vec3::new(0.0, -1.0, 0.0), y: Vec3::new(0.0, 0.0, -1.0) };
    // from x = `from` to `to` across the joint, then cut off from y = `lo` to `hi`
    let half = |from: f64, to: f64, lo: f64, hi: f64| {
        let corners = [(from, -T), (to, -T), (to, 0.0), (from, 0.0)].map(|(x, y)| Vec2::new(x, y));
        let body = sweep(&start, &Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }, &path).unwrap();
        less(&body, &[(lo, -1.0), (hi, -1.0), (hi, 2.0 * R + 1.0), (lo, 2.0 * R + 1.0)], -51.0, R + 1.0)
    };
    let (left, right) = (half(-W, 0.0, -1.0, GAP / 2.0), half(0.0, W, -GAP / 2.0, 1.0));
    assert_eq!((groove(&left).len(), groove(&right).len()), (1, 1), "one end face each");
    let step = less(&right, &[(-2.0, -1.0), (0.0, -1.0), (0.0, 5.0), (-2.0, 5.0)], -51.0, -36.0);
    // (more than round the bend of 90 degrees, its first flange 30 long)
    let more = GAP * T * 20.0 + FRAC_PI_2 * (R - T / 2.0) * GAP * T + 56.0;
    end_butt_is("a bend of 180 degrees", [&left, &step], more, 1, "steps along a flange");
}

/// W25: 8 off a flange's end leaves the sheets 10 apart there, more than the 8 a weld between 4 mm sheets bridges.
/// Off the far 10 of the first sheet: the weld stops there, 2 × 4 × 10 = 80 mm³ less. A notch 10 wide, x -27 to -17,
/// in either sheet, the 3 beyond it 0.1 further back: a bead on each side of it, 2 × 4 × 13 = 104 mm³ less and
/// 2.1 × 4 × 3 = 25.2 more. Clicked beside the bend these were refused, or welded up to the notch with no word.
#[test]
fn a_weld_round_a_bend_stops_at_a_notch_and_goes_on_after_it_w025notch() {
    let [left, right] = square_sheets(false);
    let off = |body: &Body, side: f64, [by, from, to]: [f64; 3]| {
        let y = if side > 0.0 { [0.0, by] } else { [-by, 0.0] };
        less(body, &[(y[0], -1.0), (y[1], -1.0), (y[1], 5.0), (y[0], 5.0)], from, to)
    };
    end_butt_is("corner", [&off(&left, 1.0, [9.0, -31.0, -20.0]), &right], -80.0, 1, "10.00 mm apart over 10.00 mm");
    let notched = |body: &Body, side: f64| off(&off(body, side, [9.0, -27.0, -17.0]), side, [1.1, -31.0, -27.0]);
    end_butt_is("first", [&notched(&left, 1.0), &right], -78.8, 2, "10.00 mm apart over 10.00 mm");
    end_butt_is("second", [&left, &notched(&right, -1.0)], -78.8, 2, "10.00 mm apart over 10.00 mm");
}

/// N7: a U, 2 apart over root faces 1 high, its rounds of 2 and walls 1 up from there, from the outside of the bend: 2 + (4 + 2 pi) + 6 =
/// 18.2832 mm2, their moment about the toe's face -(7 + 8 + 2 pi + 16 / 3 + 3). Along 30 + 24, and by Pappus a quarter round at 12 from the
/// axis: 987.292 + 298.108 = 1285.400 mm3, and the V's backing run on its back.
#[test]
fn a_u_round_a_bend_is_built_flange_by_flange_n7() {
    use cad_values::Seg2;
    let start = Plane { origin: Vec3::new(-L1, 0.0, 0.0), x: Vec3::new(0.0, -1.0, 0.0), y: Vec3::new(0.0, 0.0, -1.0) };
    let u_sheet = |before: &[(f64, f64)], middle: f64, from: f64, after: &[(f64, f64)]| {
        let lines = |of: &[(f64, f64)]| -> Vec<Seg2> {
            of.windows(2).map(|two| Seg2::Line { a: Vec2::new(two[0].0, two[0].1), b: Vec2::new(two[1].0, two[1].1) }).collect()
        };
        let round = Seg2::Arc { center: Vec2::new(middle, -1.0), radius: 2.0, start: from, sweep: -FRAC_PI_2 };
        let segs = [lines(before), vec![round], lines(after)].concat();
        sweep(&start, &Region2 { outer: Loop2 { segs }, holes: Vec::new() }, &path(L2)).unwrap()
    };
    let left = u_sheet(&[(-W, -T), (-1.0, -T), (-1.0, -3.0)], -1.0, -FRAC_PI_2, &[(-3.0, -1.0), (-3.0, 0.0), (-W, 0.0), (-W, -T)]);
    let right = u_sheet(&[(1.0, -T), (W, -T), (W, 0.0), (3.0, 0.0), (3.0, -1.0)], 1.0, 0.0, &[(1.0, -3.0), (1.0, -T)]);
    let cut = |b: &Body| {
        let round = |s: &FaceSurface| match *s {
            FaceSurface::Cylinder { radius, .. } => (radius - 2.0).abs() < 1e-9,
            FaceSurface::Torus { .. } => true,
            _ => false,
        };
        [groove(b), faces_where(b, round)].concat()
    };
    let (lf, lo, rf, ro) = (cut(&left), outer(&left), cut(&right), outer(&right));
    let (l, r) = (BentPick { part: &left, faces: &lf, outer: &lo }, BentPick { part: &right, faces: &rf, outer: &ro });
    let got = super::bent_groove_by_faces([&l, &r], &flush(), true).unwrap();
    let sum = |of: &[Body]| of.iter().map(|b| b.volume_at(1e-9).unwrap()).sum::<f64>();
    let (laid, behind) = (sum(&got.bodies), sum(&got.behind));
    let run = closed_form(&[(-T / 2.0, -T), (T / 2.0, -T), (T / 2.0, -T - 0.2), (-T / 2.0, -T - 0.2)]);
    assert!((laid - 1285.400).abs() < 1e-2, "{laid}");
    assert!(!got.bare && (behind - run).abs() <= 1e-6 * run, "{behind} != {run}");
}

/// N3: flange by flange and round the bend the backing run on a V's back is the one of
/// [`both_sides_of_a_v_round_a_bend_lay_a_backing_run_and_the_other_side_alone_is_refused_w453`]: 4 wide, 0.2 high. A square gap has none.
#[test]
fn a_groove_built_flange_by_flange_has_its_backing_run_n3back() {
    let behind = |left: &Body, right: &Body| {
        let (lf, lo, rf, ro) = (groove(left), outer(left), groove(right), outer(right));
        let (l, r) = (BentPick { part: left, faces: &lf, outer: &lo }, BentPick { part: right, faces: &rf, outer: &ro });
        let got = super::bent_groove_by_faces([&l, &r], &flush(), true).unwrap();
        assert!(!got.bare);
        got.behind.iter().map(|run| run.volume_at(1e-9).unwrap()).sum::<f64>()
    };
    for side in [-1.0, 1.0] {
        let (left, right) = v_sheets(side, L2);
        let (half, root, low) = (T / 2.0, side * T, side * (T + 0.2));
        let want = closed_form(&[(-half, root), (half, root), (half, low), (-half, low)]);
        let got = behind(&left, &right);
        assert!((got - want).abs() <= 1e-6 * want, "side {side}: {got} != {want}");
    }
    let [left, right] = square_sheets(false);
    assert!(behind(&left, &right).abs() < 1e-9);
}

/// B22-13, W97: Both on a V round a bend, from its outside and from its inside, is the V and a backing run
/// on its back: a strip as wide as the sheet is thick, 0.2 high, swept as the weld is. With a convex face the
/// one bead has that face at the root too. The other side alone is refused with the reason.
#[test]
fn both_sides_of_a_v_round_a_bend_lay_a_backing_run_and_the_other_side_alone_is_refused_w453() {
    use crate::weld::{WeldPick, WeldSettings};
    use crate::weld_build::{WeldBuildRefusal, WeldNotice, build_weld};
    for side in [-1.0, 1.0] {
        let (left, right) = v_sheets(side, L2);
        let p = [-15.0, GAP / 2.0 + bevel() / 2.0, -side * (T - LAND) / 2.0];
        let (_, index) = left.nearest_face(p.into()).unwrap();
        let weld = |face: &str, both_sides: bool, on: &str| {
            let pick = WeldPick {
                point: None,
                edge: None,
                face: Some(p),
                body: Some("left".into()),
                index: Some(index),
                name: None,
                from_edges: None,
                source: None,
            };
            let s = WeldSettings {
                weld_type: "butt".into(),
                face: face.into(),
                both_sides,
                side: on.into(),
                size: [("h".into(), 0.5)].into_iter().collect(),
                picks: [("groove".into(), vec![pick])].into_iter().collect(),
                ..WeldSettings::default()
            };
            build_weld(&s, &[("left", &left), ("right", &right)])
        };
        let flat = weld("flat", true, "arrow").unwrap_or_else(|e| panic!("side {side}: {e}"));
        let [bead, run] = &flat.bodies[..] else { panic!("side {side}: {} bodies, {:?}", flat.bodies.len(), flat.notices) };
        let (half, root) = (T / 2.0, side * T);
        let strip = [(-half, root), (half, root), (half, root + side * 0.2), (-half, root + side * 0.2)];
        for (body, want) in [(bead, closed_form(&v_weld(side))), (run, closed_form(&strip))] {
            let volume = body.volume_at(1e-9).unwrap();
            assert!((volume - want).abs() <= 1e-6 * want, "side {side}: {volume} != {want}");
        }
        let convex = weld("convex", true, "arrow").unwrap_or_else(|e| panic!("side {side}: {e}"));
        assert_eq!(convex.bodies.len(), 1, "side {side}");
        for built in [&flat, &convex] {
            assert!(!built.notices.iter().any(|n| matches!(n, WeldNotice::OtherSideNotBuilt { .. })), "side {side}: {:?}", built.notices);
        }
        let other = weld("flat", false, "other");
        assert!(
            matches!(&other, Err(e @ WeldBuildRefusal::WrongJoint(_)) if e.to_string().contains("open on the other face")),
            "side {side}: {:?}",
            other.err()
        );
    }
}

/// W70: the V of the sheets here, [`T`] = 4 thick with a gap of 2 and a root face of 1, named a Y: outside ISO 9692-1:2004 by its
/// thickness and its root face, from one side (Table 1 ref. 1.5: 5 to 40, 2 to 4) and from both (Table 2 ref. 2.3: over 10, 2 to
/// 4). As the V it is it is within refs 1.3 and 2.2: nothing to tell.
#[test]
fn a_groove_round_a_bend_is_held_against_its_row_w70() {
    use crate::weld::{WeldPick, WeldSettings};
    use crate::weld_build::{WeldNotice, build_weld};
    use crate::weld_inspected::Looked;
    let (left, right) = v_sheets(-1.0, L2);
    let p = [-15.0, GAP / 2.0 + bevel() / 2.0, (T - LAND) / 2.0];
    let (_, index) = left.nearest_face(p.into()).unwrap();
    for (groove, both_sides) in [("y", false), ("y", true), ("v", false), ("v", true)] {
        let body = Some("left".into());
        let pick = WeldPick { point: None, edge: None, face: Some(p), body, index: Some(index), name: None, from_edges: None, source: None };
        let s = WeldSettings {
            weld_type: "butt".into(),
            groove: groove.into(),
            face: "flat".into(),
            both_sides,
            size: [("h".into(), 0.5)].into_iter().collect(),
            picks: [("groove".into(), vec![pick])].into_iter().collect(),
            ..WeldSettings::default()
        };
        let built = build_weld(&s, &[("left", &left), ("right", &right)]).unwrap_or_else(|e| panic!("{groove}, both {both_sides}: {e}"));
        let told = built.notices.iter().filter_map(|n| if let WeldNotice::Inspected(told) = n { Some(told) } else { None });
        let told: Vec<Vec<(Looked, f64)>> = told.map(|told| told.found.iter().map(|f| (f.what, f.value)).collect()).collect();
        let want = if groove == "y" { vec![vec![(Looked::PlateThickness, T), (Looked::RootFace, LAND)]] } else { Vec::new() };
        assert_eq!(told, want, "{groove}, both {both_sides}");
    }
}

// ---- curved T joints (Q218 B) ----

const STEM: f64 = 6.0;
const BEVEL: f64 = 4.0;

/// A bent sheet standing on a plate: the sheet [`STEM`] thick swept along [`path`], 20 high above
/// its toe, its end beveled 45° from the toe down to the plate [`BEVEL`] below it (section `x`
/// towards the plate, world -y), welded from the outside of the bend (`side` -1) or the inside
/// (1); the plate 8 thick under it, its face at world y = -`BEVEL` - `lift`. The sheet, the plate
/// and the plate's face.
fn tee(side: f64, lift: f64) -> (Body, Body, Vec<usize>) {
    let s = side;
    let mut corners = vec![(-20.0, s * STEM), (BEVEL, s * STEM), (BEVEL, s * BEVEL), (0.0, 0.0), (-20.0, 0.0)];
    if side > 0.0 {
        corners.reverse();
    }
    let stem = sheet(&corners, L2);
    let face = -BEVEL - lift;
    let from = Plane { origin: Vec3::new(0.0, face, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let outline = [(-50.0, -30.0), (50.0, -30.0), (50.0, 70.0), (-50.0, 70.0)].map(|(x, y)| Vec2::new(x, y));
    let path = [PathSeg::Line { a: from.origin, b: Vec3::new(0.0, face - 8.0, 0.0) }];
    let plate = sweep(&from, &Region2 { outer: Loop2::polygon(&outline), holes: Vec::new() }, &path).unwrap();
    let top = faces_where(&plate, |s| matches!(*s, FaceSurface::Plane { normal, point } if normal.y.abs() > 0.999 && (point.y - face).abs() < 1e-9));
    assert_eq!(top.len(), 1, "{top:?}");
    (stem, plate, top)
}

/// The sheet's bevel: planes leaning across world y along the flanges, a cone round the bend.
fn tee_bevel(b: &Body) -> Vec<usize> {
    faces_where(b, |s| match *s {
        FaceSurface::Plane { normal, .. } => normal.y.abs() > 1e-6 && normal.y.abs() < 0.999,
        FaceSurface::Cone { .. } => true,
        _ => false,
    })
}

#[test]
fn a_bent_sheet_beveled_on_a_plate_is_filled_along_both_flanges_and_round_the_bend() {
    for side in [-1.0, 1.0] {
        let (stem, plate, top) = tee(side, 0.0);
        let before = [stem.try_record().unwrap().clone(), plate.try_record().unwrap().clone()];
        let (bevel, toe) = (tee_bevel(&stem), outer(&stem));
        assert_eq!(bevel.len(), 3, "a bevel along each flange and round the bend");
        let s = BentPick { part: &stem, faces: &bevel, outer: &toe };
        let p = BentPick { part: &plate, faces: &top, outer: &top };
        let got = bent_groove_weld([&s, &p], &flush()).unwrap();
        // the triangle from the toe down the bevel to the plate and back along the plate, flush
        // with the sheet's toe face
        let want = closed_form(&[(0.0, 0.0), (BEVEL, side * BEVEL), (BEVEL, 0.0)]);
        let volume = got.body.volume_at(1e-9).unwrap();
        assert!((volume - want).abs() <= 1e-6 * want, "side {side}: {volume} != {want}");
        assert!(got.notes().is_empty(), "{:?}", got.notes());
        // H132, blended 1 high, run out 2: the quarter of an ellipse from 4 + 2 = 6 up the sheet to 1 + 2 + 4/4 = 4 out on the
        // plate, 24 (1 - pi/4) = 5.150444 mm2 over the flush face, its middle 0.223368 x 4 = 0.893472 off the sheet
        let blended = FillOptions { face: Contour::ConvexBlended { height: 1.0, overlap: 2.0 }, ..flush() };
        let got = bent_groove_weld([&s, &p], &blended).unwrap();
        let want = want + 5.150_444 * (L1 + L2 + FRAC_PI_2 * (R - side * 0.893_472));
        let volume = got.body.volume_at(1e-9).unwrap();
        assert!((volume - want).abs() <= 1e-5 * want, "side {side}, blended: {volume} != {want}");
        assert!(got.notes().is_empty(), "{:?}", got.notes());
        assert_eq!([stem.try_record().unwrap().clone(), plate.try_record().unwrap().clone()], before, "the parts are only read");
    }
}

/// BR16 (weld test guide): a bent sheet's bevel on the first flange picked, nothing else, builds
/// along both flanges and round the bend onto the plate, not along the one flange picked
/// (bentpicktee).
#[test]
fn a_bent_sheet_beveled_on_a_plate_from_one_bevel_picked_runs_round_the_bend_bentpicktee() {
    use crate::weld::{WeldPick, WeldSettings};
    for side in [-1.0, 1.0] {
        let (stem, plate, _) = tee(side, 0.0);
        // the bevel's middle, 15 along the first flange
        let p = [-15.0, -BEVEL / 2.0, -side * BEVEL / 2.0];
        let (_, index) = stem.nearest_face(p.into()).unwrap();
        let pick = WeldPick {
            point: None,
            edge: None,
            face: Some(p),
            body: Some("stem".into()),
            index: Some(index),
            name: None,
            from_edges: None,
            source: None,
        };
        let s = WeldSettings {
            weld_type: "butt".into(),
            face: "flat".into(),
            picks: [("groove".into(), vec![pick])].into_iter().collect(),
            ..WeldSettings::default()
        };
        let got = crate::weld_build::build_weld(&s, &[("stem", &stem), ("plate", &plate)]).unwrap_or_else(|e| panic!("side {side}: {e}"));
        let [bead] = &got.bodies[..] else { panic!("side {side}: {} bodies", got.bodies.len()) };
        let want = closed_form(&[(0.0, 0.0), (BEVEL, side * BEVEL), (BEVEL, 0.0)]);
        let volume = bead.volume_at(1e-9).unwrap();
        assert!((volume - want).abs() <= 1e-6 * want, "side {side}: {volume} != {want}");
    }
}

/// H124: a root gap of 2 asked. The sheet beveled 4 of its 6 standing on the plate: the bevel's triangle 8 and 2 x 6 under the
/// whole sheet, its wall alone moved; 0 asked: the triangle. Two sheets with a V over root faces 1 high that touch: the V of
/// [`v_weld`], the root faces its sides too.
#[test]
fn a_root_gap_asked_round_a_bend_h124() {
    let built = |picks: [&BentPick<'_>; 2], gap: f64| {
        let got = super::bent_groove_weld_as_asked(picks, &flush(), Some(gap), None, false).unwrap();
        got.body.volume_at(1e-9).unwrap()
    };
    for side in [-1.0, 1.0] {
        let (stem, plate, top) = tee(side, 0.0);
        let (cut, toe) = (tee_bevel(&stem), outer(&stem));
        let s = BentPick { part: &stem, faces: &cut, outer: &toe };
        let p = BentPick { part: &plate, faces: &top, outer: &top };
        let (deep, all) = (side * BEVEL, side * STEM);
        let open = closed_form(&[(-2.0, 0.0), (2.0, deep), (2.0, all), (BEVEL, all), (BEVEL, 0.0)]);
        for (gap, want) in [(2.0, open), (0.0, closed_form(&[(0.0, 0.0), (BEVEL, deep), (BEVEL, 0.0)]))] {
            let got = built([&s, &p], gap);
            assert!((got - want).abs() <= 1e-6 * want, "side {side}, {gap} asked: {got} != {want}");
        }
        let (o, land) = (bevel(), side * (T - LAND));
        let mut left = vec![(-W, side * T), (0.0, side * T), (0.0, land), (-o, 0.0), (-W, 0.0)];
        let mut right = vec![(0.0, side * T), (W, side * T), (W, 0.0), (o, 0.0), (0.0, land)];
        if side > 0.0 {
            left.reverse();
            right.reverse();
        }
        let (left, right) = (sheet(&left, L2), sheet(&right, L2));
        let (lf, lo, rf, ro) = (tee_bevel(&left), outer(&left), tee_bevel(&right), outer(&right));
        let (l, r) = (BentPick { part: &left, faces: &lf, outer: &lo }, BentPick { part: &right, faces: &rf, outer: &ro });
        let (got, want) = (built([&l, &r], GAP), closed_form(&v_weld(side)));
        assert!((got - want).abs() <= 1e-6 * want, "side {side}, a V: {got} != {want}");
    }
}

/// (H124: a sheet 1 off its plate is welded across the gap, the bevel's triangle and 1 x 4 more; one 1 in it is refused.)
#[test]
fn a_curved_t_joint_with_the_plate_first_or_the_sheet_in_the_plate_is_refused() {
    let (stem, plate, top) = tee(-1.0, 0.0);
    let (bevel, toe) = (tee_bevel(&stem), outer(&stem));
    let s = BentPick { part: &stem, faces: &bevel, outer: &toe };
    let p = BentPick { part: &plate, faces: &top, outer: &top };
    let got = bent_groove_weld([&p, &s], &flush()).unwrap_err();
    assert!(matches!(got, BentRefusal::Groove(GrooveRefusal::Invalid(_))), "{got:?}");
    let (stem, plate, top) = tee(-1.0, 1.0);
    let (bevel, toe) = (tee_bevel(&stem), outer(&stem));
    let s = BentPick { part: &stem, faces: &bevel, outer: &toe };
    let p = BentPick { part: &plate, faces: &top, outer: &top };
    let got = bent_groove_weld([&s, &p], &flush()).unwrap().body.volume_at(1e-9).unwrap();
    let want = closed_form(&[(0.0, 0.0), (BEVEL, -BEVEL), (BEVEL + 1.0, -BEVEL), (BEVEL + 1.0, 0.0)]);
    assert!((got - want).abs() <= 1e-6 * want, "1 off: {got} != {want}");
    let (stem, plate, top) = tee(-1.0, -1.0);
    let (bevel, toe) = (tee_bevel(&stem), outer(&stem));
    let s = BentPick { part: &stem, faces: &bevel, outer: &toe };
    let p = BentPick { part: &plate, faces: &top, outer: &top };
    let got = bent_groove_weld([&s, &p], &flush()).unwrap_err();
    assert_eq!(got, BentRefusal::Groove(GrooveRefusal::StemOffThroughPart { part: JointPart::Left }));
}

/// T216: the V between the two bent sheets, both turned 37° about (1, 2, 3), moved by
/// (10, -20, 5) and read back from their records, is the weld built in place moved the same way.
#[test]
fn the_weld_between_bent_sheets_follows_them_turned_and_read_back() {
    let (left, right) = v_sheets(-1.0, L2);
    let (lf, lo, rf, ro) = (groove(&left), outer(&left), groove(&right), outer(&right));
    let move_it = |b: &Body| {
        let m = solidcraft_kernel::transform(b, Vec3::new(10.0, -20.0, 5.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 37f64.to_radians()).unwrap();
        Body::from_record(m.try_record().unwrap().clone()).unwrap()
    };
    let build = |left: &Body, right: &Body| {
        let l = BentPick { part: left, faces: &lf, outer: &lo };
        let r = BentPick { part: right, faces: &rf, outer: &ro };
        bent_groove_weld([&l, &r], &flush()).unwrap().body
    };
    let here = build(&left, &right);
    let there = build(&move_it(&left), &move_it(&right));
    let (vh, vt) = (here.volume_at(1e-9).unwrap(), there.volume_at(1e-9).unwrap());
    assert!((vh - vt).abs() <= 1e-6 * vh, "volume {vh} here, {vt} there");
    let (a, b) = (move_it(&here).exact_bounds().unwrap(), there.exact_bounds().unwrap());
    for (p, q) in [(a.min, b.min), (a.max, b.max)] {
        assert!((p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6 && (p.z - q.z).abs() < 1e-6, "{a:?} against {b:?}");
    }
}
