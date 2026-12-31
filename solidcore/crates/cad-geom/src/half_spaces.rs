//! Half-spaces seen in a plane: what they all keep of a box in it, as an outline to cut regions of
//! the plane with. Plain values in and out, nothing panics.

use cad_values::{Loop2, Plane, Vec2, Vec3};

use crate::aabb2::Aabb2;
use crate::plate_layout::clip_half_plane;
use crate::prelude::*;

/// What half-spaces keep of a box in a plane ([`kept_in_plane`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Kept {
    /// All of it.
    All,
    /// None of it.
    Nothing,
    /// What lies in this outline: convex, counter-clockwise, and past the box on the sides no
    /// half-space cuts.
    Within(Loop2),
}

/// The part of `reach`, a box in `plane`'s coordinates, that every one of `half_spaces` keeps.
///
/// Each half-space is a point of its own plane and that plane's normal (any length), which points
/// away from what is kept. A strip no deeper than `tolerance` (mm) counts neither as cut off nor
/// as kept, so a half-space whose plane is `plane` itself keeps the whole box.
///
/// `None` for a half-space with a point that is not finite or a normal without a direction.
#[must_use]
pub fn kept_in_plane(
    plane: &Plane,
    reach: &Aabb2,
    half_spaces: &[(Vec3, Vec3)],
    tolerance: f64,
) -> Option<Kept> {
    let corners = |b: &Aabb2| {
        [
            b.min,
            Vec2::new(b.max.x, b.min.y),
            b.max,
            Vec2::new(b.min.x, b.max.y),
        ]
    };
    // Room round the box, so that no side of the outline runs along one of the box's.
    let mut outline = Loop2::polygon(&corners(&reach.inflated(reach.diagonal() + 1.0)));
    let mut all = true;
    for &(point, normal) in half_spaces {
        let out = normal.normalized().filter(|_| point.is_finite())?;
        // How far past the half-space's plane a point of `plane` is: linear over it, so the box
        // is furthest out and furthest in at a corner.
        let past = |p: Vec2| (plane.to_world(p) - point).dot(out);
        let (least, most) = corners(reach)
            .into_iter()
            .map(past)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| {
                (lo.min(h), hi.max(h))
            });
        if most <= tolerance {
            continue;
        }
        if least >= -tolerance {
            return Some(Kept::Nothing);
        }
        // The two planes meet along the line square to `slope` through the foot of the middle.
        let slope = plane.dir_to_local(out);
        let middle = reach.center();
        let foot = middle - slope * (past(middle) / slope.len2());
        outline = clip_half_plane(&outline, foot, slope);
        if outline.segs.is_empty() {
            return Some(Kept::Nothing);
        }
        all = false;
    }
    Some(if all {
        Kept::All
    } else {
        Kept::Within(outline)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const REACH: Aabb2 = Aabb2 {
        min: Vec2::new(0.0, 0.0),
        max: Vec2::new(60.0, 25.0),
    };

    /// What `half_spaces` keep of [`REACH`] in the plane through (0, 0, 7) along X and Y.
    fn kept(half_spaces: &[(Vec3, Vec3)]) -> Option<Kept> {
        let plane = Plane {
            origin: Vec3::new(0.0, 0.0, 7.0),
            ..Plane::XY
        };
        kept_in_plane(&plane, &REACH, half_spaces, 1e-6)
    }

    /// The box [`REACH`] seen through the outline of [`Kept::Within`]: the outline's own bounds,
    /// less what lies past the box.
    fn seen(half_spaces: &[(Vec3, Vec3)]) -> Aabb2 {
        let Some(Kept::Within(outline)) = kept(half_spaces) else {
            panic!("cut: {:?}", kept(half_spaces));
        };
        assert!(outline.is_closed(1e-9) && outline.is_ccw());
        let mut bounds = Aabb2::EMPTY;
        for seg in &outline.segs {
            bounds.add(seg.start());
        }
        bounds.intersection(&REACH)
    }

    fn near(a: Aabb2, min: (f64, f64), max: (f64, f64)) {
        let far = |p: Vec2, q: (f64, f64)| crate::det::hypot(p.x - q.0, p.y - q.1);
        assert!(far(a.min, min) < 1e-9 && far(a.max, max) < 1e-9, "{a:?}");
    }

    /// A half-space x <= 10 leaves x from 0 to 10, whatever its normal's length; y <= 12 with it
    /// leaves the corner 10 x 12; x >= 50 as well leaves nothing, as no point is in both.
    #[test]
    fn upright_half_spaces_cut_the_box_back() {
        let x = |x: f64, n: f64| (Vec3::new(x, 3.0, -4.0), Vec3::new(n, 0.0, 0.0));
        let y = (Vec3::new(0.0, 12.0, 0.0), Vec3::Y);
        near(seen(&[x(10.0, 1.0)]), (0.0, 0.0), (10.0, 25.0));
        near(seen(&[x(10.0, 40.0)]), (0.0, 0.0), (10.0, 25.0));
        near(seen(&[x(10.0, -1.0)]), (10.0, 0.0), (60.0, 25.0));
        near(seen(&[x(10.0, 1.0), y]), (0.0, 0.0), (10.0, 12.0));
        assert_eq!(kept(&[x(10.0, 1.0), x(50.0, -1.0)]), Some(Kept::Nothing));
    }

    /// The half-space under the plane through (20, 0, 0) at 45 degrees about Y keeps x + z <= 20:
    /// at z = 7 that is x <= 13.
    #[test]
    fn a_leaning_half_space_cuts_where_it_meets_the_plane() {
        let leaning = (Vec3::new(20.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0));
        near(seen(&[leaning]), (0.0, 0.0), (13.0, 25.0));
    }

    /// A half-space whose plane is beside this one, or misses the box, keeps all of it or nothing.
    /// One whose plane is this one keeps all, whichever side it hides.
    #[test]
    fn a_half_space_that_does_not_cut_the_box_keeps_all_or_nothing() {
        let z = |z: f64, n: f64| (Vec3::new(5.0, 5.0, z), Vec3::new(0.0, 0.0, n));
        assert_eq!(kept(&[]), Some(Kept::All));
        assert_eq!(
            kept(&[z(9.0, 1.0), z(7.0, 1.0), z(7.0, -1.0)]),
            Some(Kept::All)
        );
        assert_eq!(kept(&[z(5.0, 1.0)]), Some(Kept::Nothing));
        let x = |x: f64, n: f64| (Vec3::new(x, 0.0, 0.0), Vec3::new(n, 0.0, 0.0));
        assert_eq!(kept(&[x(60.0, 1.0), x(0.0, -1.0)]), Some(Kept::All));
        assert_eq!(kept(&[x(0.0, 1.0)]), Some(Kept::Nothing));
    }

    #[test]
    fn a_half_space_without_a_side_is_refused() {
        assert_eq!(kept(&[(Vec3::ZERO, Vec3::ZERO)]), None);
        assert_eq!(kept(&[(Vec3::new(f64::NAN, 0.0, 0.0), Vec3::X)]), None);
        assert_eq!(kept(&[(Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0))]), None);
    }
}
