//! Annotation layout on a drawing plane, in its own frame with Y running down (as the board and
//! drawing files that use it write their coordinates): a text box's axes and where its text sits
//! inside its margins, the lines of a table of such boxes, and a dimension's lines. Plain numbers
//! in, points out; the importers that read these items make the choices (which justification, which
//! lines a table asks for, how wide) and pass them in.

use crate::det::DetMath;
use cad_values::Vec2;

/// Two lengths closer than this are the same edge of a table.
const NEAR: f64 = 1e-6;

/// Where text sits along one of a box's axes: at its start, its middle or its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// Where the text starts: the box's left side (its right one for mirrored text), or its top.
    Start,
    /// Halfway between the margins.
    Middle,
    /// Where the text ends: the box's right side (its left one for mirrored text), or its bottom.
    End,
}

/// A text box's frame: its axes on the plane (`along` its text and `down` its lines, Y down) and
/// how far the box reaches along each, `[s0, s1, t0, t1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextFrame {
    along: Vec2,
    down: Vec2,
    extent: [f64; 4],
}

impl TextFrame {
    /// The axes of text turned `angle` degrees (counter-clockwise as seen, so clockwise in the
    /// Y-down frame's numbers), reaching nowhere yet: [`include`](Self::include) widens it.
    pub fn turned(angle: f64) -> Self {
        let (sin, cos) = angle.to_radians().det_sin_cos();
        Self {
            along: Vec2::new(cos, -sin),
            down: Vec2::new(sin, cos),
            extent: [f64::MAX, f64::MIN, f64::MAX, f64::MIN],
        }
    }

    /// Widens the box to reach `p`.
    pub fn include(&mut self, p: Vec2) {
        let (s, t) = (
            p.x * self.along.x + p.y * self.along.y,
            p.x * self.down.x + p.y * self.down.y,
        );
        let [s0, s1, t0, t1] = &mut self.extent;
        (*s0, *s1, *t0, *t1) = (s0.min(s), s1.max(s), t0.min(t), t1.max(t));
    }

    /// How far the box reaches along its axes, `[s0, s1, t0, t1]`.
    pub fn extent(&self) -> [f64; 4] {
        self.extent
    }

    /// The point `s` along the text and `t` down its lines.
    pub fn at(&self, s: f64, t: f64) -> Vec2 {
        self.along * s + self.down * t
    }

    /// The box's corners, round from where its text starts: (s0, t0), (s1, t0), (s1, t1), (s0, t1).
    pub fn corners(&self) -> [Vec2; 4] {
        let [s0, s1, t0, t1] = self.extent;
        [
            self.at(s0, t0),
            self.at(s1, t0),
            self.at(s1, t1),
            self.at(s0, t1),
        ]
    }

    /// The smallest box on `axes`' axes that holds this one.
    #[must_use]
    pub fn on_axes_of(&self, axes: &TextFrame) -> TextFrame {
        let mut frame = TextFrame {
            extent: [f64::MAX, f64::MIN, f64::MAX, f64::MIN],
            ..*axes
        };
        self.corners().into_iter().for_each(|p| frame.include(p));
        frame
    }

    /// Where text sits in the box, inside its `margins` (left, top, right, bottom, along the box's
    /// own sides; one that is not a positive number is none), and the width between them that its
    /// lines wrap to. Mirrored text runs the other way from its anchor, so its start is the box's
    /// right side; the margins stay on their sides. Margins wider than the box leave the text on
    /// its middle.
    pub fn anchor(
        &self,
        margins: [f64; 4],
        along: Align,
        down: Align,
        mirror: bool,
    ) -> (Vec2, f64) {
        let [left, top, right, bottom] =
            margins.map(|m| if m.is_finite() && m > 0.0 { m } else { 0.0 });
        let inset = |lo: f64, hi: f64, a: f64, b: f64| {
            if lo + a <= hi - b {
                (lo + a, hi - b)
            } else {
                ((lo + hi) * 0.5, (lo + hi) * 0.5)
            }
        };
        let [s0, s1, t0, t1] = self.extent;
        let (s0, s1) = inset(s0, s1, left, right);
        let (t0, t1) = inset(t0, t1, top, bottom);
        let (start, end) = if mirror { (s1, s0) } else { (s0, s1) };
        let pick = |align: Align, start: f64, end: f64| match align {
            Align::Start => start,
            Align::Middle => (start + end) * 0.5,
            Align::End => end,
        };
        (
            self.at(pick(along, start, end), pick(down, t0, t1)),
            s1 - s0,
        )
    }
}

/// A straight line or a closed outline through `points`, `width` wide.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The points it runs through.
    pub points: Vec<Vec2>,
    /// Whether it closes back to its first point.
    pub closed: bool,
    /// Its width.
    pub width: f64,
}

