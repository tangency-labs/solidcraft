//! Planar layout of the additional columns beside a drawing border: each field's value cell
//! beside its caption, a designation cell in the border's upper-left corner, and the rules that
//! enclose and divide them. Applications choose which fields, captions and sizes a sheet has;
//! these functions turn those plain numbers into boxes and straight segments.

use cad_values::Vec2;

use crate::Aabb2;

/// One caption cell and its value cell in the columns beside a drawing border.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeColumn {
    /// The caption cell, farthest from the border.
    pub caption: Aabb2,
    /// The value cell, immediately beside the border.
    pub value: Aabb2,
}

/// The cells of the two column groups beside a drawing border: the upper group running down
/// from the border's top and the lower group running up from its bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgeColumns {
    /// Cells stacked downward from the border's top.
    pub top: Vec<EdgeColumn>,
    /// Cells stacked upward from the border's bottom.
    pub bottom: Vec<EdgeColumn>,
}

/// The straight rules of [`EdgeColumns`] and an optional corner cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgeRules {
    /// Closed outlines of the upper and lower column groups, in that order.
    pub outlines: Vec<Aabb2>,
    /// Rules inside the column groups: the vertical column split and each row boundary.
    pub dividers: Vec<[Vec2; 2]>,
    /// Rules of the same weight as the drawing border, from a corner cell's inset edges.
    pub border_dividers: Vec<[Vec2; 2]>,
}

/// A cell `width` wide and `height` high inside the upper-left corner of `border`, when the
/// border has room for it.
#[must_use]
pub fn upper_left_cell(border: Aabb2, width: f64, height: f64) -> Option<Aabb2> {
    let size = border.size();
    (size.x >= width && size.y >= height).then(|| Aabb2 {
        min: Vec2::new(border.min.x, border.max.y - height),
        max: Vec2::new(border.min.x + width, border.max.y),
    })
}

/// The length from `start` to `end` left after `clearance` at each end, never below zero.
#[must_use]
pub fn cleared_length(start: f64, end: f64, clearance: f64) -> f64 {
    (end - start - 2.0 * clearance).max(0.0)
}

/// The local box of a frame field: `along_mm` along the baseline and `across_mm` across it,
/// starting at the origin, with `clearance` taken from both ends of each side.
#[must_use]
pub fn field_box(along_mm: f64, across_mm: f64, clearance: f64) -> Aabb2 {
    Aabb2 {
        min: Vec2::ZERO,
        max: Vec2::new(
            cleared_length(0.0, along_mm, clearance),
            cleared_length(0.0, across_mm, clearance),
        ),
    }
}

/// The height of a block of `lines` one-row texts: the first is `cap_mm` high, each next one
/// `pitch_mm` below the one before.
#[must_use]
pub fn text_block_height(cap_mm: f64, pitch_mm: f64, lines: usize) -> f64 {
    cap_mm + pitch_mm * lines.saturating_sub(1) as f64
}

/// The cap height corresponding to `measured_pitch` when `reference_cap` has `reference_pitch`:
/// a fitted text's pitch scales back to the cap height that produced it.
#[must_use]
pub fn pitch_scaled_cap(reference_cap: f64, measured_pitch: f64, reference_pitch: f64) -> f64 {
    if reference_pitch > 0.0 {
        reference_cap * measured_pitch / reference_pitch
    } else {
        reference_cap
    }
}

/// The cap height that fits a one-row text into `room_mm` when it measured `measured_width_mm` at
/// `cap_mm`, never under `least_mm` and a hair under the exact ratio so rounding stays inside.
#[must_use]
pub fn cap_for_room(cap_mm: f64, measured_width_mm: f64, room_mm: f64, least_mm: f64) -> f64 {
    (cap_mm * room_mm / measured_width_mm.max(crate::vec_geom::EPS) * (1.0 - 1e-9)).max(least_mm)
}

/// The baseline anchor of a local text block `local` at `at`, placed about the centre of a frame
/// field whose untouched box starts at `origin` and whose frame is turned `angle` radians.
#[must_use]
pub fn turned_block_anchor(origin: Vec2, angle: f64, local: Aabb2, at: Vec2) -> Vec2 {
    crate::label_place::turned_point_about(origin, angle, local.center(), at)
}

