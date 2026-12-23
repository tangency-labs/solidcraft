//! How two sheet-metal flanges meet when one stands square and the other does not.
//!
//! Not upstream (SolidCraft's sheet corner, the part that is plain geometry).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use cad_values::{Seg2, Vec2};

use crate::Aabb2;
use crate::profile::Seg2Geom;
use crate::rigid::Rigid3;
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// Sine of the angle between the meeting line `m` and the bend `dir`, in one panel's flat
/// chart. `dir` is a unit vector, as a bend's direction is. `None` when `m` has no length.
#[must_use]
pub fn meeting_lean(m: Vec2, dir: Vec2) -> Option<f64> {
    m.normalized().map(|u| u.cross(dir).abs())
}

/// How far to cut the point `corner` back along `into` so the end lies `gap` past the inner
/// face of the covering wall `cover`. The probe a step `reach` along `into`, at half the
/// thickness, says which face of `cover` the flange stands on. `None` when that step still
/// lies in the wall, the end would not move into the flange, or the flange runs along the wall.
#[must_use]
pub fn gap_behind(
    flange: &Rigid3,
    cover: &Rigid3,
    corner: Vec2,
    into: Vec2,
    reach: f64,
    t: f64,
    gap: f64,
) -> Option<f64> {
    let into = into.normalized()?;
    if !(gap.is_finite() && gap >= 0.0 && t > 0.0 && reach > t) {
        return None;
    }
    let step = (reach * 0.5).max(t * 4.0);
    let probe = flange.point((corner + into * step).extend(t * 0.5));
    let depth = (probe - cover.shift).dot(cover.z);
    let tol = 1e-6;
    let (origin, normal) = if depth > t - tol {
        (cover.shift + cover.z * (t + gap), cover.z)
    } else if depth < tol {
        (cover.shift - cover.z * gap, -cover.z)
    } else {
        return None;
    };
    let at = flange.point(corner.extend(0.0));
    let rate = normal.dot(flange.vector(into.extend(0.0)));
    if !(rate.is_finite() && rate.abs() > 1e-8) {
        return None;
    }
    let u = normal.dot(origin - at) / rate;
    (u.is_finite() && u > 1e-6 && u < reach - 1e-4).then_some(u)
}

/// Whether the outline side that leaves the bend end at `origin + dir * end` still runs square
/// to the bend: within about a degree of the bend's perpendicular. `dir` is a unit vector, as a
/// bend's direction is. `side` is which side of the bend the panel lies on (`dir` turned a
/// quarter turn, times `side`, points into the panel). A flange is drawn with a square side. A
/// side that already leans is not. `false` when that end has no straight side.
#[must_use]
pub fn side_square_to_bend(segs: &[Seg2], origin: Vec2, dir: Vec2, side: f64, end: f64) -> bool {
    let n = dir.perp() * side;
    let offset = |p: Vec2| (p - origin).dot(n);
    let count = segs.len();
    if count == 0 {
        return false;
    }
    let mut bounds = Aabb2::EMPTY;
    for seg in segs {
        bounds = bounds.union(&seg.bounds());
    }
    let tol = (bounds.diagonal().max(1.0) * 1e-9).max(1e-8);
    let on_anchor = |s: &Seg2| matches!(*s, Seg2::Line { a, b } if offset(a).abs() <= tol && offset(b).abs() <= tol);
    let corner = origin + dir * end;
    let Some(k) = (0..count).find(|&k| {
        let after = (k + 1) % count;
        segs.get(k).is_some_and(|s| s.end().dist(corner) <= tol)
            && segs.get(k).is_some_and(on_anchor) != segs.get(after).is_some_and(on_anchor)
    }) else {
        return false;
    };
    let after = (k + 1) % count;
    let Some(side_seg) = (if segs.get(k).is_some_and(on_anchor) {
        segs.get(after)
    } else {
        segs.get(k)
    }) else {
        return false;
    };
    let Seg2::Line { a, b } = *side_seg else {
        return false;
    };
    let Some(u) = (b - a).normalized() else {
        return false;
    };
    u.dot(dir).abs() < 0.02
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    #[test]
    fn a_meeting_line_square_to_a_unit_bend_leans_by_one() {
        let square = meeting_lean(Vec2::new(0.0, 2.0), Vec2::X).expect("a line has a lean");
        assert!((square - 1.0).abs() < 1e-12, "{square}");
        // 45° off the bend: the sine is 1/√2.
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let slant = meeting_lean(Vec2::new(1.0, 1.0), Vec2::X).expect("a line has a lean");
        assert!((slant - half).abs() < 1e-12, "{slant}");
        assert!(meeting_lean(Vec2::ZERO, Vec2::X).is_none());
    }

    #[test]
    fn the_cut_lands_a_gap_past_the_covering_wall() {
        // The cover's material runs along +X from the origin through thickness `t`. The
        // flange chart's +X is that same direction. A corner on the inner face, cut along
        // +X, meets the plane a gap past the outer face, so the distance is `t + gap`.
        let t = 2.5;
        let gap = 0.2;
        let cover = Rigid3::frame(Vec3::ZERO, Vec3::Y, Vec3::Z).expect("the axes are a frame");
        let past_outer = gap_behind(&Rigid3::IDENTITY, &cover, Vec2::ZERO, Vec2::X, 30.0, t, gap)
            .expect("the cut exists");
        assert!((past_outer - (t + gap)).abs() < 1e-12, "{past_outer}");
        // From the same corner the other way, the inner face is the origin and the plane
        // is `gap` before it.
        let past_inner = gap_behind(
            &Rigid3::IDENTITY,
            &cover,
            Vec2::ZERO,
            -Vec2::X,
            30.0,
            t,
            gap,
        )
        .expect("the cut exists");
        assert!((past_inner - gap).abs() < 1e-12, "{past_inner}");
        assert!(gap_behind(&Rigid3::IDENTITY, &cover, Vec2::ZERO, Vec2::Y, 30.0, t, gap).is_none());
    }

    #[test]
    fn a_square_side_is_square_to_the_bend_and_a_leaning_side_is_not() {
        use cad_values::Loop2;
        let square = Loop2::polygon(&[
            Vec2::ZERO,
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 5.0),
            Vec2::new(0.0, 5.0),
        ]);
        assert!(side_square_to_bend(
            &square.segs,
            Vec2::ZERO,
            Vec2::X,
            1.0,
            10.0
        ));
        let lean = Loop2::polygon(&[
            Vec2::ZERO,
            Vec2::new(10.0, 0.0),
            Vec2::new(12.0, 5.0),
            Vec2::new(0.0, 5.0),
        ]);
        assert!(!side_square_to_bend(
            &lean.segs,
            Vec2::ZERO,
            Vec2::X,
            1.0,
            10.0
        ));
        assert!(!side_square_to_bend(&[], Vec2::ZERO, Vec2::X, 1.0, 10.0));
    }
}
