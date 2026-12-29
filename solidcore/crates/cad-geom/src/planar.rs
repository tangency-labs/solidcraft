//! Rectangles drawn in a sketch's plane, on `[x, y]` pairs.

use crate::det::{self, DetMath};
use crate::vec_geom::Vec2Geom;
use cad_values::Vec2;

/// The opposite corner of an axis-aligned rectangle, from its anchor and cursor. Width and height
/// are full side lengths, including when the anchor is the centre. A square uses the larger cursor
/// extent, or the single supplied size. Two supplied sizes take priority over `square`. Cursor
/// coordinates equal to the anchor choose the positive direction. A normal rectangle may have a
/// collapsed extent while the cursor is still being placed. `None` for numbers that are not
/// finite, sizes not positive, overflow or a collapsed square.
#[must_use]
pub fn rectangle_corner(
    [ax, ay]: [f64; 2],
    [hx, hy]: [f64; 2],
    centered: bool,
    square: bool,
    width: Option<f64>,
    height: Option<f64>,
) -> Option<[f64; 2]> {
    if ![ax, ay, hx, hy].iter().all(|v| v.is_finite())
        || !width
            .into_iter()
            .chain(height)
            .all(|v| v.is_finite() && v > 0.0)
    {
        return None;
    }
    let (dx, dy) = (hx - ax, hy - ay);
    if !(dx.is_finite() && dy.is_finite()) {
        return None;
    }
    let scale = if centered { 0.5 } else { 1.0 };
    let (mut x, mut y) = (
        width.map_or_else(|| dx.abs(), |w| w * scale),
        height.map_or_else(|| dy.abs(), |h| h * scale),
    );
    if square && !(width.is_some() && height.is_some()) {
        let side = width.or(height).map_or_else(|| x.max(y), |s| s * scale);
        (x, y) = (side, side);
    }
    let corner = [
        ax + if dx < 0.0 { -x } else { x },
        ay + if dy < 0.0 { -y } else { y },
    ];
    let [cx, cy] = corner;
    (corner.iter().all(|v| v.is_finite()) && (!square || (cx != ax && cy != ay))).then_some(corner)
}

/// The corners of the axis-aligned rectangle from `a` to the opposite corner `b`, in order round it
/// from `a`; `centered` takes `a` as the centre instead, and starts at the corner opposite `b`.
/// `None` for numbers that are not finite or a side without a length.
#[must_use]
pub fn rectangle_corners(a: [f64; 2], b: [f64; 2], centered: bool) -> Option<[[f64; 2]; 4]> {
    let [bx, by] = b;
    let [ax, ay] = if centered {
        [a[0] * 2.0 - bx, a[1] * 2.0 - by]
    } else {
        a
    };
    let corners = [[ax, ay], [bx, ay], [bx, by], [ax, by]];
    (corners.iter().flatten().all(|v| v.is_finite()) && ax != bx && ay != by).then_some(corners)
}

/// The closed outline of a rectangle with `corners` in order round it, each rounded by `radius`
/// (clamped to fit) and drawn as `steps` chords (at least one), its first point repeated last. For a
/// preview: the points lie on the arcs. A collapsed rectangle gives its own corners. `None` for
/// numbers that are not finite.
#[must_use]
pub fn rounded_rectangle_outline(
    corners: [[f64; 2]; 4],
    radius: f64,
    steps: u32,
) -> Option<Vec<[f64; 2]>> {
    let [a, b, c, d] = corners.map(Vec2::from);
    let (along, across) = (b - a, d - a);
    let (length, height) = (along.len(), across.len());
    if !(corners.iter().flatten().all(|v| v.is_finite())
        && length.is_finite()
        && height.is_finite())
    {
        return None;
    }
    let (Some(u), Some(v)) = (along.normalized(), across.normalized()) else {
        return Some([a, b, c, d, a].map(|p| [p.x, p.y]).to_vec());
    };
    let r = if radius.is_finite() {
        radius.clamp(0.0, 0.5 * length.min(height))
    } else {
        0.0
    };
    let steps = steps.max(1);
    let mut points = Vec::new();
    // Each corner with the directions out of it: the side before it, then the side after it.
    for (corner, before, after) in [(a, v, u), (b, -u, v), (c, -v, -u), (d, u, -v)] {
        let centre = corner + (before + after) * r;
        for i in 0..=steps {
            let turn = std::f64::consts::FRAC_PI_2 * f64::from(i) / f64::from(steps);
            let (sin, cos) = turn.det_sin_cos();
            points.push(centre - (after * cos + before * sin) * r);
        }
    }
    points.extend(points.first().copied());
    Some(points.into_iter().map(|p| [p.x, p.y]).collect())
}

struct RectangleFrame {
    edge: [f64; 2],
    cursor: [f64; 2],
    normal: [f64; 2],
    length: f64,
    height: f64,
}

fn rectangle_frame(a: [f64; 2], b: [f64; 2], h: [f64; 2]) -> Option<RectangleFrame> {
    if !a.iter().chain(&b).chain(&h).all(|v| v.is_finite()) {
        return None;
    }
    let ([ax, ay], [bx, by], [hx, hy]) = (a, b, h);
    let (dx, dy, vx, vy) = (bx - ax, by - ay, hx - ax, hy - ay);
    let length = det::hypot(dx, dy);
    if !(length.is_finite() && length > 0.0 && vx.is_finite() && vy.is_finite()) {
        return None;
    }
    let (nx, ny) = (-dy / length, dx / length);
    let height = nx * vx + ny * vy;
    height.is_finite().then_some(RectangleFrame {
        edge: [dx, dy],
        cursor: [vx, vy],
        normal: [nx, ny],
        length,
        height,
    })
}