/// Columns left of `border`: `caption_width` for the captions and `value_width` for the values,
/// with `top_heights` stacked downward from the border's top and `bottom_heights` stacked upward
/// from its bottom.
#[must_use]
pub fn edge_columns(
    border: Aabb2,
    caption_width: f64,
    value_width: f64,
    top_heights: &[f64],
    bottom_heights: &[f64],
) -> EdgeColumns {
    let split = border.min.x - value_width;
    let left = border.min.x - (value_width + caption_width);
    let (x0, x1) = (left, split);
    let mut top = Vec::with_capacity(top_heights.len());
    let mut y = border.max.y;
    for &height in top_heights {
        let low = y - height;
        top.push(EdgeColumn {
            caption: Aabb2 {
                min: Vec2::new(x0, low),
                max: Vec2::new(x1, y),
            },
            value: Aabb2 {
                min: Vec2::new(split, low),
                max: Vec2::new(border.min.x, y),
            },
        });
        y = low;
    }
    let mut bottom = Vec::with_capacity(bottom_heights.len());
    let mut y = border.min.y;
    for &height in bottom_heights {
        let high = y + height;
        bottom.push(EdgeColumn {
            caption: Aabb2 {
                min: Vec2::new(x0, y),
                max: Vec2::new(x1, high),
            },
            value: Aabb2 {
                min: Vec2::new(split, y),
                max: Vec2::new(border.min.x, high),
            },
        });
        y = high;
    }
    EdgeColumns { top, bottom }
}

