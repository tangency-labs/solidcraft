use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};

use super::*;

const R: f64 = 1.5;

fn opts(style: Style) -> Options {
    Options { radius: R, style, max_angle: PI }
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn close3(a: Vec3, b: Vec3) -> bool {
    close(a.x, b.x, 1e-12) && close(a.y, b.y, 1e-12) && close(a.z, b.z, 1e-12)
}

/// Whether `r` is a [`Skip::TooOpen`] reporting the corner angle `angle` (radians, to 10⁻¹²).
fn too_open<T>(r: std::result::Result<T, Skip>, angle: f64) -> bool {
    matches!(r, Err(Skip::TooOpen { angle: got }) if close(got, angle, 1e-12))
}

/// The unit wall directions of a corner of angle `theta`: `a` along +x, `b` turned `theta` from it.
fn walls(theta: f64) -> (Vec3, Vec3) {
    (Vec3::X, Vec3::new(theta.det_cos(), theta.det_sin(), 0.0))
}

/// How far `c` lies from the line of the wall along unit `d` through the corner (the origin): a
/// relief circle of radius `R` about `c` cuts into that wall's line where this is less than `R`,
/// and touches it where it is `R`.
fn off_wall(c: Vec3, d: Vec3) -> f64 {
    c.cross(d).length()
}

fn wedge(theta: f64, style: Style) -> Wedge {
    let (a, b) = walls(theta);
    wedge_relief(a, b, Vec3::Z, 10.0, 5.0, &opts(style)).unwrap().unwrap()
}

/// The area a relief of `options` removes beyond the walls of a corner of angle `angle`
/// (radians), in closed form: what a full-depth relief cuts away is this times its depth. `None`
/// for an angle out of (0, π) and for a T-bone sharper than 90° (its bite then crosses both
/// walls and has no short closed form here).
///
/// - Normal: two circular segments, each cut off by a wall at `d = r sin(θ/2)` from the centre,
///   `r² acos(d/r) − d √(r² − d²)` each, which sum to `r² (π − θ − sin θ)`; they meet only at
///   the corner.
/// - Minimal: the same two segments with `d = (r + gap) sin(θ/2)` (none where `d >= r`); the
///   circle misses the corner, so they don't meet.
/// - T-bone at θ ≥ 90°: the centre lies on the bitten wall's line, so half the disc lies beyond
///   it, `π r² / 2`; the other half stays inside the corner.
fn removed_area(angle: f64, options: &Options) -> Option<f64> {
    let r = options.radius;
    if !(angle.is_finite() && angle > 0.0 && angle < PI) {
        return None;
    }
    let segment = |d: f64| {
        if d >= r { 0.0 } else { r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt() }
    };
    match options.style {
        Style::Normal => Some(r * r * (PI - angle - angle.det_sin())),
        Style::Minimal { gap } => Some(2.0 * segment((r + gap) * (angle / 2.0).det_sin())),
        Style::TBone { .. } if angle >= FRAC_PI_2 - 1e-9 => Some(PI * r * r / 2.0),
        Style::TBone { .. } => None,
    }
}

/// The area of the disc about `c` (radius `r`) outside the wedge of angle `theta` at the origin
/// between +x and the direction at `theta`, by a fine midpoint grid: an independent check of
/// [`removed_area`].
fn grid_area(c: Vec3, r: f64, theta: f64) -> f64 {
    let n = 1000u32;
    let h = 2.0 * r / f64::from(n);
    let mut inside_disc_outside_wedge = 0usize;
    for i in 0..n {
        for j in 0..n {
            let x = c.x - r + (f64::from(i) + 0.5) * h;
            let y = c.y - r + (f64::from(j) + 0.5) * h;
            if (x - c.x).det_powi(2) + (y - c.y).det_powi(2) > r * r {
                continue;
            }
            let ang = y.det_atan2(x);
            let in_wedge = ang >= 0.0 && ang <= theta;
            if !in_wedge {
                inside_disc_outside_wedge += 1;
            }
        }
    }
    inside_disc_outside_wedge as f64 * h * h
}

#[test]
fn a_normal_relief_of_a_square_corner_sits_on_the_bisector_through_the_corner() {
    let w = wedge(FRAC_PI_2, Style::Normal);
    assert!(close3(w.centre, Vec3::new(R * FRAC_1_SQRT_2, R * FRAC_1_SQRT_2, 0.0)));
    // The circle passes through the corner.
    assert!(close(w.centre.length(), R, 1e-12));
    // (π/2 − 1) r² beyond the walls.
    assert!(close(removed_area(FRAC_PI_2, &opts(Style::Normal)).unwrap(), (FRAC_PI_2 - 1.0) * R * R, 1e-14));
}

#[test]
fn normal_reliefs_at_60_and_120_degrees_follow_the_bisector() {
    for theta in [PI / 3.0, 2.0 * PI / 3.0] {
        let w = wedge(theta, Style::Normal);
        let half = theta / 2.0;
        assert!(close3(w.centre, Vec3::new(R * half.det_cos(), R * half.det_sin(), 0.0)), "{theta}: {:?}", w.centre);
        // Through the corner.
        assert!(close(w.centre.length(), R, 1e-12));
    }
    // r² (π − θ − sin θ): 60° → (2π/3 − √3/2) r², 120° → (π/3 − √3/2) r².
    let s3 = 3f64.sqrt() / 2.0;
    assert!(close(removed_area(PI / 3.0, &opts(Style::Normal)).unwrap(), (2.0 * PI / 3.0 - s3) * R * R, 1e-13));
    assert!(close(removed_area(2.0 * PI / 3.0, &opts(Style::Normal)).unwrap(), (PI / 3.0 - s3) * R * R, 1e-13));
}

#[test]
fn the_closed_form_areas_match_a_grid_count() {
    for theta in [PI / 3.0, FRAC_PI_2, 2.0 * PI / 3.0, 0.8 * PI] {
        for style in [Style::Normal, Style::Minimal { gap: 0.2 }, Style::TBone { side: Side::Longer }] {
            let Some(exact) = removed_area(theta, &opts(style)) else {
                assert!(matches!(style, Style::TBone { .. }) && theta < FRAC_PI_2);
                continue;
            };
            if exact == 0.0 {
                // A minimal circle that reaches no wall at this angle: no relief.
                let (a, b) = walls(theta);
                assert_eq!(wedge_relief(a, b, Vec3::Z, 10.0, 5.0, &opts(style)).unwrap(), Err(Skip::Unreached));
                continue;
            }
            let w = wedge(theta, style);
            let counted = grid_area(w.centre, R, theta);
            // The grid's error is about the disc's perimeter times a cell.
            assert!(close(counted, exact, 2.0 * PI * R * (2.0 * R / 1000.0)), "{theta} {style:?}: {counted} vs {exact}");
        }
    }
}

#[test]
fn the_normal_relief_removes_the_least_of_any_circle_through_the_corner() {
    // A circle through the corner with its centre at angle φ from wall a removes
    // r² (π − θ − sin θ cos(θ − 2φ)): least at φ = θ/2, which is where the normal relief sits.
    for theta in [PI / 3.0, FRAC_PI_2, 2.0 * PI / 3.0] {
        let normal = wedge(theta, Style::Normal).centre;
        assert!(close(normal.length(), R, 1e-12), "{theta}");
        let least = grid_area(normal, R, theta);
        for share in [0.1, 0.3, 0.7, 0.9] {
            let phi = share * theta;
            let c = Vec3::new(R * phi.det_cos(), R * phi.det_sin(), 0.0);
            assert!(grid_area(c, R, theta) > least, "{theta} {phi}");
        }
    }
}

#[test]
fn a_minimal_relief_stops_its_gap_short_of_the_corner() {
    let gap = 0.15;
    let w = wedge(FRAC_PI_2, Style::Minimal { gap });
    let s = R + gap;
    assert!(close3(w.centre, Vec3::new(s * FRAC_1_SQRT_2, s * FRAC_1_SQRT_2, 0.0)));
    // It still cuts into both walls: its centre is s/√2 from each wall's line, less than r.
    let (a, b) = walls(FRAC_PI_2);
    for d in [a, b] {
        assert!(close(off_wall(w.centre, d), s * FRAC_1_SQRT_2, 1e-12));
    }
    assert!(s * FRAC_1_SQRT_2 < R);
    // The nearest point of the circle to the corner is `gap` from it.
    assert!(close(w.centre.length() - R, gap, 1e-12));
    // Gap 0 is the normal relief.
    assert_eq!(wedge(FRAC_PI_2, Style::Minimal { gap: 0.0 }).centre, wedge(FRAC_PI_2, Style::Normal).centre);
    // A gap so large the circle reaches no wall: no relief.
    assert_eq!(wedge_relief(a, b, Vec3::Z, 1.0, 1.0, &opts(Style::Minimal { gap: R })).unwrap(), Err(Skip::Unreached));
}

#[test]
fn a_minimal_circle_that_only_touches_its_walls_is_unreached() {
    for theta in [PI / 3.0, FRAC_PI_2, 2.0 * PI / 3.0] {
        let (a, b) = walls(theta);
        let relief = |gap: f64| wedge_relief(a, b, Vec3::Z, 1.0, 1.0, &opts(Style::Minimal { gap })).unwrap();
        // The largest gap that reaches: the circle about (r + g*) on the bisector is tangent to
        // both walls, (r + g*) sin(θ/2) = r. A gap ε g* short of it goes ε g* sin(θ/2) deep.
        let largest = R * (1.0 / (theta / 2.0).det_sin() - 1.0);
        // At g* and 1e-13 g* short (under 1e-13 mm deep): a touch, no cut.
        for eps in [0.0, 1e-13] {
            assert_eq!(relief(largest * (1.0 - eps)), Err(Skip::Unreached), "{theta} {eps}");
        }
        // 1e-9 g* short (over 1e-10 mm deep, past the numeric zero tolerance): a cut.
        assert!(relief(largest * (1.0 - 1e-9)).is_ok(), "{theta}");
    }
    // The largest gap as typed for a square corner.
    let (a, b) = walls(FRAC_PI_2);
    let gap = R * (SQRT_2 - 1.0);
    assert_eq!(wedge_relief(a, b, Vec3::Z, 1.0, 1.0, &opts(Style::Minimal { gap })).unwrap(), Err(Skip::Unreached));
}

#[test]
fn a_t_bone_bites_the_wall_it_is_told_to() {
    // Wall a is 10 long, b 5: Longer takes a, Shorter b. The centre on the bitten wall's line,
    // r from the corner: the circle cuts that wall from the corner to 2 r along it.
    let (a, b) = walls(FRAC_PI_2);
    let long = wedge(FRAC_PI_2, Style::TBone { side: Side::Longer });
    assert!(close3(long.centre, Vec3::new(R, 0.0, 0.0)));
    assert!(close(off_wall(long.centre, a), 0.0, 1e-12));
    // Tangent to the other wall at 90°: no bite there.
    assert!(close(off_wall(long.centre, b), R, 1e-12));
    let short = wedge(FRAC_PI_2, Style::TBone { side: Side::Shorter });
    assert!(close3(short.centre, Vec3::new(0.0, R, 0.0)));
    assert!(close(off_wall(short.centre, a), R, 1e-12));
    assert!(close(off_wall(short.centre, b), 0.0, 1e-12));
    // Equal walls: Longer takes the wall from which the void turns counter-clockwise about
    // up(Z) = Z (a × b = Z, so a), Shorter the other.
    let eq = |side| wedge_relief(a, b, Vec3::Z, 3.0, 3.0, &opts(Style::TBone { side })).unwrap().unwrap().centre;
    assert!(close3(eq(Side::Longer), Vec3::new(R, 0.0, 0.0)));
    assert!(close3(eq(Side::Shorter), Vec3::new(0.0, R, 0.0)));
    // At 60° the circle also cuts the other wall: through the corner, it crosses that wall's
    // line again at 2 (c · b) = 2 r cos θ along it.
    let (_, b) = walls(PI / 3.0);
    let sharp = wedge(PI / 3.0, Style::TBone { side: Side::Longer });
    assert!(off_wall(sharp.centre, b) < R);
    assert!(close(2.0 * sharp.centre.dot(b), 2.0 * R * (PI / 3.0).det_cos(), 1e-12));
    assert_eq!(removed_area(FRAC_PI_2, &opts(Style::TBone { side: Side::Longer })), Some(PI * R * R / 2.0));
}

#[test]
fn a_t_bone_bites_every_corner_of_a_square_pocket_the_same_way_round() {
    // A 20 mm square pocket turned about z and moved off the origin, its corners counter-clockwise,
    // each given with either face first and its edge either way up. Its walls are equal by
    // design, their measured lengths only up to rounding. Every corner bites the same way round,
    // so a quarter turn takes each relief's centre (from its corner) to the next corner's.
    let square = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)];
    for turn in [0.0, 0.3, FRAC_PI_4, 1.0, 2.5, -2.0] {
        let (c, s) = (turn.det_cos(), turn.det_sin());
        let at = |k: usize| {
            let (x, y) = square[k % 4];
            Vec3::new(x * c - y * s + 123.4, x * s + y * c - 56.7, 8.9)
        };
        let centres: Vec<Vec3> = (0..4)
            .map(|k| {
                let (p, next, prev) = (at(k), at(k + 1), at(k + 3));
                let a = (next - p).unitized().unwrap();
                let b = (prev - p).unitized().unwrap();
                let (la, lb) = (p.distance(next), p.distance(prev));
                let (walls, lengths) = if k % 2 == 0 { ([a, b], [la, lb]) } else { ([b, a], [lb, la]) };
                let top = p + Vec3::Z * 5.0;
                let edge = if k < 2 { Edge { start: p, end: top } } else { Edge { start: top, end: p } };
                let o = opts(Style::TBone { side: Side::Longer });
                relief_cylinder(&edge, walls, lengths, [0.0, 0.0], &o).unwrap().unwrap().base - edge.start
            })
            .collect();
        for k in 0..4 {
            let quarter = Vec3::new(-centres[k].y, centres[k].x, centres[k].z);
            assert!(close3(quarter, centres[(k + 1) % 4]), "{turn} {k}");
        }
    }
}

