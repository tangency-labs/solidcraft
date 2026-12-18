//! Where a sketch dimension is drawn: extension lines from the measured geometry, the dimension
//! line (or arc) with its arrows, and the value text. Shared by the UI (drawing and hit testing)
//! and the engine (storing a dragged text position), all in sketch coordinates, and by drawings
//! in paper millimetres ([`DimSizes`]).
//!
//! A dimension's text position is kept relative to its own frame ([`Constraint::text`]), so it
//! follows the geometry: for a linear dimension it is (along, across) from the middle of the
//! measured points, for the others an offset from the centre or the vertex.
//!
//! [`Constraint::text`]: crate::Constraint::text

use cad_geom::det::DetMath;
use cad_values::{Seg2, Vec2};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, ArcMap};

use crate::model::{ConstraintKind, CurveKind, MAX_COORD, Sketch, TwoCircles};
use crate::union_find::{find, union};

/// What a dimension measures, in a form that can be drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DimFrame {
    /// The distance from `p0` to `p1` along the unit direction `dir` (aligned, horizontal or
    /// vertical).
    Linear { p0: Vec2, p1: Vec2, dir: Vec2 },
    /// Radius or diameter of a circle or arc. `arc` is the arc's (start angle, counter-clockwise
    /// sweep), None for a full circle: an arrow past the arc's ends gets an extension of the arc.
    Radial { center: Vec2, radius: f64, diameter: bool, arc: Option<(f64, f64)> },
    /// The angle at `vertex` from the unit ray `d0`, counter-clockwise by `sweep` radians.
    Angular { vertex: Vec2, d0: Vec2, sweep: f64 },
    /// Length along an arc around `center` from angle `start` by `sweep`.
    ArcLength { center: Vec2, radius: f64, start: f64, sweep: f64 },
    /// An ellipse's minor half-axis: `len` from `center` along the unit `dir` or against it,
    /// drawn as a linear dimension to the minor axis end on the text's side, as the distance
    /// to that end is when the ellipse has its axes. The text is stored from `center`, as a
    /// radius's is, so a radius placed before it was drawn this way keeps its text.
    HalfAxis { center: Vec2, dir: Vec2, len: f64 },
}

/// A drawn dimension (sketch coordinates).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DimLayout {
    /// Extension lines, dimension lines and arcs as polylines.
    pub lines: Vec<Vec<Vec2>>,
    /// Arrowheads: tip and the unit direction they point in.
    pub arrows: Vec<(Vec2, Vec2)>,
    /// Centre of the value text.
    pub text: Vec2,
    /// The direction the value text runs in: level (+x), or along a linear dimension's line when
    /// it is above it ([`DimSizes::above`]).
    pub text_dir: Vec2,
    /// How many of [`DimLayout::lines`], from the first, are extension lines: each kind lays those out
    /// before its dimension lines and arcs.
    pub extensions: usize,
}

/// The sizes a dimension is laid out with, in its frame's units: [`DimSizes::screen`] on screen,
/// paper millimetres on a drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DimSizes {
    /// An arrowhead's length.
    pub arrow: f64,
    /// The gap between what is measured and an extension line.
    pub gap: f64,
    /// The gap between the text and its dimension line or leader, and round the text where the
    /// line breaks for it.
    pub text_gap: f64,
    /// How far an extension line runs past the dimension line.
    pub overshoot: f64,
    /// How far across a linear dimension's text sits when it has no place of its own. The other
    /// kinds' default places are the same fractions of it as on screen.
    pub offset: f64,
    /// A linear dimension's text above an unbroken dimension line (ISO 129-1), instead of level in
    /// a break in it.
    pub above: bool,
}

impl DimSizes {
    /// On screen, where one pixel is `px` long in the sketch: a 9 px arrowhead, 3 px gaps, a 4 px
    /// overshoot and the text 22 px across, level in the line. A `px` that isn't a finite number
    /// above 0 counts as 1.
    pub fn screen(px: f64) -> DimSizes {
        let px = if px.is_finite() && px > 0.0 { px } else { 1.0 };
        DimSizes { arrow: 9.0 * px, gap: 3.0 * px, text_gap: 3.0 * px, overshoot: 4.0 * px, offset: 22.0 * px, above: false }
    }

    /// Each size as on a screen of 1 px unless it is a finite number above 0 and at most
    /// [`crate::MAX_COORD`] (the largest length a sketch takes, so sums of sizes stay
    /// finite): a bad style can't make a bad layout.
    fn usable(self) -> DimSizes {
        let one = DimSizes::screen(1.0);
        let or = |v: f64, fallback: f64| if v.is_finite() && v > 0.0 && v <= crate::MAX_COORD { v } else { fallback };
        DimSizes {
            arrow: or(self.arrow, one.arrow),
            gap: or(self.gap, one.gap),
            text_gap: or(self.text_gap, one.text_gap),
            overshoot: or(self.overshoot, one.overshoot),
            offset: or(self.offset, one.offset),
            above: self.above,
        }
    }
}

fn line_ends(sk: &Sketch, l: usize) -> Option<(Vec2, Vec2)> {
    match sk.curves.get(l)?.kind {
        CurveKind::Line { a, b } => Some((sk.point(a)?, sk.point(b)?)),
        _ => None,
    }
}

/// Whether a click at `at` on circle or arc `c` lies on its far side from `other`, a line or
/// another circle or arc: clearly in the half of the circle that faces away from it (#26202). A
/// dimension between them then goes to the far edge of `c`. False for any other pair, when the
/// side cannot be told (`other` passes through the centre of `c`, or the centres coincide) and
/// when one circle lies inside the other. The maths is `cad_geom::sketch`'s.
pub fn picked_far_side(sk: &Sketch, c: usize, other: usize, at: Vec2) -> bool {
    let round = |i: usize| matches!(sk.curves.get(i).map(|x| &x.kind), Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }));
    if c == other || !round(c) {
        return false;
    }
    let (Some(centre), Some(radius)) = (sk.center(c), sk.radius(c)) else { return false };
    if let Some((a, b)) = line_ends(sk, other) {
        cad_geom::sketch::far_half_from_line(centre, radius, a, b, at)
    } else if round(other) {
        match (sk.center(other), sk.radius(other)) {
            (Some(o), Some(r)) => cad_geom::sketch::far_half_from_circle(centre, radius, o, r, at),
            _ => false,
        }
    } else {
        false
    }
}

/// [`picked_far_side`] for a dimension that measures along `axis`. Along x or y between two
/// circles or arcs, the edge measured is the leftmost or rightmost point (the lowest or the
/// highest), so the click picks it by which side of the centre it lies on along the axis: the
/// side away from the other circle is the far edge. Where that side cannot be told, and for
/// an aligned dimension or any other pair, it is [`picked_far_side`].
pub fn picked_far_side_along(sk: &Sketch, c: usize, other: usize, at: Vec2, axis: LinearAxis) -> bool {
    let round = |i: usize| matches!(sk.curves.get(i).map(|x| &x.kind), Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }));
    let along = match (axis.dir(), sk.center(c), sk.center(other)) {
        (Some(dir), Some(centre), Some(o)) if c != other && round(c) && round(other) => cad_geom::sketch::far_side_along(centre, o, at, dir),
        _ => None,
    };
    along.unwrap_or_else(|| picked_far_side(sk, c, other, at))
}

/// Whether a click at `at` on circle or arc `c` picks its far edge for a dimension from point
/// `p` that measures along `axis`: aligned, the half that faces away from the point; along x or
/// y, the side of the centre away from it. False for any other curve. The maths is
/// `cad_geom::sketch`'s.
pub fn picked_far_edge_from_point(sk: &Sketch, c: usize, p: usize, at: Vec2, axis: LinearAxis) -> bool {
    if !matches!(sk.curves.get(c).map(|x| &x.kind), Some(CurveKind::Circle { .. } | CurveKind::Arc { .. })) {
        return false;
    }
    let (Some(centre), Some(radius), Some(point)) = (sk.center(c), sk.radius(c), sk.point(p)) else { return false };
    cad_geom::sketch::far_edge_from_point(centre, radius, point, at, axis.dir())
}

/// A dimension from a point to the near edge of a circle or arc, told again which side of that
/// edge its point lies on now: a reference dimension follows its point across the edge, and one
/// that starts to drive must hold the point where it is. Any other dimension stays as it is.
pub fn settle_point_side(sk: &Sketch, kind: &mut ConstraintKind) {
    if let ConstraintKind::PointCircleDistance { p, c, inside, far: false, axis, .. } = kind
        && let (Some(centre), Some(r), Some(point)) = (sk.center(*c), sk.radius(*c), sk.point(*p))
    {
        *inside = cad_geom::sketch::apart_along(centre, point, axis.dir()).0 < r;
    }
}

/// The frame of a dimension constraint (None for geometric constraints).
pub fn dim_frame(sk: &Sketch, k: &ConstraintKind) -> Option<DimFrame> {
    use ConstraintKind::*;
    let unit = |v: Vec2, or: Vec2| v.normalized().unwrap_or(or);
    Some(match *k {
        OffsetDistance { ref output, .. } => {
            let (p0, p1) = sk.offset_dimension_points(output)?;
            DimFrame::Linear { p0, p1, dir: unit(p1 - p0, Vec2::X) }
        }
        PatternSpacing { ref pattern, second, .. } => {
            let (p0, p1) = sk.pattern_spacing_points(pattern, second)?;
            DimFrame::Linear { p0, p1, dir: unit(p1 - p0, Vec2::X) }
        }
        Distance { p, q, .. } => {
            let (a, b) = (sk.point(p)?, sk.point(q)?);
            DimFrame::Linear { p0: a, p1: b, dir: unit(b - a, Vec2::X) }
        }
        DistanceX { p, q, .. } => DimFrame::Linear { p0: sk.point(p)?, p1: sk.point(q)?, dir: Vec2::X },
        DistanceY { p, q, .. } => DimFrame::Linear { p0: sk.point(p)?, p1: sk.point(q)?, dir: Vec2::Y },
        Length { l, .. } => {
            let (a, b) = line_ends(sk, l)?;
            DimFrame::Linear { p0: a, p1: b, dir: unit(b - a, Vec2::X) }
        }
        LineAngle { l, value } => {
            let (a, b) = line_ends(sk, l)?;
            let d = unit(b - a, Vec2::X);
            if value < 0.0 {
                DimFrame::Angular { vertex: a, d0: d, sweep: (-value).rem_euclid(std::f64::consts::TAU) }
            } else {
                DimFrame::Angular { vertex: a, d0: Vec2::X, sweep: value.rem_euclid(std::f64::consts::TAU) }
            }
        }
        ArcSweep { c, .. } => match sk.segs(c).first()? {
            cad_values::Seg2::Arc { center, start, sweep, .. } => DimFrame::Angular { vertex: *center, d0: Vec2::from_angle(*start), sweep: *sweep },
            _ => return None,
        },
        SlotOverallLength { a, b, .. } => {
            let (ca, cb) = (sk.center(a)?, sk.center(b)?);
            let dir = unit(cb - ca, Vec2::X);
            DimFrame::Linear { p0: ca - dir * sk.radius(a)?, p1: cb + dir * sk.radius(b)?, dir }
        }
        PointLineDistance { p, l, .. } | LinearDiameter { p, l, .. } => {
            let (a, b) = line_ends(sk, l)?;
            let q = sk.point(p)?;
            let d = unit(b - a, Vec2::X);
            let foot = a + d * (q - a).dot(d);
            let p0 = if matches!(k, LinearDiameter { .. }) { foot * 2.0 - q } else { foot };
            DimFrame::Linear { p0, p1: q, dir: unit(q - foot, d.perp()) }
        }
        LineCircleDistance { l, c, far, .. } => {
            // From the line to the circle's edge point nearest it (beyond it when the line cuts
            // the circle), or with `far` the one farthest from it, along the line's normal.
            let (a, b) = line_ends(sk, l)?;
            let (centre, r) = (sk.center(c)?, sk.radius(c)?);
            let d = unit(b - a, Vec2::X);
            let normal = unit(centre - (a + d * (centre - a).dot(d)), d.perp());
            let p1 = if far { centre + normal * r } else { centre - normal * r };
            let p0 = a + d * (p1 - a).dot(d);
            DimFrame::Linear { p0, p1, dir: unit(p1 - p0, normal) }
        }
        PointCircleDistance { p, c, far, axis, .. } => {
            // From the circle's edge, where the radius through the point crosses it, to the
            // point; with `far` from the edge across the centre. Along x or y, from the circle's
            // extreme point on that side.
            let q = sk.point(p)?;
            let (centre, r) = (sk.center(c)?, sk.radius(c)?);
            let (edge, u) = cad_geom::sketch::circle_edge_from_point(centre, r, q, far, axis.dir());
            DimFrame::Linear { p0: edge, p1: q, dir: axis.dir().unwrap_or_else(|| unit(q - edge, u)) }
        }
        CircleCircleDistance { a, b, circles, axis, .. } => {
            // Along the line through the centres, between the edge points that face each other:
            // for nested circles, where the inner one comes nearest the outer one. A far edge is
            // the edge point that faces away from the other circle. Along x or y, the same edge
            // points of the circles' reach along it: their leftmost and rightmost points, or
            // their lowest and highest.
            let ((ca, ra), (cb, rb)) = ((sk.center(a)?, sk.radius(a)?), (sk.center(b)?, sk.radius(b)?));
            let u = cad_geom::sketch::apart_along(ca, cb, axis.dir()).1;
            let (p0, p1) = match circles {
                TwoCircles::Nested if ra >= rb => (cb + u * rb, ca + u * ra),
                TwoCircles::Nested => (ca - u * ra, cb - u * rb),
                TwoCircles::Apart | TwoCircles::Crossing => (ca + u * ra, cb - u * rb),
                TwoCircles::Overall => (ca - u * ra, cb + u * rb),
                TwoCircles::FarA => (ca - u * ra, cb - u * rb),
                TwoCircles::FarB => (ca + u * ra, cb + u * rb),
            };
            DimFrame::Linear { p0, p1, dir: u }
        }
        Radius { c, .. } | Diameter { c, .. } => {
            if let (Radius { .. }, CurveKind::Ellipse { c: centre, m, r }) = (k, &sk.curves.get(c)?.kind) {
                let center = sk.point(*centre)?;
                return Some(DimFrame::HalfAxis { center, dir: unit(sk.point(*m)? - center, Vec2::X).perp(), len: *r });
            }
            let (radius, arc) = match sk.curves.get(c)?.kind {
                CurveKind::Ellipse { r, .. } => (r, None),
                CurveKind::Arc { .. } => match sk.segs(c).first()? {
                    cad_values::Seg2::Arc { radius, start, sweep, .. } => (*radius, Some((*start, *sweep))),
                    _ => return None,
                },
                _ => (sk.radius(c)?, None),
            };
            DimFrame::Radial { center: sk.center(c)?, radius, diameter: matches!(k, Diameter { .. }), arc }
        }
        ArcLength { c, .. } => match sk.segs(c).first()? {
            cad_values::Seg2::Arc { center, radius, start, sweep } => {
                DimFrame::ArcLength { center: *center, radius: *radius, start: *start, sweep: *sweep }
            }
            _ => return None,
        },
        Angle { a, b, flip, .. } => {
            let (a0, a1) = line_ends(sk, a)?;
            let (b0, b1) = line_ends(sk, b)?;
            let (da, mut db) = (unit(a1 - a0, Vec2::X), unit(b1 - b0, Vec2::Y));
            if flip {
                db = -db;
            }
            let den = da.cross(db);
            let (ma, mb) = ((a0 + a1) * 0.5, (b0 + b1) * 0.5);
            let vertex = if den.abs() < 1e-12 { (ma + mb) * 0.5 } else { a0 + da * ((b0 - a0).cross(db) / den) };
            // The angle from `da` to `db` equals the one from `-da` to `-db`: draw the pair of
            // rays that point at the lines themselves.
            let score = |s: f64| (ma - vertex).dot(da * s) + (mb - vertex).dot(db * s);
            let s = if score(1.0) >= score(-1.0) { 1.0 } else { -1.0 };
            let (d0, d1) = (da * s, db * s);
            DimFrame::Angular { vertex, d0, sweep: d0.cross(d1).det_atan2(d0.dot(d1)).rem_euclid(std::f64::consts::TAU) }
        }
        _ => return None,
    })
}

