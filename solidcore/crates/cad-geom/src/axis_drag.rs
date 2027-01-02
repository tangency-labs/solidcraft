//! How far a point goes along an axis when the pointer drags it on screen.
//!
//! What the drag does is worked out once, at the press, from the view as it is then: the way the
//! point moves on screen, the length one display point is worth, and how perspective changes that
//! length on the way. The pointer's travel alone then gives the length, so a press beside the
//! point adds nothing, and the travel back to the press gives exactly zero.
//!
//! An axis that points almost at the viewer has no usable way on screen: one display point would
//! be worth any length. Such an axis is dragged along a screen direction the caller chooses, at
//! the scale of the point's own depth.

use crate::vector::{cross, dot, length, scaled, sub};

/// World to screen: a column-major homogeneous matrix (its y up) and the view's width and height
/// in display points. Screen directions run right and down.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    /// World-to-clip transform.
    pub matrix: [[f64; 4]; 4],
    /// Width and height of the view, in display points.
    pub size: [f64; 2],
}

impl Screen {
    /// The clip coordinates x, y and w of a point (`w` = 1) or a direction (`w` = 0).
    fn clip(&self, [x, y, z]: [f64; 3], w: f64) -> [f64; 3] {
        let row = |r: fn(&[f64; 4]) -> f64| {
            let [a, b, c, d] = &self.matrix;
            r(a) * x + r(b) * y + r(c) * z + r(d) * w
        };
        [row(|c| c[0]), row(|c| c[1]), row(|c| c[3])]
    }

    /// The view direction, scaled to the depth it adds: zero in a parallel view.
    fn depth(&self) -> [f64; 3] {
        let [a, b, c, _] = &self.matrix;
        [a[3], b[3], c[3]]
    }

    /// The model length one display point covers across the view at the depth `w`.
    fn pixel(&self, w: f64) -> f64 {
        let [a, b, c, _] = &self.matrix;
        let (right, depth) = ([a[0], b[0], c[0]], self.depth());
        // An off-centre view adds a share of the depth to x; the scale across the view is the rest.
        let square = dot(depth, depth);
        let across = if square > 0.0 {
            sub(right, scaled(depth, dot(right, depth) / square))
        } else {
            right
        };
        w / (length(across) * 0.5 * self.size[0])
    }
}

/// A drag of a point along an axis, as settled at the press.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisDrag {
    /// The unit screen direction that takes the point along the axis.
    toward: [f64; 2],
    /// The length one display point of travel is worth at the point.
    rate: f64,
    /// How fast that length changes on the way, per display point: 0 in a parallel view.
    bend: f64,
    /// The most one display point is ever worth.
    most: f64,
    /// Whether the axis points almost at the viewer, so the drag runs along the caller's direction.
    facing: bool,
}

impl AxisDrag {
    /// The drag of the point `at` along the unit `axis` in the view `screen`.
    ///
    /// `least` is the sine of the smallest angle between the axis and the view at which the point
    /// is still dragged along the axis's own way on screen. Nearer the view direction the drag runs
    /// along the unit screen direction `facing` instead. In perspective that is the direction the
    /// view looks in, so a point off the middle counts as the middle does, and also the line of
    /// sight to the point, on which the axis has no way on screen either. One display point is then
    /// never worth more than `1 / least` of the length it covers across the view at the point's
    /// depth.
    ///
    /// `None` when the point is not in front of the viewer or the view is degenerate.
    pub fn new(
        screen: &Screen,
        at: impl Into<[f64; 3]>,
        axis: impl Into<[f64; 3]>,
        least: f64,
        facing: [f64; 2],
    ) -> Option<Self> {
        let axis = axis.into();
        let [x, y, w] = screen.clip(at.into(), 1.0);
        let [dx, dy, dw] = screen.clip(axis, 0.0);
        if !(w > 1e-9 && least > 0.0) {
            return None;
        }
        let pixel = screen.pixel(w);
        let [width, height] = screen.size;
        // How the point starts to move on screen, in display points per unit of length.
        let way = [
            (dx - x / w * dw) / w * 0.5 * width,
            (y / w * dw - dy) / w * 0.5 * height,
        ];
        let speed = (way[0] * way[0] + way[1] * way[1]).sqrt();
        if !(pixel.is_finite() && pixel > 0.0 && speed.is_finite()) {
            return None;
        }
        // In a parallel view `speed * pixel` is the sine of the angle to the view.
        let depth = screen.depth();
        let along_view = length(cross(axis, depth)) < least * length(depth);
        let drag = if along_view || speed * pixel < least {
            Self {
                toward: facing,
                rate: pixel,
                bend: 0.0,
                most: pixel,
                facing: true,
            }
        } else {
            let rate = 1.0 / speed;
            Self {
                toward: [way[0] * rate, way[1] * rate],
                rate,
                bend: dw / w * rate,
                most: pixel / least,
                facing: false,
            }
        };
        Some(drag)
    }