#[test]
fn corners_more_open_than_the_largest_angle_are_skipped() {
    let (a, b) = walls(FRAC_PI_2 + 0.01);
    let square_only = Options { radius: R, style: Style::Normal, max_angle: FRAC_PI_2 };
    assert!(too_open(wedge_relief(a, b, Vec3::Z, 1.0, 1.0, &square_only).unwrap(), FRAC_PI_2 + 0.01));
    // A square corner computed with rounding is still relieved.
    let (a, b) = walls(FRAC_PI_2 + 1e-9);
    assert!(wedge_relief(a, b, Vec3::Z, 1.0, 1.0, &square_only).unwrap().is_ok());
}

#[test]
fn corners_within_a_hundredth_of_a_degree_of_the_largest_angle_are_relieved() {
    let deg = |d: f64| d.to_radians();
    let limit = |max_angle: f64, style: Style| Options { radius: R, style, max_angle };
    let styles = [Style::Normal, Style::Minimal { gap: 0.1 }, Style::TBone { side: Side::Longer }, Style::TBone { side: Side::Shorter }];
    // A wall 0.0028° off square (#35551), and others up to 0.01° past the limit, are relieved
    // as the corner they are, by every style, at 90° and at other limits, a fractional one too.
    for max in [90.0, 120.0, 87.5, 30.0] {
        for past in [0.0, 0.0028, 0.005, 0.0099] {
            let (a, b) = walls(deg(max + past));
            for style in styles {
                let w = wedge_relief(a, b, Vec3::Z, 10.0, 5.0, &limit(deg(max), style)).unwrap();
                let Ok(w) = w else { panic!("{max}° + {past}°, {style:?}: {w:?}") };
                // Placed as with no limit at all: the limit decides only whether.
                assert_eq!(Ok(w), wedge_relief(a, b, Vec3::Z, 10.0, 5.0, &opts(style)).unwrap(), "{max}° + {past}°");
            }
        }
        // Past the hundredth of a degree: skipped, with the angle measured.
        for past in [0.0101, 0.02, 1.0] {
            let (a, b) = walls(deg(max + past));
            for style in styles {
                assert!(too_open(wedge_relief(a, b, Vec3::Z, 10.0, 5.0, &limit(deg(max), style)).unwrap(), deg(max + past)), "{max}° + {past}°");
            }
        }
    }
    // The slack holds for a typed limit as well: a square corner is relieved with 89.995°, and
    // skipped with 89.98°.
    let (a, b) = walls(FRAC_PI_2);
    assert!(wedge_relief(a, b, Vec3::Z, 1.0, 1.0, &limit(deg(89.995), Style::Normal)).unwrap().is_ok());
    assert!(too_open(wedge_relief(a, b, Vec3::Z, 1.0, 1.0, &limit(deg(89.98), Style::Normal)).unwrap(), FRAC_PI_2));
}

