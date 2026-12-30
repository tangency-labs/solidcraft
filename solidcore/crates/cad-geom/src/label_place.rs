//! The plain 2D maths of placing a label (a dimension's value) among other drawn things: whether
//! two segments meet, whether a segment runs into a box, how long a polyline is, whether two
//! labels stand in a row, and a point given in a frame of an origin and a direction. Applications
//! choose where a label goes (their candidates and costs); these are the measurements those
//! choices are made from, on plain numbers in any 2D space (screen points or sketch units).

use cad_values::Vec2;

use crate::vec_geom::Vec2Geom as _;

/// How far `r` lies to the left of the line from `p` through `q` (twice the signed area of the
/// triangle `p`, `q`, `r`): positive on the left, negative on the right, zero on the line.
fn side(p: Vec2, q: Vec2, r: Vec2) -> f64 {
    (q - p).cross(r - p)
}

/// Whether `r` lies within the box spanned by `p` and `q` (bounds included).
fn within(p: Vec2, q: Vec2, r: Vec2) -> bool {
    r.x >= p.x.min(q.x) && r.x <= p.x.max(q.x) && r.y >= p.y.min(q.y) && r.y <= p.y.max(q.y)
}

/// Whether the segments `a`–`b` and `c`–`d` cross or touch: each segment's ends on opposite sides
/// of the other's line, or an end lying on the other segment.
#[must_use]
pub fn segments_meet(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    (d1 == 0.0 && within(c, d, a))
        || (d2 == 0.0 && within(c, d, b))
        || (d3 == 0.0 && within(a, b, c))
        || (d4 == 0.0 && within(a, b, d))
}

/// Whether the segment `a`–`b` runs into the box from `min` to `max` (an end inside it, bounds
/// included, or the segment meeting one of its sides): [`segment_meets_box_xy`] on the
/// coordinates.
#[must_use]
pub fn segment_meets_box(a: Vec2, b: Vec2, min: Vec2, max: Vec2) -> bool {
    segment_meets_box_xy([a.x, a.y], [b.x, b.y], [min.x, min.y], [max.x, max.y])
}

/// Whether the segment `a`–`b` meets the closed box `lo`–`hi` (Liang–Barsky clipping: the
/// segment's parameter range inside each slab, narrowed until it is empty or the box is
/// reached). The one implementation of this test, shared with the mesher's cut grid
/// (`solidcore-tess`), which works on coordinate pairs.
#[must_use]
pub fn segment_meets_box_xy(a: [f64; 2], b: [f64; 2], lo: [f64; 2], hi: [f64; 2]) -> bool {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (((ad, bd), lod), hid) in a.into_iter().zip(b).zip(lo).zip(hi) {
        let delta = bd - ad;
        for (p, q) in [(-delta, ad - lod), (delta, hid - ad)] {
            if p == 0.0 {
                if q < 0.0 {
                    return false;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    t0 = t0.max(r);
                } else {
                    t1 = t1.min(r);
                }
                if t0 > t1 {
                    return false;
                }
            }
        }
    }
    true
}

/// The length of the polyline through `points` (0 for fewer than two).
#[must_use]
pub fn polyline_length(points: &[Vec2]) -> f64 {
    points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(p, q)| (*q - *p).length())
        .sum()
}

/// Whether the labels centred at `a` and `b` stand in a row or a column: their centres within
/// `tol` of each other across or along.
#[must_use]
pub fn in_row(a: Vec2, b: Vec2, tol: f64) -> bool {
    (a.y - b.y).abs() < tol || (a.x - b.x).abs() < tol
}

/// How far `p1` lies from `p0` along the unit direction `dir` (unsigned).
#[must_use]
pub fn span_along(p0: Vec2, p1: Vec2, dir: Vec2) -> f64 {
    (p1 - p0).dot(dir).abs()
}

/// The point at `local` in the frame whose origin is `origin` and whose first axis is the unit
/// direction `dir` (the second is `dir` turned a quarter counter-clockwise).
#[must_use]
pub fn from_frame(origin: Vec2, dir: Vec2, local: Vec2) -> Vec2 {
    origin + dir * local.x + dir.perp() * local.y
}

