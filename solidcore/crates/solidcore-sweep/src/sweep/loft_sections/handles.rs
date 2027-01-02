//! The geometry an application's loft handles are drawn and dragged with: a section's outline as a
//! polyline measured along its length, a point's place along it, the directions an end's arrows
//! stand in, and the angle a pointer turns the angle arrow to.
//!
//! Upstream: none (not in SMLib). SolidCraft's loft handles (`crates/ui-egui`), moved into the
//! kernel so no application computes them.
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`outline_lengths`]  | (none)   |
//! | [`outline_place`]    | (none)   |
//! | [`end_arrows`]       | (none)   |
//! | [`arrow_angle`]      | (none)   |
//!
//! Deviations: none (new code). Points and directions are plain `[x, y, z]` arrays, as an
//! application holds them.

use crate::math::{det, Vec3};

/// The length along the polyline `points` at each of its points, from 0 at the first, and
/// whether it closes: more than two points, the last within a millionth of the whole length of
/// the first.
#[must_use]
pub fn outline_lengths(points: &[[f64; 3]]) -> (Vec<f64>, bool) {
    let mut lengths = Vec::new();
    let mut sum = 0.0;
    let mut last: Option<Vec3> = None;
    for p in points.iter().map(|p| Vec3::from_array(*p)) {
        if let Some(q) = last {
            sum += p.distance(q);
        }
        lengths.push(sum);
        last = Some(p);
    }
    let ends_meet = match (points.first(), points.last()) {
        (Some(a), Some(b)) => Vec3::from_array(*a).distance(Vec3::from_array(*b)) <= sum * 1e-6,
        _ => false,
    };
    (lengths, points.len() > 2 && ends_meet)
}