/// The frame of a dimension constraint drawn with its stored text `text` (frame-relative, as
/// in [`encode_text`]). An angle between two lines measures the same value in two vertically
/// opposite sectors around their crossing; its arc goes in the one the text sits in (#11800),
/// otherwise in the one whose rays point at the lines, as [`dim_frame`] has it.
pub fn dim_frame_at(sk: &Sketch, k: &ConstraintKind, text: Option<Vec2>) -> Option<DimFrame> {
    let frame = dim_frame(sk, k)?;
    let (ConstraintKind::Angle { .. }, DimFrame::Angular { vertex, d0, sweep }, Some(t)) = (k, frame, text) else {
        return Some(frame);
    };
    Some(if !in_sector(d0, sweep, t) && in_sector(-d0, sweep, t) { DimFrame::Angular { vertex, d0: -d0, sweep } } else { frame })
}

/// Whether `t`, a text place from an angle's vertex, is in the sector from the unit ray `d0`
/// counter-clockwise by `sweep`: the one rule for which sector an angle is drawn in, a sketch's
/// ([`dim_frame_at`]) and a drawing's as its Dimension tool places it.
pub fn in_sector(d0: Vec2, sweep: f64, t: Vec2) -> bool {
    t.len() > 1e-12 && t.is_finite() && (t.angle() - d0.angle()).rem_euclid(std::f64::consts::TAU) <= sweep
}

/// Which way a dimension between two points, or to the edge of a circle or arc from a point or
/// from another one, measures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinearAxis {
    /// The distance between them.
    #[default]
    Aligned,
    /// Along x.
    Horizontal,
    /// Along y.
    Vertical,
}

impl LinearAxis {
    /// Saved only when it is not aligned.
    pub fn is_aligned(&self) -> bool {
        *self == LinearAxis::Aligned
    }
    /// The axis it measures along: none for the distance between them.
    pub fn dir(self) -> Option<Vec2> {
        match self {
            LinearAxis::Aligned => None,
            LinearAxis::Horizontal => Some(Vec2::X),
            LinearAxis::Vertical => Some(Vec2::Y),
        }
    }
    /// The axis it measures along once what it measures has turned a quarter turn.
    pub fn quarter_turned(self) -> LinearAxis {
        match self {
            LinearAxis::Aligned => LinearAxis::Aligned,
            LinearAxis::Horizontal => LinearAxis::Vertical,
            LinearAxis::Vertical => LinearAxis::Horizontal,
        }
    }
}

/// Which way a dimension between `a` and `b` (two points or a line's ends) measures with its text
/// placed at `text_at`: the sketch Dimension tool's rule, which a drawing's Dimension tool shares.
/// Across from the two, between the perpendiculars through them on either side, it is the distance
/// between them, and a little past those too (a tenth of that distance), so it takes a clear pull
/// past an end to change it. Pulled past an end, the pull as seen from that end decides: up or down
/// the horizontal distance, sideways the vertical one (#257, #7295). The two meet on the diagonals
/// through the end, so each has a wide zone however shallow or steep the line is. When the two
/// already line up with an axis, it stays the distance between them.
pub fn linear_axis(a: Vec2, b: Vec2, text_at: Vec2) -> LinearAxis {
    let d = b - a;
    let len = d.len();
    if d.x.abs() <= 1e-9 * len || d.y.abs() <= 1e-9 * len {
        return LinearAxis::Aligned;
    }
    let Some(end) = cad_geom::sketch::end_passed(a, b, text_at) else { return LinearAxis::Aligned };
    let pull = text_at - end;
    if pull.y.abs() >= pull.x.abs() { LinearAxis::Horizontal } else { LinearAxis::Vertical }
}

/// Which way a dimension between two circles or arcs, or from a point to one, measures with its
/// text placed at `text_at`: [`linear_axis`]'s rule for the two ends of their reach along the
/// line through their centres (a point is its own centre), which takes in both centres and the
/// edge points the aligned dimension `aligned` measures. Across from that reach it is the
/// aligned distance; pulled past an end, up or down from it the horizontal one, sideways the
/// vertical one.
pub fn circles_axis(sk: &Sketch, aligned: &ConstraintKind, text_at: Vec2) -> LinearAxis {
    let (a, b) = match *aligned {
        ConstraintKind::CircleCircleDistance { a, b, .. } => (sk.center(a), sk.center(b)),
        ConstraintKind::PointCircleDistance { p, c, .. } => (sk.center(c), sk.point(p)),
        _ => return LinearAxis::Aligned,
    };
    let (Some(ca), Some(cb), Some(DimFrame::Linear { p0, p1, dir })) = (a, b, dim_frame(sk, aligned)) else {
        return LinearAxis::Aligned;
    };
    match cad_geom::sketch::extent_along(&[ca, cb, p0, p1], dir) {
        Some((back, front)) => linear_axis(back, front, text_at),
        None => LinearAxis::Aligned,
    }
}

/// The stored text position for text centred at `at`.
pub fn encode_text(f: &DimFrame, at: Vec2) -> Vec2 {
    match *f {
        DimFrame::Linear { p0, p1, dir } => {
            let m = (p0 + p1) * 0.5;
            Vec2::new((at - m).dot(dir), (at - m).dot(dir.perp()))
        }
        DimFrame::Radial { center, .. } | DimFrame::ArcLength { center, .. } => at - center,
        DimFrame::Angular { vertex, .. } => at - vertex,
        DimFrame::HalfAxis { center, .. } => at - center,
    }
}

/// The linear frame a [`DimFrame::HalfAxis`] is drawn as for the stored text `t`: to the end
/// on the text's side, with `t` re-expressed for that frame.
fn half_axis_side(center: Vec2, dir: Vec2, len: f64, t: Vec2) -> (DimFrame, Vec2) {
    let dir = if t.dot(dir) < 0.0 { -dir } else { dir };
    let linear = DimFrame::Linear { p0: center, p1: center + dir * len, dir };
    (linear, encode_text(&linear, center + t))
}

/// Per point: the centre of the connected geometry it belongs to (points joined by curves),
/// which a dimension's default place keeps away from.
pub fn chain_centres(sk: &Sketch) -> Vec<Vec2> {
    let n = sk.points.len();
    let mut parent: Vec<usize> = (0..n).collect();
    for c in &sk.curves {
        let ids = c.kind.point_ids();
        for w in ids.windows(2) {
            union(&mut parent, w[0], w[1]);
        }
    }
    let mut sum = vec![(Vec2::ZERO, 0usize); n];
    let roots: Vec<usize> = (0..n).map(|i| find(&mut parent, i)).collect();
    for (i, r) in roots.iter().enumerate() {
        if let (Some(s), Some(p)) = (sum.get_mut(*r), sk.points.get(i)) {
            s.0 += p.pos;
            s.1 += 1;
        }
    }
    roots.iter().map(|r| sum.get(*r).map(|(s, k)| *s / (*k).max(1) as f64).unwrap_or_default()).collect()
}

/// The default text place of a dimension: a linear one on the side of its points away from
/// `away` (the centre of the geometry it measures), the others where [`dim_layout`] puts them.
/// `half` is the half size of the text box (sketch units): the text sits far enough out that
/// its box stays clear of the measured points (#12482).
pub fn default_text(f: &DimFrame, away: Vec2, px: f64, half: Vec2) -> Option<Vec2> {
    match *f {
        DimFrame::Linear { p0, p1, dir } => {
            let side = if ((p0 + p1) * 0.5 - away).dot(dir.perp()) < -1e-9 { -1.0 } else { 1.0 };
            // A pixel size that isn't a finite number above 0 counts as 1, as in the layout.
            let px = if px.is_finite() && px > 0.0 { px } else { 1.0 };
            Some(Vec2::new(0.0, side * linear_offset(dir, px, half)))
        }
        _ => None,
    }
}

/// How far across from its measured points a linear dimension's unplaced text sits: 22 pixels,
/// or more when the text box (drawn level on screen, `half` its half size) reaches further
/// across `dir` than that, so the box keeps 8 pixels clear of the measured line.
fn linear_offset(dir: Vec2, px: f64, half: Vec2) -> f64 {
    let n = dir.perp();
    let across = half.x.abs() * n.x.abs() + half.y.abs() * n.y.abs();
    let across = if across.is_finite() { across } else { 0.0 };
    (22.0 * px).max(across + 8.0 * px)
}

/// The text offset [`dim_layout_reaching`] uses when a dimension's text was never placed:
/// frame-relative, as in [`encode_text`]. `half` is the half size of the text box.
pub fn default_text_offset(f: &DimFrame, px: f64, half: Vec2) -> Vec2 {
    match *f {
        DimFrame::Linear { dir, .. } => Vec2::new(0.0, linear_offset(dir, px, half)),
        // Where a linear dimension to the minor axis end puts it.
        DimFrame::HalfAxis { dir, len, .. } => dir * (len * 0.5) + dir.perp() * linear_offset(dir, px, half),
        DimFrame::Radial { radius, .. } => Vec2::new(1.0, 1.0) * ((radius + 18.0 * px) * std::f64::consts::FRAC_1_SQRT_2),
        DimFrame::Angular { d0, sweep, .. } => bisector(d0, sweep) * (48.0 * px),
        DimFrame::ArcLength { radius, start, sweep, .. } => Vec2::from_angle(start + sweep * 0.5) * (radius + 20.0 * px),
    }
}

/// The unit direction halfway round an angle from the unit `d0` by `sweep`, where its text sits unless
/// it is placed.
fn bisector(d0: Vec2, sweep: f64) -> Vec2 {
    Vec2::from_angle(d0.angle() + sweep * 0.5)
}

/// Points along an arc around `c` (counter-clockwise from `a0` by `sweep`).
fn arc_pts(c: Vec2, r: f64, a0: f64, sweep: f64) -> Vec<Vec2> {
    let n = ((sweep.abs() / 0.08).ceil() as usize).clamp(2, 200);
    (0..=n).map(|i| c + Vec2::from_angle(a0 + sweep * i as f64 / n as f64) * r).collect()
}

