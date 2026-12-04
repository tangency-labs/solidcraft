//! A section view's cutting line as its parent shows it (ISO 128-44): a narrow long-dash dotted line
//! through its points, wide for a short way at its ends and at each turn, an arrow at each end looking
//! the way the section looks, and the section's letter beyond each arrow. Sizes are fixed here until
//! the drafting profile (#4896) gives them.

use solidcraft_doc::drawing::cutting_line::ArrowSide;
use solidcraft_geom::paper::annotate::Leader;
use solidcraft_geom::paper::line::{LineGroup, LineKind};
use solidcraft_geom::paper::{Group, Item};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Seg2, Vec2};
use solidcraft_kernel::points::unit_direction;

use crate::drawing_dimension_paper::ARROW;

/// How far the wide line runs from each end and each turn, in paper mm.
const WIDE_MM: f64 = 5.0;
/// An arrow's length from the line's end to its tip, in paper mm.
const ARROW_MM: f64 = 7.0;
/// The gap between an arrow's tip and its letter, in paper mm (a detail's mark keeps the same).
const LETTER_GAP_MM: f64 = 2.0;

/// The items for a cutting line through `points` on paper, its arrows on `arrows`' side walked from
/// its first point, in line `group`, with `letter` (set round its own middle, `half` its size) beyond
/// each arrow. None when two points in a row are the same.
pub(super) fn items(points: &[Vec2], arrows: ArrowSide, group: LineGroup, letter: &Group, half: Vec2) -> Option<Vec<Item>> {
    let (narrow, wide) = (LineKind::Thin.width_mm(group), LineKind::Visible.width_mm(group));
    let segments: Vec<(Vec2, Vec2)> = points.windows(2).filter_map(|w| Some((*w.first()?, *w.get(1)?))).collect();
    let (&(a, b), &(c, d)) = (segments.first()?, segments.last()?);
    let mut items = Vec::new();
    for &(from, to) in &segments {
        let length = (to - from).len();
        if length <= 0.0 {
            return None;
        }
        let pattern = crate::drawing_view::chain_line(1, group, length);
        items.push(Item::Stroke { path: vec![Seg2::Line { a: from, b: to }], closed: false, width_mm: narrow, pattern: Some(pattern) });
        // Wide from both ends of every segment: the line's ends and both sides of each turn.
        let along = (to - from) * (WIDE_MM.min(length / 2.0) / length);
        for (at, way) in [(from, along), (to, -along)] {
            items.push(Item::Stroke { path: vec![Seg2::Line { a: at, b: at + way }], closed: false, width_mm: wide, pattern: None });
        }
    }
    // The arrows look across the end segments, to the left or right of the way the line is walked.
    // The kernel makes the way unit (apps compute no vector maths of their own).
    let across = |from: Vec2, to: Vec2| {
        let [x, y, _] = unit_direction([to.x - from.x, to.y - from.y, 0.0])?;
        let left = Vec2::new(x, y).perp();
        Some(if arrows == ArrowSide::Left { left } else { -left })
    };
    for (end, way) in [(a, across(a, b)?), (d, across(c, d)?)] {
        let tip = end + way * ARROW_MM;
        items.extend(Leader { points: vec![tip, end], landing_mm: None, terminator: ARROW, width_mm: narrow }.items().ok()?);
        // The letter's middle half its size further out, so its nearest side meets the gap.
        let at = tip + way * LETTER_GAP_MM + Vec2::new(way.x * half.x, way.y * half.y);
        items.extend(super::moved(letter, at).items);
    }
    Some(items)
}