#[test]
fn wall_chords_of_square_corner_reliefs() {
    // A square corner, walls along +x and +y, a 3 mm bit (R = 1.5).
    let chord = |c: Vec3, d: Vec3| wall_chord(c, d, R).unwrap();
    let near = |(n, f): (f64, f64), want: (f64, f64)| close(n, want.0, 1e-12) && close(f, want.1, 1e-12);
    // Normal: the centre on the bisector through the corner, a chord r√2 on each wall.
    let normal = (Vec3::X + Vec3::Y) * (R * FRAC_1_SQRT_2);
    assert!(near(chord(normal, Vec3::X), (0.0, R * SQRT_2)));
    assert!(near(chord(normal, Vec3::Y), (0.0, R * SQRT_2)));
    // T-bone on the x wall: a chord 2r on it, and the y wall only touched.
    let tbone = Vec3::X * R;
    assert!(near(chord(tbone, Vec3::X), (0.0, 2.0 * R)));
    assert!(near(chord(tbone, Vec3::Y), (0.0, 0.0)));
    assert!(bites(tbone, Vec3::X, R));
    assert!(!bites(tbone, Vec3::Y, R));
    // A circle off the corner: the stretch starts past it.
    assert!(near(chord(Vec3::new(5.0, 0.9, 0.0), Vec3::X), (3.8, 6.2)));
    // A circle clear of the wall's line, or wholly behind the corner, misses the wall.
    assert_eq!(wall_chord(Vec3::Y * (2.0 * R), Vec3::X, R), None);
    assert_eq!(wall_chord(Vec3::X * (-3.0 * R), Vec3::X, R), None);
    assert_eq!(wall_chord(Vec3::X * f64::NAN, Vec3::X, R), None);
}