/// The arc around `c` from the nearer end of the arc (`start`, counter-clockwise by `sweep`) to
/// angle `at`, and `over` past it; None when `at` lies on the arc.
fn arc_extension(c: Vec2, r: f64, start: f64, sweep: f64, at: f64, over: f64) -> Option<Vec<Vec2>> {
    if !(r > 0.0 && r.is_finite() && sweep.is_finite() && at.is_finite()) {
        return None;
    }
    let ta = (at - start).rem_euclid(std::f64::consts::TAU);
    if ta <= sweep + 1e-9 {
        return None;
    }
    let past = over / r;
    let (after_end, before_start) = (ta - sweep, std::f64::consts::TAU - ta);
    Some(if after_end <= before_start { arc_pts(c, r, start + sweep, after_end + past) } else { arc_pts(c, r, at - past, before_start + past) })
}

/// The lines a dimension's two extension lines may start from (#1361), for its `p0` and `p1`
/// sides: a dimension to a line reaches the nearest part of that line, not the foot of the
/// measured point, and a dimension between two parallel lines reaches the nearest part of the
/// line whose end it measures from. An angle dimension's two rays reach the lines it measures
/// (#15610). `None` for a side that measures a point.
pub fn dim_reach(sk: &Sketch, k: &ConstraintKind) -> [Option<(Vec2, Vec2)>; 2] {
    use ConstraintKind::*;
    let (p, l, to_line) = match *k {
        PointLineDistance { p, l, .. } => (p, l, true),
        LinearDiameter { p, l, .. } => (p, l, false),
        LineCircleDistance { l, .. } => return [line_ends(sk, l), None],
        Angle { a, b, .. } => return [line_ends(sk, a), line_ends(sk, b)],
        _ => return [None, None],
    };
    let Some((a, b)) = line_ends(sk, l) else { return [None, None] };
    let d = b - a;
    // A line ending at `p` that runs parallel to `l`.
    let parallel = sk.curves.iter().enumerate().find_map(|(i, c)| match c.kind {
        CurveKind::Line { a: pa, b: pb } if i != l && (pa == p || pb == p) => {
            let (u, v) = line_ends(sk, i)?;
            let e = v - u;
            (e.len() > 1e-12 && d.cross(e).abs() <= 1e-9 * d.len() * e.len()).then_some((u, v))
        }
        _ => None,
    });
    [to_line.then_some((a, b)), parallel]
}

/// Where an extension line from what it measures at `p` out to `q` starts: `gap` along it, or at `q`
/// when that is nearer. At `p` when they meet. A drawing's ordinate leaders start by this rule too.
pub fn extension_start(p: Vec2, q: Vec2, gap: f64) -> Vec2 {
    let v = q - p;
    v.normalized().map_or(p, |u| p + u * gap.min(v.len()))
}

/// How close to a gap clear of its view's lines an ordinate leader's start counts as clear: rounding.
const CLEAR_MM: f64 = 1e-6;
/// How near a straight line of its view an ordinate leader runs along it: drawn over it.
const ALONG_MM: f64 = 0.01;
/// The fewest millimetres a leader's start moves on along it in each step of [`clear_start`]'s search,
/// and the most steps: a leader across a whole sheet in its smallest steps.
const CLEAR_STEP_MM: f64 = 1e-4;
const CLEAR_STEPS: usize = 100_000;

/// Where a leader from `p` running along `u` (a unit direction), `across` of it signed along `u`
/// to where it ends or turns, starts, `gap` being the drawing's extension-line gap: as an extension
/// line does, a gap along it ([`extension_start`]), and on past any of `lines` it runs along, until it is a gap clear of them all, so it is never drawn
/// over an object line and leaves a visible gap from the outline (ASME Y14.5). A leader can cross a
/// line further out. Where it ends when it is never clear before then; a gap along `u` when it ends
/// before its point.
pub fn clear_start(p: Vec2, u: Vec2, across: f64, lines: &[Seg2], gap: f64) -> Vec2 {
    if across.is_nan() || across <= 0.0 {
        return p + u * gap;
    }
    let (to, length) = (p + u * across, across);
    let first = extension_start(p, to, gap);
    let corridor: Aabb2 = [p, to].into_iter().collect::<Aabb2>().inflated(gap);
    let near: Vec<&Seg2> = lines.iter().filter(|seg| seg.bounds().meets(&corridor)).collect();
    if near.is_empty() {
        return first;
    }
    // A straight line it runs along, from the leader's point: past its far end.
    let side = u.perp();
    let along = |seg: &&Seg2| match **seg {
        Seg2::Line { a, b } => {
            let parallel = (b - a).normalized().is_some_and(|v| v.perp().dot(u).abs() <= 1e-9);
            (parallel && side.dot(a - p).abs() <= ALONG_MM && side.dot(b - p).abs() <= ALONG_MM).then(|| u.dot(a - p).max(u.dot(b - p)))
        }
        _ => None,
    };
    let mut t = near.iter().filter_map(along).fold(p.dist(first), f64::max);
    // Then on until it is a gap clear of every line: no nearer start can be, as a point moved by `d`
    // along the leader comes at most `d` nearer a line.
    for _ in 0..CLEAR_STEPS {
        if t >= length {
            return to;
        }
        let clear = near.iter().map(|seg| seg.distance_to(p + u * t)).fold(f64::INFINITY, f64::min);
        if !clear.is_finite() || clear >= gap - CLEAR_MM {
            break;
        }
        t += (gap - clear).max(CLEAR_STEP_MM);
    }
    p + u * t.min(length)
}

/// `seg` turned back by the turn whose sine and cosine are `sin` and `cos`: a drawing view's piece of
/// line on paper, on the view's own axes.
pub fn turned_back(seg: &Seg2, sin: f64, cos: f64) -> Seg2 {
    let back = |p: Vec2| Vec2::new(cos * p.x + sin * p.y, -sin * p.x + cos * p.y);
    seg.mapped(back, ArcMap::turn(-sin.det_atan2(cos), false))
}

/// The point of segment `s` nearest `q`.
fn nearest_on(s: (Vec2, Vec2), q: Vec2) -> Vec2 {
    let d = s.1 - s.0;
    let l2 = d.dot(d);
    if !(l2 > 1e-24) {
        return s.0;
    }
    s.0 + d * ((q - s.0).dot(d) / l2).clamp(0.0, 1.0)
}

/// How far the ray from `vertex` along `u` reaches the segment `s`: the distance to the point
/// of `s` on the ray's line, negative when that point lies behind the vertex. Zero when the
/// segment does not lie on the ray's line, as when the two lines are parallel and have no
/// vertex to meet at.
fn ray_reach(vertex: Vec2, u: Vec2, s: (Vec2, Vec2)) -> f64 {
    let d = nearest_on(s, vertex) - vertex;
    let along = d.dot(u);
    if (d - u * along).len() > 1e-6 * (1.0 + along.abs()) {
        return 0.0;
    }
    along
}

/// How far a line from the centre of an upright text box of half size `half` runs along the
/// unit `u` before it leaves the box. An axis `u` doesn't move along gives `h / 0` (infinite,
/// or NaN for an empty box), which `min` passes over.
fn box_exit(half: Vec2, u: Vec2) -> f64 {
    (half.x / u.x.abs()).min(half.y / u.y.abs())
}

/// How far a linear dimension's line runs on past an arrow that is outside, in arrow lengths.
const TAIL: f64 = 1.8;
/// How far an angle's arc runs on past an arrow that is outside, in arrow lengths.
const ARC_TAIL: f64 = 2.0;

/// Half a dimension's text along its line where that runs along the unit `dir` (level, or running
/// along it when `above`), and its text gap.
fn half_along(sizes: &DimSizes, dir: Vec2, half: Vec2) -> f64 {
    let text = if sizes.above { half.x } else { half.x * dir.x.abs() + half.y * dir.y.abs() };
    text + sizes.text_gap
}

/// Whether a dimension's arrows go inside its `span` (a length along its line or arc): it holds them and
/// its text, and the text, `s` along from the middle and `along` half long ([`half_along`]), lies between them.
fn fits(span: f64, s: f64, along: f64, arrow: f64) -> bool {
    span > 2.0 * arrow + 2.0 * along && s.abs() + along <= span * 0.5
}

/// Where [`dim_layout_sized`] puts a dimension's text, from its frame's origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DimText {
    /// The default place ([`default_text_offset`]).
    Default,
    /// A place of its own.
    At(Vec2),
    /// A linear dimension's text this far across its line, and along it in the middle when it fits
    /// between the arrows, or else beyond the arrow at the line's `dir` end, a gap past the arrow's
    /// tail (ISO 129-1). An angle's text this far out from its vertex, in the middle of its arc when it
    /// fits there, or else beyond the arrow at the arc's counter-clockwise end, a gap past the arrow's tail
    /// along the arc's tangent there. The other kinds take their default place.
    Across(f64),
    /// A linear dimension's text this far across its line, near its `end`: its box twice an arrow
    /// and its text gap in from that end's extension line. An angle's this far out from its vertex,
    /// on its arc, as far in from that end's ray. Where it can't be so near that end and still fit
    /// between the arrows it is in the middle, and where it doesn't fit there either it goes beyond
    /// that end's arrow ([`DimText::Beyond`]). The other kinds take their default place (#27222).
    Near(DimEnd, f64),
    /// A linear dimension's or an angle's text as [`DimText::Across`] puts one that doesn't fit, but
    /// beyond the arrow at its `end`, whether it fits between the arrows or not (#27222). The other
    /// kinds take their default place.
    Beyond(DimEnd, f64),
}

/// One end of a linear dimension's line or of an angle's arc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimEnd {
    /// A linear dimension's end its line's `dir` points away from; an angle's clockwise end, its `d0`.
    Low,
    /// A linear dimension's end its line's `dir` points to; an angle's counter-clockwise end.
    High,
}

impl DimEnd {
    /// The other end.
    pub fn other(self) -> DimEnd {
        match self {
            DimEnd::Low => DimEnd::High,
            DimEnd::High => DimEnd::Low,
        }
    }

    /// -1 at the low end, 1 at the high.
    fn sign(self) -> f64 {
        match self {
            DimEnd::Low => -1.0,
            DimEnd::High => 1.0,
        }
    }
}

/// Lay a dimension out. `text` is the stored text position (None: the default place), `px`
/// the sketch length of one screen pixel and `half` the half size of the text box (sketch
/// units), which the dimension line leaves a gap for.
pub fn dim_layout(f: &DimFrame, text: Option<Vec2>, px: f64, half: Vec2) -> DimLayout {
    dim_layout_reaching(f, text, px, half, [None, None])
}

/// [`dim_layout`] with the extension lines of a linear dimension starting from the nearest
/// point of the geometry in `reach` ([`dim_reach`]) instead of the measured points, and an
/// angle dimension's rays reaching the lines they measure.
pub fn dim_layout_reaching(f: &DimFrame, text: Option<Vec2>, px: f64, half: Vec2, reach: [Option<(Vec2, Vec2)>; 2]) -> DimLayout {
    dim_layout_sized(f, text.map_or(DimText::Default, DimText::At), &DimSizes::screen(px), half, reach)
}

