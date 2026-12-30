//! A box given by one corner and that corner's three neighbours. Unlike two opposite corners, the
//! four points say which box it is however it is turned, so they can be carried from one frame to
//! another as points.

use cad_values::Vec3;

use crate::affine::{Matrix, from_axes};
use crate::frame::proper_axes;
use crate::values::Aabb3;
use crate::vector::{cross, dot, length, sub, unit};

/// How far from square its edges may be (the cosine of the angle between two).
const SQUARE: f64 = 1e-6;
/// How far an edge may leave a coordinate axis and still lie along it.
const ALONG: f64 = 1e-9;

/// A box by its extent along its own axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerBox {
    /// Its extent along its own axes.
    pub bounds: Aabb3,
    /// The rigid placement of its own axes; `None` for a box along the coordinate axes, whose
    /// `bounds` are where it is.
    pub placed: Option<Matrix>,
}

/// The least corner of `b` and its neighbours along X, Y and Z ([`corner_box`]'s points).
#[must_use]
pub const fn corners(b: &Aabb3) -> [Vec3; 4] {
    let (lo, hi) = (b.min, b.max);
    [
        lo,
        Vec3::new(hi.x, lo.y, lo.z),
        Vec3::new(lo.x, hi.y, lo.z),
        Vec3::new(lo.x, lo.y, hi.z),
    ]
}

/// The box with a corner at the first point and that corner's neighbours at the other three.
/// `None` for a point that is not finite, a neighbour on the corner and edges that are not square
/// to each other.
#[must_use]
pub fn corner_box(points: [Vec3; 4]) -> Option<CornerBox> {
    if !points.iter().all(|p| p.is_finite()) {
        return None;
    }
    let [o, x, y, z] = points.map(|p| [p.x, p.y, p.z]);
    let edges = [sub(x, o), sub(y, o), sub(z, o)];
    let [ex, ey, ez] = edges;
    let (ux, uy, uz) = (unit(ex)?, unit(ey)?, unit(ez)?);
    if [dot(ux, uy), dot(uy, uz), dot(uz, ux)]
        .into_iter()
        .any(|c| c.abs() > SQUARE)
    {
        return None;
    }
    let along = |u: [f64; 3]| u.iter().filter(|c| c.abs() > ALONG).count() == 1;
    if [ux, uy, uz].into_iter().all(along) {
        let mut bounds = Aabb3::EMPTY;
        for p in points {
            bounds.add(p);
        }
        return Some(CornerBox {
            bounds,
            placed: None,
        });
    }
    // Proper axes: the neighbours may stand left-handed round the corner.
    let w = unit(cross(ux, uy))?;
    let v = cross(w, ux);
    if !proper_axes([ux, v, w], ALONG) {
        return None;
    }
    let mut bounds = Aabb3::EMPTY;
    bounds.add(Vec3::ZERO);
    bounds.add(Vec3::new(length(ex), dot(ey, v), dot(ez, w)));
    Some(CornerBox {
        bounds,
        placed: Some(from_axes([ux, v, w], o)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine::{apply_point, rotation};

    fn block() -> Aabb3 {
        Aabb3 {
            min: Vec3::new(-20.0, -10.0, -5.0),
            max: Vec3::new(20.0, 30.0, 45.0),
        }
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        let d = a - b;
        d.x.abs().max(d.y.abs()).max(d.z.abs()) < 1e-9
    }

    /// A box along the axes comes back as it was given, exactly, from any of its corners.
    #[test]
    fn a_box_along_the_axes_is_its_bounds() {
        let b = block();
        let want = CornerBox {
            bounds: b,
            placed: None,
        };
        assert_eq!(corner_box(corners(&b)), Some(want));
        // From the greatest corner, its neighbours in another order.
        let [_, x, y, z] = corners(&Aabb3 {
            min: b.max,
            max: b.min,
        });
        assert_eq!(corner_box([b.max, z, x, y]), Some(want));
    }

    /// Turned, it keeps its size, 40 by 40 by 50, and stands where its points were carried to.
    #[test]
    fn a_turned_box_keeps_its_size() {
        let b = block();
        let m = rotation([3.0, 4.0, 5.0], [1.0, 2.0, 2.0], 0.7).unwrap();
        let points = corners(&b).map(|p| Vec3::from(apply_point(&m, p.into())));
        for order in [[0, 1, 2, 3], [0, 2, 1, 3]] {
            let turned = corner_box(order.map(|i: usize| points[i])).unwrap();
            assert!((turned.bounds.volume() - 80_000.0).abs() < 1e-6);
            let placed = turned.placed.unwrap();
            // The corner opposite the first one.
            let far = turned.bounds.image_bounds(|p| p);
            let far = Vec3::new(far.max.x, far.max.y, {
                if order[1] == 1 { far.max.z } else { far.min.z }
            });
            assert!(near(
                Vec3::from(apply_point(&placed, far.into())),
                Vec3::from(apply_point(&m, b.max.into()))
            ));
        }
    }

    /// Points that give no box.
    #[test]
    fn points_that_make_no_box_are_refused() {
        let [o, x, y, z] = corners(&block());
        for points in [
            [o, o, y, z],
            [o, x, x, z],
            [o, x, y + (x - o) * 0.1, z],
            [o, x, y, Vec3::new(f64::NAN, 0.0, 0.0)],
        ] {
            assert_eq!(corner_box(points), None, "{points:?}");
        }
    }

    #[test]
    fn a_box_grown_by_its_room_is_the_outer_box() {
        let inner = Aabb3 {
            min: Vec3::new(1.0, 2.0, 3.0),
            max: Vec3::new(4.0, 5.0, 6.0),
        };
        let by = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let outer = inner.grown(by);
        assert_eq!(outer.min, Vec3::new(0.0, -1.0, -2.0));
        assert_eq!(outer.max, Vec3::new(6.0, 9.0, 12.0));
        assert_eq!(inner.room_in(&outer), by);
        assert_eq!(outer.room_in(&inner), by.map(|b| -b));
    }
}
