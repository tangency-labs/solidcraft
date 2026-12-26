//! Annotation layout on a drawing plane, in its own frame with Y running down (as the board and
//! drawing files that use it write their coordinates): a text box's axes and where its text sits
//! inside its margins, the lines of a table of such boxes, and a dimension's lines. Plain numbers
//! in, points out; the importers that read these items make the choices (which justification, which
//! lines a table asks for, how wide) and pass them in.

use crate::det::DetMath;
use cad_values::{Plane, Vec2};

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

/// Minimum projected length of each world axis on a view plane for the view to be treated as
/// axonometric (all three principal axes visibly foreshortened and distinct).
const AXONOMETRIC_MIN_AXIS: f64 = 0.1;
/// Minimum sine of the angle between any two projected world axes in an axonometric view,
/// rejecting orthographic and single-fold auxiliary/section views where two axes collapse.
const AXONOMETRIC_MIN_CROSS: f64 = 0.1;
/// Minimum sine of the angle between a dimension line and an oblique extension axis so the
/// extension lines never run nearly parallel to the dimension line.
const OBLIQUE_MIN_SIN: f64 = 0.25;
/// Tie-break tolerance when comparing two candidate projected world axes by their perpendicularity
/// to the dimension line.
const OBLIQUE_TIE_EPS: f64 = 1e-3;
/// Minimum determinant `ext · n` accepted before falling back to orthogonal extension lines.
const OBLIQUE_MIN_DET: f64 = 1e-6;

/// Unit vector of `v` using deterministic hypot, or `None` if zero or non-finite.
fn unit2(v: Vec2) -> Option<Vec2> {
    if !v.x.is_finite() || !v.y.is_finite() {
        return None;
    }
    let len = v.x.det_hypot(v.y);
    (len > NEAR && len.is_finite()).then(|| v * (1.0 / len))
}

/// The oblique extension-line unit direction for a linear dimension running along `dir` on a view
/// with orthonormal 3D `basis`, when the view is axonometric (isometric, dimetric, or trimetric).
///
/// Why: in ISO 129-1 isometric/axonometric drawings, a dimension's extension lines run parallel to
/// one of the other projected world axes rather than perpendicular to the dimension line on paper,
/// so the dimension lies visually in one of the model's principal planes.
///
/// Returns `None` for orthographic, single-fold auxiliary, or orthogonal section views (where at
/// least one world axis projects to zero or two projected axes are collinear), or if `dir` or
/// `basis` is degenerate/non-finite. The returned unit vector is oriented so `ext · dir.perp() > 0`.
pub fn axonometric_extension_axis(basis: &Plane, dir: Vec2) -> Option<Vec2> {
    let dir = unit2(dir)?;
    let raw = [
        Vec2::new(basis.x.x, basis.y.x),
        Vec2::new(basis.x.y, basis.y.y),
        Vec2::new(basis.x.z, basis.y.z),
    ];
    let mut axes = [Vec2::ZERO; 3];
    for (slot, v) in axes.iter_mut().zip(raw) {
        if !v.x.is_finite() || !v.y.is_finite() {
            return None;
        }
        let len = v.x.det_hypot(v.y);
        if len <= AXONOMETRIC_MIN_AXIS || !len.is_finite() {
            return None;
        }
        *slot = v * (1.0 / len);
    }
    // Reject single-fold auxiliary or section views where two projected world axes are collinear.
    let [ax, ay, az] = axes;
    for (a, b) in [(ax, ay), (ax, az), (ay, az)] {
        let cross = a.x * b.y - a.y * b.x;
        if cross.abs() <= AXONOMETRIC_MIN_CROSS {
            return None;
        }
    }
    let n = Vec2::new(-dir.y, dir.x);
    let mut best: Option<(Vec2, f64)> = None;
    for axis in axes {
        let sin = (axis.x * n.x + axis.y * n.y).abs();
        if sin < OBLIQUE_MIN_SIN {
            continue;
        }
        let better = match best {
            None => true,
            Some((prev, prev_sin)) => {
                if sin > prev_sin + OBLIQUE_TIE_EPS {
                    true
                } else if (sin - prev_sin).abs() <= OBLIQUE_TIE_EPS {
                    // Prefer the more vertical projected axis (e.g. world Z for X/Y edges in standard
                    // isometric views) so extension lines stand vertically whenever equally oblique.
                    axis.y.abs() > prev.y.abs() + OBLIQUE_TIE_EPS
                } else {
                    false
                }
            }
        };
        if better {
            best = Some((axis, sin));
        }
    }
    let (axis, _) = best?;
    let dot = axis.x * n.x + axis.y * n.y;
    Some(if dot < 0.0 { -axis } else { axis })
}

/// Dimension-line endpoints `(q0, q1)` and midpoint `mid` for a linear dimension from `p0` to `p1`
/// along unit direction `dir`, offset by signed perpendicular distance `h` from `(p0 + p1) / 2`.
///
/// Why: when `ext` is `Some(u)`, extension lines run obliquely along `u` instead of `dir.perp()`,
/// shifting the dimension line's midpoint along `dir` by `h * (u · dir) / (u · n)`. When `ext` is
/// `None` or nearly parallel to `dir`, falls back to orthogonal `dir.perp()` identically to the
/// standard orthogonal layout.
pub fn oblique_line_ends(
    p0: Vec2,
    p1: Vec2,
    dir: Vec2,
    ext: Option<Vec2>,
    h: f64,
) -> (Vec2, Vec2, Vec2) {
    let n = Vec2::new(-dir.y, dir.x);
    let m = (p0 + p1) * 0.5;
    let d0 = (p0.x - m.x) * n.x + (p0.y - m.y) * n.y;
    let d1 = (p1.x - m.x) * n.x + (p1.y - m.y) * n.y;
    if let Some(u) = ext {
        let det = u.x * n.x + u.y * n.y;
        if det.is_finite() && det.abs() > OBLIQUE_MIN_DET {
            let q0 = p0 + u * ((h - d0) / det);
            let q1 = p1 + u * ((h - d1) / det);
            let mid = (q0 + q1) * 0.5;
            return (q0, q1, mid);
        }
    }
    let q0 = p0 + n * (h - d0);
    let q1 = p1 + n * (h - d1);
    (q0, q1, m + n * h)
}