/// The outlines and rules of `columns` beside `border`, with the inset edges of
/// `upper_left_cell` when a corner cell is given.
#[must_use]
pub fn edge_rules(border: Aabb2, columns: &EdgeColumns, corner: Option<Aabb2>) -> EdgeRules {
    let mut rules = EdgeRules::default();
    let left = columns
        .top
        .first()
        .or_else(|| columns.bottom.first())
        .map_or(border.min.x, |column| column.caption.min.x);
    let split = columns
        .top
        .first()
        .or_else(|| columns.bottom.first())
        .map_or(border.min.x, |column| column.value.min.x);
    for group in [&columns.top, &columns.bottom] {
        let Some(first) = group.first() else { continue };
        let mut low = first.caption.min.y;
        let mut high = first.caption.max.y;
        for column in group {
            low = low.min(column.caption.min.y);
            high = high.max(column.caption.max.y);
        }
        rules.outlines.push(Aabb2 {
            min: Vec2::new(left, low),
            max: Vec2::new(border.min.x, high),
        });
        rules
            .dividers
            .push([Vec2::new(split, low), Vec2::new(split, high)]);
    }
    for column in columns.top.iter().skip(1) {
        let y = column.caption.max.y;
        rules
            .dividers
            .push([Vec2::new(left, y), Vec2::new(border.min.x, y)]);
    }
    for column in columns
        .bottom
        .iter()
        .take(columns.bottom.len().saturating_sub(1))
    {
        let y = column.caption.max.y;
        rules
            .dividers
            .push([Vec2::new(left, y), Vec2::new(border.min.x, y)]);
    }
    if let Some(corner) = corner {
        rules.border_dividers.push([
            Vec2::new(corner.max.x, corner.min.y),
            Vec2::new(corner.max.x, border.max.y),
        ]);
        rules.border_dividers.push([
            Vec2::new(border.min.x, corner.min.y),
            Vec2::new(corner.max.x, corner.min.y),
        ]);
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An A3 drawing border with a 20 mm filing margin and 5 mm other margins.
    fn border() -> Aabb2 {
        Aabb2 {
            min: Vec2::new(20.0, 5.0),
            max: Vec2::new(415.0, 292.0),
        }
    }

    fn line(a: [f64; 2], b: [f64; 2]) -> [Vec2; 2] {
        [Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1])]
    }

    #[test]
    fn columns_pair_each_caption_with_its_value_and_stack_from_both_edges() {
        let columns = edge_columns(border(), 5.0, 7.0, &[60.0, 60.0], &[25.0, 35.0]);
        let top = &columns.top;
        assert_eq!(top.len(), 2);
        assert_eq!((top[0].caption.min.x, top[0].caption.max.x), (8.0, 13.0));
        assert_eq!((top[0].value.min.x, top[0].value.max.x), (13.0, 20.0));
        assert_eq!((top[0].caption.min.y, top[0].caption.max.y), (232.0, 292.0));
        assert_eq!(top[0].caption.min.y, top[0].value.min.y);
        assert_eq!((top[1].caption.min.y, top[1].caption.max.y), (172.0, 232.0));
        let bottom = &columns.bottom;
        assert_eq!(bottom.len(), 2);
        assert_eq!(
            (bottom[0].caption.min.y, bottom[0].caption.max.y),
            (5.0, 30.0)
        );
        assert_eq!(
            (bottom[1].caption.min.y, bottom[1].caption.max.y),
            (30.0, 65.0)
        );
        assert_eq!(bottom[1].caption.min.x, top[0].caption.min.x);
        assert_eq!(bottom[1].value.max.x, top[0].value.max.x);
    }

    #[test]
    fn an_upper_left_cell_is_inset_from_the_border_and_needs_room() {
        assert_eq!(
            upper_left_cell(border(), 70.0, 14.0),
            Some(Aabb2 {
                min: Vec2::new(20.0, 278.0),
                max: Vec2::new(90.0, 292.0),
            })
        );
        assert_eq!(upper_left_cell(border(), 396.0, 14.0), None);
        assert_eq!(upper_left_cell(border(), 70.0, 288.0), None);
    }

    #[test]
    fn cleared_frame_boxes_and_text_blocks_measure_their_limits() {
        assert_eq!(cleared_length(5.0, 30.0, 0.4), 24.2);
        assert_eq!(cleared_length(0.0, 0.5, 0.4), 0.0);
        assert_eq!(
            field_box(25.0, 5.0, 0.4),
            Aabb2 {
                min: Vec2::ZERO,
                max: Vec2::new(24.2, 4.2),
            }
        );
        assert!((text_block_height(2.5, 4.0, 3) - 10.5).abs() < 1e-12);
        assert_eq!(text_block_height(2.5, 4.0, 0), 2.5);
        assert_eq!(pitch_scaled_cap(2.5, 4.0, 4.0), 2.5);
        assert_eq!(pitch_scaled_cap(2.5, 3.2, 4.0), 2.0);
        assert_eq!(pitch_scaled_cap(2.5, 3.2, 0.0), 2.5);
        let fitted = cap_for_room(2.5, 28.0, 24.2, 0.02);
        assert!(
            (fitted - 2.5 * 24.2 / 28.0 * (1.0 - 1e-9)).abs() < 1e-12,
            "{fitted}"
        );
        assert_eq!(cap_for_room(2.5, 1000.0, 1.0, 0.02), 0.02);
        assert_eq!(cap_for_room(2.5, 28.0, 24.2, 3.0), 3.0);
        let local = Aabb2 {
            min: Vec2::ZERO,
            max: Vec2::new(24.2, 4.2),
        };
        let anchor = turned_block_anchor(Vec2::new(10.0, 20.0), 0.0, local, Vec2::new(2.0, 1.0));
        assert!((anchor.x + 0.1).abs() < 1e-12 && (anchor.y - 18.9).abs() < 1e-12);
    }

    #[test]
    fn rules_outline_both_groups_divide_their_rows_and_close_the_corner_cell() {
        let columns = edge_columns(
            border(),
            5.0,
            7.0,
            &[60.0, 60.0],
            &[25.0, 35.0, 25.0, 25.0, 35.0],
        );
        let corner = upper_left_cell(border(), 70.0, 14.0);
        let rules = edge_rules(border(), &columns, corner);
        assert_eq!(
            rules.outlines,
            vec![
                Aabb2 {
                    min: Vec2::new(8.0, 172.0),
                    max: Vec2::new(20.0, 292.0),
                },
                Aabb2 {
                    min: Vec2::new(8.0, 5.0),
                    max: Vec2::new(20.0, 150.0),
                },
            ]
        );
        assert_eq!(
            rules.dividers,
            vec![
                line([13.0, 172.0], [13.0, 292.0]),
                line([13.0, 5.0], [13.0, 150.0]),
                line([8.0, 232.0], [20.0, 232.0]),
                line([8.0, 30.0], [20.0, 30.0]),
                line([8.0, 65.0], [20.0, 65.0]),
                line([8.0, 90.0], [20.0, 90.0]),
                line([8.0, 115.0], [20.0, 115.0]),
            ]
        );
        assert_eq!(
            rules.border_dividers,
            vec![
                line([90.0, 278.0], [90.0, 292.0]),
                line([20.0, 278.0], [90.0, 278.0])
            ]
        );
    }
}