#[test]
fn corner_centres_of_a_square_slot_corner() {
    // The slot corner of the Tab and Slot fixture: walls 10.2 mm along +x and 6.2 mm along +y.
    let centre = |a: Vec3, b: Vec3, axis: Vec3, la: f64, lb: f64, style: Style| {
        let o = Options { max_angle: FRAC_PI_2, ..opts(style) };
        corner_centre(a, b, axis, la, lb, &o).unwrap().unwrap()
    };
    let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
    let t = |side| Style::TBone { side };
    let half = R * FRAC_1_SQRT_2;
    assert!(close3(centre(x, y, z, 10.2, 6.2, Style::Normal), Vec3::new(half, half, 0.0)));
    assert!(close3(centre(x, y, z, 10.2, 6.2, t(Side::Longer)), x * R));
    assert!(close3(centre(x, y, z, 10.2, 6.2, t(Side::Shorter)), y * R));
    // Given the other way round, the same walls bite the same.
    assert!(close3(centre(y, x, z, 6.2, 10.2, t(Side::Longer)), x * R));
    // Equal walls: Longer takes the wall from which the void turns counter-clockwise about up,
    // whatever the order of the walls or the way the axis points; Shorter the other.
    for axis in [z, -z] {
        assert!(close3(centre(x, y, axis, 6.2, 6.2, t(Side::Longer)), x * R));
        assert!(close3(centre(y, x, axis, 6.2, 6.2, t(Side::Longer)), x * R));
        assert!(close3(centre(x, y, axis, 6.2, 6.2, t(Side::Shorter)), y * R));
    }
    // The next corner of a counter-clockwise square (walls +y and −x) bites a quarter turn on.
    assert!(close3(centre(y, -x, z, 6.2, 6.2, t(Side::Longer)), y * R));
    // Skips and refusals pass through.
    let o = Options { max_angle: FRAC_PI_2, ..opts(Style::Normal) };
    let (a, b) = walls(FRAC_PI_2 + 0.01);
    assert!(too_open(corner_centre(a, b, z, 1.0, 1.0, &o).unwrap(), FRAC_PI_2 + 0.01));
    let bad = Options { radius: 0.0, ..o };
    assert!(corner_centre(x, y, z, 1.0, 1.0, &bad).is_err());
}

/// A face along an edge for [`edge_corner`] and [`edge_relief`], with no sides.
fn face(outward: Vec3, left: bool) -> Wall<'static> {
    Wall { outward, left, sides: &[] }
}

/// An end of an edge with no other face.
const NO_FACES: &[Option<Vec3>] = &[];

/// The edge from `start` to `end`.
fn edge(start: Vec3, end: Vec3) -> Edge {
    Edge { start, end }
}