/// The widths of the lines a table draws, `None` for those it does not: its outline, the line
/// under its first row (`header`, which `rows` stands in for when it is `None`), and the lines
/// between its other rows and its columns.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TableLines {
    /// The line round the table.
    pub outline: Option<f64>,
    /// The line under the first row.
    pub header: Option<f64>,
    /// The lines between rows.
    pub rows: Option<f64>,
    /// The lines between columns.
    pub cols: Option<f64>,
}

/// A table's lines: `table` is the box round all its cells and `cells` each cell's extent on its
/// axes. The outline goes round the table; each cell draws the line on its right and the one below
/// it unless that is the outline, so no line crosses a merged cell.
pub fn table_lines(table: &TextFrame, cells: &[[f64; 4]], widths: TableLines) -> Vec<Line> {
    let [_, right, top, bottom] = table.extent;
    // The header line is under the first row: the nearest bottom of a cell that starts at the top.
    let first_row = cells
        .iter()
        .filter_map(|&[_, _, t0, t1]| ((t0 - top).abs() <= NEAR).then_some(t1))
        .fold(f64::INFINITY, f64::min);
    let mut lines = Vec::new();
    if let Some(width) = widths.outline {
        lines.push(Line {
            points: table.corners().to_vec(),
            closed: true,
            width,
        });
    }
    for &[s0, s1, t0, t1] in cells {
        if let Some(width) = widths.cols.filter(|_| s1 < right - NEAR) {
            lines.push(Line {
                points: vec![table.at(s1, t0), table.at(s1, t1)],
                closed: false,
                width,
            });
        }
        let under = if (t0 - top).abs() <= NEAR && (t1 - first_row).abs() <= NEAR {
            widths.header.or(widths.rows)
        } else {
            widths.rows
        };
        if let Some(width) = under.filter(|_| t1 < bottom - NEAR) {
            lines.push(Line {
                points: vec![table.at(s0, t1), table.at(s1, t1)],
                closed: false,
                width,
            });
        }
    }
    lines
}

/// The kinds of dimension [`dimension_lines`] lays out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension {
    /// Measures along its two points; its line runs beside them, `height` away.
    Aligned {
        /// How far the line lies from the points.
        height: f64,
    },
    /// Measures level (`level`) or upright; its line runs `height` away from the first point.
    Orthogonal {
        /// How far the line lies from the first point.
        height: f64,
        /// Whether it measures level rather than upright.
        level: bool,
    },
    /// A line from the first point, which the arrow marks, to the second.
    Leader,
    /// From the second point (on the circle, which the arrow marks) out along the radius by
    /// `leader_length`.
    Radial {
        /// How far the line runs out past the circle.
        leader_length: f64,
    },
    /// A cross on the first point, its arms as long as the second point is far from it.
    Center,
}

/// The sizes a dimension's lines share: arrows `arrow_length` long (none when 0), their barbs 30°
/// each side, facing out unless `inward`; extension lines starting `extension_offset` from each
/// point and running `extension_height` past the dimension line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DimensionStyle {
    /// How long the arrows' barbs are (no arrows when 0).
    pub arrow_length: f64,
    /// How far from each point its extension line starts.
    pub extension_offset: f64,
    /// How far past the dimension line the extension lines run.
    pub extension_height: f64,
    /// Whether the arrows face in rather than out.
    pub inward: bool,
}

