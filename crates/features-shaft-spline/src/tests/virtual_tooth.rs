//! An external tooth worked out for the crate's gears (`External::tooth_typed`): on a whole count of
//! teeth it is the tooth of the outline, piece for piece; on a count that is not whole it is the
//! same construction on the pitch circle that count gives; its half angle on the root fillet is a
//! point of the fillet; and the largest round of the rack's tip corners is where the two rounds of
//! one rack tooth meet. Its tips finished (`Tooth::shaped_side`): a relieved flank is the involute
//! turned back in proportion to the radius, a tip round touches the flank and the tip circle, and
//! the largest round leaves the land asked for.

use super::common::{det, dist};
use crate::involute::{External, Tips, inv};
use crate::outline::curve_tolerance;
use crate::{Piece, Point, Role, TeethFailure, Why};

fn shaft_of(module: f64, teeth: u32, shift: f64) -> External {
    External { module, teeth, pressure_angle: 20.0, addendum: 1.0, dedendum: 1.25, shift, tool_tip_radius: 0.3, thinning: 0.0 }
}

fn polar(radius: f64, angle: f64) -> Point {
    [radius * det::cos(angle), radius * det::sin(angle)]
}

/// The distance from `p` to the nearest chord of `line`.
fn to_line(p: Point, line: &[Point]) -> f64 {
    line.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let e = [b[0] - a[0], b[1] - a[1]];
            let l2 = e[0] * e[0] + e[1] * e[1];
            let t = if l2 > 0.0 { (((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
            dist(p, [a[0] + e[0] * t, a[1] + e[1] * t])
        })
        .fold(f64::INFINITY, f64::min)
}

/// The points of the outline's pieces with `role` on the upper side of the tooth (positive y).
fn upper(pieces: &[Piece], role: Role) -> Vec<Point> {
    pieces
        .iter()
        .filter(|p| p.role() == role)
        .find_map(|p| match p {
            Piece::Curve { points, .. } if points.iter().all(|q| q[1] >= -1e-12) => Some(points.iter().rev().copied().collect::<Vec<_>>()),
            _ => None,
        })
        .expect("an upper piece")
}

#[test]
fn on_a_whole_count_the_tooth_is_the_outlines_tooth() -> crate::Result<()> {
    for shaft in [shaft_of(2.0, 20, 0.0), shaft_of(3.0, 7, 0.0), shaft_of(1.0, 31, 0.4), External { thinning: 0.1, ..shaft_of(2.5, 17, 0.1) }] {
        let tooth = shaft.tooth_typed(f64::from(shaft.teeth)).expect("a tooth");
        assert_eq!(tooth.pitch_radius(), shaft.pitch_radius()?);
        assert_eq!(tooth.base_radius(), shaft.base_radius()?);
        assert_eq!(tooth.root_radius(), shaft.root_radius()?);
        assert_eq!(tooth.tip_radius(), shaft.tip_radius()?);
        assert_eq!(tooth.form_radius(), shaft.form_radius()?);
        assert_eq!(tooth.is_undercut(), shaft.is_undercut()?);
        let outline = shaft.outline(1e-3)?;
        let (fillet, flank) = tooth.upper_side(curve_tolerance(1e-3)).expect("the sides");
        // The outline's tooth is the same points, run the other way on its upper side.
        assert_eq!(fillet, upper(outline.tooth(), Role::Fillet));
        assert_eq!(flank, upper(outline.tooth(), Role::Flank));
        let tip = outline
            .tooth()
            .iter()
            .find_map(|p| match p {
                Piece::Arc { sweep, role: Role::Tip, .. } => Some(sweep / 2.0),
                _ => None,
            })
            .expect("a tip arc");
        assert!((tooth.tip_half_angle() - tip).abs() < 1e-15);
        // The root fillet starts on the root circle at the root half angle, and meets the flank.
        let first = fillet.first().copied().expect("a first point");
        assert!(dist(first, polar(tooth.root_radius(), tooth.root_half_angle())) < 1e-9);
        let (last, start) = (fillet.last().copied(), flank.first().copied());
        assert!(dist(last.expect("a last"), start.expect("a start")) < 1e-9);
    }
    Ok(())
}

#[test]
fn a_count_that_is_not_whole_moves_the_pitch_circle() {
    let shaft = shaft_of(2.0, 20, 0.2);
    let tooth = shaft.tooth_typed(23.47).expect("a tooth");
    // The circles: half module times teeth, the base circle by the pressure angle, the tip and
    // root by the addendum, dedendum and shift.
    let r = 2.0 * 23.47 / 2.0;
    assert!((tooth.pitch_radius() - r).abs() < 1e-12);
    assert!((tooth.base_radius() - r * det::cos(20f64.to_radians())).abs() < 1e-12);
    assert!((tooth.tip_radius() - (r + 2.0 * 1.2)).abs() < 1e-12);
    assert!((tooth.root_radius() - (r - 2.0 * 1.05)).abs() < 1e-12);
    // On the flank, the half angle of the involute: s / 2r + inv(a) - inv(a at radius).
    let alpha = 20f64.to_radians();
    let s = std::f64::consts::PI * 2.0 / 2.0 + 2.0 * 0.2 * 2.0 * det::tan(alpha);
    for radius in [tooth.form_radius(), 0.5 * (tooth.form_radius() + tooth.tip_radius()), tooth.tip_radius()] {
        let at = det::acos(tooth.base_radius() / radius);
        let want = s / (2.0 * r) + inv(alpha) - inv(at);
        let got = tooth.half_angle_at(radius).expect("on the flank");
        assert!((got - want).abs() < 1e-12, "at {radius}: {got} against {want}");
    }
    // Between the two whole counts' teeth.
    let (below, above) = (shaft.tooth_typed(23.0).expect("23"), shaft.tooth_typed(24.0).expect("24"));
    assert!(below.form_radius() < tooth.form_radius() && tooth.form_radius() < above.form_radius());
}

#[test]
fn on_the_fillet_the_half_angle_is_a_point_of_the_fillet() {
    for (shaft, teeth) in [(shaft_of(2.0, 20, 0.0), 20.0), (shaft_of(3.0, 7, 0.0), 7.5), (shaft_of(1.0, 12, -0.2), 12.0)] {
        let tooth = shaft.tooth_typed(teeth).expect("a tooth");
        let tolerance = 1e-5;
        let (fillet, _) = tooth.upper_side(tolerance).expect("the sides");
        let (rf, form) = (tooth.root_radius(), tooth.form_radius());
        assert!((tooth.half_angle_at(rf).expect("at the root") - tooth.root_half_angle()).abs() < 1e-9);
        for k in 1..20 {
            let radius = rf + (form - rf) * f64::from(k) / 20.0;
            let half = tooth.half_angle_at(radius).expect("on the fillet");
            let off = to_line(polar(radius, half), &fillet);
            assert!(off <= tolerance, "{teeth} teeth at {radius}: {off} from the fillet");
        }
        // The fillet and the flank meet: the half angle runs on without a step at the form radius.
        let just = |d: f64| tooth.half_angle_at(form * (1.0 + d)).expect("near the form radius");
        assert!((just(-1e-9) - just(1e-9)).abs() < 1e-6);
    }
    // Outside the root and tip circles nothing is measured.
    let tooth = shaft_of(2.0, 20, 0.0).tooth_typed(20.0).expect("a tooth");
    for radius in [0.98 * tooth.root_radius(), 1.02 * tooth.tip_radius(), f64::NAN] {
        assert!(matches!(tooth.half_angle_at(radius), Err(TeethFailure::OutOfRange { what: "radius", .. })));
    }
}

#[test]
fn counts_of_teeth_that_are_no_part_are_refused() {
    let shaft = shaft_of(2.0, 20, 0.0);
    for teeth in [2.0, 1.5, -3.0, 2000.5, f64::NAN, f64::INFINITY] {
        assert!(matches!(shaft.tooth_typed(teeth), Err(TeethFailure::OutOfRange { what: "teeth", .. })), "{teeth}");
    }
    // The module is checked first, as the outline checks it.
    let bad = External { module: -1.0, ..shaft };
    assert!(matches!(bad.tooth_typed(f64::NAN), Err(TeethFailure::OutOfRange { what: "module", .. })));
    // A tooth the rack would cut through is refused in the outline's words.
    let thin = External { thinning: 3.0, ..shaft };
    assert_eq!(thin.tooth_typed(20.0).err(), thin.outline(1e-3).err().and_then(|e| e.teeth_failure().copied()));
}

#[test]
fn the_largest_tool_tip_radius_is_where_the_rounds_meet() {
    for (shaft, thinning) in [(shaft_of(2.0, 24, 0.0), 0.0), (shaft_of(2.0, 24, 0.6), 0.0), (shaft_of(1.5, 40, -0.3), 0.08)] {
        let shaft = External { thinning, ..shaft };
        let largest = shaft.largest_tool_tip_radius_typed().expect("a radius");
        // The closed form: rho (1 - sin a) / cos a = pi / 4 + thinning / 2m - dedendum tan a.
        let a = 20f64.to_radians();
        let m = shaft.module;
        let want = (std::f64::consts::FRAC_PI_4 + thinning / (2.0 * m) - 1.25 * det::tan(a)) * det::cos(a) / (1.0 - det::sin(a));
        assert!((largest - want).abs() < 1e-12, "{largest} against {want}");
        let with = |rho: f64| External { tool_tip_radius: rho, ..shaft };
        assert!(with(0.999 * largest).outline(1e-3).is_ok());
        assert_eq!(
            with(1.001 * largest).outline(1e-3).err().and_then(|e| e.teeth_failure().copied()),
            Some(TeethFailure::Invalid(Why::TipRoundsOverlap))
        );
    }
    // A rack whose tip has no width even with sharp corners.
    let deep = External { dedendum: 2.5, ..shaft_of(2.0, 24, 0.0) };
    assert_eq!(deep.largest_tool_tip_radius_typed(), Err(TeethFailure::Invalid(Why::TipRoundsOverlap)));
}

#[test]
fn a_relieved_flank_falls_away_from_the_involute_in_proportion_to_the_radius() {
    let shaft = shaft_of(2.0, 24, 0.0);
    let tooth = shaft.tooth_typed(24.0).expect("a tooth");
    let (relief, height) = (0.03, 0.8);
    let tips = Tips { relief, relief_height: height, round: 0.0 };
    let tolerance = 1e-5;
    let side = tooth.shaped_side(&tips, tolerance).expect("a relieved side");
    assert!(side.round_centre.is_none());
    let (ra, rb) = (tooth.tip_radius(), tooth.base_radius());
    let rs = ra - height;
    // Each point is the involute's, turned back by relief / rb at the tip, in proportion to the
    // radius above rs: within the tolerance along the normal.
    for &[x, y] in &side.flank {
        let r = det::hypot(x, y);
        let turn = if r > rs { relief / rb * (r - rs) / height } else { 0.0 };
        let want = tooth.half_angle_at(r.min(ra)).expect("on the flank") - turn;
        let off = (det::atan2(y, x) - want) * rb;
        assert!(off.abs() < 1e-9, "at r {r}: {off} off");
    }
    // On the tip circle the flank stands the relief inside the involute, along its normal.
    let &[x, y] = side.flank.last().expect("a last point");
    assert!((det::hypot(x, y) - ra).abs() < 1e-9 * ra);
    let normal = (tooth.tip_half_angle() - det::atan2(y, x)) * rb;
    assert!((normal - relief).abs() < 1e-12, "{normal}");
    assert!((side.tip_half_angle - det::atan2(y, x)).abs() < 1e-15);
    // Below the relief the flank is the plain involute (checked above), and it starts where the
    // fillet ends.
    assert!(side.flank.iter().filter(|p| det::hypot(p[0], p[1]) < rs - 1e-9).count() > 2);
    let (fillet, start) = (side.fillet.last().copied(), side.flank.first().copied());
    assert!(dist(fillet.expect("a fillet"), start.expect("a flank")) < 1e-9);
}

#[test]
fn a_tip_round_touches_the_flank_and_the_tip_circle() {
    for (shaft, relief) in [(shaft_of(2.0, 24, 0.0), 0.0), (shaft_of(2.0, 30, 0.3), 0.02)] {
        let tooth = shaft.tooth_typed(f64::from(shaft.teeth)).expect("a tooth");
        let tips = Tips { relief, relief_height: 0.8, round: 0.4 };
        let side = tooth.shaped_side(&tips, 1e-5).expect("a rounded side");
        let centre = side.round_centre.expect("a round");
        let radius = tips.round;
        let ra = tooth.tip_radius();
        let [cx, cy] = centre;
        // Inside the tip circle by its radius, and where the land starts.
        assert!((det::hypot(cx, cy) + radius - ra).abs() < 1e-12 * ra);
        assert!((side.tip_half_angle - det::atan2(cy, cx)).abs() < 1e-15);
        // It touches the flank where the flank ends, and the flank runs outside it.
        let last = side.flank.last().copied().expect("a last point");
        assert!((dist(last, centre) - radius).abs() < 1e-9, "{}", dist(last, centre));
        for &p in &side.flank {
            assert!(dist(p, centre) > radius - 1e-9);
        }
        // Tangent there: the last chord of the flank is square to the radius within its length.
        let before = side.flank[side.flank.len() - 2];
        let (d, n) = ([last[0] - before[0], last[1] - before[1]], [last[0] - cx, last[1] - cy]);
        let cos = (d[0] * n[0] + d[1] * n[1]) / (det::hypot(d[0], d[1]) * det::hypot(n[0], n[1]));
        assert!(cos.abs() < dist(last, before) / radius, "{cos}");
    }
}

#[test]
fn the_largest_tip_round_leaves_the_land_asked_for() {
    let shaft = shaft_of(1.0, 12, 0.5);
    let tooth = shaft.tooth_typed(12.0).expect("a tooth");
    let plain = Tips { relief: 0.0, relief_height: 0.0, round: 0.0 };
    let (ra, form) = (tooth.tip_radius(), tooth.form_radius());
    let land = 0.01 / ra;
    let lowest = form + 0.05 * (ra - form);
    let largest = tooth.largest_tip_round(&plain, 0.45 * (ra - form), lowest, land).expect("a radius");
    assert!(largest > 0.01 && largest < 0.45 * (ra - form), "{largest}");
    let at = |round: f64| tooth.shaped_side(&Tips { round, ..plain }, 1e-5).expect("a side");
    let got = at(largest).tip_half_angle;
    // (The search and the side work the angle out by different routes: a few ulps apart.)
    assert!(got >= land * (1.0 - 1e-12), "land {land}, largest {largest}: tip half angle {got}");
    assert!(at(1.001 * largest).tip_half_angle < land);
    // Asked for less than the largest, the asked radius.
    assert_eq!(tooth.largest_tip_round(&plain, 0.5 * largest, lowest, land), Ok(0.5 * largest));
}

#[test]
fn tips_that_cannot_be_finished_are_refused() {
    let tooth = shaft_of(2.0, 24, 0.0).tooth_typed(24.0).expect("a tooth");
    let tips = |relief: f64, round: f64| Tips { relief, relief_height: 1.0, round };
    // A relief deeper than the tip is thick.
    let deep = tooth.tip_half_angle() * tooth.base_radius() * 1.01;
    assert_eq!(tooth.shaped_side(&tips(deep, 0.0), 1e-4), Err(TeethFailure::Invalid(Why::PointedBelowTip)));
    // A round as large as the tooth.
    assert_eq!(tooth.shaped_side(&tips(0.0, 3.0), 1e-4), Err(TeethFailure::Invalid(Why::TipCornersMeet)));
    for bad in [f64::NAN, -1.0, f64::INFINITY] {
        assert!(matches!(tooth.shaped_side(&tips(bad, 0.0), 1e-4), Err(TeethFailure::OutOfRange { what: "tip relief", .. })));
        assert!(matches!(tooth.shaped_side(&tips(0.0, bad), 1e-4), Err(TeethFailure::OutOfRange { what: "tip round", .. })));
    }
    // Nothing asked: the plain side.
    let plain = tooth.shaped_side(&tips(0.0, 0.0), 1e-4).expect("a side");
    let (fillet, flank) = tooth.upper_side(1e-4).expect("the plain side");
    assert_eq!((plain.fillet, plain.flank, plain.round_centre), (fillet, flank, None));
}