#[test]
fn hostile_options_and_points_are_refused() {
    let (a, b) = walls(FRAC_PI_2);
    let up = edge(Vec3::ZERO, Vec3::Z);
    let pocket = [face(Vec3::Y, true), face(Vec3::X, false)];
    for radius in [0.0, -1.0, f64::NAN, f64::INFINITY, 2e6] {
        let o = Options { radius, style: Style::Normal, max_angle: PI };
        assert!(wedge_relief(a, b, Vec3::Z, 1.0, 1.0, &o).is_err(), "{radius}");
        assert!(edge_relief(&up, &pocket, [NO_FACES, NO_FACES], &o).is_err());
    }
    for gap in [-0.1, f64::NAN, f64::INFINITY] {
        assert!(opts(Style::Minimal { gap }).checked().is_err());
    }
    for max_angle in [0.0, -1.0, 4.0, f64::NAN] {
        assert!(Options { radius: 1.0, style: Style::Normal, max_angle }.checked().is_err());
    }
    assert!(wedge_relief(Vec3::new(f64::NAN, 0.0, 0.0), b, Vec3::Z, 1.0, 1.0, &opts(Style::Normal)).is_err());
    assert!(wedge_relief(a, b, Vec3::Z, f64::NAN, 1.0, &opts(Style::Normal)).is_err());
    assert!(edge_corner(&edge(Vec3::ZERO, Vec3::ZERO), &[face(Vec3::X, true), face(Vec3::X, true)]).is_err());
    assert!(edge_corner(&up, &[face(Vec3::ZERO, true), face(Vec3::ZERO, true)]).is_err());
    assert!(edge_corner(&edge(Vec3::ZERO, Vec3::new(0.0, 0.0, f64::NAN)), &[face(Vec3::X, true), face(Vec3::X, true)]).is_err());
    let w = [Vec3::X, Vec3::Y];
    assert!(relief_cylinder(&up, w, [1.0; 2], [-1.0, 0.0], &opts(Style::Normal)).is_err());
    assert!(relief_cylinder(&edge(Vec3::ZERO, Vec3::ZERO), w, [1.0; 2], [0.0; 2], &opts(Style::Normal)).is_err());
    assert!(end_slope(Vec3::ZERO, Vec3::ZERO, Vec3::Z).is_err());
    assert!(end_slope(Vec3::ZERO, Vec3::Z, Vec3::ZERO).is_err());
    assert!(up.lean(Vec3::ZERO).is_err());
    assert!(up.lean(Vec3::new(f64::NAN, 0.0, 1.0)).is_err());
    assert!(edge(Vec3::Z, Vec3::Z).lean(Vec3::Z).is_err());
    let in_line = Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [2.0, 0.0, 0.0] };
    assert_eq!(outward(&in_line, true), None);
    let sides = [edge(Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0))];
    assert!(wall_length(&sides).is_err());
}

#[test]
fn a_pocket_wall_edge_is_concave_and_a_box_edge_convex() {
    // A pocket's corner on the z axis, running up (t = +z): wall y = 0 (normal +y into the
    // pocket) runs along +x, wall x = 0 (normal +x) along +y. A face is on the edge's left when
    // n × t points into it.
    let up = edge(Vec3::ZERO, Vec3::new(0.0, 0.0, 6.0));
    // n × t for the wall y = 0: (0,1,0) × (0,0,1) = (1,0,0): into that face, so it is on the left.
    let wy = face(Vec3::Y, true);
    // (1,0,0) × (0,0,1) = (0,-1,0): away from the wall x = 0, which lies along +y: on the right.
    let wx = face(Vec3::X, false);
    match edge_corner(&up, &[wy, wx]).unwrap() {
        EdgeCorner::Concave { walls } => {
            assert!(close3(walls[0], Vec3::X) && close3(walls[1], Vec3::Y));
            assert!(close(walls[0].cross(walls[1]).length().det_atan2(walls[0].dot(walls[1])), FRAC_PI_2, 1e-15));
        }
        c => panic!("{c:?}"),
    }
    // A box's edge on the z axis, the box in x < 0, y < 0: face y = 0 (normal +y) lies along -x
    // (on the right of +z seen from +y), face x = 0 (normal +x) along -y (on the left).
    let by = face(Vec3::Y, false);
    let bx = face(Vec3::X, true);
    assert_eq!(edge_corner(&up, &[by, bx]).unwrap(), EdgeCorner::Convex);
    // Two faces in one plane: smooth.
    let flat_a = face(Vec3::Y, true);
    let flat_b = face(Vec3::Y, false);
    assert_eq!(edge_corner(&up, &[flat_a, flat_b]).unwrap(), EdgeCorner::Smooth);
}

