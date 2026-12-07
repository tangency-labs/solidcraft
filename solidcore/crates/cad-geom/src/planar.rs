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
