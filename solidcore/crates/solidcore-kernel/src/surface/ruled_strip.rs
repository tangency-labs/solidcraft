//! The numbers a ruled strip along a chain of edges is checked and refined by, for the law
//! extension (a strip leaving the edges at a constant angle to their surface) and the ruled
//! surface it is built as. Each strip has an edge (its base curve) and a far edge, with one
//! parameter between them, joined by straight rulings.
//!
//! - The angle: the law extension's angle to the surface, `±`[`ANGLE_LIMIT`] (a right angle:
//!   perpendicular to the surface) at most, as the angle from the surface's normal a ruled
//!   surface takes ([`ruling_angle`]).
//! - Folding: where the far edge runs against the edge (or stands still), the rulings between
//!   have crossed and the strip overlaps itself ([`folds`], [`strip_folds`] at
//!   [`FOLD_SAMPLES`] parameters).
//! - Closeness: a free far edge is fitted to its rulings' ends; it strays when it passes more
//!   than a tolerance ([`far_tolerance`]) from them at any of [`STRAY_SAMPLES`] parameters
//!   ([`strays`]; sampled only, no whole-span bound: see its notes). The edge's spans are then
//!   halved ([`crate::nurbs::knots::span_midpoints`]), at most [`MAX_HALVINGS`] times.
//! - A straight strip whose corners leave no length along its edge ([`cut_away`]).
//! - The axis a round corner between two strips off two different faces turns about
//!   ([`corner_axis`]).
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::geom::vector3d::Vec3;
use crate::math::det;

/// The largest law-extension angle (radians, either way): a right angle, where the strip stands
/// along the surface's normal (a perpendicular extension). An angle past it within
/// [`ANGLE_ROUNDING`] (a right angle typed in degrees and converted) is taken as the right angle.
pub const ANGLE_LIMIT: f64 = std::f64::consts::FRAC_PI_2;

/// How far past [`ANGLE_LIMIT`] (radians) an angle is still taken as the right angle: the
/// rounding of a right angle converted from degrees, with room to spare.
pub const ANGLE_ROUNDING: f64 = 1e-12;

/// How near its rulings' ends a law strip's far edge passes, in parts of the body's size and the
/// strip's length together ([`far_tolerance`]).
pub const FAR_TOLERANCE: f64 = 1e-5;

/// Parameters along a strip, ends included, where [`strip_folds`] compares its far edge with
/// its edge.
pub const FOLD_SAMPLES: usize = 64;

/// Parameters along a free strip, ends included, where [`strays`] measures its far edge against
/// its rulings' ends.
pub const STRAY_SAMPLES: usize = 64;

/// Most rounds of halving a free strip's spans while its far edge strays.
pub const MAX_HALVINGS: usize = 6;

/// The angle from the surface's normal, turned away from the face, that a ruled surface takes
/// for a law extension at `angle` to the surface (0: tangent to it, positive toward the side the
/// face's normal points to): `π/2 − angle`. `None` for an angle that is not finite or lies past
/// `±`[`ANGLE_LIMIT`] by more than [`ANGLE_ROUNDING`]; within it, the right angle itself (0 or
/// `π` from the normal: along it, or against it).
#[must_use]
pub fn ruling_angle(angle: f64) -> Option<f64> {
    (angle.is_finite() && angle.abs() <= ANGLE_LIMIT + ANGLE_ROUNDING)
        .then(|| std::f64::consts::FRAC_PI_2 - angle.clamp(-ANGLE_LIMIT, ANGLE_LIMIT))
}

/// How near its rulings' ends the far edge of a law strip `length` long, on a body of `size`,
/// must pass: [`FAR_TOLERANCE`] of the two together.
#[must_use]
pub fn far_tolerance(size: f64, length: f64) -> f64 {
    FAR_TOLERANCE * (size + length)
}

