//! Rectangles drawn in a sketch's plane, on `[x, y]` pairs.

use crate::det;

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

/// A rectangle centred on `center`, symmetric in both directions, with one pair of sides
/// parallel to the ray from `center` to `side`. The full length of those sides is twice the
/// distance from `center` to `side`. The other pair lies on both sides of that ray; twice the
/// perpendicular distance from `across` to the ray is their full length. Corners
/// `[bottom_left, bottom_right, top_right, top_left]` in the frame whose x runs from `center`
/// towards `side` and whose y is a quarter turn to its left. `None` for numbers that are not
/// finite, a `side` at the centre, an `across` on the ray, overflow or collapsed geometry.
#[must_use]
pub fn rectangle_center_three_point(
    center: [f64; 2],
    side: [f64; 2],
    across: [f64; 2],
) -> Option<[[f64; 2]; 4]> {
    if !center
        .iter()
        .chain(&side)
        .chain(&across)
        .all(|v| v.is_finite())
    {
        return None;
    }
    let ([cx, cy], [sx, sy], [ax, ay]) = (center, side, across);
    let (dx, dy) = (sx - cx, sy - cy);
    // Collinearity is checked before normalising: rounding the normal's projection can leave a
    // tiny nonzero width for points that lie exactly on the ray.
    if crate::exact::diff_products_sign(dx, ay - cy, dy, ax - cx)? == 0 {
        return None;
    }
    let half_length = det::hypot(dx, dy);
    if !(half_length.is_finite() && half_length > 0.0) {
        return None;
    }
    let (nx, ny) = (-dy / half_length, dx / half_length);
    let half_width = (nx * (ax - cx) + ny * (ay - cy)).abs();
    if !(half_width.is_finite() && half_width > 0.0) {
        return None;
    }
    let (fx, fy) = (nx * half_width, ny * half_width);
    let corners = [
        [cx - dx - fx, cy - dy - fy],
        [cx + dx - fx, cy + dy - fy],
        [cx + dx + fx, cy + dy + fy],
        [cx - dx + fx, cy - dy + fy],
    ];
    let [q0, q1, q2, q3] = corners;
    (corners.iter().flatten().all(|v| v.is_finite())
        && q0 != q1
        && q1 != q2
        && q2 != q3
        && q3 != q0
        && q0 != q2
        && q1 != q3)
        .then_some(corners)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn center_three_point_rectangle_is_symmetric_in_both_directions() {
        let corners = rectangle_center_three_point([0.0, 0.0], [10.0, 0.0], [0.0, 3.0]).unwrap();
        for (got, want) in
            corners
                .into_iter()
                .zip([[-10.0, -3.0], [10.0, -3.0], [10.0, 3.0], [-10.0, 3.0]])
        {
            assert!(near(got, want), "{got:?} != {want:?}");
        }
        // The side of the width point does not matter: the rectangle is symmetric.
        let other = rectangle_center_three_point([0.0, 0.0], [10.0, 0.0], [0.0, -3.0]).unwrap();
        assert_eq!(corners, other);
        // The first point is the centre, wherever it is, and the rectangle turns with the first
        // point's ray.
        let moved = rectangle_center_three_point([5.0, -2.0], [5.0, 8.0], [9.0, -2.0]).unwrap();
        for (got, want) in
            moved
                .into_iter()
                .zip([[9.0, -12.0], [9.0, 8.0], [1.0, 8.0], [1.0, -12.0]])
        {
            assert!(near(got, want), "{got:?} != {want:?}");
        }
    }

    #[test]
    fn center_three_point_rectangle_turns_to_any_angle() {
        for deg in [30.0_f64, 135.0, -70.0, 210.0] {
            let (sin, cos) = det::sin_cos(deg.to_radians());
            let (half_length, half_width) = (8.0, 3.0);
            let center = [4.0, -3.0];
            let side = [center[0] + cos * half_length, center[1] + sin * half_length];
            let across = [center[0] - sin * half_width, center[1] + cos * half_width];
            let corners = rectangle_center_three_point(center, side, across).unwrap();
            // Opposite corners are reflections about the centre, and the side lengths are twice
            // the distances the two points set. Adjacent sides are perpendicular.
            let mid = |a: [f64; 2], b: [f64; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            assert!(
                near(mid(corners[0], corners[2]), center),
                "{deg}: {corners:?}"
            );
            assert!(
                near(mid(corners[1], corners[3]), center),
                "{deg}: {corners:?}"
            );
            let d = |a: [f64; 2], b: [f64; 2]| det::hypot(b[0] - a[0], b[1] - a[1]);
            assert!(
                (d(corners[0], corners[1]) - 2.0 * half_length).abs() < 1e-9,
                "{deg}"
            );
            assert!(
                (d(corners[1], corners[2]) - 2.0 * half_width).abs() < 1e-9,
                "{deg}"
            );
            let a = [corners[1][0] - corners[0][0], corners[1][1] - corners[0][1]];
            let b = [corners[2][0] - corners[1][0], corners[2][1] - corners[1][1]];
            assert!(
                (a[0] * b[0] + a[1] * b[1]).abs() < 1e-9,
                "{deg}: not square"
            );
        }
    }

    #[test]
    fn center_three_point_rectangle_refuses_degenerate_or_bad_numbers() {
        assert!(rectangle_center_three_point([0.0, 0.0], [0.0, 0.0], [1.0, 1.0]).is_none());
        assert!(rectangle_center_three_point([0.0, 0.0], [1.0, 0.0], [2.0, 0.0]).is_none());
        // Rotated collinear points stay collinear even though normalising rounds the projection.
        assert!(rectangle_center_three_point([0.0, 0.0], [3.0, 4.0], [6.0, 8.0]).is_none());
        assert!(rectangle_center_three_point([0.0, 0.0], [3.0, 4.0], [6.0, 9.0]).is_some());
        assert!(rectangle_center_three_point([f64::NAN, 0.0], [1.0, 0.0], [0.0, 1.0]).is_none());
        assert!(rectangle_center_three_point([0.0, 0.0], [1e308, 1e308], [0.0, 1.0]).is_none());
    }
}