/// Along-line text offset `s` for a text centred at `at` on a linear dimension at signed
/// perpendicular offset `h` with optional oblique extension direction `ext`.
///
/// Why: recovers `s` relative to the obliquely shifted dimension-line midpoint at `h`, so dragging
/// text (which is lifted perpendicular to `dir`) does not introduce shear drift along `dir`.
pub fn oblique_along_offset(
    p0: Vec2,
    p1: Vec2,
    dir: Vec2,
    ext: Option<Vec2>,
    at: Vec2,
    h: f64,
) -> f64 {
    let (_, _, mid) = oblique_line_ends(p0, p1, dir, ext, h);
    (at.x - mid.x) * dir.x + (at.y - mid.y) * dir.y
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

    /// Standard front-right isometric basis looking from (+1, -1, +1) toward the origin.
    fn iso_front_right_basis() -> Plane {
        use cad_values::Vec3;
        let toward = Vec3::new(-1.0, 1.0, -1.0) * (1.0 / 3.0_f64.sqrt());
        let x = Vec3::new(1.0, 1.0, 0.0) * (1.0 / 2.0_f64.sqrt());
        let y = Vec3::new(
            x.y * toward.z - x.z * toward.y,
            x.z * toward.x - x.x * toward.z,
            x.x * toward.y - x.y * toward.x,
        );
        Plane {
            origin: Vec3::ZERO,
            x,
            y,
        }
    }

    #[test]
    fn axonometric_extension_axis_selects_isometric_axes_and_skips_orthographic() {
        use cad_values::Vec3;
        let front = Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Z,
        };
        assert_eq!(axonometric_extension_axis(&front, Vec2::X), None);
        // Single-fold auxiliary view looking along (1, 1, 0)/sqrt(2): X and Y are collinear.
        let aux = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(-1.0, 1.0, 0.0) * (1.0 / 2.0_f64.sqrt()),
            y: Vec3::Z,
        };
        assert_eq!(axonometric_extension_axis(&aux, Vec2::X), None);

        let iso = iso_front_right_basis();
        let px = unit2(Vec2::new(iso.x.x, iso.y.x)).unwrap();
        let py = unit2(Vec2::new(iso.x.y, iso.y.y)).unwrap();
        let pz = unit2(Vec2::new(iso.x.z, iso.y.z)).unwrap();

        // X and Y edges prefer vertical Z extension lines.
        let ext_x = axonometric_extension_axis(&iso, px).unwrap();
        assert!(
            (ext_x.x - pz.x).abs() < 1e-9 && (ext_x.y - pz.y).abs() < 1e-9,
            "{ext_x:?}"
        );
        let ext_y = axonometric_extension_axis(&iso, py).unwrap();
        assert!(
            (ext_y.x - pz.x).abs() < 1e-9 && (ext_y.y - pz.y).abs() < 1e-9,
            "{ext_y:?}"
        );
        // Vertical Z edge uses an oblique X extension line oriented with ext · n > 0.
        let ext_z = axonometric_extension_axis(&iso, pz).unwrap();
        let n_z = Vec2::new(-pz.y, pz.x);
        assert!(ext_z.x * n_z.x + ext_z.y * n_z.y > 0.5, "{ext_z:?}");
        assert!(
            (ext_z.x.abs() - px.x.abs()).abs() < 1e-9 && (ext_z.y.abs() - px.y.abs()).abs() < 1e-9,
            "{ext_z:?}"
        );
    }

    #[test]
    fn oblique_line_ends_and_along_offset_preserve_dimension_length_and_round_trip() {
        let iso = iso_front_right_basis();
        let dir = unit2(Vec2::new(iso.x.x, iso.y.x)).unwrap();
        let ext = axonometric_extension_axis(&iso, dir).unwrap();
        let p0 = Vec2::ZERO;
        let p1 = dir * 40.0;
        let h = 10.0;
        let (q0, q1, mid) = oblique_line_ends(p0, p1, dir, Some(ext), h);
        // Dimension line keeps the exact projected length and direction.
        let diff = q1 - q0;
        assert!((diff.x - (p1.x - p0.x)).abs() < 1e-9 && (diff.y - (p1.y - p0.y)).abs() < 1e-9);
        // Extension lines run strictly along `ext`.
        let e0 = unit2(q0 - p0).unwrap();
        assert!((e0.x - ext.x).abs() < 1e-9 && (e0.y - ext.y).abs() < 1e-9);
        // Lifting text perpendicular to `dir` preserves along-line offset `s`.
        let n = Vec2::new(-dir.y, dir.x);
        let at = mid + dir * 7.5 + n * 2.75;
        let s = oblique_along_offset(p0, p1, dir, Some(ext), at, h);
        assert!((s - 7.5).abs() < 1e-9, "got {s}");
    }
}