/// A dimension's lines between its points `p0` and `p1`, each a polyline. An aligned or orthogonal
/// dimension's line lies on the side of its points where its `text` is, when there is one; with
/// none, a positive height lies to the left of the way from `p0` to `p1` (in the Y-down frame).
/// Lines of no length and lines that do not stay finite are left out. `None` when the dimension
/// has no direction to measure along.
pub fn dimension_lines(
    kind: Dimension,
    p0: Vec2,
    p1: Vec2,
    style: DimensionStyle,
    text: Option<Vec2>,
) -> Option<Vec<Vec<Vec2>>> {
    let arrow = style.arrow_length.max(0.0);
    let (offset, beyond) = (
        style.extension_offset.max(0.0),
        style.extension_height.max(0.0),
    );
    let mut lines: Vec<Vec<Vec2>> = Vec::new();
    // An arrow with its tip at `tip`, its barbs back along `back` (a unit vector).
    let arrow_at = |lines: &mut Vec<Vec<Vec2>>, tip: Vec2, back: Vec2| {
        if arrow > 0.0 {
            let (sin, cos) = 30f64.to_radians().det_sin_cos();
            for side in [1.0, -1.0] {
                let barb = Vec2::new(
                    back.x * cos - side * back.y * sin,
                    side * back.x * sin + back.y * cos,
                );
                lines.push(vec![tip + barb * arrow, tip]);
            }
        }
    };
    let sq = |v: Vec2| v.x * v.x + v.y * v.y;
    let unit = |v: Vec2| -> Option<Vec2> {
        let length = sq(v).sqrt();
        (length > 1e-9).then(|| v * (1.0 / length))
    };
    match kind {
        Dimension::Aligned { height } | Dimension::Orthogonal { height, .. } => {
            // Where the dimension line crosses each point's extension line, on one side or the other.
            let way = |d: f64| if d < 0.0 { -1.0 } else { 1.0 };
            // The way the dimension measures, and the dimension line's side of it (one convention
            // for both kinds).
            let along = match kind {
                Dimension::Orthogonal { level: true, .. } => Vec2::new(way(p1.x - p0.x), 0.0),
                Dimension::Orthogonal { level: false, .. } => Vec2::new(0.0, way(p1.y - p0.y)),
                _ => unit(p1 - p0)?,
            };
            let normal = Vec2::new(-along.y, along.x);
            let crossing = |side: f64| -> (Vec2, Vec2) {
                let shift = normal * (height * side);
                match kind {
                    Dimension::Orthogonal { level: true, .. } => (
                        Vec2::new(p0.x, p0.y + shift.y),
                        Vec2::new(p1.x, p0.y + shift.y),
                    ),
                    Dimension::Orthogonal { level: false, .. } => (
                        Vec2::new(p0.x + shift.x, p0.y),
                        Vec2::new(p0.x + shift.x, p1.y),
                    ),
                    _ => (p0 + shift, p1 + shift),
                }
            };
            let (a, b) = crossing(1.0);
            let (c0, c1) = match text {
                Some(t) => {
                    let (a2, b2) = crossing(-1.0);
                    let far = |a: Vec2, b: Vec2| sq((a + b) * 0.5 - t);
                    if far(a2, b2) < far(a, b) {
                        (a2, b2)
                    } else {
                        (a, b)
                    }
                }
                None => (a, b),
            };
            for (feature, cross) in [(p0, c0), (p1, c1)] {
                if let Some(dir) = unit(cross - feature) {
                    // An offset past the dimension line leaves only the part beyond it.
                    let start = if sq(cross - feature) > offset * offset {
                        feature + dir * offset
                    } else {
                        cross
                    };
                    lines.push(vec![start, cross + dir * beyond]);
                }
            }
            lines.push(vec![c0, c1]);
            if let Some(along) = unit(c1 - c0) {
                let back = if style.inward { -1.0 } else { 1.0 };
                arrow_at(&mut lines, c0, along * back);
                arrow_at(&mut lines, c1, along * -back);
            }
        }
        Dimension::Leader => {
            lines.push(vec![p0, p1]);
            if let Some(back) = unit(p1 - p0) {
                arrow_at(&mut lines, p0, back);
            }
        }
        Dimension::Radial { leader_length } => {
            let out = unit(p1 - p0)?;
            let knee = p1 + out * leader_length.max(0.0);
            lines.push(vec![p1, knee]);
            arrow_at(&mut lines, p1, out);
        }
        Dimension::Center => {
            let arm = p1 - p0;
            let across = Vec2::new(-arm.y, arm.x);
            lines.push(vec![p0 - arm, p0 + arm]);
            lines.push(vec![p0 - across, p0 + across]);
        }
    }
    lines.retain(|l| {
        l.windows(2)
            .any(|w| matches!(w, [a, b] if sq(*b - *a) > 1e-18))
            && l.iter().all(|p| p.is_finite())
    });
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec2, b: Vec2) -> bool {
        (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9
    }

    #[test]
    fn text_sits_inside_its_margins_and_mirrored_text_starts_on_the_right() {
        let mut frame = TextFrame::turned(0.0);
        frame.include(Vec2::new(0.0, 0.0));
        frame.include(Vec2::new(20.0, 10.0));
        let (at, width) = frame.anchor([4.0, 1.0, 2.0, 3.0], Align::Start, Align::Start, false);
        assert!(
            close(at, Vec2::new(4.0, 1.0)) && (width - 14.0).abs() < 1e-9,
            "{at:?} {width}"
        );
        let (at, _) = frame.anchor([4.0, 1.0, 2.0, 3.0], Align::Start, Align::End, true);
        assert!(
            close(at, Vec2::new(18.0, 7.0)),
            "the right margin keeps mirrored text off the right side: {at:?}"
        );
        let (at, width) = frame.anchor(
            [30.0, 0.0, 30.0, f64::NAN],
            Align::Middle,
            Align::Middle,
            false,
        );
        assert!(
            close(at, Vec2::new(10.0, 5.0)) && width == 0.0,
            "{at:?} {width}"
        );
        // One margin wider than the box: the text stays on the box's middle, not past its side.
        let (at, _) = frame.anchor([30.0, 0.0, 0.0, 0.0], Align::Middle, Align::Start, false);
        assert!(close(at, Vec2::new(10.0, 0.0)), "{at:?}");
    }

    #[test]
    fn a_turned_box_is_measured_on_its_own_axes() {
        // Text at 90° reads up the plane (Y down): along is -Y, down is +X.
        let mut frame = TextFrame::turned(90.0);
        frame.include(Vec2::new(0.0, 0.0));
        frame.include(Vec2::new(5.0, 10.0));
        let (at, width) = frame.anchor([0.0; 4], Align::Start, Align::Start, false);
        assert!(
            close(at, Vec2::new(0.0, 10.0)) && (width - 10.0).abs() < 1e-9,
            "{at:?} {width}"
        );
        let level = frame.on_axes_of(&TextFrame::turned(0.0));
        assert_eq!(
            level.extent().map(|v| (v * 1e6).round() / 1e6),
            [0.0, 5.0, 0.0, 10.0]
        );
    }

    #[test]
    fn table_lines_skip_merged_cells_and_the_outline() {
        let mut table = TextFrame::turned(0.0);
        table.include(Vec2::new(0.0, 0.0));
        table.include(Vec2::new(20.0, 10.0));
        let cells = [
            [0.0, 20.0, 0.0, 5.0],
            [0.0, 10.0, 5.0, 10.0],
            [10.0, 20.0, 5.0, 10.0],
        ];
        let lines = table_lines(
            &table,
            &cells,
            TableLines {
                outline: Some(0.2),
                header: None,
                rows: Some(0.1),
                cols: Some(0.1),
            },
        );
        let ends: Vec<(Vec<Vec2>, f64)> = lines.into_iter().map(|l| (l.points, l.width)).collect();
        assert_eq!(ends.len(), 3, "{ends:?}");
        assert_eq!(
            ends[1],
            (vec![Vec2::new(0.0, 5.0), Vec2::new(20.0, 5.0)], 0.1)
        );
        assert_eq!(
            ends[2],
            (vec![Vec2::new(10.0, 5.0), Vec2::new(10.0, 10.0)], 0.1)
        );
        let header = table_lines(
            &table,
            &cells,
            TableLines {
                header: Some(0.3),
                ..TableLines::default()
            },
        );
        assert_eq!(
            header,
            [Line {
                points: vec![Vec2::new(0.0, 5.0), Vec2::new(20.0, 5.0)],
                closed: false,
                width: 0.3
            }]
        );
        // Three rows, the left cell spanning the first two: the header line is under the first
        // row only, and not through the merged cell.
        let mut tall = TextFrame::turned(0.0);
        tall.include(Vec2::new(0.0, 0.0));
        tall.include(Vec2::new(20.0, 15.0));
        let cells = [
            [0.0, 10.0, 0.0, 10.0],
            [10.0, 20.0, 0.0, 5.0],
            [10.0, 20.0, 5.0, 10.0],
            [0.0, 20.0, 10.0, 15.0],
        ];
        let header = table_lines(
            &tall,
            &cells,
            TableLines {
                header: Some(0.3),
                ..TableLines::default()
            },
        );
        assert_eq!(
            header,
            [Line {
                points: vec![Vec2::new(10.0, 5.0), Vec2::new(20.0, 5.0)],
                closed: false,
                width: 0.3
            }]
        );
    }

    #[test]
    fn an_aligned_dimension_lies_on_its_text_side_with_arrows_facing_out() {
        let style = DimensionStyle {
            arrow_length: 1.0,
            extension_offset: 0.5,
            extension_height: 1.0,
            inward: false,
        };
        let (p0, p1) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
        let lines = dimension_lines(
            Dimension::Aligned { height: 5.0 },
            p0,
            p1,
            style,
            Some(Vec2::new(5.0, -6.0)),
        )
        .unwrap_or_default();
        // Two extension lines, the dimension line and two barbs at each end.
        assert_eq!(lines.len(), 7, "{lines:?}");
        assert_eq!(lines[0], vec![Vec2::new(0.0, -0.5), Vec2::new(0.0, -6.0)]);
        assert_eq!(lines[2], vec![Vec2::new(0.0, -5.0), Vec2::new(10.0, -5.0)]);
        assert!(
            lines[3][0].x > 0.0,
            "the first arrow's barbs point back into the line: {:?}",
            lines[3]
        );
        assert!(dimension_lines(Dimension::Aligned { height: 1.0 }, p0, p0, style, None).is_none());
        let cross = dimension_lines(Dimension::Center, p0, Vec2::new(2.0, 0.0), style, None)
            .unwrap_or_default();
        assert_eq!(
            cross,
            [
                vec![Vec2::new(-2.0, 0.0), Vec2::new(2.0, 0.0)],
                vec![Vec2::new(0.0, -2.0), Vec2::new(0.0, 2.0)]
            ]
        );
    }
}