/// [`dim_layout_reaching`] with its sizes given: on paper, a drawing's in millimetres. `half` is the
/// text box's half size in the text's own direction ([`DimLayout::text_dir`]).
pub fn dim_layout_sized(f: &DimFrame, text: DimText, sizes: &DimSizes, half: Vec2, reach: [Option<(Vec2, Vec2)>; 2]) -> DimLayout {
    // The text's place from the frame's origin, given its default place.
    let place = |default: Vec2| match (text, *f) {
        (DimText::At(t), _) => t,
        (DimText::Across(h) | DimText::Near(_, h) | DimText::Beyond(_, h), DimFrame::Linear { .. }) => Vec2::new(0.0, h),
        (DimText::Across(h) | DimText::Near(_, h) | DimText::Beyond(_, h), DimFrame::Angular { d0, sweep, .. }) => bisector(d0, sweep) * h,
        (DimText::Default | DimText::Across(_) | DimText::Near(..) | DimText::Beyond(..), _) => default,
    };
    let sizes = sizes.usable();
    let (arrow, gap, text_gap, over) = (sizes.arrow, sizes.gap, sizes.text_gap, sizes.overshoot);
    // The default text places as on screen, in 22nds of the offset: a linear one 22 across, the
    // others 18, 48 and 20 out.
    let px = sizes.offset / 22.0;
    // A text box is no larger than a sketch can be.
    let size = |h: f64| if h.is_finite() { h.clamp(0.0, MAX_COORD) } else { 0.0 };
    let half = Vec2::new(size(half.x), size(half.y));
    let mut out = DimLayout { text_dir: Vec2::X, ..DimLayout::default() };
    match *f {
        DimFrame::HalfAxis { center, dir, len } => {
            let t = place(default_text_offset(f, px, half));
            let (linear, t) = half_axis_side(center, dir, len, t);
            return dim_layout_sized(&linear, DimText::At(t), &sizes, half, reach);
        }
        DimFrame::Linear { p0, p1, dir } => {
            let n = dir.perp();
            let m = (p0 + p1) * 0.5;
            let t = place(default_text_offset(&DimFrame::Linear { p0, p1, dir }, px, half));
            let h = t.y;
            // The dimension line sits `h` across from the middle of the measured points.
            let q0 = p0 + n * (h - (p0 - m).dot(n));
            let q1 = p1 + n * (h - (p1 - m).dot(n));
            for ((p, q), r) in [(p0, q0), (p1, q1)].into_iter().zip(reach) {
                let p = r.map_or(p, |r| nearest_on(r, q));
                if let Some(u) = (q - p).normalized() {
                    out.lines.push(vec![extension_start(p, q, gap), q + u * over]);
                }
            }
            out.extensions = out.lines.len();
            let len = (q1 - q0).dot(dir);
            let (lo, hi) = if len >= 0.0 { (q0, q1) } else { (q1, q0) };
            let span = len.abs();
            let along = half_along(&sizes, dir, half);
            // A text with no place along the line that doesn't fit between the arrows goes beyond the one
            // at the `dir` end, a gap past its tail.
            let beyond = span * 0.5 + arrow * TAIL + along;
            // A text near an end stands twice an arrow and its gap in from that end's extension line,
            // or nearer the middle when the line is too short for that.
            let near = (span * 0.5 - 2.0 * arrow - along).max(0.0);
            let s = match text {
                DimText::Across(_) if !fits(span, 0.0, along, arrow) && beyond.is_finite() => beyond,
                DimText::Near(end, _) if fits(span, 0.0, along, arrow) => end.sign() * near,
                DimText::Near(end, _) | DimText::Beyond(end, _) if beyond.is_finite() => end.sign() * beyond,
                _ => t.x,
            };
            out.text = m + n * h + dir * s;
            if sizes.above {
                // Along the line, read from the bottom of the sheet or, for a vertical line, from
                // the right, `text_gap` clear of the line on its upper side.
                out.text_dir = if dir.x.abs() > 1e-9 { dir * dir.x.signum() } else { Vec2::new(0.0, 1.0) };
                out.text += out.text_dir.perp() * (text_gap + half.y);
            }
            // The line stops where it meets the text box (`meet`): `along` for text above it, the box's
            // edge along the line for level text.
            let meet = if sizes.above { along } else { box_exit(half, dir) + text_gap };
            if fits(span, s, along, arrow) {
                // Arrows inside, pointing out, the line broken around level text.
                out.arrows.push((lo, -dir));
                out.arrows.push((hi, dir));
                let tc = m + n * h + dir * s;
                if sizes.above {
                    out.lines.push(vec![lo, hi]);
                } else {
                    out.lines.push(vec![lo, tc - dir * meet]);
                    out.lines.push(vec![tc + dir * meet, hi]);
                }
            } else {
                // Too tight (or the text pulled out): arrows outside pointing in, short tails.
                out.arrows.push((lo, dir));
                out.arrows.push((hi, -dir));
                let tail = arrow * TAIL;
                out.lines.push(vec![lo - dir * tail, hi + dir * tail]);
                // A text outside the extension lines gets a leader along the line.
                let tc = m + n * h + dir * s;
                let reach = (tc - m - n * h).dot(dir);
                if reach.abs() > span * 0.5 + tail {
                    let end = if reach > 0.0 { hi + dir * tail } else { lo - dir * tail };
                    // Level text ends the leader where it meets the text box; text above it has
                    // the leader run on under it.
                    let side = if sizes.above { reach.signum() } else { -reach.signum() };
                    out.lines.push(vec![end, tc + dir * (meet * side)]);
                }
            }
        }
        DimFrame::Radial { center, radius, diameter, arc } => {
            let t = place(default_text_offset(&DimFrame::Radial { center, radius, diameter, arc }, px, half));
            let u = t.normalized().unwrap_or(Vec2::new(1.0, 1.0) * std::f64::consts::FRAC_1_SQRT_2);
            let d = t.len();
            let at = center + u * radius;
            out.text = center + t;
            // An arrow past the ends of an arc points at the arc's extension (#3393).
            if let Some((start, sweep)) = arc {
                let tips: &[Vec2] = if diameter { &[u, -u] } else { &[u] };
                for tip in tips {
                    if let Some(ext) = arc_extension(center, radius, start, sweep, tip.angle(), over) {
                        out.lines.push(ext);
                    }
                }
            }
            out.extensions = out.lines.len();
            // The leader stops where it meets the (level) text box.
            let rim = box_exit(half, u) + text_gap;
            let from = if diameter { center - u * radius } else { center };
            if d > radius {
                // Leader from the far side (or centre) out to the text, arrows on the rim.
                out.lines.push(vec![from, center + u * (d - rim).max(radius)]);
                out.arrows.push((at, u));
                if diameter {
                    out.arrows.push((center - u * radius, -u));
                }
            } else {
                // Text inside: the line runs rim to rim (or centre to rim) around it.
                let end = center + u * radius;
                let t0 = (d - rim).max(0.0);
                let start_d = if diameter { -radius } else { 0.0 };
                if t0 > start_d {
                    out.lines.push(vec![from, center + u * t0]);
                }
                if d + rim < radius {
                    out.lines.push(vec![center + u * (d + rim), end]);
                }
                out.arrows.push((at, u));
                if diameter {
                    out.arrows.push((center - u * radius, -u));
                }
            }
        }
        DimFrame::Angular { vertex, d0, sweep } => {
            let a0 = d0.angle();
            let t = place(default_text_offset(&DimFrame::Angular { vertex, d0, sweep }, px, half));
            let r = t.len().max(arrow);
            out.text = vertex + t;
            // Extension rays from the vertex out past the arc, reaching the lines they measure
            // (#15610): two lines that do not meet have their vertex where their extensions
            // cross, far from them, and the rays are what keeps the dimension attached.
            for (a, seg) in [a0, a0 + sweep].into_iter().zip(reach) {
                let u = Vec2::from_angle(a);
                let along = seg.map_or(0.0, |s| ray_reach(vertex, u, s));
                let from = if along < 0.0 { along } else { (r * 0.15).min(gap * 3.0) };
                let to = if along > r + over { along } else { r + over };
                out.lines.push(vec![vertex + u * from, vertex + u * to]);
            }
            out.extensions = out.lines.len();
            let arc_len = r * sweep;
            // A text with no place along the arc that doesn't fit on it between the arrows goes beyond the
            // one at the counter-clockwise end, as a linear one does: from its tip along the arc's tangent out
            // of the angle (`out_dir`), its tail, a gap and half the level text. Its box is then past the line
            // through the vertex and that tip, where no part of the angle reaches, and the tail's arc, which
            // runs no further along `out_dir` than its own length, stays short of it (#13937).
            let end = Vec2::from_angle(a0 + sweep);
            let out_dir = end.perp();
            let level = DimSizes { above: false, ..sizes };
            // Beyond the arrow at either end, out of the angle along the arc's tangent there.
            let beyond_at = |e: DimEnd| {
                let (tip, out) = match e {
                    DimEnd::High => (end, out_dir),
                    DimEnd::Low => (Vec2::from_angle(a0), -Vec2::from_angle(a0).perp()),
                };
                vertex + tip * r + out * (ARC_TAIL * arrow + half_along(&level, out, half))
            };
            let along = half_along(&level, bisector(d0, sweep).perp(), half);
            let fits_arc = fits(arc_len, 0.0, along, arrow);
            let beyond = match text {
                DimText::Across(_) if !fits_arc => Some(beyond_at(DimEnd::High)),
                DimText::Near(e, _) if !fits_arc => Some(beyond_at(e)),
                DimText::Beyond(e, _) => Some(beyond_at(e)),
                _ => None,
            };
            // Near an end: twice an arrow and its gap along the arc in from that end's ray, or nearer
            // the middle when the arc is too short for that.
            if let DimText::Near(e, _) = text
                && fits_arc
            {
                let near = (arc_len * 0.5 - 2.0 * arrow - along).max(0.0) / r;
                out.text = vertex + Vec2::from_angle(a0 + sweep * 0.5 + e.sign() * near) * r;
            }
            if arc_len > 2.5 * arrow && beyond.is_none() {
                out.lines.push(arc_pts(vertex, r, a0, sweep));
                out.arrows.push((vertex + Vec2::from_angle(a0) * r, -Vec2::from_angle(a0).perp()));
                out.arrows.push((vertex + end * r, out_dir));
            } else {
                // A narrow angle, or its text beyond: arrows outside the sector pointing in.
                let tail = ARC_TAIL * arrow / r;
                out.lines.push(arc_pts(vertex, r, a0 - tail, sweep + 2.0 * tail));
                out.arrows.push((vertex + Vec2::from_angle(a0) * r, Vec2::from_angle(a0).perp()));
                out.arrows.push((vertex + end * r, -out_dir));
            }
            if let Some(at) = beyond {
                out.text = at;
            }
            // Text placed beyond the sector: the arc reaches round to it.
            let ta = (t.angle() - a0).rem_euclid(std::f64::consts::TAU);
            if ta > sweep && beyond.is_none() {
                let (from, by) =
                    if ta - sweep < std::f64::consts::TAU - ta { (a0 + sweep, ta - sweep) } else { (t.angle(), std::f64::consts::TAU - ta) };
                out.lines.push(arc_pts(vertex, r, from, by));
            }
        }
        DimFrame::ArcLength { center, radius, start, sweep } => {
            let t = place(default_text_offset(&DimFrame::ArcLength { center, radius, start, sweep }, px, half));
            let r = t.len().max(arrow);
            out.text = center + t;
            for a in [start, start + sweep] {
                let u = Vec2::from_angle(a);
                let (from, to) = if r >= radius { (radius + gap, r + over) } else { (radius - gap, r - over) };
                out.lines.push(vec![center + u * from, center + u * to]);
            }
            out.extensions = out.lines.len();
            out.lines.push(arc_pts(center, r, start, sweep));
            out.arrows.push((center + Vec2::from_angle(start) * r, -Vec2::from_angle(start).perp()));
            out.arrows.push((center + Vec2::from_angle(start + sweep) * r, Vec2::from_angle(start + sweep).perp()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec2, b: Vec2) -> bool {
        a.dist(b) < 1e-9
    }

    #[test]
    fn linear_dimension_has_extension_lines_and_inward_arrows() {
        let f = DimFrame::Linear { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(100.0, 0.0), dir: Vec2::X };
        let l = dim_layout(&f, Some(Vec2::new(0.0, 10.0)), 0.1, Vec2::new(2.0, 1.0));
        assert!(close(l.text, Vec2::new(50.0, 10.0)));
        assert_eq!(l.arrows.len(), 2);
        // Arrows at the dimension line ends, pointing outwards.
        assert!(close(l.arrows[0].0, Vec2::new(0.0, 10.0)) && close(l.arrows[0].1, -Vec2::X));
        assert!(close(l.arrows[1].0, Vec2::new(100.0, 10.0)) && close(l.arrows[1].1, Vec2::X));
        // Two extension lines going up from the points, then the line broken around the text.
        assert_eq!(l.lines.len(), 4);
        assert!(l.lines[0][0].y > 0.0 && l.lines[0][1].y > 10.0);
        assert!(l.lines[2][1].x < 48.0 && l.lines[3][0].x > 52.0);
    }

    #[test]
    fn short_linear_dimension_flips_arrows_outside() {
        let f = DimFrame::Linear { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(2.0, 0.0), dir: Vec2::X };
        let l = dim_layout(&f, None, 0.1, Vec2::new(2.0, 1.0));
        assert!(close(l.arrows[0].1, Vec2::X) && close(l.arrows[1].1, -Vec2::X));
    }

    #[test]
    fn unplaced_linear_text_sits_beside_the_line_it_measures() {
        // #12482: the value is drawn level on screen, so on a vertical line a wide value reached
        // back over the line from the fixed 22 px default place. One pixel is 0.1 here and the
        // text box is 60 x 16 px.
        let (px, half) = (0.1, Vec2::new(3.0, 0.8));
        // How far the text box stays from the measured line, along `n`.
        let clear = |f: &DimFrame, text: Option<Vec2>, n: Vec2| {
            let DimFrame::Linear { p0, .. } = *f else { return f64::NAN };
            let at = dim_layout(f, text, px, half).text;
            let across = half.x * n.x.abs() + half.y * n.y.abs();
            (at - p0).dot(n).abs() - across
        };
        let tall = DimFrame::Linear { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(0.0, 10.0), dir: Vec2::Y };
        // The shape is to the right of the line: the text goes left, clear of the line.
        let t = default_text(&tall, Vec2::new(5.0, 5.0), px, half);
        assert!(dim_layout(&tall, t, px, half).text.x < 0.0, "{t:?}");
        assert!(clear(&tall, t, Vec2::X) >= 8.0 * px - 1e-9, "{}", clear(&tall, t, Vec2::X));
        assert!(clear(&tall, None, Vec2::X) >= 8.0 * px - 1e-9);
        // A slanted line too.
        let d = Vec2::new(1.0, 2.0).normalized().unwrap_or(Vec2::X);
        let slant = DimFrame::Linear { p0: Vec2::ZERO, p1: d * 10.0, dir: d };
        let t = default_text(&slant, Vec2::new(5.0, 0.0), px, half);
        assert!(clear(&slant, t, d.perp()) >= 8.0 * px - 1e-9);
        // A short value over a level line keeps the 22 px place it always had.
        let wide = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(10.0, 0.0), dir: Vec2::X };
        let t = default_text(&wide, Vec2::new(5.0, 5.0), px, half);
        assert!(t.is_some_and(|t| close(t, Vec2::new(0.0, -2.2))), "{t:?}");
        // A box of no finite size still gets a finite place.
        assert!(default_text(&tall, Vec2::ZERO, px, Vec2::new(f64::INFINITY, f64::NAN)).is_some_and(|t| t.is_finite()));
    }

    #[test]
    fn text_position_round_trips_through_the_frame() {
        let f = DimFrame::Linear { p0: Vec2::new(1.0, 2.0), p1: Vec2::new(31.0, 42.0), dir: Vec2::new(0.6, 0.8) };
        let at = Vec2::new(7.0, 30.0);
        let enc = encode_text(&f, at);
        assert!(close(dim_layout(&f, Some(enc), 0.1, Vec2::ZERO).text, at));
        let r = DimFrame::Radial { center: Vec2::new(5.0, 5.0), radius: 3.0, diameter: true, arc: None };
        assert!(close(dim_layout(&r, Some(encode_text(&r, at)), 0.1, Vec2::ZERO).text, at));
    }

    #[test]
    fn an_ellipse_s_minor_radius_is_drawn_as_the_distance_to_its_axis_end() {
        // A turned ellipse whose minor axis line was deleted: its minor radius is drawn as the
        // distance from the centre to the minor axis end would be, on whichever side the text is.
        let mut sk = Sketch::new();
        let major = Vec2::new(1.0, 1.0) * (20.0 * std::f64::consts::FRAC_1_SQRT_2);
        let c = sk.add_point(Vec2::ZERO, None).unwrap_or(0);
        let m = sk.add_point(major, None).unwrap_or(0);
        let e = sk.add_curve(CurveKind::Ellipse { c, m, r: 8.0 }, None).unwrap_or(0);
        let f =
            dim_frame(&sk, &ConstraintKind::Radius { c: e, value: 8.0 }).unwrap_or(DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::ZERO, dir: Vec2::X });
        assert!(matches!(f, DimFrame::HalfAxis { .. }), "{f:?}");
        // Its text is stored from the centre, as it was while it was drawn as a radius, so a
        // design saved then keeps the text where it was placed.
        let at = Vec2::new(3.0, 17.0);
        let radial = DimFrame::Radial { center: Vec2::ZERO, radius: 8.0, diameter: false, arc: None };
        assert!(close(encode_text(&f, at), encode_text(&radial, at)));
        assert!(close(dim_layout(&f, Some(encode_text(&radial, at)), 0.1, Vec2::ZERO).text, at));
        let minor = Vec2::new(-1.0, 1.0) * (8.0 * std::f64::consts::FRAC_1_SQRT_2);
        for end in [minor, minor * -1.0] {
            let to_end = DimFrame::Linear { p0: Vec2::ZERO, p1: end, dir: end * (1.0 / 8.0) };
            for at in [end * 1.6 + major * 0.2, end * 0.5 - major * 0.9] {
                let half = dim_layout(&f, Some(encode_text(&f, at)), 0.1, Vec2::new(2.0, 1.0));
                let axis = dim_layout(&to_end, Some(encode_text(&to_end, at)), 0.1, Vec2::new(2.0, 1.0));
                let same = |a: &[Vec2], b: &[Vec2]| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| close(*p, *q));
                assert!(close(half.text, at) && close(half.text, axis.text), "{at:?}");
                assert!(
                    half.lines.len() == axis.lines.len() && half.lines.iter().zip(&axis.lines).all(|(a, b)| same(a, b)),
                    "{at:?}: {half:?} {axis:?}"
                );
                let tips = |l: &DimLayout| l.arrows.iter().map(|a| a.0).collect::<Vec<_>>();
                assert!(same(&tips(&half), &tips(&axis)), "{at:?}");
            }
        }
    }

    #[test]
    fn diameter_has_arrows_on_both_sides() {
        let r = DimFrame::Radial { center: Vec2::ZERO, radius: 10.0, diameter: true, arc: None };
        let l = dim_layout(&r, Some(Vec2::new(20.0, 0.0)), 0.1, Vec2::new(2.0, 1.0));
        assert_eq!(l.arrows.len(), 2);
        assert!(close(l.arrows[0].0, Vec2::new(10.0, 0.0)) && close(l.arrows[1].0, Vec2::new(-10.0, 0.0)));
        let r = DimFrame::Radial { center: Vec2::ZERO, radius: 10.0, diameter: false, arc: None };
        assert_eq!(dim_layout(&r, None, 0.1, Vec2::ZERO).arrows.len(), 1);
    }

    #[test]
    fn an_arrow_past_the_end_of_an_arc_points_at_its_extension() {
        // #3393: a quarter arc from 0° to 90°; a radius dimension dragged to 135° gets the arc
        // continued from its 90° end round to the arrow, and a little past it.
        let mut sk = Sketch::new();
        let c = sk.add_arc(Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), [None, None, None], None).unwrap_or(0);
        let f =
            dim_frame(&sk, &ConstraintKind::Radius { c, value: 10.0 }).unwrap_or(DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::ZERO, dir: Vec2::X });
        let DimFrame::Radial { arc: Some((start, sweep)), .. } = f else { panic!("an arc's frame keeps its span: {f:?}") };
        assert!(start.abs() < 1e-9 && (sweep - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        let on_circle = |line: &Vec<Vec2>| line.len() > 2 && line.iter().all(|p| (p.len() - 10.0).abs() < 1e-9);
        let lay = dim_layout(&f, Some(Vec2::from_angle(0.75 * std::f64::consts::PI) * 20.0), 0.1, Vec2::new(2.0, 1.0));
        let ext: Vec<_> = lay.lines.iter().filter(|l| on_circle(l)).collect();
        assert_eq!(ext.len(), 1, "{:?}", lay.lines);
        let (first, last) = (ext[0][0], ext[0][ext[0].len() - 1]);
        assert!(first.dist(Vec2::new(0.0, 10.0)) < 1e-9, "starts at the arc's end: {first:?}");
        assert!((last.angle() - (0.75 * std::f64::consts::PI + 0.4 / 10.0)).abs() < 1e-9, "ends just past the arrow: {last:?}");
        // Dragged before the start (at -45°) the extension runs from the arrow to the start.
        let lay = dim_layout(&f, Some(Vec2::from_angle(-0.25 * std::f64::consts::PI) * 20.0), 0.1, Vec2::new(2.0, 1.0));
        let ext: Vec<_> = lay.lines.iter().filter(|l| on_circle(l)).collect();
        assert_eq!(ext.len(), 1);
        assert!(ext[0][ext[0].len() - 1].dist(Vec2::new(10.0, 0.0)) < 1e-9);
        // On the arc, or on a full circle, nothing is added.
        let on_arc = dim_layout(&f, Some(Vec2::from_angle(0.25 * std::f64::consts::PI) * 20.0), 0.1, Vec2::new(2.0, 1.0));
        assert!(!on_arc.lines.iter().any(on_circle));
        let circle = DimFrame::Radial { center: Vec2::ZERO, radius: 10.0, diameter: false, arc: None };
        assert!(!dim_layout(&circle, Some(Vec2::new(-20.0, 0.0)), 0.1, Vec2::ZERO).lines.iter().any(on_circle));
        // A diameter of the arc extends towards both arrows.
        let DimFrame::Radial { center, radius, arc, .. } = f else { return };
        let dia = DimFrame::Radial { center, radius, diameter: true, arc };
        let lay = dim_layout(&dia, Some(Vec2::from_angle(0.75 * std::f64::consts::PI) * 20.0), 0.1, Vec2::new(2.0, 1.0));
        assert_eq!(lay.lines.iter().filter(|l| on_circle(l)).count(), 2);
    }

    #[test]
    fn angle_frame_uses_the_rays_toward_the_lines() {
        let mut sk = Sketch::new();
        let a = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), None, None, None).unwrap_or(0);
        let b = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0), Some(1), None, None).unwrap_or(0);
        let k = ConstraintKind::Angle { a, b, value: std::f64::consts::FRAC_PI_2, flip: false };
        let Some(DimFrame::Angular { vertex, d0, sweep }) = dim_frame(&sk, &k) else { panic!("no frame") };
        assert!(close(vertex, Vec2::ZERO) && close(d0, Vec2::X));
        assert!((sweep - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let l = dim_layout(&DimFrame::Angular { vertex, d0, sweep }, None, 0.1, Vec2::ZERO);
        assert_eq!(l.arrows.len(), 2);
        assert!(l.text.x > 0.0 && l.text.y > 0.0);
    }

    #[test]
    fn an_angle_dimension_reaches_the_lines_it_measures() {
        // #15610: two lines joined by an arc do not meet, so the angle's vertex is where their
        // extensions cross, far from the geometry; its rays have to reach the lines it measures.
        let mut sk = Sketch::new();
        let a = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), None, None, None).unwrap_or(0);
        let b = sk.add_line(Vec2::new(0.0, 10.0), Vec2::new(100.0, 20.0), None, None, None).unwrap_or(0);
        let k = ConstraintKind::Angle { a, b, value: 0.1, flip: false };
        let f = dim_frame(&sk, &k).unwrap_or(DimFrame::Radial { center: Vec2::ZERO, radius: 1.0, diameter: false, arc: None });
        let DimFrame::Angular { vertex, .. } = f else { panic!("an angle is drawn as an angle: {f:?}") };
        assert!(vertex.dist(Vec2::new(-100.0, 0.0)) < 1e-6, "the vertex is where the extensions cross: {vertex:?}");
        let reach = dim_reach(&sk, &k);
        assert!(reach[0].is_some() && reach[1].is_some(), "{reach:?}");
        let ray_ends = |lay: &DimLayout| -> Vec<Vec2> { lay.lines.iter().filter(|l| l.len() == 2).map(|l| l[l.len() - 1]).collect() };
        let lay = dim_layout_reaching(&f, None, 0.1, Vec2::new(2.0, 1.0), reach);
        let ends = ray_ends(&lay);
        assert!(ends.iter().any(|p| p.dist(Vec2::new(0.0, 0.0)) < 1e-6), "the first ray reaches the lower line: {ends:?}");
        assert!(ends.iter().any(|p| p.dist(Vec2::new(0.0, 10.0)) < 1e-6), "the second ray reaches the upper line: {ends:?}");
        // Without the lines the rays stop at the arc, short of the lines.
        let plain = ray_ends(&dim_layout(&f, None, 0.1, Vec2::new(2.0, 1.0)));
        assert!(plain.iter().all(|p| p.dist(vertex) < 20.0), "{plain:?}");
        // Two lines that meet keep their rays at the arc: there is nothing to reach.
        let mut sk = Sketch::new();
        let a = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), None, None, None).unwrap_or(0);
        let b = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0), Some(1), None, None).unwrap_or(0);
        let k = ConstraintKind::Angle { a, b, value: std::f64::consts::FRAC_PI_2, flip: false };
        let f = dim_frame(&sk, &k).unwrap_or(DimFrame::Radial { center: Vec2::ZERO, radius: 1.0, diameter: false, arc: None });
        let ends = ray_ends(&dim_layout_reaching(&f, None, 0.1, Vec2::new(2.0, 1.0), dim_reach(&sk, &k)));
        assert!(ends.iter().all(|p| p.dist(Vec2::ZERO) < 20.0), "{ends:?}");
    }

    #[test]
    fn angle_frame_follows_its_text_into_the_opposite_sector() {
        // #11800: a long base running left to the corner, a short line up and right from it.
        // The 45° between the base's direction and the slanted one is drawn below left, past
        // the slanted line, unless the text sits above right, past the base.
        let mut sk = Sketch::new();
        let a = sk.add_line(Vec2::new(-100.0, 0.0), Vec2::new(0.0, 0.0), None, None, None).unwrap_or(0);
        let b = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(30.0, 30.0), Some(2), None, None).unwrap_or(0);
        let k = ConstraintKind::Angle { a, b, value: std::f64::consts::FRAC_PI_4, flip: false };
        let d0 = |text: Option<Vec2>| match dim_frame_at(&sk, &k, text) {
            Some(DimFrame::Angular { d0, sweep, .. }) if (sweep - std::f64::consts::FRAC_PI_4).abs() < 1e-12 => d0,
            other => panic!("{other:?}"),
        };
        assert!(close(d0(None), -Vec2::X));
        assert!(close(d0(Some(Vec2::new(20.0, 5.0))), Vec2::X));
        assert!(close(d0(Some(Vec2::new(-20.0, -5.0))), -Vec2::X));
        // Text in a sector of the other angle, at the vertex or not finite: as without text.
        for t in [Vec2::new(-5.0, 20.0), Vec2::ZERO, Vec2::new(f64::NAN, 1.0)] {
            assert!(close(d0(Some(t)), -Vec2::X), "{t:?}");
        }
        // Other dimensions do not change with their text.
        let len = ConstraintKind::Length { l: a, value: 100.0 };
        assert_eq!(dim_frame_at(&sk, &len, Some(Vec2::new(0.0, -30.0))), dim_frame(&sk, &len));
    }

    #[test]
    fn extension_lines_reach_the_nearest_part_of_the_lines_measured() {
        // #1361: two parallel lines dimensioned from the low end of one; the dimension placed
        // across their middles needs no extension lines, one placed above them reaches their
        // top ends, not the low end.
        let mut sk = Sketch::new();
        let l = sk.add_line(Vec2::new(0.0, -100.0), Vec2::new(0.0, 100.0), None, None, None).unwrap_or(0);
        let m = sk.add_line(Vec2::new(30.0, -80.0), Vec2::new(30.0, 90.0), None, None, None).unwrap_or(0);
        let p = sk.curves[m].kind.point_ids()[0];
        let k = ConstraintKind::PointLineDistance { p, l, value: 30.0 };
        let f = dim_frame(&sk, &k).unwrap_or(DimFrame::Radial { center: Vec2::ZERO, radius: 1.0, diameter: false, arc: None });
        let reach = dim_reach(&sk, &k);
        assert!(reach[0].is_some() && reach[1].is_some());
        let extension_ys = |at: Vec2| -> Vec<(f64, f64)> {
            let lay = dim_layout_reaching(&f, Some(encode_text(&f, at)), 0.1, Vec2::new(2.0, 1.0), reach);
            lay.lines.iter().filter(|line| line.len() == 2 && (line[0].x - line[1].x).abs() < 1e-9).map(|line| (line[0].y, line[1].y)).collect()
        };
        assert!(extension_ys(Vec2::new(15.0, 50.0)).is_empty(), "{:?}", extension_ys(Vec2::new(15.0, 50.0)));
        let above = extension_ys(Vec2::new(15.0, 120.0));
        assert_eq!(above.len(), 2);
        assert!((above[0].0 - 100.3).abs() < 1e-9 && (above[1].0 - 90.3).abs() < 1e-9, "{above:?}");
        // Without the lines' reach the extension lines start at the measured point's height.
        let lay = dim_layout(&f, Some(encode_text(&f, Vec2::new(15.0, 120.0))), 0.1, Vec2::new(2.0, 1.0));
        assert!(lay.lines.iter().any(|line| (line[0].y + 79.7).abs() < 1e-9));
        // A point that is not the end of a parallel line keeps its own extension line.
        let mut sk = Sketch::new();
        let l = sk.add_line(Vec2::new(0.0, -100.0), Vec2::new(0.0, 100.0), None, None, None).unwrap_or(0);
        let q = sk.add_point(Vec2::new(30.0, -80.0), None).unwrap_or(0);
        assert!(dim_reach(&sk, &ConstraintKind::PointLineDistance { p: q, l, value: 30.0 })[1].is_none());
    }

    /// Example paper sizes in millimetres, round numbers rather than any standard's.
    const PAPER: DimSizes = DimSizes { arrow: 3.0, gap: 1.0, text_gap: 1.0, overshoot: 2.0, offset: 10.0, above: false };

    /// One frame of each kind.
    fn each_kind() -> [DimFrame; 4] {
        [
            DimFrame::Linear { p0: Vec2::new(1.0, 2.0), p1: Vec2::new(31.0, 42.0), dir: Vec2::new(0.6, 0.8) },
            DimFrame::Radial { center: Vec2::new(5.0, 5.0), radius: 3.0, diameter: true, arc: Some((0.2, 1.0)) },
            DimFrame::Angular { vertex: Vec2::ZERO, d0: Vec2::X, sweep: 1.0 },
            DimFrame::ArcLength { center: Vec2::ZERO, radius: 10.0, start: 0.5, sweep: 2.0 },
        ]
    }

    fn same_layout(a: &DimLayout, b: &DimLayout, tol: f64) -> bool {
        let near = |p: &Vec2, q: &Vec2| p.dist(*q) <= tol;
        let same_lines = a.lines.len() == b.lines.len()
            && a.lines.iter().zip(&b.lines).all(|(l, m)| l.len() == m.len() && l.iter().zip(m).all(|(p, q)| near(p, q)));
        let same_arrows = a.arrows.len() == b.arrows.len() && a.arrows.iter().zip(&b.arrows).all(|(p, q)| near(&p.0, &q.0) && near(&p.1, &q.1));
        same_lines && same_arrows && near(&a.text, &b.text) && near(&a.text_dir, &b.text_dir)
    }

    #[test]
    fn screen_sizes_keep_every_default_place() {
        let px = 0.1;
        let s = DimSizes::screen(px);
        assert_eq!((s.arrow, s.gap, s.overshoot, s.offset, s.above), (9.0 * px, 3.0 * px, 4.0 * px, 22.0 * px, false));
        // The default places as they were written before the sizes were a parameter.
        let [linear, radial, angular, arc] = each_kind();
        let defaults = [
            (linear, Vec2::new(0.0, 22.0 * px)),
            (radial, Vec2::new(1.0, 1.0) * ((3.0 + 18.0 * px) * std::f64::consts::FRAC_1_SQRT_2)),
            (angular, Vec2::from_angle(0.5) * (48.0 * px)),
            (arc, Vec2::from_angle(1.5) * (10.0 + 20.0 * px)),
        ];
        // A 10 x 5 px text box: across the slanted linear one it reaches 5.5 px, short of the 14 px
        // past which an unplaced text moves further out to stay 8 px clear (#12482).
        let half = Vec2::new(0.5, 0.25);
        for (f, t) in defaults {
            let lay = dim_layout(&f, None, px, half);
            assert!(same_layout(&lay, &dim_layout(&f, Some(t), px, half), 1e-12), "{f:?}: {lay:?}");
            assert_eq!(lay, dim_layout_sized(&f, DimText::Default, &s, half, [None, None]));
            assert_eq!(lay.text_dir, Vec2::X);
        }
        assert_eq!(default_text(&linear, Vec2::ZERO, px, half), Some(Vec2::new(0.0, 22.0 * px)));
        assert_eq!(default_text(&linear, Vec2::new(0.0, 100.0), px, half), Some(Vec2::new(0.0, -22.0 * px)));
        // A pixel size that isn't a finite number above 0 counts as 1, there as in the layout.
        assert_eq!(default_text(&linear, Vec2::ZERO, f64::NAN, half), Some(Vec2::new(0.0, 22.0)));
    }

    #[test]
    fn paper_sizes_are_the_same_length_at_every_scale() {
        // A 100 mm edge at 1:2 is 50 mm on paper; its dimension line sits 10 mm from it by default.
        let edge = |scale: f64| DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(100.0 * scale, 0.0), dir: Vec2::X };
        let half = Vec2::new(4.0, 1.75);
        let lay = dim_layout_sized(&edge(0.5), DimText::Default, &PAPER, half, [None, None]);
        assert!(close(lay.arrows[0].0, Vec2::new(0.0, 10.0)) && close(lay.arrows[1].0, Vec2::new(50.0, 10.0)), "{lay:?}");
        for scale in [1.0, 0.5, 0.2] {
            let lay = dim_layout_sized(&edge(scale), DimText::Default, &PAPER, half, [None, None]);
            let end = 100.0 * scale;
            // Extension lines `gap` clear of the edge and `overshoot` past the dimension line.
            assert!(close(lay.lines[0][0], Vec2::new(0.0, 1.0)) && close(lay.lines[0][1], Vec2::new(0.0, 12.0)), "1:{}: {lay:?}", 1.0 / scale);
            assert!(close(lay.lines[1][0], Vec2::new(end, 1.0)) && close(lay.lines[1][1], Vec2::new(end, 12.0)), "1:{}: {lay:?}", 1.0 / scale);
            // The line broken round the text, `gap` clear of it on each side.
            let mid = end / 2.0;
            assert!(
                close(lay.lines[2][1], Vec2::new(mid - 5.0, 10.0)) && close(lay.lines[3][0], Vec2::new(mid + 5.0, 10.0)),
                "1:{}: {lay:?}",
                1.0 / scale
            );
        }
        // A 5 mm span is too tight: the arrows go outside, pointing in, with tails of 1.8 arrows.
        let lay = dim_layout_sized(&edge(0.05), DimText::Default, &PAPER, half, [None, None]);
        assert!(close(lay.arrows[0].1, Vec2::X) && close(lay.arrows[1].1, -Vec2::X), "{lay:?}");
        assert!(close(lay.lines[2][0], Vec2::new(-5.4, 10.0)) && close(lay.lines[2][1], Vec2::new(10.4, 10.0)), "{lay:?}");
    }

    /// The text's own gap moves only what stands round the text: every extension line, on every
    /// kind, stays where the measured gap puts it (#32090).
    #[test]
    fn the_text_gap_moves_the_text_and_never_an_extension_line() {
        let half = Vec2::new(4.0, 1.75);
        for sizes in [PAPER, DimSizes { above: true, ..PAPER }] {
            let wide = DimSizes { text_gap: 3.0, ..sizes };
            for f in each_kind() {
                let a = dim_layout_sized(&f, DimText::Default, &sizes, half, [None, None]);
                let b = dim_layout_sized(&f, DimText::Default, &wide, half, [None, None]);
                assert_eq!(a.extensions, b.extensions, "{f:?}");
                assert_eq!(a.lines[..a.extensions], b.lines[..b.extensions], "{f:?}");
            }
        }
        // A level text breaks its line 2 mm further off on each side; a text above stands 2 mm higher.
        let f = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(100.0, 0.0), dir: Vec2::X };
        let at = DimText::At(Vec2::new(0.0, 10.0));
        let level = dim_layout_sized(&f, at, &DimSizes { text_gap: 3.0, ..PAPER }, half, [None, None]);
        assert!(close(level.lines[2][1], Vec2::new(43.0, 10.0)) && close(level.lines[3][0], Vec2::new(57.0, 10.0)), "{level:?}");
        let above = dim_layout_sized(&f, at, &DimSizes { text_gap: 3.0, above: true, ..PAPER }, half, [None, None]);
        assert!(close(above.text, Vec2::new(50.0, 14.75)), "{above:?}");
    }

    #[test]
    fn text_above_runs_along_an_unbroken_line() {
        let above = DimSizes { above: true, ..PAPER };
        let half = Vec2::new(8.0, 1.75);
        let f = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(100.0, 0.0), dir: Vec2::X };
        let lay = dim_layout_sized(&f, DimText::At(Vec2::new(0.0, 10.0)), &above, half, [None, None]);
        // Two extension lines and one stroke from arrow to arrow.
        assert_eq!(lay.lines.len(), 3, "{lay:?}");
        assert!(close(lay.lines[2][0], Vec2::new(0.0, 10.0)) && close(lay.lines[2][1], Vec2::new(100.0, 10.0)), "{lay:?}");
        // The text `gap` and half its height above the line, running along it.
        assert!(close(lay.text, Vec2::new(50.0, 12.75)) && close(lay.text_dir, Vec2::X), "{lay:?}");
        // A vertical line's text is on its left, read from the right.
        let v = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(0.0, 100.0), dir: Vec2::new(0.0, 1.0) };
        let lay = dim_layout_sized(&v, DimText::At(Vec2::new(0.0, 10.0)), &above, half, [None, None]);
        assert!(close(lay.text, Vec2::new(-12.75, 50.0)) && close(lay.text_dir, Vec2::new(0.0, 1.0)), "{lay:?}");
        // Along a vertical line it is the text's length that has to fit: 16 mm of it doesn't fit
        // between the arrows of a 20 mm span, so they go outside, pointing in.
        let short = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(0.0, 20.0), dir: Vec2::new(0.0, 1.0) };
        let lay = dim_layout_sized(&short, DimText::At(Vec2::new(0.0, 10.0)), &above, half, [None, None]);
        assert!(close(lay.arrows[0].1, Vec2::new(0.0, 1.0)), "{lay:?}");
        // At any angle and either way round, the text runs along the line pointing right (up when
        // vertical), on its upper side.
        for deg in [0.0_f64, 45.0, 90.0, 135.0] {
            let d = Vec2::from_angle(deg.to_radians());
            let (a, b) = (Vec2::new(3.0, 4.0), Vec2::new(3.0, 4.0) + d * 50.0);
            for (p0, p1, dir) in [(a, b, d), (b, a, d), (a, b, -d), (b, a, -d)] {
                let lay = dim_layout_sized(&DimFrame::Linear { p0, p1, dir }, DimText::At(Vec2::new(0.0, 10.0)), &above, half, [None, None]);
                let t = lay.text_dir;
                assert!(t.x > 1e-9 || close(t, Vec2::new(0.0, 1.0)), "{deg}°: {t:?}");
                assert!((t.dot(d).abs() - 1.0).abs() < 1e-9, "{deg}°: {t:?} along the line");
                let on_line = (p0 + p1) * 0.5 + dir.perp() * 10.0;
                assert!(close(lay.text, on_line + t.perp() * 2.75), "{deg}°: {lay:?}");
            }
        }
        // Too tight, with the text pulled out to the right: the leader runs on under the whole text.
        let tight = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(5.0, 0.0), dir: Vec2::X };
        let lay = dim_layout_sized(&tight, DimText::At(Vec2::new(20.0, 10.0)), &above, half, [None, None]);
        assert!(close(lay.arrows[0].1, Vec2::X) && close(lay.text, Vec2::new(22.5, 12.75)), "{lay:?}");
        let leader = lay.lines.last();
        assert!(leader.is_some_and(|l| close(l[0], Vec2::new(10.4, 10.0)) && close(l[1], Vec2::new(31.5, 10.0))), "{lay:?}");
    }

    /// A text with no place of its own that doesn't fit between the arrows goes beyond the arrow at
    /// the line's `dir` end, a gap past its tail, and the line runs on under it (#13393, ISO 129-1).
    /// It moves exactly where the arrows go outside.
    #[test]
    fn an_unplaced_text_that_does_not_fit_goes_beyond_an_arrow() {
        let above = DimSizes { above: true, ..PAPER };
        // "10.00" in 3.5 mm text over a 10 mm span: 5 to the middle, a 5.4 tail, a 1 gap and half the text.
        let half = Vec2::new(6.5, 1.75);
        let f = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(10.0, 0.0), dir: Vec2::X };
        let lay = dim_layout_sized(&f, DimText::Across(10.0), &above, half, [None, None]);
        // 17.9 along from the middle, 1.75 above the line and a gap.
        assert!(close(lay.arrows[0].1, Vec2::X) && close(lay.text, Vec2::new(22.9, 12.75)), "{lay:?}");
        let leader = lay.lines.last();
        assert!(leader.is_some_and(|l| close(l[0], Vec2::new(15.4, 10.0)) && close(l[1], Vec2::new(30.4, 10.0))), "{lay:?}");
        // Upright, it goes beyond the top arrow; reversed points change nothing.
        let up = DimFrame::Linear { p0: Vec2::new(0.0, 10.0), p1: Vec2::ZERO, dir: Vec2::new(0.0, 1.0) };
        let lay = dim_layout_sized(&up, DimText::Across(10.0), &above, half, [None, None]);
        assert!(close(lay.text, Vec2::new(-12.75, 22.9)), "{lay:?}");
        // At the length the arrows flip: inside it fits and stays in the middle, just short of it it moves.
        for sizes in [above, PAPER] {
            for d in [Vec2::X, Vec2::new(0.0, 1.0), Vec2::new(0.6, 0.8)] {
                let flip = 2.0 * sizes.arrow + 2.0 * half_along(&sizes, d, half);
                for (span, moves) in [(flip + 0.01, false), (flip - 0.01, true)] {
                    let f = DimFrame::Linear { p0: Vec2::ZERO, p1: d * span, dir: d };
                    let middle = dim_layout_sized(&f, DimText::At(Vec2::new(0.0, 10.0)), &sizes, half, [None, None]);
                    let free = dim_layout_sized(&f, DimText::Across(10.0), &sizes, half, [None, None]);
                    let inside = middle.arrows[0].1.dot(d) < 0.0;
                    assert_eq!((free != middle, inside), (moves, !moves), "{span} along {d:?}, above {}", sizes.above);
                }
            }
        }
        // Radii and arc lengths take their default place (an angle's is the next test), and a text that has no
        // finite place stays in the middle.
        let others = [
            DimFrame::Radial { center: Vec2::ZERO, radius: 1.0, diameter: true, arc: None },
            DimFrame::ArcLength { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: 0.1 },
        ];
        for o in &others {
            assert_eq!(
                dim_layout_sized(o, DimText::Across(10.0), &above, half, [None, None]),
                dim_layout_sized(o, DimText::Default, &above, half, [None, None])
            );
        }
        for bad in [Vec2::new(f64::INFINITY, 1.0), Vec2::new(f64::NAN, 1.0)] {
            let middle = dim_layout_sized(&f, DimText::At(Vec2::new(0.0, 10.0)), &above, bad, [None, None]);
            assert_eq!(dim_layout_sized(&f, DimText::Across(10.0), &above, bad, [None, None]), middle, "{bad:?}");
        }
        // A place across the line so far out that one point's extension line overflows: the span is NaN, so the
        // text doesn't fit, and its place beyond an arrow isn't finite. The text keeps a finite place.
        let far = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(0.0, f64::MAX), dir: Vec2::X };
        for sizes in [above, PAPER] {
            let lay = dim_layout_sized(&far, DimText::Across(-1e308), &sizes, half, [None, None]);
            assert!(lay.text.x.is_finite() && lay.text.y.is_finite(), "{lay:?}");
        }
    }

    /// A text near an end stands twice an arrow and its gap in from that end's extension line, the
    /// arrows inside and the line broken round it, or above it unbroken; one beyond an end goes past
    /// that end's arrow, the arrows outside, whether it fits in the middle or not (#27222).
    #[test]
    fn a_text_near_or_beyond_an_end_stands_by_that_end() {
        let half = Vec2::new(4.0, 1.75);
        let f = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(100.0, 0.0), dir: Vec2::X };
        let lay = |text: DimText, sizes: &DimSizes| dim_layout_sized(&f, text, sizes, half, [None, None]);
        // Half the text and its gap is 5 along the line: its box's edge 2 arrows and the gap (7) in.
        for (end, x) in [(DimEnd::Low, 11.0), (DimEnd::High, 89.0)] {
            let level = lay(DimText::Near(end, 10.0), &PAPER);
            assert!(close(level.text, Vec2::new(x, 10.0)), "{end:?}: {level:?}");
            assert!(close(level.arrows[0].1, -Vec2::X) && close(level.arrows[1].1, Vec2::X), "inside: {level:?}");
            // The line breaks round it: two strokes after the extension lines.
            assert_eq!(level.lines.len(), 4, "{level:?}");
            assert!(close(level.lines[2][1], Vec2::new(x - 5.0, 10.0)) && close(level.lines[3][0], Vec2::new(x + 5.0, 10.0)), "{level:?}");
            let above = lay(DimText::Near(end, 10.0), &DimSizes { above: true, ..PAPER });
            assert!(close(above.text, Vec2::new(x, 12.75)) && above.lines.len() == 3, "{end:?}: {above:?}");
        }
        // Beyond: 50 to the end, a 5.4 tail and 5, with the arrows outside pointing in.
        for (end, x) in [(DimEnd::Low, -10.4), (DimEnd::High, 110.4)] {
            let beyond = lay(DimText::Beyond(end, 10.0), &PAPER);
            assert!(close(beyond.text, Vec2::new(x, 10.0)), "{end:?}: {beyond:?}");
            assert!(close(beyond.arrows[0].1, Vec2::X) && close(beyond.arrows[1].1, -Vec2::X), "outside: {beyond:?}");
        }
        // Too short to stand 2 arrows in, it stays in the middle while it fits there, and goes beyond its
        // own end where it doesn't.
        let short = |span: f64, end: DimEnd| {
            let f = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(span, 0.0), dir: Vec2::X };
            dim_layout_sized(&f, DimText::Near(end, 10.0), &PAPER, half, [None, None]).text
        };
        assert!(close(short(20.0, DimEnd::Low), Vec2::new(10.0, 10.0)) && close(short(20.0, DimEnd::High), Vec2::new(10.0, 10.0)));
        assert!(close(short(15.0, DimEnd::Low), Vec2::new(-10.4, 10.0)) && close(short(15.0, DimEnd::High), Vec2::new(25.4, 10.0)));
        // Radii and arc lengths take their default place.
        for o in [
            DimFrame::Radial { center: Vec2::ZERO, radius: 1.0, diameter: true, arc: None },
            DimFrame::ArcLength { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: 0.1 },
        ] {
            for text in [DimText::Near(DimEnd::Low, 10.0), DimText::Beyond(DimEnd::High, 10.0)] {
                assert_eq!(
                    dim_layout_sized(&o, text, &PAPER, half, [None, None]),
                    dim_layout_sized(&o, DimText::Default, &PAPER, half, [None, None])
                );
            }
        }
    }

    /// An angle's text near an end stands on its arc, twice an arrow and its gap in from that end's
    /// ray; one beyond an end goes past that end's arrow out of the angle (#27222).
    #[test]
    fn an_angle_text_near_or_beyond_an_end_stands_by_that_end() {
        use std::f64::consts::FRAC_PI_2;
        let half = Vec2::new(4.0, 1.75);
        let f = DimFrame::Angular { vertex: Vec2::ZERO, d0: Vec2::X, sweep: FRAC_PI_2 };
        let level = DimSizes { above: false, ..PAPER };
        let along = half_along(&level, bisector(Vec2::X, FRAC_PI_2).perp(), half);
        let ends: [(DimEnd, fn(f64) -> f64); 2] = [(DimEnd::Low, |a| a), (DimEnd::High, |a| FRAC_PI_2 - a)];
        for (end, from_ray) in ends {
            let lay = dim_layout_sized(&f, DimText::Near(end, 20.0), &PAPER, half, [None, None]);
            assert!((lay.text.len() - 20.0).abs() < 1e-9, "on the arc: {lay:?}");
            assert!((from_ray(lay.text.angle()) * 20.0 - (6.0 + along)).abs() < 1e-9, "{end:?}: {lay:?}");
            assert!(lay.arrows[0].1.dot(Vec2::new(0.0, 1.0)) < 0.0, "inside: {lay:?}");
        }
        // Beyond the clockwise end: its tip at (20, 0), then down out of the angle a tail of 2 arrows,
        // the gap and half the box's height.
        let lay = dim_layout_sized(&f, DimText::Beyond(DimEnd::Low, 20.0), &PAPER, half, [None, None]);
        assert!(close(lay.text, Vec2::new(20.0, -8.75)), "{lay:?}");
        assert!(lay.arrows[0].1.dot(Vec2::new(0.0, 1.0)) > 0.0, "outside, pointing in: {lay:?}");
        let lay = dim_layout_sized(&f, DimText::Beyond(DimEnd::High, 20.0), &PAPER, half, [None, None]);
        assert!(close(lay.text, Vec2::new(-(6.0 + 5.0), 20.0)), "{lay:?}");
    }

    /// Whether any line of `lay`, or a ray from `vertex` along `rays`, comes into the level text box of
    /// half size `half` at `lay.text`. Each piece is checked at 200 points along it.
    fn crosses_text(lay: &DimLayout, half: Vec2, vertex: Vec2, rays: [Vec2; 2]) -> bool {
        let inside = |p: Vec2| (p.x - lay.text.x).abs() < half.x && (p.y - lay.text.y).abs() < half.y;
        let rays = rays.map(|u| vec![vertex, vertex + u * 100.0]);
        let mut pieces = lay.lines.iter().chain(&rays).flat_map(|line| line.iter().zip(line.iter().skip(1)));
        pieces.any(|(a, b)| (0..=200).any(|i| inside(*a + (*b - *a) * (i as f64 / 200.0))))
            || lay.arrows.iter().any(|(tip, dir)| (0..=20).any(|i| inside(*tip - *dir * (PAPER.arrow * i as f64 / 20.0))))
    }

    /// An angle's text with no place of its own that doesn't fit on its arc between the arrows goes beyond
    /// the arrow at the counter-clockwise end, along the arc's tangent there, a gap past the arrow's tail, as
    /// a linear one does (#13937, #13393). It is level, and nothing of the angle reaches into it.
    #[test]
    fn an_unplaced_angle_text_that_does_not_fit_goes_beyond_its_arc() {
        let deg = std::f64::consts::PI / 180.0;
        // The issue's wedge: "10.00°" in 3.5 mm text, 10 mm out from the corner of a 10° angle.
        let (vertex, half) = (Vec2::new(3.0, -2.0), Vec2::new(7.0, 1.75));
        let narrow = DimFrame::Angular { vertex, d0: Vec2::X, sweep: 10.0 * deg };
        let end = Vec2::from_angle(10.0 * deg);
        let out = end.perp();
        // The tip at 10°, then along the tangent there: a tail of 2 arrows, a gap and the box's half reach.
        let want = vertex + end * 10.0 + out * (6.0 + 1.0 + 7.0 * out.x.abs() + 1.75 * out.y.abs());
        for sizes in [PAPER, DimSizes { above: true, ..PAPER }] {
            let lay = dim_layout_sized(&narrow, DimText::Across(10.0), &sizes, half, [None, None]);
            assert!(close(lay.text, want) && lay.text_dir == Vec2::X, "{lay:?}");
            assert!(lay.arrows[0].1.dot(Vec2::new(0.0, 1.0)) > 0.0 && lay.arrows[1].1.dot(out) < 0.0, "outside, pointing in: {lay:?}");
            assert!(!crosses_text(&lay, half, vertex, [Vec2::X, end]), "{lay:?}");
            // Its two rays and its arc with a tail past each arrow: nothing reaches round to the text.
            assert_eq!(lay.lines.len(), 3, "{lay:?}");
        }
        // It moves exactly where it stops fitting: at a radius 0.01 either side of the arrows, the gaps and
        // the box's reach along the arc's middle.
        for sweep in [10.0 * deg, 45.0 * deg, 90.0 * deg] {
            let f = DimFrame::Angular { vertex, d0: Vec2::X, sweep };
            let middle = Vec2::from_angle(sweep * 0.5);
            let tangent = middle.perp();
            let need = 2.0 * PAPER.arrow + 2.0 * (half.x * tangent.x.abs() + half.y * tangent.y.abs() + PAPER.gap);
            for (r, moves) in [((need + 0.01) / sweep, false), ((need - 0.01) / sweep, true)] {
                let lay = dim_layout_sized(&f, DimText::Across(r), &PAPER, half, [None, None]);
                assert_eq!(!close(lay.text, vertex + middle * r), moves, "{} deg at {r}: {lay:?}", sweep / deg);
                let rays = [Vec2::X, Vec2::from_angle(sweep)];
                assert!(!moves || !crosses_text(&lay, half, vertex, rays), "{} deg at {r}: {lay:?}", sweep / deg);
                // Arc lengths here are all over 2.5 arrows, so the arrows go outside only because the text does.
                let out_dir = Vec2::from_angle(sweep).perp();
                assert_eq!(lay.arrows[1].1.dot(out_dir) < 0.0, moves, "{} deg at {r}: {lay:?}", sweep / deg);
            }
        }
        // A negative place out lays out as its size does: the arc doesn't reach round to the middle's far side.
        let laid = |h: f64| format!("{:?}", dim_layout_sized(&narrow, DimText::Across(h), &PAPER, half, [None, None]));
        assert_eq!(laid(-10.0), laid(10.0));
        // A placed text keeps its place, however narrow the angle.
        let at = Vec2::from_angle(5.0 * deg) * 10.0;
        assert!(close(dim_layout_sized(&narrow, DimText::At(at), &PAPER, half, [None, None]).text, vertex + at));
        // An angle of no sweep goes beyond its arrow too.
        let zero = DimFrame::Angular { vertex: Vec2::ZERO, d0: Vec2::X, sweep: 0.0 };
        let lay = dim_layout_sized(&zero, DimText::Across(10.0), &PAPER, half, [None, None]);
        assert!(close(lay.text, Vec2::new(10.0, 6.0 + 1.0 + 1.75)), "{lay:?}");
        // A box of no finite size, or a place as far out as a number goes: a finite layout. An infinite place
        // lays out as a placed text there would; one that isn't a number takes the arrow's length, as a
        // placed one does, and goes beyond.
        for (h, half) in [(10.0, Vec2::new(f64::INFINITY, f64::NAN)), (1e308, half), (f64::NAN, half)] {
            let lay = dim_layout_sized(&narrow, DimText::Across(h), &PAPER, half, [None, None]);
            let mut points = lay.lines.iter().flatten().chain(lay.arrows.iter().map(|(p, _)| p));
            assert!(lay.text.is_finite() && points.all(|p| p.is_finite()), "{h} {half:?}: {lay:?}");
        }
        for h in [f64::INFINITY, f64::NEG_INFINITY] {
            let lay = dim_layout_sized(&narrow, DimText::Across(h), &PAPER, half, [None, None]);
            let placed = dim_layout_sized(&narrow, DimText::At(Vec2::from_angle(5.0 * deg) * h), &PAPER, half, [None, None]);
            assert_eq!(format!("{lay:?}"), format!("{placed:?}"), "{h}");
        }
    }

    #[test]
    fn bad_sizes_lay_out_as_on_a_one_pixel_screen() {
        let one = DimSizes::screen(1.0);
        let half = Vec2::new(2.0, 1.0);
        let finite = |l: &DimLayout| {
            let points = l.lines.iter().flatten().chain(l.arrows.iter().flat_map(|a| [&a.0, &a.1]));
            points.chain([&l.text, &l.text_dir]).all(|p| p.is_finite())
        };
        for bad in [f64::NAN, 0.0, -1.0, 1e308, f64::INFINITY, f64::NEG_INFINITY] {
            let cases = [
                (DimSizes { arrow: bad, ..PAPER }, DimSizes { arrow: one.arrow, ..PAPER }),
                (DimSizes { gap: bad, ..PAPER }, DimSizes { gap: one.gap, ..PAPER }),
                (DimSizes { overshoot: bad, ..PAPER }, DimSizes { overshoot: one.overshoot, ..PAPER }),
                (DimSizes { offset: bad, above: true, ..PAPER }, DimSizes { offset: one.offset, above: true, ..PAPER }),
            ];
            for f in each_kind() {
                for (sizes, fallback) in &cases {
                    let lay = dim_layout_sized(&f, DimText::Default, sizes, half, [None, None]);
                    assert!(finite(&lay), "{bad} in {sizes:?}, {f:?}: {lay:?}");
                    assert!(lay.extensions <= lay.lines.len(), "{bad} in {sizes:?}, {f:?}: {lay:?}");
                    assert_eq!(lay, dim_layout_sized(&f, DimText::Default, fallback, half, [None, None]), "{bad} in {sizes:?}, {f:?}");
                }
                // A screen pixel that big makes every size too big: all fall back together.
                assert_eq!(dim_layout(&f, None, bad, half), dim_layout(&f, None, 1.0, half), "px {bad}, {f:?}");
            }
        }
    }

    /// Where a line from the centre of an upright text box of half size `half` leaves it, along `u`.
    fn exit(half: Vec2, u: Vec2) -> f64 {
        (half.x / u.x.abs()).min(half.y / u.y.abs())
    }

    #[test]
    fn a_line_through_its_text_stops_at_the_text_box() {
        // A leader or a dimension line at an angle stops the gap past the text box's edge, not
        // where the box's farthest corner reaches along it.
        let (px, half) = (0.1, Vec2::new(2.5, 0.8));
        let gap = 3.0 * px;
        let deg = std::f64::consts::PI / 180.0;
        for a in [0.0, 1e-9, 30.0 * deg, 45.0 * deg, 90.0 * deg - 1e-9, 90.0 * deg, 135.0 * deg, 270.0 * deg] {
            let u = Vec2::from_angle(a);
            let want = exit(half, u) + gap;
            for diameter in [false, true] {
                let circle = DimFrame::Radial { center: Vec2::new(5.0, -3.0), radius: 10.0, diameter, arc: None };
                // Text outside: the leader ends `want` short of the text.
                let lay = dim_layout(&circle, Some(u * 30.0), px, half);
                let end = lay.lines[0][lay.lines[0].len() - 1];
                assert!((end.dist(lay.text) - want).abs() < 1e-9, "{a} {diameter}: {} vs {want}", end.dist(lay.text));
                // Text inside: the line breaks `want` either side of it.
                let lay = dim_layout(&circle, Some(u * 4.0), px, half);
                assert_eq!(lay.lines.len(), 2, "{a} {diameter}");
                assert!((lay.lines[0][1].dist(lay.text) - want).abs() < 1e-9 && (lay.lines[1][0].dist(lay.text) - want).abs() < 1e-9);
            }
        }
        // An aligned linear dimension at 0°, 45° and 90°: the line breaks `want` either side of its text.
        for a in [0.0, 45.0 * deg, 90.0 * deg] {
            let dir = Vec2::from_angle(a);
            let f = DimFrame::Linear { p0: Vec2::ZERO, p1: dir * 100.0, dir };
            let lay = dim_layout(&f, Some(Vec2::new(0.0, 10.0)), px, half);
            let want = exit(half, dir) + gap;
            assert_eq!(lay.lines.len(), 4, "{a}");
            assert!((lay.lines[2][1].dist(lay.text) - want).abs() < 1e-9, "{a}: {} vs {want}", lay.lines[2][1].dist(lay.text));
            assert!((lay.lines[3][0].dist(lay.text) - want).abs() < 1e-9);
            // Pulled out past the extension lines: the leader along the line reaches it too.
            let lay = dim_layout(&f, Some(Vec2::new(80.0, 10.0)), px, half);
            assert_eq!(lay.lines.len(), 4, "{a}");
            assert!((lay.lines[3][1].dist(lay.text) - want).abs() < 1e-9, "{a}: {} vs {want}", lay.lines[3][1].dist(lay.text));
        }
        // Whether the text fits between the arrows still goes by the whole box: at 45° a 6 long
        // dimension fits the line's crossing of the box (2.86 with the gaps) but not its corners.
        let dir = Vec2::from_angle(45.0 * deg);
        let l = dim_layout(&DimFrame::Linear { p0: Vec2::ZERO, p1: dir * 6.0, dir }, Some(Vec2::new(0.0, 10.0)), px, half);
        assert!(close(l.arrows[0].1, dir) && close(l.arrows[1].1, -dir), "arrows outside: {:?}", l.arrows);
    }

    #[test]
    fn hostile_text_boxes_lay_out_finite() {
        let frames = [
            DimFrame::Radial { center: Vec2::ZERO, radius: 10.0, diameter: false, arc: None },
            DimFrame::Radial { center: Vec2::ZERO, radius: 10.0, diameter: true, arc: Some((0.0, 1.0)) },
            DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(70.0, 70.0), dir: Vec2::new(1.0, 1.0) * std::f64::consts::FRAC_1_SQRT_2 },
            DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(100.0, 0.0), dir: Vec2::X },
        ];
        let sizes = [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, 1e-300, f64::MAX];
        let texts = [Vec2::new(20.0, 20.0), Vec2::new(3.0, 0.0), Vec2::new(0.0, 1e-9), Vec2::new(300.0, 10.0), Vec2::new(-300.0, -10.0)];
        for f in &frames {
            for (hx, hy) in sizes.iter().flat_map(|x| sizes.iter().map(move |y| (*x, *y))) {
                for text in texts {
                    let lay = dim_layout(f, Some(text), 0.1, Vec2::new(hx, hy));
                    let mut points = lay.lines.iter().flatten().chain(lay.arrows.iter().map(|(p, _)| p));
                    assert!(lay.text.is_finite() && points.all(|p| p.is_finite()), "{f:?} {hx} {hy} {text:?}: {:?}", lay.lines);
                    assert!(lay.extensions <= lay.lines.len(), "{f:?} {hx} {hy} {text:?}: {lay:?}");
                }
            }
        }
    }

    /// Each kind lays out its extension lines (ISO 129-1) first and counts them, so a reader can tell
    /// them from its dimension lines: a linear one's two, none when both would have no length; a
    /// radius's extension of its arc when its arrow is past the arc's end, none on the arc or on a
    /// whole circle; an angle's two rays; an arc length's two; a half axis's as the linear dimension it
    /// is drawn as. Each starts at what it measures, out by the gap (an angle's ray by its own rule).
    #[test]
    fn each_kind_counts_its_extension_lines_first() {
        use std::f64::consts::{FRAC_PI_2, PI};
        // On a screen of one pixel: a 9 arrowhead, a 3 gap, a 4 overshoot and 22 across.
        let (px, half) = (1.0, Vec2::new(2.0, 1.0));
        let starts = |l: &DimLayout| l.lines.iter().take(l.extensions).map(|line| line[0]).collect::<Vec<_>>();

        // 10 above an 80 long line: from the gap above each end (3) to the overshoot past the line (14).
        let linear = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(80.0, 0.0), dir: Vec2::X };
        let lay = dim_layout(&linear, Some(Vec2::new(0.0, 10.0)), px, half);
        assert_eq!(lay.extensions, 2, "{lay:?}");
        assert!(close(lay.lines[0][0], Vec2::new(0.0, 3.0)) && close(lay.lines[0][1], Vec2::new(0.0, 14.0)), "{lay:?}");
        assert!(close(lay.lines[1][0], Vec2::new(80.0, 3.0)) && close(lay.lines[1][1], Vec2::new(80.0, 14.0)), "{lay:?}");
        // On the line it measures, both have no length and neither is laid out; the line still is.
        let flat = dim_layout(&linear, Some(Vec2::ZERO), px, half);
        assert!(flat.extensions == 0 && !flat.lines.is_empty(), "{flat:?}");

        // A quarter arc of radius 10 from 0° to 90°, its radius's text 20 out at 135°: the arc continued
        // from its 90° end, (0, 10). At 45° the arrow is on the arc, and a whole circle has no ends.
        let arc = DimFrame::Radial { center: Vec2::ZERO, radius: 10.0, diameter: false, arc: Some((0.0, FRAC_PI_2)) };
        let past = dim_layout(&arc, Some(Vec2::from_angle(0.75 * PI) * 20.0), px, half);
        assert_eq!(past.extensions, 1, "{past:?}");
        assert!(close(starts(&past)[0], Vec2::new(0.0, 10.0)), "{past:?}");
        assert_eq!(dim_layout(&arc, Some(Vec2::from_angle(0.25 * PI) * 20.0), px, half).extensions, 0);
        let circle = DimFrame::Radial { center: Vec2::ZERO, radius: 10.0, diameter: false, arc: None };
        assert_eq!(dim_layout(&circle, Some(Vec2::new(-20.0, 0.0)), px, half).extensions, 0);

        // An angle of 1 radian from +x, its text 48 out by default: each ray from 0.15 of 48 out (7.2,
        // short of three gaps, 9).
        let angle = DimFrame::Angular { vertex: Vec2::ZERO, d0: Vec2::X, sweep: 1.0 };
        let lay = dim_layout(&angle, None, px, half);
        assert_eq!(lay.extensions, 2, "{lay:?}");
        assert!(close(starts(&lay)[0], Vec2::X * 7.2) && close(starts(&lay)[1], Vec2::from_angle(1.0) * 7.2), "{lay:?}");

        // An arc of radius 10 from 0.5 by 2 radians, its text 10 + 20 out by default: each end's line
        // from the gap past the arc (13).
        let arc_length = DimFrame::ArcLength { center: Vec2::ZERO, radius: 10.0, start: 0.5, sweep: 2.0 };
        let lay = dim_layout(&arc_length, None, px, half);
        assert_eq!(lay.extensions, 2, "{lay:?}");
        assert!(close(starts(&lay)[0], Vec2::from_angle(0.5) * 13.0) && close(starts(&lay)[1], Vec2::from_angle(2.5) * 13.0), "{lay:?}");

        // A half axis 8 long up +y, its text at (10, 4): the linear dimension from the centre to (0, 8),
        // 10 to its right, its extension lines from the gap right of each end (x 3).
        let half_axis = DimFrame::HalfAxis { center: Vec2::ZERO, dir: Vec2::Y, len: 8.0 };
        let to_end = DimFrame::Linear { p0: Vec2::ZERO, p1: Vec2::new(0.0, 8.0), dir: Vec2::Y };
        let lay = dim_layout(&half_axis, Some(Vec2::new(10.0, 4.0)), px, half);
        assert_eq!(lay, dim_layout(&to_end, Some(encode_text(&to_end, Vec2::new(10.0, 4.0))), px, half));
        assert_eq!(lay.extensions, 2, "{lay:?}");
        assert!(close(starts(&lay)[0], Vec2::new(3.0, 0.0)) && close(starts(&lay)[1], Vec2::new(3.0, 8.0)), "{lay:?}");
    }
}