/// The point `local` in the frame at `origin` turned `angle` radians anticlockwise: local x runs
/// along the baseline and local y across it.
#[must_use]
pub fn turned_point(origin: Vec2, angle: f64, local: Vec2) -> Vec2 {
    let (sin, cos) = crate::det::sin_cos(angle);
    from_frame(origin, Vec2::new(cos, sin), local)
}

/// [`turned_point`] for a local point measured in a box whose own origin is `reference`: the
/// offset from the box's origin is placed in the turned frame at `origin`.
#[must_use]
pub fn turned_point_about(origin: Vec2, angle: f64, reference: Vec2, local: Vec2) -> Vec2 {
    turned_point(origin, angle, local - reference)
}

/// The first baseline of a label whose capital-height centre is `centre`, on a baseline turned
/// `angle` radians anticlockwise: half a capital height back along the label's up direction.
#[must_use]
pub fn label_baseline(centre: Vec2, angle: f64, cap_height: f64) -> Vec2 {
    turned_point(centre, angle, Vec2::new(0.0, -cap_height / 2.0))
}

/// The y coordinate of the first baseline of `lines` lines centred top to bottom on `centre_y`,
/// each `cap` high and `pitch` apart: the block's middle is `centre_y`.
#[must_use]
pub fn middle_baseline_y(centre_y: f64, lines: usize, cap: f64, pitch: f64) -> f64 {
    let last = lines.saturating_sub(1) as f64 * pitch;
    centre_y + (cap + last) / 2.0 - cap
}

/// Whether `spot` (from an angle's vertex) lies in the middle of the angle that opens at
/// direction `start` and turns counter-clockwise by `sweep` (radians): between a tenth and nine
/// tenths of it, so a value put there reads as that angle's, not as a neighbour's or the reflex
/// one's. No for a spot at the vertex or not finite.
#[must_use]
pub fn in_sector_middle(start: Vec2, sweep: f64, spot: Vec2) -> bool {
    let off = (spot.angle() - start.angle()).rem_euclid(core::f64::consts::TAU);
    spot.len() > 1e-12 && spot.is_finite() && off >= 0.1 * sweep && off <= 0.9 * sweep
}

/// The two sides of an arrowhead whose tip is `tip` and whose shaft runs back to `back`: each
/// from the tip to a point `length` back along the shaft and `half_width` to one side, so a value
/// placed later keeps clear of the head too. Both collapse onto the tip when `back` is the tip.
#[must_use]
pub fn arrowhead_sides(tip: Vec2, back: Vec2, length: f64, half_width: f64) -> [[Vec2; 2]; 2] {
    let along = (back - tip).normalized().unwrap_or(Vec2::ZERO);
    let (shaft, across) = (along * length, along.perp() * half_width);
    [[tip, tip + shaft + across], [tip, tip + shaft - across]]
}

/// Whether `spot`, taken from a circle's centre, lies strictly inside the circle of `radius`:
/// a value inside an arc length's arc is in its fallback tier.
#[must_use]
pub fn within_radius(spot: Vec2, radius: f64) -> bool {
    spot.dot(spot) < radius * radius
}

/// Whether `a` and `b`, in a linear dimension's frame (its line along x through the origin),
/// lie on the same side of the line: a point on the line counts as above it.
#[must_use]
pub fn same_side_of_line(a: Vec2, b: Vec2) -> bool {
    (a.y < 0.0) == (b.y < 0.0)
}

/// Whether `at` lies on `end`'s side of `centre`: ahead of the line through `centre` square to
/// the direction from `centre` to `end` (as a half-axis's value sits by the end it measures to).
#[must_use]
pub fn on_end_side(centre: Vec2, end: Vec2, at: Vec2) -> bool {
    (at - centre).dot(end - centre) > 0.0
}

/// The point `distance` from a centre or vertex in the direction `angle` (radians,
/// counter-clockwise from +x), relative to it: where a value is tried round a circle or in an
/// angle.
#[must_use]
pub fn polar(angle: f64, distance: f64) -> Vec2 {
    Vec2::from_angle(angle) * distance
}