#[test]
fn a_relief_cylinder_runs_the_edge_and_its_extensions() {
    let walls = [Vec3::X, Vec3::Y];
    let c = relief_cylinder(&edge(Vec3::new(2.0, 3.0, 4.0), Vec3::new(2.0, 3.0, 10.0)), walls, [5.0, 5.0], [0.0, 1.5], &opts(Style::Normal))
        .unwrap()
        .unwrap();
    let d = R * FRAC_1_SQRT_2;
    assert!(close3(c.base, Vec3::new(2.0 + d, 3.0 + d, 4.0)));
    assert!(close3(c.axis, Vec3::Z));
    assert_eq!((c.radius, c.height), (R, 7.5));
    // Extended below the start too, and running the other way.
    let c = relief_cylinder(&edge(Vec3::new(0.0, 0.0, 6.0), Vec3::ZERO), walls, [5.0, 5.0], [2.0, 0.0], &opts(Style::Normal)).unwrap().unwrap();
    assert!(close3(c.base, Vec3::new(d, d, 8.0)));
    assert!(close3(c.axis, -Vec3::Z));
    assert_eq!(c.height, 8.0);
    // Skipped like a wedge.
    let open = Options { radius: R, style: Style::Normal, max_angle: 1.0 };
    assert!(too_open(relief_cylinder(&edge(Vec3::ZERO, Vec3::Z), walls, [1.0; 2], [0.0; 2], &open).unwrap(), FRAC_PI_2));
}

#[test]
fn a_relief_clears_a_sloped_open_end() {
    // A square corner up the z axis, walls +x and +y, under a top face that falls back over the
    // relief (outward normal (-1, -1, 1)): 54.7° from square, tan β = √2. The relief's section
    // reaches 2 r from the edge line; every point of its cap lies on the open side of the top.
    let (floor, top) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 6.0));
    let n = Vec3::new(-1.0, -1.0, 1.0);
    let faces = [Some(n)];
    let e = extension(floor, top, &faces, R, 2.0 * R).unwrap();
    assert!(close(e, R + 2.0 * R * 2.0_f64.sqrt(), 1e-12));
    let c = relief_cylinder(&edge(floor, top), [Vec3::X, Vec3::Y], [1.0; 2], [0.0, e], &opts(Style::Normal)).unwrap().unwrap();
    let cap = c.base + c.axis * c.height;
    for k in 0..64 {
        let phi = f64::from(k) * PI / 32.0;
        let p = cap + Vec3::new(phi.det_cos(), phi.det_sin(), 0.0) * R;
        assert!((p - top).dot(n) >= 0.0, "{phi}");
    }
    // No face at the end: blind. A square top: the radius.
    assert!(close(extension(floor, top, &faces[..0], R, 2.0 * R).unwrap(), 0.0, 0.0));
    assert!(close(extension(floor, top, &[Some(Vec3::Z)], R, 2.0 * R).unwrap(), R, 1e-12));
}

#[test]
fn an_open_end_nearly_along_the_edge_skips_the_corner() {
    // The pocket corner edge of `an_edge_relief_reads_its_walls_and_ends`, its top face falling
    // back over the relief with tan β = 1 / rise: the relief runs R + 2R·tan β past it.
    let up = edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 0.0, 10.0));
    let along_x = [edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(20.0, 0.0, 4.0))];
    let along_y = [edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 14.0, 4.0))];
    let walls = [Wall { outward: Vec3::Y, left: true, sides: &along_x }, Wall { outward: Vec3::X, left: false, sides: &along_y }];
    let floor: &[Option<Vec3>] = &[Some(Vec3::Z)];
    let lean = Vec3::new(-FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0);
    let o = opts(Style::Normal);
    // tan β = 10⁵: 3·10⁵ mm past the end, within the largest size: a relief that long.
    let top: &[Option<Vec3>] = &[Some(lean + Vec3::Z * 1e-5)];
    let EdgeRelief::Relief(c) = edge_relief(&up, &walls, [floor, top], &o).unwrap() else {
        panic!("tan β = 1e5: no relief");
    };
    assert!(close(c.height, 6.0 + R + 2.0 * R * 1e5, 1e-6), "{c:?}");
    // tan β = 10⁷: 3·10⁷ mm, past the largest size: that corner is skipped, never refused.
    let top: &[Option<Vec3>] = &[Some(lean + Vec3::Z * 1e-7)];
    assert_eq!(edge_relief(&up, &walls, [floor, top], &o).unwrap(), EdgeRelief::Skipped(Skip::TooLong));
}

#[test]
fn ends_axes_and_planes() {
    // A floor facing up at the bottom of an edge running up: blind; the top face: open.
    let (top, floor) = (Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 4.0));
    assert!(end_slope(top, floor, Vec3::Z).unwrap().is_none());
    assert!(close(end_slope(floor, top, Vec3::Z).unwrap().unwrap(), 0.0, 1e-12));
    assert!(close(end_slope(top, Vec3::Z, Vec3::new(0.0, 0.3, -1.0)).unwrap().unwrap(), 0.3, 1e-12));
    assert!(end_slope(floor, top, Vec3::X).unwrap().is_none());
    // An edge along the axis either way leans 0 from it; one off by 0.01 leans that much.
    assert!(edge(Vec3::ZERO, Vec3::new(0.0, 0.0, -2.0)).lean(Vec3::new(0.0, 0.0, 5.0)).unwrap() <= 1e-9);
    assert!(edge(Vec3::ZERO, Vec3::new(0.0, 0.01, 1.0)).lean(Vec3::Z).unwrap() > 1e-3);
    assert!(edge(Vec3::ZERO, Vec3::new(0.0, 0.0001, 1.0)).lean(Vec3::Z).unwrap() <= 1e-3);
    let plane = Surface::Plane { origin: [0.0; 3], u_axis: [2.0, 0.0, 0.0], v_axis: [0.0, 3.0, 0.0] };
    assert!(close3(outward(&plane, true).unwrap(), Vec3::Z));
    // Used against its natural normal by the shell: the other way.
    assert!(close3(outward(&plane, false).unwrap(), -Vec3::Z));
    let through = Surface::PlaneThrough { origin: [1.0, 1.0, 1.0], u_point: [1.0, 2.0, 1.0], v_point: [2.0, 1.0, 1.0] };
    assert!(close3(outward(&through, true).unwrap(), -Vec3::Z));
    assert_eq!(edge(Vec3::ZERO, Vec3::new(2.0, 4.0, 6.0)).middle(), Vec3::new(1.0, 2.0, 3.0));
    // A wall is as long as its longest side.
    let sides = [edge(Vec3::ZERO, Vec3::new(3.0, 4.0, 0.0)), edge(Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0))];
    assert_eq!(wall_length(&sides).unwrap(), 5.0);
    assert_eq!(wall_length(&[]).unwrap(), 0.0);
}