/// Whether a strip folds where its edge runs along `along` and its far edge, at the same
/// parameter, along `far`: the far edge does not run forward with the edge (its tangent's
/// component along the edge's is not positive, past rounding), so the rulings there have
/// crossed. A tangent that is not a number folds.
#[must_use]
pub fn folds(along: Vec3, far: Vec3) -> bool {
    let ahead = far.dot(along).partial_cmp(&(1e-9 * along.length_squared()));
    ahead != Some(std::cmp::Ordering::Greater)
}

/// Whether a strip folds anywhere at [`FOLD_SAMPLES`] parameters `f` from 0 to 1, `at(f)`
/// giving its edge's and its far edge's tangents there ([`folds`]). `None` where `at` cannot
/// evaluate one.
pub fn strip_folds(mut at: impl FnMut(f64) -> Option<(Vec3, Vec3)>) -> Option<bool> {
    for i in 0..=FOLD_SAMPLES {
        let (along, far) = at(i as f64 / FOLD_SAMPLES as f64)?;
        if folds(along, far) {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether a far edge strays more than `tol` from its rulings' ends at any of [`STRAY_SAMPLES`]
/// parameters `f` from 0 to 1, `at(f)` giving the far edge's point and the ruling's end there.
/// `None` where `at` cannot evaluate one, where a distance is not a number, or for a tolerance
/// that is not a finite, non-negative number: nothing is accepted that was not measured.
///
/// What `Some(false)` guarantees, and what it does not (a known limit, not a certificate):
/// - Guaranteed: at each of the `STRAY_SAMPLES + 1` parameters `f = i / STRAY_SAMPLES`
///   (`i = 0 ..= 64`) the far edge lies within `tol` of the ruling's end, every distance
///   measured finite. The law extension passes `tol` = [`far_tolerance`]
///   (`FAR_TOLERANCE · (size + length)`).
/// - Only sampled: between two of those parameters nothing is measured, so a far edge that
///   leaves `tol` and comes back between samples is not caught. This is no whole-span
///   enclosure (control-point, Bernstein or interval bound) of the deviation.
/// - Why: `at` gives points only, and the rulings' ends are the edge pushed along a direction
///   taken from its face's normal (an offset-like curve with no spline form here). Bounding the
///   gap between samples needs a bound on how fast those ends move, that is on the face's
///   curvature along the edge, which this function is not given. A hull bound on the fitted far
///   edge alone would not bound the difference.
/// - Exact strips (on planes, cylinders, cones) are built in closed form and never checked here.
pub fn strays(tol: f64, mut at: impl FnMut(f64) -> Option<(Vec3, Vec3)>) -> Option<bool> {
    if !(tol.is_finite() && tol >= 0.0) {
        return None;
    }
    for i in 0..=STRAY_SAMPLES {
        let (far, end) = at(i as f64 / STRAY_SAMPLES as f64)?;
        let off = (far - end).length();
        if !off.is_finite() {
            return None;
        }
        if off > tol {
            return Some(true);
        }
    }
    Some(false)
}

/// The next, longer length tried for an extension up to a target that it missed, short of any
/// that was too long: twice `length` (a caller holds it under its longest).
#[must_use]
pub fn doubled_length(length: f64) -> f64 {
    2.0 * length
}

/// The next, shorter length tried for a strip up to a target while it folds: half of `length`.
#[must_use]
pub fn halved_length(length: f64) -> f64 {
    0.5 * length
}

/// The length halfway between a strip `lo` long that the target missed and one `hi` long that
/// folded, tried next; halved first, so lengths near the largest finite number do not overflow.
#[must_use]
pub fn length_between(lo: f64, hi: f64) -> f64 {
    0.5 * lo + 0.5 * hi
}

/// Whether a straight strip's far edge, from corner to corner (`step`), leaves no more than
/// `eps` along its edge's direction `direction`: the corners have cut the strip away.
#[must_use]
pub fn cut_away(step: Vec3, direction: Vec3, eps: f64) -> bool {
    step.dot(direction) <= eps
}

/// How far apart two faces' unit normals must be for the faces to have a direction square to both
/// ([`corner_axis`]).
const TWO_NORMALS: f64 = 1e-6;
/// How far from square to that direction an edge may run (the cosine of the angle between them) and
/// still be level ([`corner_axis`]).
const LEVEL: f64 = 1e-6;

/// One strip at a corner: the unit direction of its edge, the unit normal of the face its rulings
/// are measured from, and its unit ruling, all at the corner.
#[derive(Clone, Copy, Debug)]
pub struct AtCorner {
    /// The edge's direction.
    pub along: Vec3,
    /// The face's normal.
    pub normal: Vec3,
    /// The ruling.
    pub ruling: Vec3,
}

/// The direction square to the normals of two different faces, where a round corner between a strip
/// off each turns its ruling about that one (two upright walls: the upright direction). `None` where
/// it turns about the bisector of the two normals, or about neither.
///
/// Both strips must keep the same angle to the direction. Where both edges run square to it (the
/// level top edges of two walls) the corner is the one that leans from the walls' normal, turned
/// from the one to the other, as much as the strips do all the way: rulings at the angle `α` to
/// the normals of walls that turn by `T` sweep `w² / 2 · cos α · T`. About the bisector the same
/// rulings go up and over instead, by nearly half a turn where `α` is small.
///
/// Where the edges are not square to it (two slopes that meet at a hip) neither axis keeps the
/// lean, and the one the ruling has the shorter way about is taken.
#[must_use]
pub fn corner_axis(a: AtCorner, b: AtCorner) -> Option<Vec3> {
    let across = a.normal.cross(b.normal);
    if across.length() <= TWO_NORMALS {
        return None;
    }
    let upright = across.unitize().ok()?;
    let way = ruling_way(a.ruling, b.ruling, upright)?;
    let level = |along: Vec3| along.dot(upright).abs() <= LEVEL;
    if level(a.along) && level(b.along) {
        return Some(upright);
    }
    let bisector = (a.normal + b.normal).unitize().ok();
    let over = bisector.and_then(|axis| ruling_way(a.ruling, b.ruling, axis));
    over.is_none_or(|over| way < over - 1e-9).then_some(upright)
}

/// How far the end of the unit ruling `a` runs when it is turned into `b` about the unit direction
/// `axis`, the shorter way round. `None` where the two are at different angles to the axis, run
/// along it, or lie half a turn apart about it.
fn ruling_way(a: Vec3, b: Vec3, axis: Vec3) -> Option<f64> {
    if (a.dot(axis) - b.dot(axis)).abs() > 1e-9 {
        return None;
    }
    let (from, to) = (a - axis * a.dot(axis), b - axis * b.dot(axis));
    let turn = det::atan2(from.cross(to).length(), from.dot(to));
    let known = from.length() > 1e-6 && to.length() > 1e-6;
    (known && turn < std::f64::consts::PI - 1e-6).then(|| from.length() * turn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_6};

    #[test]
    fn the_ruling_angle_is_measured_from_the_normal() {
        assert_eq!(ruling_angle(0.0), Some(FRAC_PI_2));
        assert_eq!(ruling_angle(FRAC_PI_6), Some(FRAC_PI_2 - FRAC_PI_6));
        assert_eq!(ruling_angle(-FRAC_PI_3), Some(FRAC_PI_2 + FRAC_PI_3));
        // A right angle stands along the normal, either way: perpendicular to the surface.
        assert_eq!(ruling_angle(FRAC_PI_2), Some(0.0));
        assert_eq!(ruling_angle(-FRAC_PI_2), Some(std::f64::consts::PI));
        assert_eq!(ruling_angle(90f64.to_radians() + 1e-15), Some(0.0));
        for a in [
            FRAC_PI_2 + 1e-6,
            -FRAC_PI_2 - 1e-6,
            2.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert_eq!(ruling_angle(a), None, "{a}");
        }
    }

    #[test]
    fn the_far_tolerance_grows_with_size_and_length() {
        assert_eq!(far_tolerance(10.0, 5.0), FAR_TOLERANCE * 15.0);
        assert!((far_tolerance(10.0, 5.0) - 1.5e-4).abs() < 1e-18);
    }

    #[test]
    fn a_far_edge_running_against_its_edge_folds() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(!folds(x, x));
        assert!(!folds(x, Vec3::new(0.5, 3.0, 0.0)));
        assert!(folds(x, Vec3::new(-0.5, 3.0, 0.0)));
        assert!(folds(x, Vec3::new(0.0, 0.0, 0.0)));
        assert!(folds(x, Vec3::new(f64::NAN, 0.0, 0.0)));
    }

    /// A quarter arc of radius 10 (tangent 10 (−sin φ, cos φ) per unit of φ = f π/2), its rulings
    /// leaning in 60° over a length `l`: the far edge is the arc of radius 10 − l sin 60°, which
    /// runs backward past l = 10 / sin 60° = 11.547 (its rulings cross on the axis).
    #[test]
    fn an_arc_leaning_in_folds_past_its_axis() {
        let strip = |l: f64| {
            let r = 10.0 - l * det::sin(FRAC_PI_3);
            strip_folds(|f| {
                let phi = f * FRAC_PI_2;
                let t = Vec3::new(-det::sin(phi), det::cos(phi), 0.0);
                Some((t * 10.0, t * r))
            })
        };
        assert_eq!(strip(5.0), Some(false));
        assert_eq!(strip(11.5), Some(false));
        assert_eq!(strip(11.6), Some(true));
        assert_eq!(strip(15.0), Some(true));
        assert_eq!(strip_folds(|_| None), None);
    }

    /// A far edge 1e-4 off its rulings' ends in the middle only (f = 1/2): it strays past 5e-5,
    /// not past 2e-4.
    #[test]
    fn a_far_edge_strays_where_it_passes_beyond_the_tolerance() {
        let at = |f: f64| {
            let off = if f == 0.5 { 1e-4 } else { 0.0 };
            Some((Vec3::new(f, off, 0.0), Vec3::new(f, 0.0, 0.0)))
        };
        assert_eq!(strays(5e-5, at), Some(true));
        assert_eq!(strays(2e-4, at), Some(false));
        assert_eq!(strays(1.0, |_| None), None);
    }

    /// A distance that is not a number (a NaN point), or a tolerance that is not a finite,
    /// non-negative number, is no measurement: `None`, never an accepted far edge. A tolerance of
    /// 0 still accepts a far edge exactly on its rulings' ends.
    #[test]
    fn a_far_edge_not_measured_is_not_accepted() {
        let on = |f: f64| Some((Vec3::new(f, 0.0, 0.0), Vec3::new(f, 0.0, 0.0)));
        let nan = |f: f64| Some((Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(f, 0.0, 0.0)));
        assert_eq!(strays(1.0, nan), None);
        for tol in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(strays(tol, on), None, "{tol}");
        }
        assert_eq!(strays(0.0, on), Some(false));
    }

    /// Halved: 2000 → 1000; between 7.8125 and 15.625: 11.71875 (all exact in binary); between
    /// 1e308 and 1.6e308, whose sum overflows: 1.3e308.
    #[test]
    fn lengths_are_halved_and_bisected() {
        assert_eq!(halved_length(2000.0), 1000.0);
        assert_eq!(length_between(7.8125, 15.625), 11.71875);
        assert!((length_between(1e308, 1.6e308) / 1.3e308 - 1.0).abs() < 1e-15);
    }

    /// A strip off a wall that faces `face` (degrees round z), whose top edge climbs by `climb`,
    /// leaning by `lean` from the wall's normal, up along the wall.
    fn off_a_wall(face: f64, climb: f64, lean: f64) -> AtCorner {
        let (c, s) = (det::cos(face.to_radians()), det::sin(face.to_radians()));
        let (cc, sc) = (det::cos(climb.to_radians()), det::sin(climb.to_radians()));
        let (cl, sl) = (det::cos(lean.to_radians()), det::sin(lean.to_radians()));
        let normal = Vec3::new(c, s, 0.0);
        let level = Vec3::new(-s, c, 0.0);
        let up = Vec3::new(0.0, 0.0, 1.0);
        AtCorner {
            along: level * cc + up * sc,
            normal,
            ruling: normal * cl + (up * cc - level * sc) * sl,
        }
    }

    /// Two walls 50° apart with level tops: the upright direction at every lean but straight up,
    /// where the two rulings are one. The ruling's end runs cos(lean) · 50° about it (#41463).
    #[test]
    fn a_corner_between_two_level_topped_walls_turns_about_the_upright() {
        for lean in [0.0, 0.1, 1.0, 5.0, 20.0, 54.3, 80.0, -30.0] {
            let (a, b) = (off_a_wall(0.0, 0.0, lean), off_a_wall(50.0, 0.0, lean));
            let axis = corner_axis(a, b).unwrap_or_else(|| panic!("{lean}: no axis"));
            assert!(
                (axis - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-12,
                "{lean}: {axis:?}"
            );
            let way = ruling_way(a.ruling, b.ruling, axis).unwrap();
            let want = det::cos(lean.to_radians()) * 50f64.to_radians();
            assert!((way - want).abs() < 1e-12, "{lean}: {way}, not {want}");
        }
        assert!(corner_axis(off_a_wall(0.0, 0.0, 90.0), off_a_wall(50.0, 0.0, 90.0)).is_none());
    }

    /// Tops that climb by 5° to the corner and fall from it, or climb on past it: at a small lean
    /// the upright is the shorter way (the bisector's is nearly half a turn), at a large one it is
    /// not. Climbing by 5° and then by 9° the rulings are at different angles to it, except
    /// straight out from the walls.
    #[test]
    fn a_corner_between_two_sloping_topped_walls_turns_the_shorter_way() {
        let (a, b) = (off_a_wall(0.0, 5.0, 2.0), off_a_wall(50.0, -5.0, 2.0));
        assert!(corner_axis(a, b).is_some());
        assert!(corner_axis(a, off_a_wall(50.0, 5.0, 2.0)).is_some());
        assert!(corner_axis(off_a_wall(0.0, 5.0, 60.0), off_a_wall(50.0, -5.0, 60.0)).is_none());
        assert!(corner_axis(a, off_a_wall(50.0, 9.0, 2.0)).is_none());
        assert!(corner_axis(off_a_wall(0.0, 5.0, 0.0), off_a_wall(50.0, 9.0, 0.0)).is_some());
    }

    /// Strips that carry two roof slopes of 10° on over their eaves at a square corner: about the
    /// hip between the two they would go up and over, so it is the bisector, as for a flat top,
    /// whose normals are one.
    #[test]
    fn a_corner_between_two_slopes_or_on_one_face_does_not_turn_about_the_hip() {
        let (c, s) = (det::cos(10f64.to_radians()), det::sin(10f64.to_radians()));
        for (c, s) in [(c, s), (1.0, 0.0)] {
            let a = AtCorner {
                along: Vec3::new(0.0, 1.0, 0.0),
                normal: Vec3::new(s, 0.0, c),
                ruling: Vec3::new(c, 0.0, -s),
            };
            let b = AtCorner {
                along: Vec3::new(-1.0, 0.0, 0.0),
                normal: Vec3::new(0.0, s, c),
                ruling: Vec3::new(0.0, c, -s),
            };
            assert!(corner_axis(a, b).is_none(), "{c} {s}");
        }
    }

    #[test]
    fn corners_meeting_past_each_other_cut_a_strip_away() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(!cut_away(Vec3::new(2.0, 1.0, 0.0), x, 1e-9));
        assert!(cut_away(Vec3::new(0.0, 1.0, 0.0), x, 1e-9));
        assert!(cut_away(Vec3::new(-2.0, 0.0, 0.0), x, 1e-9));
    }
}
