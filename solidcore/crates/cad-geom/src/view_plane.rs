//! The point under the pointer when nothing lies there: on a world plane, the one that faces
//! the view most.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// Where the ray from `origin` along `direction` meets the world plane through `through` that
/// faces the view along `view` most. Of two that face it alike (the isometric views) the first is
/// taken: XY, then ZX. `None` behind the origin.
///
/// The plane is the view's and not the ray's: in perspective each point of the view has a ray of
/// its own, and a small move of the pointer would change the plane and jump.
pub fn on_facing_plane(origin: Vec3, direction: Vec3, through: Vec3, view: Vec3) -> Option<Vec3> {
    let facing = |axis: Vec3| view.dot(axis).abs();
    let normal = [Vec3::Y, Vec3::X].into_iter().fold(Vec3::Z, |best, axis| {
        if facing(axis) > facing(best) + 1e-6 {
            axis
        } else {
            best
        }
    });
    let distance = (through - origin).dot(normal) / direction.dot(normal);
    let point = origin + direction * distance;
    (distance >= 0.0 && point.is_finite()).then_some(point)
}

/// How far `held` moves to come under the ray, on the plane [`on_facing_plane`] picks through it.
pub fn moved_on_facing_plane(
    origin: Vec3,
    direction: Vec3,
    held: Vec3,
    view: Vec3,
) -> Option<Vec3> {
    on_facing_plane(origin, direction, held, view).map(|point| point - held)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each view gets its own plane, and an isometric one the ground.
    #[test]
    fn the_plane_that_faces_the_view_most_is_met() {
        let through = Vec3::new(1.0, 2.0, 3.0);
        let at = |origin, direction| on_facing_plane(origin, direction, through, direction);
        assert_eq!(
            at(Vec3::new(7.0, 8.0, 50.0), Vec3::new(0.0, 0.0, -1.0)),
            Some(Vec3::new(7.0, 8.0, 3.0))
        );
        assert_eq!(
            at(Vec3::new(7.0, -50.0, 9.0), Vec3::new(0.0, 1.0, 0.0)),
            Some(Vec3::new(7.0, 2.0, 9.0))
        );
        assert_eq!(
            at(Vec3::new(50.0, 8.0, 9.0), Vec3::new(-1.0, 0.0, 0.0)),
            Some(Vec3::new(1.0, 8.0, 9.0))
        );
        assert_eq!(
            at(Vec3::new(10.0, 10.0, 13.0), Vec3::new(-1.0, -1.0, -1.0)),
            Some(Vec3::new(0.0, 0.0, 3.0))
        );
    }

    /// Two rays of one perspective view that differ by a hair, on both sides of where another plane
    /// would face the ray itself more, meet the same plane beside each other.
    #[test]
    fn a_small_move_of_the_pointer_stays_on_the_plane_of_the_view() {
        let origin = Vec3::new(100.0, 100.0, 100.0);
        let through = Vec3::new(0.0, 30.0, 0.0);
        let view = Vec3::new(-0.5, -0.5, -0.7);
        let at = |y| on_facing_plane(origin, Vec3::new(-1.0, y, -1.0), through, view);
        let (Some(one), Some(other)) = (at(-1.0), at(-1.00001)) else {
            panic!("both rays meet the plane")
        };
        assert_eq!((one.z, other.z), (0.0, 0.0));
        assert!((one - other).len() < 0.01, "{one:?} {other:?}");
    }

    /// What is held moves in the plane alone, by where the ray meets it.
    #[test]
    fn what_is_held_moves_in_the_plane() {
        let down = Vec3::new(0.0, 0.0, -1.0);
        let by = moved_on_facing_plane(
            Vec3::new(7.0, 8.0, 50.0),
            down,
            Vec3::new(1.0, 2.0, 3.0),
            down,
        );
        assert_eq!(by, Some(Vec3::new(6.0, 6.0, 0.0)));
    }

    /// Nothing is met behind the eye, or by a ray without a direction.
    #[test]
    fn nothing_is_met_behind_the_eye() {
        let eye = Vec3::new(0.0, 0.0, 5.0);
        assert_eq!(on_facing_plane(eye, Vec3::Z, Vec3::ZERO, Vec3::Z), None);
        assert_eq!(on_facing_plane(eye, Vec3::ZERO, Vec3::ZERO, Vec3::Z), None);
    }
}