#[test]
fn an_edge_relief_reads_its_walls_and_ends() {
    // A pocket's corner edge from its floor (z = 4) up to the plate's top (z = 10), walls y = 0
    // (20 long along x) and x = 0 (14 long along y), as `a_pocket_wall_edge_is_concave_...`.
    let up = edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 0.0, 10.0));
    let along_x = [edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(20.0, 0.0, 4.0))];
    let along_y = [edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 14.0, 4.0))];
    let walls = [Wall { outward: Vec3::Y, left: true, sides: &along_x }, Wall { outward: Vec3::X, left: false, sides: &along_y }];
    // The floor faces up, back along the edge: blind; the top faces up, on past it: open.
    let floor: &[Option<Vec3>] = &[Some(Vec3::Z)];
    let top: &[Option<Vec3>] = &[Some(Vec3::Z)];
    let relief = |style, ends: [&[Option<Vec3>]; 2]| match edge_relief(&up, &walls, ends, &opts(style)).unwrap() {
        EdgeRelief::Relief(c) => c,
        r => panic!("{r:?}"),
    };
    let c = relief(Style::Normal, [floor, top]);
    let d = R * FRAC_1_SQRT_2;
    assert!(close3(c.base, Vec3::new(d, d, 4.0)));
    assert_eq!(c.height, 6.0 + R);
    // An end with a face that is not planar, or with no other face, is blind.
    let curved: &[Option<Vec3>] = &[Some(Vec3::Z), None];
    assert_eq!(relief(Style::Normal, [floor, curved]).height, 6.0);
    assert_eq!(relief(Style::Normal, [floor, NO_FACES]).height, 6.0);
    // A T-bone bites the longer wall (along x), or the shorter one.
    let long = relief(Style::TBone { side: Side::Longer }, [floor, top]);
    assert!(close3(long.base, Vec3::new(R, 0.0, 4.0)));
    let short = relief(Style::TBone { side: Side::Shorter }, [floor, top]);
    assert!(close3(short.base, Vec3::new(0.0, R, 4.0)));
    // The same edge on a box's outside, and between two faces of one plane.
    let outside = [face(Vec3::Y, false), face(Vec3::X, true)];
    assert_eq!(edge_relief(&up, &outside, [floor, top], &opts(Style::Normal)).unwrap(), EdgeRelief::Skipped(Skip::Convex));
    let flat = [face(Vec3::Y, true), face(Vec3::Y, false)];
    assert_eq!(edge_relief(&up, &flat, [floor, top], &opts(Style::Normal)).unwrap(), EdgeRelief::Smooth);
    // A wall 0.0028° off square, from its exact face normal (as #35551 measured it: outward
    // (0.99999999877, 4.95e-5, 0)), is relieved with the largest angle 90°, on the corner's
    // bisector; 0.02° off, it is skipped with the angle it measures.
    let square = Options { radius: R, style: Style::Normal, max_angle: FRAC_PI_2 };
    for (lean, relieved) in [(4.95e-5_f64, true), (0.02_f64.to_radians(), false)] {
        let (s, c) = (lean.det_sin(), lean.det_cos());
        let tilted = [edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(-14.0 * s, 14.0 * c, 4.0))];
        let walls = [Wall { outward: Vec3::Y, left: true, sides: &along_x }, Wall { outward: Vec3::new(c, s, 0.0), left: false, sides: &tilted }];
        match edge_relief(&up, &walls, [floor, top], &square).unwrap() {
            EdgeRelief::Relief(cyl) if relieved => {
                let bisector = (Vec3::X + Vec3::new(-s, c, 0.0)).unitized().unwrap();
                assert!(close3(cyl.base, Vec3::new(0.0, 0.0, 4.0) + bisector * R), "{cyl:?}");
            }
            EdgeRelief::Skipped(skip) if !relieved => assert!(too_open(Err::<(), _>(skip), FRAC_PI_2 + lean), "{skip:?}"),
            r => panic!("lean {lean}: {r:?}"),
        }
    }
    // A corner more open than the largest angle.
    let narrow = Options { radius: R, style: Style::Normal, max_angle: 1.0 };
    let EdgeRelief::Skipped(skip) = edge_relief(&up, &walls, [floor, top], &narrow).unwrap() else {
        panic!("relieved a corner more open than 1 rad")
    };
    assert!(too_open(Err::<(), _>(skip), FRAC_PI_2));
}