/// A three-point rectangle's base length and signed perpendicular cursor height. A cursor on the
/// base may have zero height. `None` for a zero base, numbers that are not finite or overflow.
#[must_use]
pub fn rectangle_three_point_dimensions(
    a: [f64; 2],
    b: [f64; 2],
    h: [f64; 2],
) -> Option<(f64, f64)> {
    rectangle_frame(a, b, h).map(|frame| (frame.length, frame.height))
}

/// The rectangle on the edge from `a` to `b`, with the cursor `h` choosing its perpendicular
/// height. A square keeps the edge and uses its quarter turn as the other side; otherwise the
/// height is the cursor's projection onto that quarter turn. The cursor chooses the side (exactly,
/// [`crate::exact::diff_products_sign`]); a cursor on the edge chooses its left for a square.
/// Corners `[a, b, far_from_b, far_from_a]`; `None` for numbers that are not finite, overflow or
/// collapsed geometry.
#[must_use]
pub fn rectangle_three_point(
    a: [f64; 2],
    b: [f64; 2],
    h: [f64; 2],
    square: bool,
) -> Option<[[f64; 2]; 4]> {
    let RectangleFrame {
        edge: [dx, dy],
        cursor: [vx, vy],
        normal: [nx, ny],
        height,
        ..
    } = rectangle_frame(a, b, h)?;
    let ([ax, ay], [bx, by]) = (a, b);
    // For a square the unnormalised quarter turn is exact when the base coordinates are exact.
    let (ox, oy) = if square {
        let sign = if crate::exact::diff_products_sign(dx, vy, dy, vx)? < 0 {
            -1.0
        } else {
            1.0
        };
        (-dy * sign, dx * sign)
    } else {
        if height == 0.0 {
            return None;
        }
        (nx * height, ny * height)
    };
    let far_b = [bx + ox, by + oy];
    let far_a = [ax + ox, ay + oy];
    let corners = [a, b, far_b, far_a];
    (corners.iter().flatten().all(|v| v.is_finite()) && far_b != b && far_a != a && far_b != far_a)
        .then_some(corners)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From a corner or from the centre, in any quadrant, starting opposite the corner given.
    #[test]
    fn rectangle_corners_run_round_from_the_far_corner() {
        assert_eq!(
            rectangle_corners([1.0, 2.0], [-3.0, 5.0], false),
            Some([[1.0, 2.0], [-3.0, 2.0], [-3.0, 5.0], [1.0, 5.0]])
        );
        assert_eq!(
            rectangle_corners([1.0, 2.0], [-3.0, 5.0], true),
            Some([[5.0, -1.0], [-3.0, -1.0], [-3.0, 5.0], [5.0, 5.0]])
        );
        for b in [
            [1.0, 9.0],
            [9.0, 2.0],
            [f64::NAN, 9.0],
            [f64::INFINITY, 9.0],
        ] {
            assert_eq!(rectangle_corners([1.0, 2.0], b, true), None, "{b:?}");
        }
    }

    /// A turned rectangle's outline: each point on a side or a round of the given radius, closed,
    /// in the order of the corners either way round; a radius too large is fitted, and a rectangle
    /// without a width keeps its corners.
    #[test]
    fn a_rounded_outline_lies_on_its_sides_and_rounds() {
        // 50 along (30, 40), 20 across.
        let corners = [[0.0, 0.0], [30.0, 40.0], [14.0, 52.0], [-16.0, 12.0]];
        let mirrored = [corners[0], corners[3], corners[2], corners[1]];
        for (corners, radius, r) in [
            (corners, 4.0, 4.0),
            (mirrored, 4.0, 4.0),
            (corners, 99.0, 10.0),
        ] {
            let outline = rounded_rectangle_outline(corners, radius, 8).unwrap_or_default();
            assert_eq!(outline.len(), 37);
            assert_eq!(outline.first(), outline.last());
            for p in &outline {
                // In the rectangle's own frame, from its middle.
                let (x, y) = (p[0] - 7.0, p[1] - 26.0);
                let (u, v) = ((0.6 * x + 0.8 * y).abs(), (0.6 * y - 0.8 * x).abs());
                let (du, dv) = (u - (25.0 - r), v - (10.0 - r));
                assert!(du > -1e-9 && dv > -1e-9, "{p:?} is not at a corner");
                assert!(
                    (du.max(0.0).det_hypot(dv.max(0.0)) - r).abs() < 1e-9,
                    "{p:?}"
                );
            }
        }
        let sharp = rounded_rectangle_outline(corners, f64::NAN, 0).unwrap_or_default();
        assert_eq!(sharp.len(), 9);
        assert!(sharp.iter().all(|p| corners.contains(p)));
        let flat = [[0.0, 0.0], [5.0, 0.0], [5.0, 0.0], [0.0, 0.0]];
        let closed = [flat[0], flat[1], flat[2], flat[3], flat[0]].to_vec();
        assert_eq!(rounded_rectangle_outline(flat, 1.0, 8), Some(closed));
        assert_eq!(rounded_rectangle_outline([[f64::NAN; 2]; 4], 1.0, 8), None);
    }
}
