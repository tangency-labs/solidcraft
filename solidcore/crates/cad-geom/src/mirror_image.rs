//! Whether one planar curve lies on the mirror image of another, told from the points that define
//! them: a sketch asks it before it draws a mirror image a second time.

use crate::prelude::*;
use cad_values::Vec2;

/// Which defining point of one curve lies on the image of each defining point of another, when
/// both list their points in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageOrder {
    /// The point that lies on the image of the first one.
    pub first: usize,
    /// The curve runs the other way than the image does.
    pub reversed: bool,
}

impl ImageOrder {
    /// The point that lies on image `index`, of `count` points.
    #[must_use]
    pub fn point(self, index: usize, count: usize) -> usize {
        let count = count.max(1);
        let index = index % count;
        let on = if self.reversed { count - index } else { index };
        (self.first % count + on) % count
    }
}

/// `p` across the line through `on` along the unit vector `along`.
#[must_use]
pub fn across(p: Vec2, on: Vec2, along: Vec2) -> Vec2 {
    opposite(p, on + along * (p - on).dot(along))
}

/// `p` on the other side of `centre`, as far away.
#[must_use]
pub fn opposite(p: Vec2, centre: Vec2) -> Vec2 {
    centre * 2.0 - p
}

/// The two points lie within `tol` of each other. A point that is not finite lies near none.
#[must_use]
pub fn same_place(a: Vec2, b: Vec2, tol: f64) -> bool {
    (a - b).len() < tol
}

/// The orders in which `points` lie on `images`, each within `tol`: from the first to the last or
/// back, and for a `closed` curve from any of its points round either way. None when the counts
/// differ or there is no point.
pub fn image_orders<'a>(
    images: &'a [Vec2],
    points: &'a [Vec2],
    closed: bool,
    tol: f64,
) -> impl Iterator<Item = ImageOrder> + 'a {
    let count = if images.len() == points.len() {
        points.len()
    } else {
        0
    };
    (0..count)
        .flat_map(|first| [false, true].map(|reversed| ImageOrder { first, reversed }))
        .filter(move |order| closed || order.first == if order.reversed { count - 1 } else { 0 })
        .filter(move |order| {
            images.iter().enumerate().all(|(index, image)| {
                points
                    .get(order.point(index, count))
                    .is_some_and(|point| same_place(*image, *point, tol))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over_y(points: &[(f64, f64)]) -> Vec<Vec2> {
        points
            .iter()
            .map(|&(x, y)| across(Vec2::new(x, y), Vec2::new(0.0, 7.0), Vec2::new(0.0, 1.0)))
            .collect()
    }

    fn at(points: &[(f64, f64)]) -> Vec<Vec2> {
        points.iter().map(|&(x, y)| Vec2::new(x, y)).collect()
    }

    #[test]
    fn a_curve_symmetric_about_the_line_is_its_own_image_run_backwards() {
        let bow = [(-10.0, 0.0), (-4.0, 3.0), (4.0, 3.0), (10.0, 0.0)];
        let orders: Vec<_> = image_orders(&over_y(&bow), &at(&bow), false, 1e-6).collect();
        assert_eq!(
            orders,
            [ImageOrder {
                first: 3,
                reversed: true
            }]
        );
        assert_eq!([0, 1, 2, 3].map(|i| orders[0].point(i, 4)), [3, 2, 1, 0]);
    }

    #[test]
    fn a_curve_beside_the_line_is_the_image_of_its_twin_only() {
        let (right, left) = ([(2.0, 0.0), (5.0, 1.0)], [(-2.0, 0.0), (-5.0, 1.0)]);
        let twin: Vec<_> = image_orders(&over_y(&right), &at(&left), false, 1e-6).collect();
        assert_eq!(
            twin,
            [ImageOrder {
                first: 0,
                reversed: false
            }]
        );
        assert_eq!(
            image_orders(&over_y(&right), &at(&right), false, 1e-6).count(),
            0
        );
        assert_eq!(
            image_orders(&over_y(&right), &at(&left[..1]), false, 1e-6).count(),
            0
        );
        assert_eq!(image_orders(&[], &[], true, 1e-6).count(), 0);
    }

    #[test]
    fn a_closed_curve_may_start_at_any_of_its_points() {
        let kite = [(0.0, 5.0), (3.0, 0.0), (0.0, -9.0), (-3.0, 0.0)];
        let turned = [(0.0, -9.0), (-3.0, 0.0), (0.0, 5.0), (3.0, 0.0)];
        let orders: Vec<_> = image_orders(&over_y(&kite), &at(&turned), true, 1e-6).collect();
        assert_eq!(
            orders,
            [ImageOrder {
                first: 2,
                reversed: true
            }]
        );
        assert_eq!(
            image_orders(&over_y(&kite), &at(&turned), false, 1e-6).count(),
            0
        );
        let out = [(f64::NAN, 0.0), (3.0, 0.0)];
        assert_eq!(image_orders(&at(&out), &at(&out), true, 1e-6).count(), 0);
    }
}