    /// The unit screen direction the point goes in as its length along the axis grows.
    pub fn toward(&self) -> [f64; 2] {
        self.toward
    }

    /// Whether the axis points almost at the viewer, so the drag runs along the direction the
    /// caller chose for that.
    pub fn facing(&self) -> bool {
        self.facing
    }

    /// The length along the axis for the pointer's travel on screen since the press.
    ///
    /// The point stays under the pointer, in perspective too: a travel `s` along the axis's way on
    /// screen is the length `s·rate / (1 - s·bend)`. Towards the axis's vanishing point that grows
    /// without bound, so from where one display point is worth the most it may, it goes on evenly.
    pub fn along(&self, travel: [f64; 2]) -> f64 {
        let s = travel[0] * self.toward[0] + travel[1] * self.toward[1];
        let left = 1.0 - s * self.bend;
        // One display point is worth rate / left² here, so `most` at this share.
        let end = (self.rate / self.most).sqrt();
        if left >= end || self.bend == 0.0 {
            return s * self.rate / left;
        }
        let even = (1.0 - end) / self.bend;
        even * self.rate / end + (s - even) * self.most
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    const UP_LEFT: [f64; 2] = [
        -std::f64::consts::FRAC_1_SQRT_2,
        -std::f64::consts::FRAC_1_SQRT_2,
    ];

    /// The sine of 10 degrees.
    fn least() -> f64 {
        10f64.to_radians().det_sin()
    }

    /// A view 1280 x 720 along -z from z = 150: a parallel one of 0.25 a display point, or a
    /// perspective one of 0.25 a display point at z = 0.
    fn view(perspective: bool) -> Screen {
        let (sx, sy) = (2.0 / (1280.0 * 0.25), 2.0 / (720.0 * 0.25));
        let matrix = if perspective {
            [
                [sx * 150.0, 0.0, 0.0, 0.0],
                [0.0, sy * 150.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, -1.0],
                [0.0, 0.0, 0.0, 150.0],
            ]
        } else {
            [
                [sx, 0.0, 0.0, 0.0],
                [0.0, sy, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
        };
        Screen {
            matrix,
            size: [1280.0, 720.0],
        }
    }

    fn on_screen(screen: &Screen, p: [f64; 3]) -> [f64; 2] {
        let [x, y, w] = screen.clip(p, 1.0);
        [x / w * 640.0, -y / w * 360.0]
    }

    /// The unit axis `degrees` off the view direction, away from the viewer or towards it.
    fn axis(degrees: f64, away: bool) -> [f64; 3] {
        let (s, c) = (
            degrees.to_radians().det_sin(),
            degrees.to_radians().det_cos(),
        );
        [s, 0.0, if away { -c } else { c }]
    }

    #[test]
    fn a_hundred_points_straight_at_the_viewer_are_worth_a_hundred_across_the_view() {
        for perspective in [false, true] {
            // In the middle of the view and off it, where the line of sight is 21 degrees out.
            for (away, at) in [
                (false, [0.0; 3]),
                (true, [0.0; 3]),
                (true, [-50.0, 30.0, 0.0]),
            ] {
                let drag = AxisDrag::new(&view(perspective), at, axis(0.0, away), least(), UP_LEFT)
                    .unwrap();
                assert!(drag.facing());
                assert_eq!(drag.toward(), UP_LEFT);
                let moved = drag.along(UP_LEFT.map(|c| c * 100.0));
                assert!(
                    (moved - 25.0).abs() < 1e-9,
                    "perspective {perspective}: {moved}"
                );
                assert_eq!(drag.along([0.0; 2]), 0.0);
            }
        }
    }

    #[test]
    fn the_point_stays_under_the_pointer() {
        for perspective in [false, true] {
            for degrees in [15.0, 40.0, 54.7, 90.0, 120.0] {
                let screen = view(perspective);
                let (at, n) = ([7.0, -4.0, 5.0], axis(degrees, true));
                let drag = AxisDrag::new(&screen, at, n, least(), UP_LEFT).unwrap();
                assert!(!drag.facing());
                let from = on_screen(&screen, at);
                for t in [-20.0, -3.0, 0.5, 12.0] {
                    let to = on_screen(&screen, [0, 1, 2].map(|k: usize| at[k] + n[k] * t));
                    let moved = drag.along([to[0] - from[0], to[1] - from[1]]);
                    assert!(
                        (moved - t).abs() < 1e-9,
                        "perspective {perspective}, {degrees} degrees: {moved} for {t}"
                    );
                }
            }
        }
    }

    /// From 0 to 90 degrees, off centre too, one display point is worth at most `1 / least` of what
    /// it covers across the view, however far the drag goes, and the length only ever grows.
    #[test]
    fn no_display_point_is_worth_more_than_the_limit() {
        for perspective in [false, true] {
            for tenth in 0..=1800 {
                for at in [[0.0; 3], [40.0, 20.0, 0.0]] {
                    let n = axis(f64::from(tenth) / 10.0, true);
                    let drag = AxisDrag::new(&view(perspective), at, n, least(), UP_LEFT).unwrap();
                    let [x, y] = drag.toward();
                    let length = |s: i32| drag.along([x * f64::from(s), y * f64::from(s)]);
                    for s in -600..600 {
                        let step = length(s + 1) - length(s);
                        assert!(
                            step > 0.0 && step <= 0.25 / least() + 1e-9,
                            "perspective {perspective}, {tenth} tenths, point {s}: {step}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_off_centre_view_has_the_same_scale() {
        // The view shifted by a share of the depth, as a window beside a panel shows it.
        let mut screen = view(true);
        for column in &mut screen.matrix {
            column[0] += 0.3 * column[3];
        }
        let drag = AxisDrag::new(&screen, [0.0; 3], axis(0.0, true), least(), UP_LEFT).unwrap();
        let moved = drag.along(UP_LEFT.map(|c| c * 100.0));
        assert!(drag.facing() && (moved - 25.0).abs() < 1e-9, "{moved}");
    }

    #[test]
    fn a_point_behind_the_viewer_has_no_drag() {
        assert_eq!(
            AxisDrag::new(
                &view(true),
                [0.0, 0.0, 151.0],
                axis(40.0, true),
                least(),
                UP_LEFT
            ),
            None
        );
        let empty = Screen {
            size: [0.0; 2],
            ..view(false)
        };
        assert_eq!(
            AxisDrag::new(&empty, [0.0; 3], axis(40.0, true), least(), UP_LEFT),
            None
        );
        assert_eq!(
            AxisDrag::new(
                &view(false),
                [f64::NAN; 3],
                axis(40.0, true),
                least(),
                UP_LEFT
            ),
            None
        );
    }
}
