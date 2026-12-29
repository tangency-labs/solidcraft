//! Where a GD&T frame's or datum feature's leader meets the line it marks (#26059), and a datum
//! feature's filled triangle: paper maths for the drawing's GD&T, in paper millimetres.

use solidcraft_geom::paper::Item;
use solidcraft_math::{Loop2, Region2, Seg2, Vec2, Vec2Geom};

/// Where a leader from `toward` meets the straight piece `a`..`b` square to it: its nearest point,
/// kept `keep` (a part of the piece's length, 0 to 0.5) off each end so it never reads as pointing
/// at the next line. None when the piece has no length, or when `middle` (the piece's own middle as
/// the caller found it) is off the line through `a` and `b`: the piece is curved, and its middle is
/// the leader's end.
pub fn foot_on_line(a: Vec2, b: Vec2, middle: Vec2, toward: Vec2, keep: f64) -> Option<Vec2> {
    let run = b - a;
    let length = run.len();
    if !(length > 1e-9) || !(0.0..=0.5).contains(&keep) {
        return None;
    }
    if ((middle - a).cross(run) / length).abs() > 1e-6 * length.max(1.0) {
        return None;
    }
    let t = ((toward - a).dot(run) / (length * length)).clamp(keep, 1.0 - keep);
    Some(a + run * t)
}

/// Where a datum feature's triangle sits on a dimension drawn with the dimension `lines` (each a run
/// of points): the point of them nearest `toward`, the datum's box. None when no line has a piece
/// with length, or a point is not a number.
pub fn foot_on_dimension(lines: &[Vec<Vec2>], toward: Vec2) -> Option<Vec2> {
    solidcraft_math::nearest_on_polylines(lines, toward)
}

/// Where a datum's leader leaves the box `min`..`max` for its triangle at `to`: `side`, the place a
/// leader leaves it, or, when that is too near for a leader (twice the triangle's `size_mm`), the
/// box's point nearest `to`, its corners included. The triangle then points square at the box and
/// stays outside it, where one aimed at the middle of a side from beside a corner would cross the
/// box's outline.
pub fn datum_box_point(min: Vec2, max: Vec2, to: Vec2, side: Vec2, size_mm: f64) -> Vec2 {
    if side.dist(to) > 2.0 * size_mm || min.x > max.x || min.y > max.y {
        return side;
    }
    Vec2::new(to.x.clamp(min.x, max.x), to.y.clamp(min.y, max.y))
}

/// A datum feature's filled triangle on the line it marks at `at`, its base across the leader coming
/// from `from` and its apex `size_mm` towards it, and the leader's line from the apex to `from`, that
/// `width_mm` wide. A box close to its line keeps the triangle, which is what shows the feature it
/// names (#31808): the leader is whatever is left between the apex and `from`, and is left out when
/// nothing is; nearer than `size_mm`, the triangle keeps its base and is as high as the room there
/// is, so it ends at the box. None when `from` is at `at`, or a size isn't a finite positive number.
pub fn datum_triangle(at: Vec2, from: Vec2, size_mm: f64, width_mm: f64) -> Option<Vec<Item>> {
    let along = (from - at).normalized()?;
    if !(size_mm.is_finite() && size_mm > 0.0 && width_mm.is_finite() && width_mm > 0.0) {
        return None;
    }
    let room = at.dist(from);
    let height = size_mm.min(room);
    let across = along.perp() * size_mm;
    let apex = at + along * height;
    // Anticlockwise, as every filled region on paper is.
    let triangle = Item::Fill { region: Region2 { outer: Loop2::polygon(&[at - across, apex, at + across]), holes: Vec::new() } };
    let mut items = vec![triangle];
    if room - height > 1e-9 {
        items.push(Item::Stroke { path: vec![Seg2::Line { a: apex, b: from }], closed: false, width_mm, pattern: None, layer: None });
    }
    Some(items)
}

#[cfg(test)]
#[path = "gdt_leader_tests.rs"]
mod tests;