/// The direction of `v` in radians, counter-clockwise from +x: the angle a value's spot is
/// turned from, as [`polar`] takes it.
#[must_use]
pub fn direction(v: Vec2) -> f64 {
    v.angle()
}

/// The letter height at which a text, broken into rows as wide as `room` (width, height), fills it:
/// `long` is the text's length on one row and `pitch` the distance between rows, both for letters 1
/// high. With letters `c` high there are `long * c / width` rows, the first's own height with them,
/// so `pitch * long * c² / width = height + pitch * c`; the positive root.
#[must_use]
pub fn filling_height(long: f64, pitch: f64, room: Vec2) -> f64 {
    let wide = room.x * pitch;
    (wide + (wide * wide + 4.0 * pitch * long * room.x * room.y).sqrt()) / (2.0 * pitch * long)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A spot 2 along +x, 3 along +y and 1 at 45 degrees; a direction read back by [`direction`]
    /// gives the same spot through [`polar`] (#29994: the Dimension tool's candidate spots).
    #[test]
    fn polar_spots_and_directions_agree() {
        let close = |a: Vec2, b: Vec2| (a.x - b.x).abs() < 1e-12 && (a.y - b.y).abs() < 1e-12;
        assert!(close(polar(0.0, 2.0), Vec2::new(2.0, 0.0)));
        assert!(close(
            polar(core::f64::consts::FRAC_PI_2, 3.0),
            Vec2::new(0.0, 3.0)
        ));
        let h = core::f64::consts::FRAC_1_SQRT_2;
        assert!(close(
            polar(core::f64::consts::FRAC_PI_4, 1.0),
            Vec2::new(h, h)
        ));
        for d in [
            Vec2::new(1.0, 2.0),
            Vec2::new(-3.0, 0.5),
            Vec2::new(0.0, -1.0),
        ] {
            let length = (d.x * d.x + d.y * d.y).sqrt();
            assert!(close(polar(direction(d), length), d), "{d:?}");
        }
    }

    #[test]
    fn turned_points_and_label_baselines_keep_their_local_axes() {
        let close = |a: Vec2, b: Vec2| (a.x - b.x).abs() < 1e-12 && (a.y - b.y).abs() < 1e-12;
        // A quarter turn anticlockwise maps local x to +y and local y to -x.
        let quarter = core::f64::consts::FRAC_PI_2;
        assert!(close(
            turned_point(v(10.0, 20.0), quarter, v(3.0, -2.0)),
            v(12.0, 23.0)
        ));
        // Half a turn maps both local axes to their opposites.
        assert!(close(
            turned_point(v(10.0, 20.0), core::f64::consts::PI, v(3.0, -2.0)),
            v(7.0, 22.0)
        ));
        assert!(close(
            turned_point_about(v(10.0, 20.0), quarter, v(5.0, 1.0), v(8.0, -3.0)),
            v(14.0, 23.0)
        ));
        // A caption whose capital centre is at (17.75, 250) rises to the left: its baseline is
        // half a 2.5 mm capital height to its right, while the line stays at its middle.
        let (centre, angle, cap) = (v(17.75, 250.0), quarter, 2.5);
        assert!(close(label_baseline(centre, angle, cap), v(19.0, 250.0)));
        assert!(close(turned_point(centre, angle, Vec2::ZERO), centre));
    }

    #[test]
    fn a_middle_baseline_centres_the_whole_lines_block_on_the_box_middle() {
        // One 2.5 mm line: its baseline sits half a cap below the middle.
        assert!((middle_baseline_y(100.0, 1, 2.5, 4.0) - 98.75).abs() < 1e-12);
        // Three lines, cap 2.5 and pitch 4: the first line's top and the last line's baseline
        // sit symmetrically round the box middle.
        let first = middle_baseline_y(100.0, 3, 2.5, 4.0);
        let last = first - 2.0 * 4.0;
        assert!((first - 102.75).abs() < 1e-12);
        assert!((last - 94.75).abs() < 1e-12);
        assert!(((first + 2.5) + last - 200.0).abs() < 1e-12);
        // No lines keeps the first line's baseline, as the placement rule always did.
        assert_eq!(middle_baseline_y(100.0, 0, 2.5, 4.0), 98.75);
    }

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// The middle of a 90 degree angle from +x is its own; a spot near either side, outside it,
    /// at the vertex or not finite is not (#29994).
    #[test]
    fn a_spot_is_in_the_sector_middle_only_well_inside_the_angle() {
        let quarter = core::f64::consts::FRAC_PI_2;
        assert!(in_sector_middle(v(1.0, 0.0), quarter, v(1.0, 1.0)));
        assert!(
            !in_sector_middle(v(1.0, 0.0), quarter, v(1.0, 0.05)),
            "by the start side"
        );
        assert!(
            !in_sector_middle(v(1.0, 0.0), quarter, v(0.05, 1.0)),
            "by the end side"
        );
        assert!(
            !in_sector_middle(v(1.0, 0.0), quarter, v(-1.0, -1.0)),
            "the reflex angle"
        );
        assert!(
            !in_sector_middle(v(1.0, 0.0), quarter, v(0.0, 0.0)),
            "the vertex"
        );
        assert!(
            !in_sector_middle(v(1.0, 0.0), quarter, v(f64::NAN, 1.0)),
            "not finite"
        );
        // an angle starting past the x axis, its middle across it
        assert!(in_sector_middle(v(1.0, -1.0), quarter, v(1.0, 0.0)));
    }

    /// A point ahead of the centre toward the end is on the end's side; one behind or square
    /// to it is not (#29994).
    #[test]
    fn a_point_is_on_the_end_side_only_ahead_of_the_centre() {
        let (centre, end) = (v(2.0, 1.0), v(6.0, 1.0));
        assert!(on_end_side(centre, end, v(3.0, 5.0)));
        assert!(!on_end_side(centre, end, v(1.0, -5.0)));
        assert!(!on_end_side(centre, end, v(2.0, 9.0)), "square to it");
    }

    /// An arrowhead pointing left from a shaft along +x has its sides 9 back along the shaft
    /// and 3 to either side; a shaft of no length leaves both on the tip.
    #[test]
    fn an_arrowheads_sides_run_back_along_the_shaft_and_out_to_each_side() {
        let [a, b] = arrowhead_sides(v(1.0, 2.0), v(21.0, 2.0), 9.0, 3.0);
        assert_eq!((a[0], b[0]), (v(1.0, 2.0), v(1.0, 2.0)));
        let mut ends = [a[1], b[1]].map(|p| (p.x, p.y));
        ends.sort_by(|p, q| p.1.total_cmp(&q.1));
        assert_eq!(ends, [(10.0, -1.0), (10.0, 5.0)]);
        assert_eq!(
            arrowhead_sides(v(1.0, 2.0), v(1.0, 2.0), 9.0, 3.0),
            [[v(1.0, 2.0); 2]; 2]
        );
    }

    /// Crossing segments meet; parallel and apart ones do not; an end on the other segment and a
    /// shared end count as meeting, as a label touching a line is not clear of it.
    #[test]
    fn segments_meet_when_they_cross_or_touch() {
        assert!(segments_meet(
            v(0.0, 0.0),
            v(10.0, 10.0),
            v(0.0, 10.0),
            v(10.0, 0.0)
        ));
        assert!(!segments_meet(
            v(0.0, 0.0),
            v(10.0, 0.0),
            v(0.0, 1.0),
            v(10.0, 1.0)
        ));
        assert!(
            !segments_meet(v(0.0, 0.0), v(4.0, 0.0), v(5.0, -1.0), v(5.0, 1.0)),
            "short of the other"
        );
        assert!(
            segments_meet(v(0.0, 0.0), v(5.0, 0.0), v(5.0, -1.0), v(5.0, 1.0)),
            "an end on the other"
        );
        assert!(
            segments_meet(v(0.0, 0.0), v(5.0, 5.0), v(5.0, 5.0), v(9.0, 0.0)),
            "a shared end"
        );
        assert!(
            !segments_meet(v(0.0, 0.0), v(2.0, 0.0), v(3.0, 0.0), v(5.0, 0.0)),
            "in line, apart"
        );
    }

    /// A segment through a box, one ending inside it and one past it.
    #[test]
    fn a_segment_meets_a_box_it_runs_into() {
        let (min, max) = (v(0.0, 0.0), v(10.0, 5.0));
        assert!(
            segment_meets_box(v(-5.0, 2.0), v(15.0, 2.0), min, max),
            "through it"
        );
        assert!(
            segment_meets_box(v(5.0, 2.0), v(5.0, 20.0), min, max),
            "from inside"
        );
        assert!(
            !segment_meets_box(v(-5.0, 6.0), v(15.0, 6.0), min, max),
            "above it"
        );
        assert!(
            !segment_meets_box(v(11.0, -1.0), v(20.0, 9.0), min, max),
            "beside it"
        );
    }

    /// The arc-length fallback tier and the pointer's side of a linear dimension's line, the
    /// tests Automatic placement makes on its candidates (#29997).
    #[test]
    fn inside_a_radius_and_the_side_of_a_line() {
        assert!(within_radius(v(3.0, 4.0), 5.5));
        assert!(
            !within_radius(v(3.0, 4.0), 5.0),
            "on the circle is not inside"
        );
        assert!(!within_radius(v(-6.0, 0.0), 5.0));
        assert!(same_side_of_line(v(10.0, 2.0), v(-40.0, 25.0)));
        assert!(same_side_of_line(v(10.0, -2.0), v(3.0, -0.5)));
        assert!(!same_side_of_line(v(10.0, 2.0), v(10.0, -2.0)));
        assert!(
            same_side_of_line(v(0.0, 0.0), v(5.0, 1.0)),
            "on the line counts as above"
        );
        assert!(!same_side_of_line(v(0.0, 0.0), v(5.0, -1.0)));
    }

    #[test]
    fn polyline_length_rows_and_frames() {
        assert_eq!(
            polyline_length(&[v(0.0, 0.0), v(3.0, 4.0), v(3.0, 10.0)]),
            11.0
        );
        assert_eq!(polyline_length(&[v(1.0, 1.0)]), 0.0);
        assert!(in_row(v(0.0, 10.0), v(50.0, 11.0), 1.5));
        assert!(in_row(v(10.0, 0.0), v(11.0, 50.0), 1.5));
        assert!(!in_row(v(0.0, 0.0), v(5.0, 5.0), 1.5));
        assert_eq!(span_along(v(0.0, 0.0), v(-30.0, 4.0), v(1.0, 0.0)), 30.0);
        // The frame's second axis is its first turned counter-clockwise: (0, 1) for (1, 0).
        assert_eq!(
            from_frame(v(5.0, 5.0), v(1.0, 0.0), v(2.0, 3.0)),
            v(7.0, 8.0)
        );
        assert_eq!(
            from_frame(v(0.0, 0.0), v(0.0, 1.0), v(2.0, 3.0)),
            v(-3.0, 2.0)
        );
    }

    /// At that height the rows' whole depth is the box's height and one pitch more, for texts short and
    /// long in boxes low and high; a longer text or a smaller box has smaller letters.
    #[test]
    fn a_text_fills_its_box_at_its_filling_height() {
        for (long, pitch, room) in [
            (100.0, 1.67, Vec2::new(47.65, 5.0)),
            (3.0, 1.2, Vec2::new(10.0, 80.0)),
            (4096.0, 1.67, Vec2::new(27.0, 4.0)),
        ] {
            let high = filling_height(long, pitch, room);
            let rows = long * high / room.x;
            assert!(
                high > 0.0 && (rows * pitch * high - room.y - pitch * high).abs() < 1e-9 * room.y,
                "{long} on {room:?}: {high}"
            );
            assert!(filling_height(2.0 * long, pitch, room) < high);
            assert!(filling_height(long, pitch, room * 0.5) < high);
        }
    }
}