/// The point at the place `s` along the polyline `points` (`lengths` as [`outline_lengths`] gives
/// them), `s` held to the polyline's ends. `None` for fewer than two points or a place or length
/// that is not a number.
fn outline_point(points: &[[f64; 3]], lengths: &[f64], s: f64) -> Option<Vec3> {
    let n = lengths.len().min(points.len());
    let total = *lengths.last()?;
    if n < 2 || total < 0.0 || !total.is_finite() || !s.is_finite() {
        return None;
    }
    // (max and min, not clamp: they never panic)
    let s = s.max(0.0).min(total);
    let i = lengths
        .partition_point(|l| *l <= s)
        .saturating_sub(1)
        .min(n - 2);
    let (a, b) = (*lengths.get(i)?, *lengths.get(i + 1)?);
    let t = if b > a {
        ((s - a) / (b - a)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pa = Vec3::from_array(*points.get(i)?);
    let pb = Vec3::from_array(*points.get(i + 1)?);
    Some(pa + (pb - pa) * t)
}

/// The place along the polyline `points` (its length from the first point; `lengths` as
/// [`outline_lengths`] gives them) of the polyline's point nearest `point`: 0 for fewer than two
/// points.
#[must_use]
pub fn outline_place(points: &[[f64; 3]], lengths: &[f64], point: [f64; 3]) -> f64 {
    let p = Vec3::from_array(point);
    let mut best = (f64::INFINITY, 0.0);
    for (i, w) in points.windows(2).enumerate() {
        let ([a, b], Some(l)) = (w, lengths.get(i)) else {
            continue;
        };
        let (a, b) = (Vec3::from_array(*a), Vec3::from_array(*b));
        let ab = b - a;
        let len2 = ab.dot(ab);
        let t = if len2 > 0.0 {
            ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = (a + ab * t).distance(p);
        if d < best.0 {
            best = (d, l + len2.sqrt() * t);
        }
    }
    best.1
}

/// What an end's arrows are drawn from ([`end_arrows`]).
#[derive(Clone, Debug, Default)]
pub struct EndArrowsGiven {
    /// The arrows' foot, on the section.
    pub foot: [f64; 3],
    /// The other end's foot.
    pub other: Option<[f64; 3]>,
    /// The kernel's unit direction the loft leaves the section in there, into the loft.
    pub leaving: Option<[f64; 3]>,
    /// The section plane's normal.
    pub normal: Option<[f64; 3]>,
    /// The section's tangent at the foot.
    pub tangent: Option<[f64; 3]>,
    /// The section's outward normal in its plane at the foot.
    pub outward: Option<[f64; 3]>,
    /// The draft (radians) the loft leaves with there at angle 0, from the direction above
    /// towards the side a positive angle turns to: that of the walls beside the section.
    pub draft: f64,
    /// The section's outline as a polyline.
    pub outline: Vec<[f64; 3]>,
    /// The outline's [`outline_lengths`].
    pub lengths: Vec<f64>,
}

/// The directions an end's arrows stand in ([`end_arrows`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndArrows {
    /// The unit direction the strength arrow stands in at angle 0.
    pub direction: [f64; 3],
    /// The unit direction square to `direction` that a positive angle turns it towards; `None`
    /// where none can be found.
    pub side: Option<[f64; 3]>,
}

/// The directions of an end's arrows ([`EndArrows`]) from what is given:
/// - `direction`: the kernel's leaving direction, else the section plane's normal (else the
///   outline's own normal, which way round it runs) turned towards the other end's foot;
/// - `side`: the section's tangent (else the outline's direction at the foot) crossed with
///   `direction`, on the side of the kernel's outward normal; without a tangent, the outward
///   normal made square to `direction`; without an outward normal, the side away from the
///   outline's middle.
///
/// Both are then turned by the `draft`, where there is a side to turn towards.
///
/// `None` where no direction can be found.
#[must_use]
pub fn end_arrows(given: &EndArrowsGiven) -> Option<EndArrows> {
    let unit = |v: Vec3| v.unitize().ok();
    let zero = Vec3::new(0.0, 0.0, 0.0);
    let foot = Vec3::from_array(given.foot);
    let outline: Vec<Vec3> = given.outline.iter().map(|p| Vec3::from_array(*p)).collect();
    // (a count of polyline points)
    #[allow(clippy::cast_precision_loss)]
    let share = 1.0 / outline.len().max(1) as f64;
    let centre = outline.iter().fold(zero, |s, p| s + *p) * share;
    let turn = outline.windows(2).fold(zero, |s, w| match w {
        [a, b] => s + (*a - centre).cross(*b - centre),
        _ => s,
    });
    let other = given.other.map(Vec3::from_array);
    let towards_other = |n: Vec3| {
        if other.is_some_and(|o| (o - foot).dot(n) < 0.0) {
            -n
        } else {
            n
        }
    };
    let leaving = given.leaving.map(Vec3::from_array).and_then(unit);
    let direction = match (leaving, given.normal) {
        (Some(l), _) => l,
        (None, Some(n)) => towards_other(unit(Vec3::from_array(n))?),
        (None, None) if !outline.is_empty() => towards_other(unit(turn)?),
        (None, None) => return None,
    };
    let tangent = given
        .tangent
        .map(Vec3::from_array)
        .and_then(unit)
        .or_else(|| {
            let (points, lengths) = (&given.outline, &given.lengths);
            let s = outline_place(points, lengths, given.foot);
            let span = lengths.last().copied().unwrap_or(0.0) * 0.001;
            unit(
                outline_point(points, lengths, s + span)?
                    - outline_point(points, lengths, s - span)?,
            )
        });
    let outward = given.outward.map(Vec3::from_array).and_then(unit);
    let side = match (tangent.and_then(|t| unit(t.cross(direction))), outward) {
        (Some(s), Some(out)) => Some(if s.dot(out) < 0.0 { -s } else { s }),
        (None, Some(out)) => unit(out - direction * out.dot(direction)),
        (Some(s), None) => {
            let inward = !outline.is_empty() && (foot - centre).dot(s) < 0.0;
            Some(if inward { -s } else { s })
        }
        (None, None) => None,
    };
    let (direction, side) = match side.filter(|_| given.draft != 0.0) {
        Some(s) => {
            let (cos, sin) = (det::cos(given.draft), det::sin(given.draft));
            (direction * cos + s * sin, Some(s * cos - direction * sin))
        }
        None => (direction, side),
    };
    Some(EndArrows {
        direction: direction.to_array(),
        side: side.map(Vec3::to_array),
    })
}

/// The angle (degrees) a pointer turns an end's angle arrow to: where the pointer's ray (from
/// `origin` along the unit `ray`) meets the plane through `foot` spanned by the arrows'
/// `direction` and `side` ([`EndArrows`]), as the angle from `side` towards `-direction`, the
/// way the angle arrow turns when the strength arrow turns from `direction` towards `side`.
/// `None` where the ray runs nearly in that plane, where the meeting point magnifies the
/// pointer's smallest move.
#[must_use]
pub fn arrow_angle(
    origin: [f64; 3],
    ray: [f64; 3],
    foot: [f64; 3],
    direction: [f64; 3],
    side: [f64; 3],
) -> Option<f64> {
    let (o, r, f) = (
        Vec3::from_array(origin),
        Vec3::from_array(ray),
        Vec3::from_array(foot),
    );
    let (l, s) = (Vec3::from_array(direction), Vec3::from_array(side));
    let m = l.cross(s);
    let den = r.dot(m);
    if den.abs() <= 0.05 {
        return None;
    }
    let q = o + r * ((f - o).dot(m) / den) - f;
    let angle = det::atan2(-q.dot(l), q.dot(s)).to_degrees();
    angle.is_finite().then_some(angle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square's outline measures its sides and closes; a point beside a side is placed at its
    /// foot on that side.
    #[test]
    fn a_square_outline_is_measured_and_a_point_placed_on_it() {
        let square = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
            [0.0, 0.0, 0.0],
        ];
        let (lengths, closed) = outline_lengths(&square);
        assert_eq!(lengths, vec![0.0, 2.0, 4.0, 6.0, 8.0]);
        assert!(closed);
        assert!((outline_place(&square, &lengths, [2.5, 1.5, 0.3]) - 3.5).abs() < 1e-12);
        let (open, closes) = outline_lengths(&square[..3]);
        assert_eq!(open, vec![0.0, 2.0, 4.0]);
        assert!(!closes);
    }

    /// With no kernel frame, the arrows stand along the outline's normal turned towards the
    /// other end and turn towards the outside of the section; the pointer's angle is 0 on the
    /// side direction and -90 degrees up the strength arrow.
    #[test]
    fn arrows_without_a_frame_stand_on_the_section_and_turn_outward() {
        let square = vec![
            [-1.0, -1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0],
            [-1.0, -1.0, 0.0],
        ];
        let (lengths, _) = outline_lengths(&square);
        let given = EndArrowsGiven {
            foot: [0.0, -1.0, 0.0],
            other: Some([0.0, 0.0, -5.0]),
            outline: square,
            lengths,
            ..EndArrowsGiven::default()
        };
        let arrows = end_arrows(&given).expect("arrows");
        assert_eq!(arrows.direction, [0.0, 0.0, -1.0]);
        let side = arrows.side.expect("side");
        assert!(side[0].abs() < 1e-12 && (side[1] + 1.0).abs() < 1e-12 && side[2].abs() < 1e-12);
        let looking = [1.0, 0.0, 0.0];
        let at = |p: [f64; 3]| {
            arrow_angle(
                [p[0] - 10.0, p[1], p[2]],
                looking,
                given.foot,
                arrows.direction,
                side,
            )
        };
        assert!(at([0.0, -2.0, 0.0]).expect("on the side").abs() < 1e-9);
        assert!((at([0.0, -1.0, -1.0]).expect("up the arrow") + 90.0).abs() < 1e-9);
        let along = arrow_angle(
            [0.0; 3],
            [0.0, 1.0, 0.0],
            given.foot,
            arrows.direction,
            side,
        );
        assert_eq!(along, None);
        // Walls that lean 30 degrees outward turn both arrows by that.
        let given = EndArrowsGiven {
            draft: 30.0_f64.to_radians(),
            ..given
        };
        let arrows = end_arrows(&given).expect("arrows");
        let (direction, side) = (arrows.direction, arrows.side.expect("side"));
        let (half, most) = (0.5, 0.75_f64.sqrt());
        for (got, want) in [(direction, [0.0, -half, -most]), (side, [0.0, -most, half])] {
            assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-12), "{got:?}");
        }
    }
}