#[test]
fn a_relief_stops_short_of_a_tilted_blind_floor() {
    // The pocket corner edge of `an_edge_relief_reads_its_walls_and_ends`, up from its floor at
    // z = 4 to the open top at z = 10; a normal relief's centre sits (R/√2, R/√2) off the edge.
    let up = edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 0.0, 10.0));
    let along_x = [edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(20.0, 0.0, 4.0))];
    let along_y = [edge(Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 14.0, 4.0))];
    let walls = [Wall { outward: Vec3::Y, left: true, sides: &along_x }, Wall { outward: Vec3::X, left: false, sides: &along_y }];
    let top: &[Option<Vec3>] = &[Some(Vec3::Z)];
    let here = Vec3::new(0.0, 0.0, 4.0);
    let o = opts(Style::Normal);
    // A floor tilted β, rising under the relief (its normal leans away from the corner's void):
    // the relief stops 2R·tan β (reach · tan β) short of the floor, its end disc on or above it.
    for beta in [0.1_f64, 0.4, 0.9] {
        let lean = Vec3::new(-FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0);
        let n = Vec3::Z * beta.det_cos() + lean * beta.det_sin();
        let floor: &[Option<Vec3>] = &[Some(n)];
        let EdgeRelief::Relief(c) = edge_relief(&up, &walls, [floor, top], &o).unwrap() else {
            panic!("tilted floor β = {beta}: no relief");
        };
        let back = 2.0 * R * beta.det_tan();
        assert!((c.base.z - (4.0 + back)).abs() < 1e-9, "β = {beta}: {c:?}");
        assert!((c.height - (6.0 + R - back)).abs() < 1e-9, "β = {beta}: {c:?}");
        for k in 0..64 {
            let a = f64::from(k) * PI / 32.0;
            let p = c.base + Vec3::new(a.det_cos(), a.det_sin(), 0.0) * R;
            assert!(n.dot(p - here) >= -1e-9, "β = {beta}: {p:?} under the floor");
        }
        // Tilted the other way the floor falls away under the relief: nothing to stop short of.
        let n = Vec3::Z * beta.det_cos() - lean * beta.det_sin();
        let floor: &[Option<Vec3>] = &[Some(n)];
        let EdgeRelief::Relief(c) = edge_relief(&up, &walls, [floor, top], &o).unwrap() else {
            panic!("falling floor β = {beta}: no relief");
        };
        assert!((c.base.z - 4.0).abs() < 1e-9, "β = {beta}: {c:?}");
        assert!((c.height - (6.0 + R)).abs() < 1e-9, "β = {beta}: {c:?}");
    }
    // A square floor gives no pull-back, exactly.
    let square: &[Option<Vec3>] = &[Some(Vec3::Z)];
    let EdgeRelief::Relief(c) = edge_relief(&up, &walls, [square, top], &o).unwrap() else {
        panic!("square floor: no relief");
    };
    assert_eq!(c.base.z, 4.0);
    assert_eq!(c.height, 6.0 + R);
    // A floor so steep that the relief would stop short by more than the edge's length: skipped,
    // never cut under it.
    let lean = Vec3::new(-FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0);
    let steep_n = (Vec3::Z * 0.05 + lean).unitized().unwrap();
    let steep: &[Option<Vec3>] = &[Some(steep_n)];
    assert_eq!(edge_relief(&up, &walls, [steep, top], &o).unwrap(), EdgeRelief::Skipped(Skip::Overhang));
    // A floor that leaves `left` of the relief's 6 + R: 2R·tan β = 6 + R − left. 10⁻³ mm
    // left is cut; 10⁻⁷ mm, within the zone tolerance, is a sliver: skipped as an overhang.
    let leaving = |left: f64| {
        let n = Vec3::Z + lean * ((6.0 + R - left) / (2.0 * R));
        let floor: &[Option<Vec3>] = &[Some(n)];
        edge_relief(&up, &walls, [floor, top], &o).unwrap()
    };
    let EdgeRelief::Relief(c) = leaving(1e-3) else {
        panic!("1e-3 left: no relief");
    };
    assert!(close(c.height, 1e-3, 1e-9), "{c:?}");
    assert_eq!(leaving(1e-7), EdgeRelief::Skipped(Skip::Overhang));
    // A face along the edge at its end (a wall split there, say) does not stop the relief short.
    let split: &[Option<Vec3>] = &[Some(Vec3::Z), Some(Vec3::Y), Some(lean)];
    let EdgeRelief::Relief(c) = edge_relief(&up, &walls, [split, top], &o).unwrap() else {
        panic!("split wall: no relief");
    };
    assert_eq!(c.base.z, 4.0);
    assert_eq!(c.height, 6.0 + R);
}

/// Review of PR 24576: the chord comes from the centre's distance from the wall's line, so a
/// centre far from the corner keeps it (h² − (|c|² − r²) loses it to cancellation), a circle
/// tangent within rounding touches the wall, and one wholly behind the corner still misses it.
#[test]
fn a_far_circle_keeps_its_chord_and_a_tangent_one_touches() {
    let far = 134_217_728.0; // 2^27
    assert_eq!(wall_chord(Vec3::X * far, Vec3::X, 1.0), Some((far - 1.0, far + 1.0)));
    let touch = wall_chord(Vec3::new(4.0, 1.0 + f64::EPSILON, 0.0), Vec3::X, 1.0);
    assert_eq!(touch, Some((4.0, 4.0)));
    assert_eq!(wall_chord(Vec3::new(4.0, 1.0 + 1e-9, 0.0), Vec3::X, 1.0), None);
    assert_eq!(wall_chord(Vec3::X * -far, Vec3::X, 1.0), None);
}
